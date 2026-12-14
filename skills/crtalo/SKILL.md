---
name: crtalo
description: Draw, sketch, illustrate, diagram, chart or annotate with Crtalo, the local drawing app, through its crtalo-headless MCP tools. Use this whenever the person asks to draw, sketch or doodle something by hand (an animal, a person, an object, a scene), to make a flowchart, sequence, swimlane or architecture diagram, a database or ERD (entity relationship) diagram with cardinalities, a chart (bar, line, area, pie, donut, scatter, function plot) or timeline, a UI wireframe or mockup, to circle, label or annotate a screenshot or picture, to organise scenes for a feature tour or full-screen presentation, to export a drawing as PNG, SVG or PDF, to make a replay video (mp4) or GIF (with speed or scene camera controls), or to continue or edit an existing Crtalo drawing. Also use it whenever Crtalo, canvas_open, draw, fill, look or finish is mentioned.
---

# Crtalo

Crtalo keeps each drawing on this computer as an editable document. You work on it through the `crtalo-headless` MCP tools: open a drawing, add strokes or shapes in calls, look at the picture, fix what is wrong, finish, export. Each call that changes a drawing takes the `revision` from the previous answer. Each answer lists measured bounds, coverage and warnings. Read the warnings before you go on.

If the server lists a `script` tool, read `scripting.md` and prefer scripts for multi-step work. Batch related shapes and arrows in one `canvas.shapes` call. For a bulk edit, select all matches with `canvas.query`: even full `get_state` returns a limited page. Look at the result, then correct it with small edits (`canvas.erase`, `canvas.revise`). Check `kept` versus `rolled_back` on failure and use the returned revision. A single program may advance it several times.

Use ordinary tools for single edits when listed. In the compact profile, `tool_reference` describes the tools available inside `script` and the session/job tools called directly; use `canvas.<tool>` there without the outer `id` or `revision` (name element targets with `element_id`). `get_state.capabilities` reports the active profile, the advertised-list fingerprint (`mcp.fingerprint`, plus stable `mcp.full_fingerprint`), script gates/engine/session lifetime, API version and limits. A live window must allow scripting too. The in-app editor agent lists no direct editing tools at all, so every edit goes through `script` as `canvas.<tool>(args)` with no outer `id` or `revision`; its direct tools are only `get_state`, `look`, `inspect`, `generate_image`, `read_skill`, `set_mode` and `finish`.

## Pick the reference

Read only what the task needs.

| Task | Read |
|---|---|
| Hand drawing of an animal, person, object or scene | `hand-drawing.md`, then `examples/fox-sleeping.json` |
| Where things go: focal point, balance, margins, depth, reading path (any kind of drawing) | `composition.md` |
| Words: lettering vs typeset text, hierarchy, fitting labels in boxes | `typography.md` |
| Graphs, routing, grids, gaps, alignment and lanes | `layout.md`, `examples/auto-layout-diagram.json` |
| Reusable masters, linked instances, ports, named styles and tokens | `tools.md`, `examples/component-library.json` |
| Flowchart, sequence, boxes and arrows, UI wireframe | `diagrams.md` |
| Swimlanes, database cylinder, ERD tables and cardinalities, Mermaid or SQL import | `architecture.md` |
| Lanes, tracks and events over time: a life, a project history, a clock replay | `timeline.md` |
| Bar, line, area, pie, donut, scatter or plot charts: source, JSON, edits, marks, replay | `charts.md`, then `examples/sales-chart.json` |
| Circles, steps, pins and notes over a picture or screenshot | `annotate.md` |
| PNG, SVG, PDF, MP4, GIF, replay speed/hold, crops, waiting for a job, where files go | `export-and-replay.md` |
| Several edits in one program: many boxes and arrows, slide decks, grids, bulk changes (only when a `script` tool is listed) | `scripting.md` |
| Exact arguments, result fields, errors, warnings and recovery | `tools.md` |
| A scene-tracked replay (feature tour) or full-screen presentation | `export-and-replay.md`, then `examples/feature-tour-scenes.json` |
| Slide decks and presenting: one message per slide, framing scenes, timing, rehearsal | `presentations.md` |
| Several edits batched, and what a failed batch kept (`kept` vs `rolled_back`) | `automation.md`, then `scripting.md` |
| Checking the work before `finish`: inspect, look, correct and recheck | `quality-review.md`, `examples/inspector-repair.json` |
| Drawing in an open window: editor agent scope/modes, live chats, claims, `read_skill`/`set_mode` | `live-editing.md` |
| Keeping a drawing cheap: stroke/element budgets, batching, fill/export costs | `performance.md` |
| Complete call sequences to copy | `examples/README.md` and the JSON files in `examples/` |

If your client reads MCP resources instead of this folder, the same files are at `crtalo://skill/<file>`, for example `crtalo://skill/hand-drawing.md` or `crtalo://skill/examples/fox-sleeping.json`.

## The loop

1. `canvas_open` with `brief` set to the person's request, so colours and words can be checked against it. Pass `folder` set to your working directory, as an absolute path, so the drawing is saved in that project. Later calls do not repeat it. Without `folder` the drawing stays in Crtalo's private folder, and the answer warns you. Keep the `id` and the `revision` from the answer. `mode` is `draw` for a sketch in pen strokes, `diagram` for clean shapes and arrows, `annotate` for marks over a picture, `tidy` to clean up.
2. Make changes in stages. Each edit passes `id` and the latest `revision`. Draw the big masses first, then the detail. Give every object its own `group` (or, for diagrams, its own id).
3. `look` after the outline, and again before you finish. Use `inspect` for measured problems and `look` with `crops` to check details. For slides, start with `contact_sheet:true`, then check individual slides at export size. Correct issues with `revise`, then check again.
4. `finish` with a short `summary`. Check `finished`, not just whether the call succeeded. Resolve any blocking findings and finish again. Only use `accept` for warning codes you deliberately keep, and explain why.
5. `export` a `png` (and an `mp4` or `gif` when a replay was asked for, using `seconds` or `speed` and `camera: "scenes"` for a tour). `wait` for a video. Exports of a project drawing go to `<folder>/.crtalo/drawings/export/`, named `<name>-<label>-<nnn>.<ext>`, and are never overwritten. Give the person the absolute `path` from the answer (and the `relative_path`, when there is one).

## Rules that prevent most failures

- Coordinates are world units: x grows right, y grows down. A new page fills the monitor in pixels (1200 by 800 where no display size is known) unless `size` says otherwise.
- A stale `revision` is refused. Call `look`, take the revision from the newest answer, and send the call again.
- A refused ordinary tool call changes nothing; fix its reported problems and retry. A `script` may have saved earlier operations before an error: check `kept` or `rolled_back` and the returned revision before continuing, as explained in `scripting.md`.
- Warnings are the tool telling you what to fix. Each code has a fix in `tools.md` and in the reference for the task.
- `tidy` is the deterministic Region Tidy: exact `ids` or a `region`, no model, same result every time. It only grids, levels, spaces and straightens; it is not the AI Tidy and never redraws a sketch.
- `auto_layout` with `preview:true` returns proposed positions and routes. Repeat without `preview` to apply. For a larger headless edit, run `script` with `preview:true` and `on_error:"rollback"`, review the images and changed ids, then use `apply_preview` with the returned token to commit that exact result once.
- Write words only when the request asks for them. Unrequested words get an `unasked_label` warning.
- Never invent a file path. A `place` image must be an absolute path to a real picture (not inside a hidden folder such as `~/.cache`, except a drawing's own `.crtalo/drawings` folder), or base64 data.
- Keep the strokes you draw as a person would: one pull of the pen per stroke, curves for organic shapes, no fringe of identical hairs.

## Do not

- Place a saved stamp unless the person asks for that stamp. `stamps` (with `{}`) lists them. Save one with `stamp_add` only when the person asks for a stamp; it never changes the drawing.
- Call a redaction secure deletion. `picture` redacts exports, but Crtalo keeps the source image and `reset` can bring the area back (see `annotate.md`).
- Use `live` unless the person has allowed agent chats to draw in an open window. With `live`, pass a `scope` (a region, a scene or some elements) and stay inside it; other chats may be drawing elsewhere in the same window.

## What to report back

The drawing `id`, the absolute path of each exported file (or the `mp4_path`), and each warning you chose not to fix, with the reason.
