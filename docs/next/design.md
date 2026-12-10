# Crtalo next: drawing like a hand, and the editor it is missing

Proposal, 2026-12-03. Based on `main` at `9065498`, the fox MCP run and the two in-editor fish runs. Nothing in the repo has been changed.

## 1. What the tests showed

| | |
|---|---|
| **Today.** The fox from the MCP test, as rendered. | **Same model points**, new ink engine. The line now reads as a hand; the drawing is still wrong. |
| **Staged plan + ink engine** (prototype). | **Same strokes drawn by the real Crtalo binary**, as 5,544 variable-width segments. Rune needs no GPU work. |


Prototype replay, 18 s. Construction, contour, detail, marker colour, shade.

There are two separate problems. **Line quality** is ours to fix in the renderer and needs no model. **Drawing quality** comes from what we tell the model, what it can see, and whether it gets a second look. Smoothing alone will not rescue a bad plan.

The comparison has a confound: a different model planned the after picture, and it wrote that plan knowing the proposed format. It shows the format and engine can carry a good drawing, not how much each model will improve.

| Measure | Human | Today | Prototype |
|---|---|---|---|
| Median turn per vertex | under 2° | 25.7° (23 px straight segments) | 0.8° |
| Speed vs curvature slope | about −0.33 | 0.00 | −0.15 (needs tuning) |
| Pen-up gap variation (CV) | high | 0.00 (constant 35 units) | 0.61 |
| Width variation in a stroke (CV) | visible | 0.00 | 0.22 |

### Why it looks mechanical

| Cause | Evidence |
|---|---|
| Strokes are raw polylines | `view.rs:461` passes model points straight to `Shape::stroke`. Rune already has `Path::cubic_to` and `stroke_path`. |
| One width, no pressure, no texture | `Style` (`scene.rs:79`) has a single `stroke_width`; `roughness` is stored and never drawn. |
| Closed strokes cannot be filled | Freehand ignores `fill`, so body, tail and head show through each other. |
| Replay timing is constant | `replay.rs:72-98`: time is proportional to length, one sine wobble, identical 35-unit pauses, 12 fps (`service.rs:390`). It does not slow in corners or pause to think. |
| The pen tip is an 8 px dot | It travels in straight lines between strokes. |
| User strokes drop timing | `Gesture::Stroke` (`app.rs:792`) keeps x and y only, so even a real person's drawing cannot replay at their rhythm. |

### Why the drawing itself is wrong

| Cause | Evidence |
|---|---|
| The model never looked | Fox run: one `create_drawing`, one status poll, no preview (the test prompt said to skip it at first, and it never went back). The MCP has no revise tool, so a fix means resending everything. |
| **The editor's snapshot misses the drawing** | `ai.rs:404` renders a fixed 1200×800 from the top-left of the viewport. In the fish runs the pointer was outside it. Below left is what the "make another fish eat this fish" model was given. |
| **Ellipses render as pills** | `view.rs:536` draws an ellipse as a rounded rect. The fish body is a capsule for that reason. |
| **Dark ink is recoloured** | `view.rs:448` replaces any dark stroke with lilac in dark mode. Requested dark brown would have come out violet. |
| **Wrong keys are dropped silently** | `Element` and `Style` accept unknown fields, so `color`, `stroke_color` or `opacity` do nothing and the default violet applies. The fox plan had no `style` at all, despite orange and brown being requested. |
| The prompt forbids drawing | `ai.rs:26`: "Prefer clean geometry, editable shapes and UI primitives" and apply a patch "ONCE". Both fish are ellipses, diamonds and lines with no pen strokes. |
| Contradictory contract | The system prompt asks for COMPLETE elements; the tool says partial updates are merged. First fish patch: 15 half-elements with four IDs sent twice, rejected with only "missing field `w`". |
| Sizes are not checked | All 11 fox strokes declare a box larger than their points (one says 400×300, really 249×205), which breaks selection and resize. |
| Output theme is accidental | `service.rs:375` passes no theme, so the fox came out on a dark background. |

| | |
|---|---|
| What the model saw (re-rendered from the recorded scene and viewport). | What was on the canvas. |

## 2. Ink engine (`src/ink/`)

One pure function, used by the window, PNG, replay and exports: `ink(stroke, hand, seed) -> samples[x, y, width, t]`. Seed is the element ID, so renders are stable and golden-testable.

1. **Fit.** Centripetal Catmull-Rom through model points, keeping real corners (over about 60°). SVG path `d` strings are accepted too, because models write curves better than long point lists.
2. **Hand.** Low-frequency wobble, small tremor, overshoot at ends, imperfect closure. Long contours split into overlapping strokes.
3. **Motion.** Speed follows curvature (two-thirds power law), starts and ends slowly, and long strokes run faster than short ones. Pen-up travel follows Fitts's law along a slight arc, with longer pauses between objects and stages.
4. **Pressure.** Derived from speed plus a taper at both ends, or real pressure when recorded.
5. **Brush.** `ink`, `pencil`, `brush`, `marker`, `highlighter`. Markers and highlighter draw inside an element with opacity, which Rune composites once, so overlaps do not double up.
6. **Colouring.** `fill_style: none | solid | hatch | marker`. Hatch and marker generate zig-zag passes that stay slightly inside the line, so colouring replays as strokes.
7. **Lettering.** A single-stroke font for handwritten text, so labels are written letter by letter instead of popping in.

**Hands:** `clean` (diagrams), `careful`, `sketch`, `loose`, and **`mine`**: draw six calibration strokes once and Crtalo measures your speed, wobble, overshoot, taper and slant. AI drawings then come out in your hand.

**Replay** runs at 30 fps with a real pencil, marker or pen cursor with a shadow that lifts between strokes. To hit a target duration it shortens pauses first and only then speeds up the hand. `natural` keeps true timing.

Performance: draw one cached `Shape` per stroke. The proof above used one canvas per segment and took 333 ms CPU in a debug build, which is the wrong way to ship it.

## 3. AI and MCP

### Staged drawing with a second look

`read reference -> construction -> contour -> LOOK -> correct -> detail -> colour -> shade -> LOOK -> finish`

All stages belong to one run and commit as **one undo step**, as today. The model may stage several patches before finishing.

| Tool (headless and editor share these) | Purpose |
|---|---|
| `canvas_open {title, size, paper, theme, file?}` | Start or continue a drawing. Returns id and revision. |
| `draw {stage, group, strokes[]}` | Each stroke: `points` or `d`, plus brush, colour, size, hand, closed. Returns measured bounds and **warnings** (off canvas, unstyled, few points, open region). |
| `fill {region, style, color, angle}` | Region is stroke IDs or a path. |
| `letter {text, at, size, hand}` | Handwritten text as strokes. |
| `look {crop?, scale?, grid?, ids?, beside_reference?}` | Picture of the region that matters, with an optional labelled coordinate grid. |
| `revise {move, scale, replace, delete}` | Change a part without resending the rest. |
| `place {image \| code \| mermaid \| svg}` | See section 5. |
| `wait {job, seconds}` | Replaces tight polling. Returns the preview when ready. |
| `export {png, svg, pdf, mp4, gif}` | Theme, background, crop-to-content and scale are explicit. |
| `list`, `open_in_editor` | Find earlier drawings, open one in the app. |

`create_drawing` stays for compatibility and simple diagrams. Add MCP `prompts` and a `crtalo://guide/drawing` resource with craft rules: big masses first, far to near, hidden lines are not drawn, light source, 30–90 strokes for an animal, always colour when asked, always `look` before finishing. Reject unknown fields with "did you mean `stroke`?", and report every bad element at once.

### One entry and one agent; modes are internal

The AI panel has one entry: Ctrl+K, the AI button, or Ask AI on the region or selection bar. Generate and Beautify are gone, and so are the Draw, Annotate, Diagram and Tidy tabs. One agent has every editing tool the headless MCP has, plus the crtalo skill, and it works like a headless chat: it picks the workflow itself.

The working modes below stay internal. They set defaults and warnings, as the headless `canvas_open` `mode` argument does, and the panel does not show them as tabs.

| Internal mode | Behaviour |
|---|---|
| **Draw** | Pen strokes and stages. Shapes only if asked. |
| **Annotate** | Marks over an image or code without altering it, anchored so marks move with it. |
| **Diagram** | Clean or sketch shapes with bound connectors. |
| **Tidy** | Cleaning up existing shapes, including "ink over my sketch" and "recognise shapes". The deterministic Tidy (grid, alignment, spacing, straightening; no model) is a button on the region or selection bar and is shared with the MCP `tidy` tool; it is not an AI mode. |

Scope is the only limit on where the agent works: nothing selected is the whole canvas (it may edit and add); a selection is its bounds plus a margin (it may change only the selected elements and what it adds); a marked region is that region.

### It should feel like working next to someone

- Strokes appear live at hand speed with a named AI cursor, instead of a spinner followed by everything at once.
- **Pause, Take the pen, Redo stage, Stop.** Taking the pen pauses the AI. Today any canvas gesture cancels the run (`app.rs`, `Phase::Down`).
- Follow-ups ("make the tail bushier") keep the same run context and selected strokes.
- Snapshot framing: viewport plus selection plus pointer, at the real window size, with a second whole-canvas thumbnail.
- **Live canvas from chat**, off by default: a per-window "Let OpenCode chats draw here" switch, using the same tools.

## 4. Editor



Concept mock. The annotations, boxes and lettering in it come from the prototype engine.

**Colour.** Stroke and fill palettes, hex field, eyedropper (hold Alt), recent and per-document palette, opacity. Pen settings persist before drawing; today the pen is always violet at 2 px and only three fills exist. Add an `auto` ink token: only `auto` adapts to dark mode, explicit colours never change. Paper colour is a document setting. Palette sets: Default, Warm marker, Blueprint, Print-safe, colour-blind safe, and from image.

**Tools.** Existing shortcuts stay.

| Missing today | Key | Notes |
|---|---|---|
| Line, diamond buttons | `L`, `G` | Kinds exist but have no button or key. |
| Brush family, highlighter | `P`, `M` | |
| Eraser | `E` | Stroke erase and partial erase. Stylus eraser later. |
| Hand / Space-drag, Fit, zoom to selection | `H`, `Shift+1/2` | `zoom_by` (`app.rs:959`) currently zooms around the top-left corner. |
| Marquee, lasso, select all | drag, `Ctrl+A` | |
| Group, lock, order, align, distribute | `Ctrl+G`, `Ctrl+[` `]` | |
| Eight handles, rotate, flip | | One corner handle today. |
| Arrow nudge, snap guides, grid snap | arrows, `Ctrl` | |
| Elbow and curved connectors, labels, arrowhead styles | `A` | |
| Inline text, size, font, wrap, alignment | `T` | Text is a modal, fixed at 14 px, and overflows its box. |
| Sticky note, frame | `S`, `F` | Frames double as slides and export regions. |
| Image, code, eyedropper, laser | `I`, `\``, `Y`, `Q` | |
| Hold-to-snap | pen | Hold at stroke end: rough circle becomes a circle. |
| Layers and object list | | Also the keyboard route promised in `DESIGN.md`. |

**Copy and paste.** Nothing exists today: no copy, cut, paste or duplicate.

- `Ctrl+C/X/V/D`, Alt-drag duplicate, paste-in-place `Ctrl+Shift+V`, copy and paste style `Ctrl+Alt+C/V`.
- The clipboard holds typed JSON as text (Rune writes one form per copy on Linux). New IDs, connectors remapped when both ends are included.
- Copy as PNG, SVG, Mermaid, or handwritten text.

## 5. Paste anything

Paste at the pointer. Detect, insert the best guess, then show a small chooser to switch: *Shapes · Code · Picture · Text*.

| Pasted | Becomes |
|---|---|
| Crtalo or Excalidraw JSON | Editable elements |
| PNG, screenshot, image file | Image |
| SVG | Editable paths, or picture |
| Mermaid, SQL DDL, docker-compose, OpenAPI | Editable diagram, bound arrows, auto layout |
| Other architecture (PlantUML, D2, Terraform, k8s, ASCII art, prose) | "Diagram this" through AI |
| Code | Code card |
| CSV or Markdown table | Table |
| URL or plain text | Link card or text |

**Images.** Rune already decodes and draws images and reads clipboard PNGs on Linux. Crop, opacity, lock, replace. Marks drawn over an image attach to it and move, scale and export with it. Annotation kit: arrow, box, numbered steps, spotlight, magnifier, **redact** (destroys the pixels on export, not a removable blur). **Trace mode** dims and locks the image as an underlay. AI can annotate it, trace it as strokes, or turn a whiteboard photo into editable shapes. Files dragged from a file manager do not reach native Wayland windows in Rune, so paste and an Insert button come first.

**Code cards.** Language detection, line numbers, highlighted lines, theme, optional `path:start-end` link with a "changed on disk" badge. Arrows bind to a **line**, so a connector can run from line 4 to a box. Highlighting comes from `rune-kit::syntax`. Draw over it freely. The current replay shows the finished card rather than typing it in; typed card text is a later pass.

**Architecture.** `rune-mermaid` parses 17 diagram types but only exposes a finished picture; its parser is private. Use it for *Picture* now, write our own flowchart, sequence and ER parsers for *Shapes*, and offer the exposure upstream. Keep the source on the group so "edit as Mermaid" round-trips until shapes are changed by hand.

## 6. More

- **Omarchy capture:** `crtalo annotate -` reads a PNG from stdin, so `grim -g "$(slurp)" - | crtalo annotate -` can be one keybinding. Copy result on close.
- **Presentation:** frames as slides, replay a stage per click, laser that fades.
- **Voice-over:** record narration while drawing, export one MP4.
- **Stroke library:** save a drawing as a stamp ("my server icon") that AI may also use.
- **Pressure and tilt.** Rune's `Drag` has none, and neither do the newer revisions cached here. `x11rb` is already a dependency, so reading XInput2 pressure under XWayland is worth a spike. **Timing needs no Rune change** and should be recorded now.
- **History** with named versions, and a visual diff of what the AI changed.
- **Recovery** for unsaved drawings, which are lost on close today.
- **Export** crop-to-content, 2x, transparent, SVG, PDF. PNG is fixed at 1200×800 and can miss the drawing.

## 7. Document v2

```jsonc
{ "version": 2, "meta": { "paper": "#fbf8f1", "palette": ["#3a241a"] },
  "elements": [
    { "id": "s1", "kind": "freehand", "brush": "ink", "hand": "sketch", "closed": false,
      "points": [[0,0],[12,4]], "pressure": [0.2,0.7], "time_ms": [0,16],
      "author": "ai", "stage": "contour", "group": "head",
      "style": { "stroke": "#3a241a", "fill": "transparent", "fill_style": "none", "width": 4.6, "opacity": 1 } },
    { "id": "i1", "kind": "image", "asset": "sha256-9f…", "crop": [0,0,1,1], "locked": true },
    { "id": "c1", "kind": "code", "lang": "rust", "text": "…", "highlight": [4], "source": "src/retry.rs:10-17" } ] }
```

v1 loads unchanged with `hand: clean`. Optional fields are omitted when default. Images are embedded in the JSON as base64 (document version 3), so the file alone is the whole drawing. Version 2 kept them beside the document as `name.assets/<sha256>.png`; that layout is still read but no longer written.

## 8. Build order

| Step | Contents | Rough size |
|---|---|---|
| **0. Truth fixes** | Real ellipses, no ink recolouring, freehand fill, strict fields and full error lists, computed bounds, text wrap, snapshot framing, explicit theme, prompt contradiction | 1 day |
| **1. Ink engine** | Section 2, replay, record timing, hand-drawn rects and arrows | 3–4 days |
| **2. AI protocol** | Draw mode, stages, `look`, `revise`, guide resource, live strokes, take the pen | 3 days |
| **3. Editing basics** | Style panel, palette, clipboard, marquee, group, order, handles, eraser, inline text | 4 days |
| **4. Paste anything** | Images and annotation, code cards, Mermaid and DDL | 4 days |
| **5. Extras** | My hand, capture command, exports, frames, live chat canvas, pressure spike | as wanted |

Steps 1 and 3 can run in parallel worktrees once step 0 has landed. Step 3 should go through `app.rs` first, since tools and clipboard both touch it.

## 9. How we know it worked

- **Measured:** the four numbers in section 1, as tests. Slope between −0.25 and −0.4, gap CV above 0.3, no unflagged turn above 15°.
- **Golden images:** every brush, hand, fill style and theme.
- **Fixed prompt set:** fox, fish, cat face, coffee cup, bicycle, hand, house, checkout flow, annotated screenshot, whiteboard photo. Run on three models. A separate vision model grades recognisability, colour adherence and "drawn by a person or a program?" without knowing which build made it.
- **Adherence checks, no model:** asked-for colours present, drawing at least 35% of the canvas, nothing off canvas, at least one `look` before finish.
- **Regression:** the "second fish" prompt with the pointer past x = 1200 must include both fish in its snapshot.

## 10. Decisions

1. **Image storage:** decided: always embedded in the document (version 3). No sidecar folder, and no Single file option.
2. **Live canvas from chat:** opt-in per window (recommended) or keep headless only.
3. **Default look:** sketch for Draw, clean for Diagram (recommended), or one look everywhere.
