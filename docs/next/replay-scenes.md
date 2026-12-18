# Replay scenes: a camera that follows the drawing

Proposal, 2026-12-05; decisions confirmed the same day (section 10). Based on `main` at `483bc89` and the feature tour video
(`~/Videos/crtalo-feature-tour-2026-12-05.mp4`, 2:08). Nothing in the code has been changed.

## 1. The problem

The first 1:45 of the tour works because the window follows each chapter at 100%: ink, shapes, insert,
lanes, paste, picture, timeline, pins, tidy. Every chapter fills the frame and its labels are readable.
The replay at the end works differently. It fits the whole drawing into one fixed frame, about 31% in a
1440×900 window. The 16-unit labels end up about 5 px tall, and most of each frame is canvas the pen
hasn't reached yet.

The cause is that a replay has one camera for its whole length. `look::Frame` is chosen once from
`crop` (drawing, page or selection), and every video frame uses it. The in-app replay bar does the same:
it never moves the viewport.

## 2. The idea

You mark **numbered areas (scenes)** on the canvas. The replay plays them in order. For each scene the
camera:

1. **glides** to the scene so it fills the frame,
2. **draws** the elements in that scene, scaled to fit the time the scene gets,
3. **holds** briefly, then glides to the next scene.

At the end, an optional **overview** pulls back to the whole drawing, like the tour's last shot.

```
 ┌─1 Ink──────┐   ┌─2 Shapes───┐   ┌─3 Insert───┐
 │ ♡  ~~~~    │──▶│ [Idea]→(●) │──▶│ (DB)→[ERD] │──▶ … ──▶ overview
 └────────────┘   └────────────┘   └────────────┘
   glide · draw · hold   glide · draw · hold
```

## 3. Model

### Scene element

A new element kind, `scene`: a rectangle with a number, a label and a few replay settings. It is part of the
document, so it can be edited, undone and saved, and the headless service can see it. It is **never
painted** in PNG, SVG or PDF exports, in a replay, or in a presentation. In the editor, scenes sit on their
own **Scenes layer** with a show/hide toggle (section 6). While the layer is shown, scenes are drawn, can be
selected, moved and resized, and the Scene tool adds new ones. While it is hidden, scenes are invisible and
cannot be clicked, so they never get in the way of drawing.

```jsonc
{ "kind": "scene", "id": "s2", "x": 520, "y": 120, "w": 760, "h": 475,
  "label": "Shapes",
  "scene": { "order": 2, "hold": 0.6, "transition": "glide" } }   // transition: glide | cut
```

`order` is explicit. Scenes are not numbered by document order, because front/back reordering would then
quietly change the scene order. Renumbering works like pins do now: delete scene 3 and scenes 4, 5, … move
up one.

Frames remain visible objects. **Fallback:** a drawing with no scenes uses its frames as scenes, in the
same order presentation already uses. So a drawing laid out as frames gets a following camera for free.

### Which elements belong to which scene (one rule, used everywhere)

- An element belongs to the **lowest-numbered scene that contains its centre**. This is the same centre
  test `replay_slide` uses today. It moves into a shared `scenes::assign`, and `replay_slide` calls it.
- A **bound connector** belongs to the latest of three scenes: its own, its start's and its end's. It is
  never drawn before both ends, which matches the existing linked-arrow deferral.
- A scene that gets **no new elements** is a camera move only. Because a scene inside an earlier one draws
  nothing new, "zoom in on the ERD after drawing the whole flow" needs no extra feature.
- **Unassigned elements** are drawn during the closing overview by default. Options: `rest: overview |
  first | skip`.

## 4. Timing

`ScenePlan` wraps the existing `ReplayPlan`. The only change inside `ReplayPlan` is the order of parts:
a stable sort by (scene, current order). The ink timeline itself stays as it is. `ScenePlan` maps
**video time** to **(ink time, camera rectangle)** through a list of segments:

| Segment | Ink | Camera |
|---|---|---|
| `Move{from,to}` | frozen | eased glide (or cut) |
| `Draw{scene, ink a..b}` | runs a→b, linearly stretched to the segment length | fixed on the scene |
| `Hold` | frozen | fixed |
| `Overview` | remaining unassigned ink | eases out to the whole drawing |

How time is split for a total length `T`:

- Moves take 0.5–1.1 s, by log distance. Holds take `scene.hold` (0.6 s default, 1.2 s after the last
  scene).
- The time left over is shared between scenes in proportion to their natural ink time, with at least
  1.5 s per scene. With **Natural** pace there is no stretch, and `T` is whatever the parts add up to.
- Today's 60 s limit (`spec::MAX_SECONDS`) is too short for a tour: 13 chapters would get about 4 s each.
  Scene replays get **180 s**. Plain replays keep 60 s. Rendering already runs in parallel segments
  (`canvas_api/segments.rs`), and `camera_at(t)` is pure, so the segments stay independent.

## 5. Camera

The camera is **one shared module**, `src/camera.rs`. `fit`, `ease` and `lerp` move there from
`app/present.rs`, and `ScenePlan::camera_at(t)` is added. Present, the in-app replay and export all use it,
so all three show the same picture.

- **Fit:** the scene rectangle is grown to the output's aspect ratio, with a 6% margin. Zoom is capped at
  2×, so a tiny scene doesn't fill the frame with blown-up ink.
- **Glide:** an eased pan and zoom. When the next scene is more than about 1.5 frame widths away, the
  camera follows the van Wijk–Nuij arc: it zooms out on the way and back in on arrival. You see where you
  are going, and a long pan doesn't smear the frame.
- **Cut:** an instant change. Use it for scenes that are far apart, or for a chapter break.

## 6. Editor UI

| Where | What |
|---|---|
| Toolbar, next to Region | **Scene tool.** Drag a rectangle to make a scene. It snaps to the export aspect (16:10 by default); hold Shift for a free rectangle. |
| Region tool bar | **Make scene** next to Tidy: the region you just marked becomes the next scene. |
| **Scenes layer toggle** (Layers panel header, and View → Show scenes) | Shows the Scenes layer for editing. When shown, each scene is a dashed accent outline with a numbered badge at the top left (`2 · Shapes`) that can be selected, moved, resized and deleted like a shape, and the Scene tool is enabled. Choosing the Scene tool turns the layer on. When hidden, scenes are not drawn and not hit-tested. Never exported. |
| **Scenes panel** (a tab next to Layers) | Numbered rows. Drag a row to reorder; rename; hold and transition per scene. Also **Suggest scenes**, **Play from here**, and the `rest` choice. |
| Replay bar | Numbered ticks on the scrubber. `[` `]` or 1–9 jump to a scene. The camera follows; if you pan or zoom yourself it stops following and a **Follow** chip appears to resume. |
| Present | Slides are scenes, then frames, then the whole drawing. "Replay this slide" replays that scene's elements. |
| Export dialog | **Camera: Fixed / Scenes** (Scenes is chosen when scenes exist), and **Captions**. With Captions on, the scene label shows as a small lower-third while that scene is on screen; it is off by default. With App window on, the drawn window's viewport and zoom readout follow the camera too, which is what the tour's first part looks like. |

**Suggest scenes** makes the showcase case one click. It groups content by spatial gaps: bounding boxes
are grown by about 120 units and overlapping ones merged. The groups are ordered by their earliest element
in the document, and each is fitted to the aspect. On the tour drawing (`crtalo-tour-source/full.json`)
this should find the chapters, because each chapter was panned to empty space. You review the suggestion
and edit it; nothing is applied silently.

## 7. MCP and headless

- A new tool, **`scenes`**: `{set:[{id?, at, box, label?, hold?, transition?}], order:[ids], delete:[ids],
  suggest:true}`. It returns the numbered list and how many elements each scene holds. `revise` can move
  and resize scenes like any other element.
- In **`export`**, `camera: "auto" | "fixed" | "scenes"`. `auto` means scenes when any exist (or frames,
  through the fallback), otherwise fixed. Two more parameters: `captions` (bool) and `rest`. `seconds`
  goes up to 180 with scenes.
- `get_state` lists scenes in its summary. `look` with `crop:"s2"` shows exactly what the camera frames.
- The skill files (`export-and-replay.md`, `function-reference.md`) get a short "replay a tour" recipe: lay out
  chapters apart → `scenes {"suggest":"apply"}` → `look` each scene → `export mp4 camera:scenes`.
- Schema: `kind:"scene"` plus an optional `scene` object. Before this ships, check how older builds treat
  an unknown kind. They should skip it, not refuse the file.

## 8. Build order

1. **Core.** `scenes::assign`, `ScenePlan` (segments, time map, `camera_at`), and `src/camera.rs`
   extracted from present. Then `export camera:scenes` in the headless renderer and the `scenes` MCP tool.
   Prove it on `full.json`.
2. **Playback.** The replay bar follows the camera and gets scrubber ticks and scene keys. Present uses
   scenes. `replay_slide` uses the shared assignment.
3. **Authoring.** Scene tool, badges, Scenes panel, Region → Make scene, Suggest scenes, export dialog
   controls.
4. **Polish.** The zoom-out arc for long glides, captions, and the camera driving the chrome viewport.

## 9. How we know it worked

- With suggested scenes, the tour drawing rendered at 1280×800 has every label at least 12 px tall in
  the frame at the middle of its scene (measured from decoded MP4 frames).
- During `Move` and `Hold` segments the ink is frozen: consecutive frames differ only by the camera
  transform.
- A parallel segmented render gives the same frames as a single-process render.
- Present, the replay bar and export return the same camera rectangle for the same scene and time (one
  unit test across all three).
- A connector between scenes 2 and 4 first shows up in scene 4. A scene inside scene 1 draws no ink.
- A drawing without scenes or frames exports exactly as it does today.

## 10. Decisions (confirmed 2026-12-05)

1. **A new invisible `scene` kind, with frames as a fallback**, on its own Scenes layer with a show/hide
   toggle for adding, moving and resizing scenes.
2. Unassigned elements are drawn in the **closing overview** by default.
3. A **180 s** limit for scene replays; plain replays keep 60 s.
4. Captions are **off** by default.
