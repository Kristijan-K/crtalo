---
name: crtalo
description: Draw, sketch, illustrate, diagram, chart or annotate with Crtalo, the local drawing app, through its crtalo-headless MCP tool `script`. Use this whenever the person asks to draw, sketch or doodle something by hand (an animal, a person, an object, a scene), to make a flowchart, sequence, swimlane, architecture diagram, Mermaid/D2 diagram block, shape-pack diagram (60 curated shapes in 4 packs), UML diagram (native class and Mermaid sequence diagram blocks; use case, state and activity via the UML pack) or database/ERD (entity relationship) diagram with cardinalities, a chart (bar, line, area, pie, donut, scatter, function plot) or timeline, a UI wireframe or mockup, to circle, label or annotate a screenshot or picture — including blur/pixelate obscuring — to import documents with Smart Import (PowerPoint, PDF, Excel, draw.io, Visio, Word, OpenDocument, HTML, JSON, notebooks, Marp Markdown), to merge or compare drawings (`canvas.merge.*`, `crtalo.merge.analyze`), to organise scenes for a feature tour or full-screen presentation, to export a drawing as PNG, SVG or PDF, to make a replay video (mp4) or GIF (with speed or scene camera controls, connector flow, and optional scene narration/captions), or to continue or edit an existing Crtalo drawing. Also use it whenever Crtalo, crtalo.open, canvas.draw, canvas.shapes, canvas.look or canvas.finish is mentioned.
---

# Crtalo

Crtalo keeps each drawing on this computer as an editable document. You work on it through one MCP tool, `script`, on the `crtalo-headless` server. Every step is a JavaScript program: `canvas.<tool>(args)` edits the drawing, `crtalo.<name>(args)` opens, exports, lists and reads things outside it, and `layout.<name>(...)` does geometry. Each answer lists measured bounds, coverage and warnings. Read the warnings before you go on.

The quickstart below is enough for a simple drawing. Other references are on demand, not a required read: open `scripting.md` when a program fails or a result needs explaining, `functions.md` for a function's arguments and a runnable example, and `function-reference.md` for a drawing tool's full arguments and warning codes.

Batch related work in one program: many shapes and arrows in one `canvas.shapes` call, a whole slide deck in one program, a bulk edit selected with `canvas.query`. A single edit is also a `script` call; it is not a different kind of call. Look at the result, then correct it with small programs (`canvas.erase`, `canvas.revise`). Check `kept` versus `rolled_back` on failure and use the returned `revision`. One program may advance the revision several times.

`canvas.state()` also answers `capabilities`: the scripting gates, the engine, the session lifetime and the limits. A live window must allow scripting too. The in-app editor agent has the same `canvas.*` functions, scoped to its window (see `live-editing.md`). Inside its programs there is no `id` or `revision`. A `script` call on a drawing open in a window is still routed by that drawing's `id`, as for any headless drawing.

## Quickstart

```js
// 1. Service-level run (no id): open a project drawing, keep the id and revision.
return crtalo.open({title: 'Sleeping fox', brief: 'a sleeping fox on a rug', mode: 'draw', folder: '/abs/path/to/project'})

// 2. Service-level run: read the default style, or the one the person names.
// It answers {slug, name, markdown, ...}; read .markdown, it is an object, not a string.
return crtalo.style().markdown

// 3. Drawing run (id + latest revision): the silhouette, then look before any detail.
canvas.draw({stage: 'contour', strokes: [/* one or two long strokes for the outline */]})
return canvas.look({crop: 'page'})

// 4. Drawing run: detail, colour, shade, then finish (a headless run's finish is a check).
canvas.draw({stage: 'detail', strokes: [/* eye, ear, folds */]})
return canvas.finish({summary: 'Sleeping fox'})

// 5. Service-level run: export, then give the absolute path from the answer.
return crtalo.export({id, format: 'png', crop: 'page'})
```

## Work loop

- **Open in its own tiny service-level run.** Call `return crtalo.open({title, brief, mode, folder})` alone and keep the `id` and `revision` it returns. One outside effect per small run, return its result immediately, and never put fragile code after `crtalo.open` in the same run: if the program fails later, the drawing already exists and the failure's `effects` list its `id` (reuse it, do not open it again).
- **One stage per drawing run, helpers kept in the session.** Each drawing call passes the latest `revision` and does one stage (contour, detail, colour, fixes). Declare reusable helpers once in the top-level session (or `library`); they persist between drawing runs on the default engine.
- **Reflect at stage ends.** End a stage with `await crtalo.ask({question, crops: ['drawing']})` when you need a model/person decision from the picture; the run waits with the crop pictures and nothing saved, and `script {resume: run, answer}` continues it.
- **Long work runs in the background.** Start it with `background: true` and `max_seconds`, record steps with `crtalo.progress({note, look: true})`, and poll with `crtalo.wait({id})` (the latest progress and look picture are in its answer). Cancel with `script {cancel: job}`; use `on_error: "keep"` when a stopped run should keep what it made.
- **Pivot in a workspace.** Begin `crtalo.workspace.begin({id, region})` on a separate region, edit with `script {id, workspace, code}`, then `crtalo.workspace.commit({workspace})`; the drawing is untouched until commit.
- **Retry an error without losing state.** Use `on_error: "pause"`: an uncaught error waits as `status: "waiting", kind: "error"` carrying the error, `failed_call`, location and a picture. Resume with `script {resume: run, answer: {retry: true}}` to re-run the failed statement, or `{skip: true}` to continue past it.
- **Finish only when inspect is clean.** Run `canvas.inspect` (or read `canvas.finish`'s warnings) and fix every reported collision or clipped label before `canvas.finish`; accept a warning code only when you chose it on purpose.
- **Read the style as an object.** `crtalo.style()` returns `{slug, name, markdown, ...}` (and `crtalo.style(slug)` the named one); read its `markdown` text. It is not a string.

### Reading a reference in parts

`crtalo.skill('file')` returns a whole reference file. For a large one (`functions.md`, `function-reference.md`, `scripting.md`), read only the part you need: `crtalo.skill({file, section: 'canvas.draw'})` returns one section by a heading title or slug, or `crtalo.skill({file, offset})` returns the next part from a byte offset. Each part carries `next_offset`; repeat with it until `next_offset` is null. Same paths over MCP: `crtalo://skill/<file>`.

## Pick the reference

Read only what the task needs.

| Task | Read |
|---|---|
| How the drawing should look: line, colour, light, words, composition, for any drawing | the style: `crtalo.style()` (the default style the person chose), or the one the person or prompt names; `crtalo.styles.list()` lists them |
| Make or change a style: a style board, then style.md | `styles.md` |
| Make or edit template boards, start a drawing from a template (`crtalo.open`), or paste a template onto a canvas (`canvas.place`) | `templates.md` |
| Hand drawing of an animal, person, object or scene | `hand-drawing.md`, then `examples/fox-sleeping.json` |
| Where things go: auto-layout, combining shapes, placement checks (the look itself is in the style) | `composition.md` |
| Words: lettering vs typeset text, hierarchy, fitting labels in boxes | `typography.md` |
| Graphs, routing, grids, gaps, alignment and lanes | `layout.md`, `examples/auto-layout-diagram.json` |
| Reusable masters, linked instances, ports, named styles and tokens | `function-reference.md`, `examples/component-library.json` |
| Flowchart, sequence, boxes and arrows, UI wireframe, shape packs/stencils (search `canvas.stencils`, place `kind: 'shape'`), Mermaid/D2 diagram blocks vs loose shapes, smart grid routing, connector flows, and element effects (`style.effect`) | `diagrams.md`, `function-reference.md` (`canvas.shapes`/`canvas.revise` `smart_grid`/`flow`/`effect`) |
| Swimlanes, database cylinder, ERD tables and cardinalities, Mermaid or SQL import | `architecture.md` |
| UML class, sequence, use case, state and activity diagrams; UML relationships and multiplicities | `uml.md` |
| Lanes, tracks and events over time: a life, a project history, a clock replay | `timeline.md` |
| Bar, line, area, pie, donut, scatter or plot charts: source, JSON, edits, marks, replay | `charts.md`, then `examples/sales-chart.json` |
| Circles, steps, pins, notes, redaction and blur/pixelate obscuring over a picture or screenshot | `annotate.md` |
| Smart Import: inspect, prepare and import PowerPoint, PDF, Excel and secondary documents from `--import-root` (`crtalo.documents.*`, `canvas.documents`) | `function-reference.md` (`crtalo.documents.inspect`), `scripting.md` |
| Merge or compare two drawings (`crtalo.merge.analyze`, `canvas.merge.begin/look/resolve/status/apply/abort`) | `function-reference.md` (`canvas.merge.begin`), `scripting.md` |
| PNG, SVG, PDF, MP4, GIF, replay speed/hold, connector flow in video vs stills, narrated video/captions/subtitles and voices, crops, waiting for a job, where files go | `export-and-replay.md` |
| Writing a program: its functions, the answer, failures, state kept between programs | `scripting.md` |
| Every function's signature, where it works, and an example that runs | `functions.md` |
| Exact arguments, result fields, errors, warnings and recovery | `function-reference.md` |
| A scene-tracked replay (feature tour) or full-screen presentation | `export-and-replay.md`, then `examples/feature-tour-scenes.json` |
| Slide decks and presenting: one message per slide, framing scenes, timing, rehearsal | `presentations.md` |
| Several edits in one program, workspaces, savepoints and self-correction | `automation.md`, then `scripting.md` |
| Pausing a program to ask the model, then continuing from its answer (either engine) | `scripting.md`, "Pause and ask", then `examples/paused-run.json` |
| Checking the work before `finish`: inspect, look, correct and recheck | `quality-review.md`, `examples/inspector-repair.json` |
| Drawing in an open window: editor agent scope, live chats, claims | `live-editing.md` |
| Keeping a drawing cheap: stroke/element budgets, batching, fill/export costs | `performance.md` |
| Complete programs to copy | `examples/README.md` and the JSON files in `examples/` |

If your client reads MCP resources instead of this folder, the same files are at `crtalo://skill/<file>`, for example `crtalo://skill/hand-drawing.md` or `crtalo://skill/functions.md`.

Styles are guidance: the look (line, colour, light, words, composition) comes from one style, and the request wins where it differs. The built-in one is `default`. A person can make their own styles in the app (command palette, Styles mode, New style…); a style they name is the one to read.

## The loop

1. Open the drawing in a service-level run: `return crtalo.open({title, brief, mode, size, folder})`. Set `brief` to the person's request, so colours and words can be checked against it. Pass `folder` set to your working directory, as an absolute path, so the drawing is saved in that project. Keep the returned `id` and `revision`. `mode` is `draw` for a sketch in pen strokes, `diagram` for clean shapes and arrows, `annotate` for marks over a picture, `tidy` to clean up. Without `folder` the drawing stays in Crtalo's private folder, and the answer warns you.
2. Read the style before the first drawing run: `return crtalo.style().markdown` (or the style the person or prompt names: `crtalo.style('<slug>').markdown`), the default style the person chose, and follow it. The request wins where they differ. Skip this only for a service-level run that does not draw.
3. Make changes in stages, one drawing run per stage. Each run passes `id` and the latest `revision`. Draw the big masses first, then the detail. Give every object its own `group` (or, for diagrams, its own id).
4. `canvas.look` after the outline, and again before you finish. `canvas.inspect` gives measured problems; `canvas.look({crop})` checks details. For slides, start with `contact_sheet: true`, then check individual slides at export size. Correct issues with `canvas.revise`, then check again.
5. End the drawing's program with `return canvas.finish({summary})`. Check `finished`, not just whether the call succeeded. In a headless run, resolve any blocking findings and finish again. In an editor or live run, `finish` is terminal: it ends the run as one undo step, and the drawing refuses further scripts, so resolve the findings before you call it. Only use `accept` for warning codes you deliberately keep, and explain why.
6. Export in its own service-level run: `return crtalo.export({id, format: 'png'})`, and an `mp4` or `gif` when a replay was asked for, using `seconds` or `speed` and `camera: 'scenes'` for a tour. A video is a job: poll it with `return crtalo.wait({id, seconds: 60})`. Exports of a project drawing go to `<folder>/.crtalo/drawings/export/`, named `<name>-<label>-<nnn>.<ext>`, and are never overwritten. Give the person the absolute `path` from the answer (and the `relative_path`, when there is one).

## Rules that prevent most failures

- Coordinates are world units: x grows right, y grows down. A new page fills the monitor in pixels (1200 by 800 where no display size is known) unless `size` says otherwise.
- A stale `revision` runs read-only: its reads answer, every change is refused. Take the `revision` from the newest answer and run the program again.
- A failed program may have saved earlier operations: check `kept` or `rolled_back` and the returned revision before continuing, as explained in `scripting.md`. Send only the part that had not run.
- Warnings are the tool telling you what to fix. Each code has a fix in `function-reference.md` and in the reference for the task.
- `canvas.tidy` is the deterministic Region Tidy: exact `ids` or a `region`, no model, same result every time. It only grids, levels, spaces and straightens; it is not the AI Tidy and never redraws a sketch.
- `canvas.auto_layout({preview: true})` returns proposed positions and routes. Repeat without `preview` to apply. For a larger headless edit, run the program with `preview: true` and `on_error: "rollback"`, review the images and changed ids, then commit that exact result once with `crtalo.preview.apply({id, preview_token})`.
- Write words only when the request asks for them. Unrequested words get an `unasked_label` warning.
- Never invent a file path. A `canvas.place` image must be an absolute path to a real picture (not inside a hidden folder such as `~/.cache`, except a drawing's own `.crtalo/drawings` folder), or base64 data.
- To make an element clickable, pass `link: { kind: "web", url, label? }` (`http://` / `https://` only) or `link: { kind: "file", path, line?, column?, end_line?, label? }` on `canvas.shapes` or `canvas.revise` (`link: null` clears). Prefer relative paths for local files inside the project.
- Keep the strokes you draw as a person would: one pull of the pen per stroke, curves for organic shapes, no fringe of identical hairs.

## Do not

- Place a saved stamp unless the person asks for that stamp. `canvas.stamps({})` (or `crtalo.stamps()`) lists them. Save one with `crtalo.stamp_add` only when the person asks for a stamp; it never changes the drawing.
- Call a redaction secure deletion. `canvas.picture` redacts exports, but Crtalo keeps the source image and `reset` can bring the area back (see `annotate.md`).
- Use `live` unless the person has allowed agent chats to draw in an open window. With `live`, give a `scope` (a region, a scene or some elements) and stay inside it; other chats may be drawing elsewhere in the same window.
- Do not promise a generated raster picture from a headless chat: external chats draw editable art and export PNG previews; `canvas.generate_image` is editor Ask AI only (and only when asked). Sharing a saved drawing from a headless chat is `crtalo.share.create({id})` in a service-level run (never inside a drawing run), view-only by default; `web: true` adds the always-view-only browser link (local loopback only on its own; the viewer is bundled with a standard install) and `web: true` with `tunnel: true` publishes it through OpenTunnel — available by default with zero setup, nothing exposed before that explicit opt-in (the UI's **Publish** is the same opt-in), and `CRTALO_WEB_PROVIDER=off` on the service turns publishing off. Retrieve the ready address with `crtalo.share.link`, list with `crtalo.share.list` (no secrets), stop with `crtalo.share.pause`/`resume`/`disable_web`/`revoke`. The app UI and `crtalo share create FILE --view-only` do the same.

## What to report back

The drawing `id`, the absolute path of each exported file (or the `mp4_path`), and each warning you chose not to fix, with the reason.
