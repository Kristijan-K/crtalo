# Scripting with the `script` tool

`script` is the only tool the Crtalo server lists. Every drawing action is a JavaScript function inside it: `canvas.<tool>(args)` edits a drawing, and `crtalo.<name>(args)` opens, exports, lists and reads things outside it. Scripting is on by default. An explicit off value in `CRTALO_SCRIPT` (`0`, `false`, `off` or `no`) turns it off; then every call fails with that reason, and no direct tool is offered instead. The in-app editor agent works the same way, with its own scoped functions (see *Drawings open in a window* under *Keep helpers and data between scripts*). If you cannot see a `script` tool, do not read this file.

## When to use it

Use `script` when one step would take many calls:

- a diagram with many boxes and arrows, built from a list;
- a presentation: several frames, text in each, one scene per slide;
- a grid or row of repeated shapes;
- restyling or moving every element that matches a rule, with `revise` over a list;
- reading the drawing and then acting on what you found.

Every drawing change is a program, so group the edits of one stage into one program. A single edit is a one-line program; there is no other way to change a drawing.

Freehand drawing: a program may draw one stage, but you must still `look` between stages before you go on. Never draw a whole picture in one program with no look.

## The workflow

1. Open the drawing in a service-level run: `return crtalo.open({title, mode, size, folder})`. Keep the `id` and the `revision`.
2. `script` with `id`, `revision` and `code`. The program's edits are saved together at the end. If it fails halfway, the preceding work is kept by default only when a consistent checkpoint is available; check `kept` versus `rolled_back` (see "When something fails").
3. Read the answer: `ok`, `value`, `logs`, `warnings`, `revision`. Take the new `revision` into the next call. Always use the newest one. Revisions advance **per mutating inner call**, not per program: one `canvas.shapes(...)` with 200 shapes is +1, sixty one-shape calls are +60, and read-only calls (`look`, `get_state`, `inspect`, `query`, `element`, `ids`, every `layout.*` helper) are +0. A run that changes no element keeps the revision, even when it saves its sidecars (library, `memory`, TS session or checklist): a read, a memory-only run or a check that changes nothing never makes another agent's revision stale. Only a change to the drawing itself (an element, scene, page, component, token, named style or asset) moves it. The same rule applies outside scripts: reopening a drawing with `crtalo.open` and a new `size`, `paper` or `mode` needs the current revision and commits as one new revision; a stale revision is refused and nothing is written.
4. Look: at the end of the program, call `canvas.look({ crop: "all" })`.
5. Fix with another `script`. When it is right, end the drawing's program with `canvas.finish({summary})`, then export in its own service-level run: `return crtalo.export({id, format: "png"})`. `export` is an outside effect, so a drawing program refuses it.

## The answer

Success:

- `ok: true`, with `value` (what the program returned; `null` when nothing). Inside the program every `canvas.<tool>` answer has `warnings` as a list, empty when there are none. The tool's answer has `logs` (the `console.log` lines), `calls` (tool calls made), `warnings` (each `{call, tool, warning}`, the latest of each kind with `repeated` when several calls gave it; a "look now" warning that a later `canvas.look` answered is left out) and `revision`, plus the pictures of the last six `canvas.look` calls.
- Each call inside a program sees the drawing as the calls before it left it, as separate tool calls do: an id deleted earlier in the program may be used again. Ids and group names share one namespace (an element may not be called `sky` when a group is called `sky`); a refusal names every clash at once.
- Read the warnings. Fix the ones that matter.

Failure:

- `isError` is set and `ok: false`. With `kept: true` what ran before the error was saved: take the new `revision` and run only the rest. With `rolled_back: true` nothing was saved and the `revision` is the same as before; this includes explicit rollback and failures where the engine could not save a consistent session.
- `error.message` says what failed, for example `revise: No element zz`. `error.location` gives the `line` and `column` in your program. `failed_call` says which tool call failed and, when the tool refused its arguments, lists each one as `problems: [{path, problem}]` (the message names them too, e.g. `scenes: 1 problem; nothing was changed. … set[0].order: must be 1–10000`).

## The program

Globals: `canvas`, `layout`, `memory` and `console`, plus the JavaScript supported by psychoscript. There are no ambient timers, network, files or external imports. Drawing tools retain their own documented capabilities (for example `place` can read an allowed image). End with `return` and a small object, for example the ids you made.

Optional fields may be omitted or empty: an empty or blank string, an empty list or object, `false`, `null`, and `revision: 0` with no `id` all count as absent, so a call that fills them in runs as the call without them.

### canvas.<tool>(args)

Each drawing tool is a function on `canvas`. Its arguments are the same as the MCP tool's, without `id` and `revision`. It returns the tool's result, the same JSON the tool returns. A tool error throws `Error("<tool>: <message>")`.

Functions: `draw fill letter shapes stencils revise place pins scenes callouts layout_align tidy auto_layout diagram picture edit_content timeline_edit chart_edit diagram_edit uml_edit sequence_edit diagram_source components documents merge.begin merge.look merge.resolve merge.status merge.apply merge.abort get_state look inspect finish stamps erase`. `finish` checks the drawing and reports what is still wrong. In a headless run it is only a check: later calls still run. In an editor or live run it is terminal: it is the last call, it ends the run as one undo step, and the drawing then refuses further scripts with "already finished". `canvas.place({ template, at?, box?, group? })` also pastes a saved template into the current drawing as fresh copies. `set_mode` and `generate_image` are functions of the editor agent's run only: a headless program and a live chat have neither (a live chat's mode is the one its claim opened with). `auto_layout` is a counted tool call that edits the draft (its `preview: true` plans without changing anything or spending a revision); scope and locks apply exactly as for a direct call. `inspect` is read-only and spends no revision: it checks the drawing as the calls before it in the program left it and returns the same paged findings (with suggested `fix` calls it never applies for you) as the direct tool. It re-inspects the whole drawing on every call, so call it once per stage, not in a loop over an unchanged drawing.

Not in a drawing's program: the service functions `crtalo.open`, `crtalo.export`, `crtalo.import_copy`, `crtalo.create_drawing`, `crtalo.open_in_editor`, `crtalo.stamp_add`, `crtalo.styles.create`, `crtalo.styles.open`, `crtalo.styles.compile`, `crtalo.styles.set_default`, `crtalo.templates.create`, `crtalo.templates.open`, `crtalo.templates.delete`, `crtalo.documents.inspect`, `crtalo.documents.prepare`, `crtalo.documents.discard`, `crtalo.preview.apply` and `crtalo.preview.discard` change something outside the drawing, so a drawing run refuses them. Run them in their own service-level `script` call, which has no id (see *The crtalo namespace*). The read-only functions (`crtalo.list`, `crtalo.job`, `crtalo.wait`, `crtalo.stamps`, `crtalo.packs`, `crtalo.voices`, `crtalo.narration_plan`, `crtalo.workspace.list`, `crtalo.workspace.status`, `crtalo.share.list`, `crtalo.jobs.list`, `crtalo.recipes.list`, `crtalo.recipes.get`, `crtalo.merge.analyze`, `crtalo.skill`, `crtalo.style`, `crtalo.styles.list`, `crtalo.templates.list`, `crtalo.documents.status`, `crtalo.runs.list`, `crtalo.help`, `crtalo.progress`) work in a headless run. An editor or live run answers only these reads: `crtalo.packs`, `crtalo.skill`, `crtalo.style`, `crtalo.styles.list`, `crtalo.templates.list`, `crtalo.help` and `crtalo.progress` (a no-op there). Every other `crtalo.*` call is refused there by name. `crtalo.ask` pauses a drawing, workspace or background run (see *Pause and ask*). Document import in a drawing run is `canvas.documents({op: 'reference' | 'import', plan, …})` with a plan from `crtalo.documents.prepare`; import adds scenes only in a whole-drawing run.

## The crtalo namespace and service-level runs

`crtalo.<name>(args)` takes the same arguments as the tool it names and returns the same answer, as its value. An error is a catchable Error.

| Function | Effect | What it does |
|---|---|---|
| `crtalo.open(args)` | outside | Start or continue a drawing (`open`'s arguments: title, brief, mode, size, paper, folder, live, window, scope, template, style). Answers the `id` and `revision`. With `template`, pre-populates a new drawing from a saved template without modifying the template. With `style`, the answer names the style and the call to read it; nothing is stored on the drawing. |
| `crtalo.list(args)` | read | Earlier drawings, and open windows that allow drawing (`query`, `limit`, `folder`). |
| `crtalo.import_copy({path})` | outside | Copy a `.rune-canvas.json` drawing from the service's `--import-root` folder into a new drawing of yours. The original is only read; the copy records a fork of it (its drawing id and content as base) so it can merge back three-way, and keeps no path to the original. Needs `--import-root`; links, `..` parts, special files and files over 64 MiB are refused. |
| `crtalo.documents.inspect({id, path})` | outside | Admit a document file under the service's `--import-root` for a drawing and start probing. Answers a ticket; poll it with `status`. Needs `--import-root` (`import_disabled` without it). `prepare` freezes the conversion of selected 1-based unit ordinals for `canvas.documents`; `discard` releases a ticket and its plans. |
| `crtalo.documents.status({ticket, offset?, limit?})` | read | A ticket's state, issues, capabilities and a page of units; when ready, its plan id. |
| `crtalo.documents.prepare({ticket, selection, options?})` | outside | Freeze the automatic conversion of selected 1-based unit ordinals for `canvas.documents` (editable, scenes, notes). |
| `crtalo.documents.discard({ticket})` | outside | Release a ticket and its plans. |
| `crtalo.create_drawing({plan})` | outside | Make a drawing from a structured plan; answers a job. |
| `crtalo.job({job_id})` | read | A job's status. |
| `crtalo.wait({id, seconds, preview})` | read | Wait up to 60 s for a **drawing's** background job to finish. A workspace's job is polled with `crtalo.workspace.status` instead. |
| `crtalo.export({id, format, ...})` | outside | Export png, svg, pdf, mp4 or gif. Images and documents answer with the file; a video or GIF is a job for `crtalo.wait`. |
| `crtalo.voices()` | read | Configured voice engine and available voices for narrated video exports. |
| `crtalo.narration_plan({id, voice?})` | read | Timing plan for a drawing's scene narration without synthesizing or sending audio. |
| `crtalo.open_in_editor({id})` | outside | Show the drawing in the Crtalo app. |
| `crtalo.preview.apply({id, preview_token})` | outside | Apply a preview once. |
| `crtalo.preview.discard({id, preview_token})` | outside | Discard a preview. |
| `crtalo.stamps()` | read | The saved stamps. |
| `crtalo.packs()` | read | Installed shape packs (bundled and user), licence, enabled state and shape counts. Also readable in drawing runs. |
| `crtalo.stamp_add({id, ...})` | outside | Save a stamp from the drawing. |
| `crtalo.skill(file)` | read | One reference file of the skill, such as `'hand-drawing.md'` (or `{file}`). Large files page: `{file, section}` returns one heading's section; `{file, offset}` returns the part from that offset, with `next_offset` (null at the end) to pass on. Works in headless, editor and live runs. |
| `crtalo.style(slug)` | read | The guidance of one style: `'default'` for the built-in one, or a person's style by slug (or `{slug}`). Its answer is `{slug, name, builtin, markdown}`. An unknown slug is refused with the list of slugs. Works in drawing runs too, like `crtalo.skill`. |
| `crtalo.styles.list()` | read | The styles, built-in first, then the person's by name: `slug`, `name`, `summary`, `compiled`, `stale`, `by` (`rules` or `ai`), `compiling` (an AI pass is running) and `error` (why the last AI pass failed), and whether it is built-in. |
| `crtalo.styles.create({name, from})` | outside | Make a style from the starter board, or a copy of `from` (`'default'` or another style's slug), and open its board as a drawing to draw on. Answers the drawing's `id`, `revision`, `board` (the path), `slug`, `name` and `next`. The board's exports go to the style's `export` folder. See `styles.md`. |
| `crtalo.styles.open({slug})` | outside | Open a person's style board as a drawing to edit, with the same answer as `crtalo.styles.create`. Refuses `default`: `crtalo.styles.create({name, from: 'default'})` makes a copy. |
| `crtalo.styles.compile({slug, ai})` | outside | Compile a person's style board into its `style.md`. The rules pass always runs (local, deterministic). Unless `ai` is `false`, the AI pass then starts in the background: the board and the rules-pass Markdown go to the service's configured agent, and the answer's `ai` is `started` or `already running` with `job: style:<slug>`; a failed pass is recorded in the style's `error` (see `crtalo.styles.list()`). With `ai: false` nothing is sent and `ai` answers `off`. Refuses `default`. |
| `crtalo.styles.set_default({slug})` | outside | Make `slug` the default style returned by `crtalo.style()`. |
| `crtalo.templates.list()` | read | Saved templates by name: `slug`, `name`, `summary`, `elements`. |
| `crtalo.templates.create({name, from?, summary?})` | outside | Create a template (blank or copied from `from`) and open its board as a drawing. Answers `slug`, `name`, `id`, `revision`, `mode`, `board`, `canvas`, `next`. See `templates.md`. |
| `crtalo.templates.open({slug})` | outside | Open an existing template board as a drawing to edit, with the same answer as `crtalo.templates.create`. |
| `crtalo.templates.delete({slug})` | outside | Delete a template folder. Answers `{deleted, name}`. Refuses templates held by an active job or editor. |
| `crtalo.workspace.begin({id, region \| scene \| elements \| region: "whole", ttl_minutes, lock})` | outside | Opens an uncommitted copy of an area of the drawing. Answers the workspace id. See *Workspaces*. |
| `crtalo.workspace.commit(ws)` | outside | Applies the workspace's changes as one revision, if the drawing still allows them and the checklist passes. |
| `crtalo.workspace.discard(ws)` | outside | Drops the workspace and everything in it. The drawing does not change. |
| `crtalo.workspace.list({id?})` | read | The open workspaces, of one drawing or of all. |
| `crtalo.workspace.status(ws)` | read | One workspace: `region` or `scope` (its area), `lock`, `expires_at` (time left), `base_revision`, `drawing_revision`, `changed_elements`, `conflict`, `saves`, `paused_run` (the run waiting in it, if any), `running` and `job` (a background run, polled here). `released` is true when the person released its lease in a window, and then `holds` is false. |
| `crtalo.share.create({id, access?, web?, tunnel?, lifetime?, label?, max_guests?, reuse?, wait_ms?})` | outside | Create or reuse a persistent Live Share link for a saved drawing (view-only default; `web: true` adds local loopback viewer, `tunnel: true` publishes via OpenTunnel). |
| `crtalo.share.list({id})` | read | List persistent Live Share links for a drawing (metadata only, no secrets). |
| `crtalo.share.link({id, link?, wait_ms?})` | outside | Return the share link and optional web URL for a drawing's link. |
| `crtalo.share.pause({id, link?})` | outside | Pause a drawing's Live Share link. |
| `crtalo.share.resume({id, link?})` | outside | Resume a paused Live Share link. |
| `crtalo.share.revoke({id, link?})` | outside | Revoke and delete a drawing's Live Share link. |
| `crtalo.share.disable_web({id, link?})` | outside | Turn off browser access for a persistent Live Share link. |
| `crtalo.jobs.script({id, revision \| workspace, code, ...})` | outside | Start a background script run of a drawing, or of a workspace on it, answering `{job, status}` (see "Background jobs from a script"). |
| `crtalo.jobs.cancel(job)` | outside | Stop a background script run: a drawing's job (its id) or a workspace's (the workspace id). |
| `crtalo.jobs.list({id?})` | read | The background script runs, newest first (at most 20): drawings' jobs and workspaces' runs. |
| `crtalo.recipes.save({name, code, params, description, test, replace})` | outside | Keep a validated script recipe (see "Recipes"). |
| `crtalo.recipes.list()` | read | The saved script recipes, by name. |
| `crtalo.recipes.get(name)` | read | One saved recipe: its parameters and its program. |
| `crtalo.recipes.delete(name)` | outside | Delete one saved recipe. |
| `crtalo.ask({question, crops, findings, options, ttl_minutes})` | pauses | In a drawing, workspace or background run, pauses the program until a model answers; the answer is what the `await` returns. Refused by name in a service-level run, an editor or window run, a preview and a stale-revision run. See *Pause and ask*. |
| `crtalo.runs.list({id?})` | read | The waiting runs, of one drawing or of all. Each has `run`, `id`, `kind` (`drawing`, or `workspace` for a run paused inside a workspace), `engine`, `workspace` (workspace runs), `question`, `created_at`, `expires_at`, `resumes`, `active_ms` and `last_refusal` (`{code, message, at}`, the latest refused final save or resume, or null). The answer adds `count` and `max_paused_per_drawing`. Continue one with `script {resume}`, drop it with `script {cancel}`. |
| `crtalo.recipes.run({id, revision \| workspace, name, params})` | outside | Start a saved recipe as a background job on a drawing, or on a workspace on it. |
| `crtalo.merge.analyze({ours, theirs})` | read | Say what merging `theirs` into `ours` would be without starting a merge: `kind` (`three-way`, `two-way`, `matched` or `unrelated`), `disposition` (`adopt-blank`, `place-separate`, `clean-auto-apply` or `review-required`), `same_drawing`, `applied_count`, `conflicts_count` and `overlaps_count`. Each argument is a drawing id or an absolute path to a `.rune-canvas.json` file inside the service's `--import-root` folder (paths need `--import-root`). |
| `crtalo.help(name?)` | read | List every callable function, or describe one function's arguments and example. Works in any run (`canvas.help()` inside drawing runs). |
| `crtalo.progress({note, look?})` | read | Record a background script job's latest step (with an optional PNG draft snapshot when `look: true`); no-op elsewhere. |

A **service-level run** is a `script` call with `code` and no `id` (it takes `timeout_ms` too, with the same 1 to 120000 limit; a `background` job needs a drawing id). It has no drawing, so it has no revision and no drawing transaction. Its program has `crtalo` and `layout` only: there is no `canvas` and no `memory`. Its answer is the program's `value`, `logs`, `calls`, `warnings` and `engine_info`. Each service-level run starts fresh; nothing it declares is kept.

A **drawing run** is a `script` call with `id` and `revision`. Its outside effects are refused, because a rollback could not undo them; read-only functions work.

```js
// Service-level run (no id): open a drawing and keep its id and revision.
return crtalo.open({title: 'Fox', brief: 'an orange fox with brown socks', folder: '<working directory>'})

// Drawing run (id and the latest revision): draw, look, then finish.
canvas.draw({strokes: [{points: [[120, 300], [240, 180], [360, 300]], group: 'tail'}]});
return canvas.finish({summary: 'Fox tail'})

// Service-level run (no id): export the finished drawing.
return crtalo.export({id: '<id>', format: 'png'})
```

**A stale revision** (one that is not the drawing's current revision) does not stop reading. The program runs read-only: `canvas.state`, `look`, `inspect`, `query` and `element` answer from the current drawing, every tool that would change it is refused, and nothing the program does is saved (no memory, no library, no revision). The answer says `read_only: true` and names the current revision; repeat the program with that revision to change anything. A missing revision is still refused, and a preview under a stale revision is refused, because a preview is a change.

Self-checking functions (`savepoint`, `restore`, `diff`, `applyFixes`, `score`, `expect`, `spec`, `graph`, `texts`, `pixels`, `validate`, `help`, `handoff`) are described in "Check, correct and hand off" below.

The tools that used to be direct calls are now functions: `canvas_open` is `crtalo.open`, `export` is `crtalo.export`, `wait` is `crtalo.wait`, `list` is `crtalo.list`, `get_drawing` is `crtalo.job`, `apply_preview` is `crtalo.preview.apply`, `finish` is `canvas.finish`, and `tool_reference` is `canvas.help()` (plus `crtalo.skill(file)` for a reference file of the skill).

Shorthands:

| Call | Same as |
|---|---|
| `canvas.state(opts)` | `canvas.get_state(opts)`; with no argument, the summary |
| `canvas.element(id)` | the element with that id, or `null` |
| `canvas.ids()` | the ids of every element |
| `canvas.query(filters)` | every element matching the filters, as a list (brief by default; `projection: "ids"` or `"full"`; with `limit`/`offset`, one page object). Filters: kind/type, group, scene, parent, style, text, label_prefix, hidden/locked/visible, region/bounds, inside, bound, bound_to, related_to, has_flow. Paged internally, so no match is lost to a response cap; a single full element over 100 KB comes trimmed and marked `oversized`, never dropped. See the query docs in the repo (docs/features/query.md). |

What the reads return (the two forms use different geometry fields):

| Read | Elements at | Each element |
|---|---|---|
| `canvas.state()` (summary) | `state.canvas.elements`; `state.canvas.total` counts them | `{id, kind, label, box}`, where `box` is `[x, y, w, h]` |
| `canvas.state({ detail: "full" })` | `state.full_elements` | `id`, `kind`, `label`, `x`, `y`, `w`, `h`, `style`, `parent` and more |
| `canvas.element(id)` | the element itself, or `null` | as in `full_elements` |

Note that `box` in a summary is `[x, y, w, h]`, while `box` in `shapes` and `scenes` arguments is `[w, h]` with the top left in `at`.

Scenes: `order` starts at 1 for the first scene. You rarely need it: scenes are numbered in the order you create them.

### layout (geometry only, draws nothing)

Typed helpers, identical answers on both engines (the Rust engine computes them; the TS engine forwards them to Crtalo). Most take one options object; unknown extra keys are ignored, and bad arguments throw a catchable `TypeError` named `layout.<helper>: ...`. List arguments hold at most 5,000 entries; `count`/`columns` at most 1,000. Helpers spend no tool call and no revision.

| Call | Returns |
|---|---|
| `layout.row({ count, at, size, gap })` | `count` slots, left to right |
| `layout.column({ count, at, size, gap })` | slots, top to bottom |
| `layout.grid({ count, cols, at, size, gap })` | slots, row by row; `gap` a number or `[gx, gy]` |
| `layout.center({ box, in })` | one slot, centred in `in: [x, y, w, h]` |
| `layout.stack({ sizes, at, gap, direction })` | one slot per size, laid one after another (`tb` default, `lr`/`rl`/`bt` too); `sizes` entries are `[w, h]`, `{box}` or `{w, h}`, or use `count` + `size` |
| `layout.wrap({ sizes, at, gap, width })` | slots packed into rows no wider than `width` (or `columns` widest-item columns); a row is as tall as its tallest item |
| `layout.distribute({ sizes, at, in, direction, gap })` | slots spread first-to-last with equal gaps inside `in: [x, y, w, h]`, never closer than `gap` |
| `layout.fit({ box, in, mode })` | one slot: `box` scaled into `in` and centred; `mode` is `contain` (default), `cover` or `stretch` |
| `layout.flow/tree/graph/radial({ nodes, edges, at, gap, direction, root })` | `{kind, direction, slots: [{id, at, box}], positions, bounds, backEdges, warnings}` over plain nodes (id strings or `{id, size/box}`, default `[160, 80]`) and `[from, to]` or `{from, to}` edges; positional `layout.graph(nodes, edges, options)` works too |
| `layout.measureText({ text, size, font, weight, width })` | `{width, height, lines, wrapped}` (`cut: true` only if the renderer cut text) - the renderer's own metrics, the same measurement behind `text_clipped` warnings; also `layout.measureText(text, options)` |
| `layout.avoidCollisions({ rects, obstacles, gap })` | each rect pushed straight down past whatever it overlaps, kept in its own form; also positional `(rects, obstacles, gap)` |
| `layout.routeOrthogonal({ from, to, obstacles, clearance })` | `[[x, y], ...]` axis-aligned route between two points around obstacle rects; also positional |

Each slot is `{ at: [x, y], box: [w, h] }`. Pass `slot.at` and `slot.box` as a shape's `at` and `box`, or spread the slot: `{ ...slot, id: 'step' + i, kind: 'rect', label }`.

Sizing text with `measureText` instead of guessing (defaults mirror a shape label: size 14, font `sans`, weight 550; `width` wraps exactly as the renderer wraps):

    const m = layout.measureText({ text: 'Node a label', size: 14, width: 60 });
    canvas.shapes({ shapes: [{ id: 'a', kind: 'rect', at: [0, 0], box: [200, m.height + 8], label: 'Node a label' }] });

For layout that respects lanes, locks, groups and bound connectors in the actual drawing, use `canvas.auto_layout` (above), not the pure `layout.graph` family.

### Limits

- 20 seconds of run time per call by default (`timeout_ms` sets another limit, up to 120 seconds, and a background run up to 300; see "Time limits and background runs" below); 2,000 tool calls in one program; 200,000 characters of `code`, 100,000 of `library`. Host tool calls are bounded by that count and by each tool's own limits, and their time **counts** against the run's limit: five slow `canvas.inspect` calls on a large drawing use up their share of the 20 seconds, and a program that still has work to do after them can be stopped there. Measured: the Rust engine stops such a program reliably; the TypeScript engine checks the limit at its own points, so a program can finish a little past it, and a longer tail after slow calls is more likely to be stopped under load. Budget for the calls too, and keep a limit well above the calls' time. Repeated expensive calls each pay their full cost.
- 64 KiB of logs and of the returned value.
- At most the latest six `canvas.look` pictures are retained **during** the run (older ones are dropped as the run goes and counted in `engine_info.pictures_dropped`), not only in the answer.
- Per-call caps still apply inside a program: one `shapes` call carries at most 200 items, one `draw` at most 200 strokes, and so on. Batch up to the cap, then chunk (see the bulk-edit example).
- Every answer carries `engine_info.budgets` with the exact numbers for that run (source/library chars, timeout, calls, output, heap, RSS, memory, session, pictures, workers); trust it over any remembered figure.
- Memory: 256 KiB of JSON. TS session: 64 MiB saved. TS workers run on a bounded pool (default 4, `CRTALO_SCRIPT_WORKERS` 1-8): independent drawings run in parallel in the pool, runs for one drawing serialize. Under Node the worker heap flag (default 128 MiB) is enforced; under Bun the host RSS watchdog (default 512 MiB, Linux `/proc` only) stops an over-limit worker, which fails the run rolled back and starts fresh next time. On non-Linux hosts there is no RSS polling (`peak_rss_bytes` is `null`). The Rust engine uses its own 128 MiB heap cap and no worker pool.

### Time limits and background runs

**Per call.** Every `script` call runs under one time limit. The default is 20 seconds. `timeout_ms` on the call sets another, as a whole number of milliseconds from 1 to 120000; anything else (0, a longer value, a fraction, a string) is refused by name and nothing runs. The answer's `engine_info.timeout_ms` (also `engine_info.budgets.timeout_ms`) reports the limit that run had. The limit is the same on both engines.

On the `script` call, `timeout_ms` sits beside `id`, `revision` and `code`. For example `timeout_ms: 60000` allows a minute for this program:

```js
for (const n of ['a', 'b', 'c']) canvas.shapes({shapes: [{id: n, kind: 'rect', at: [0, 0], box: [80, 50]}]});
return canvas.ids();
```

Editor and live runs (Ask AI, and chats in an open window) keep the 20-second default and may only shorten it with `timeout_ms`. They hold their window's turn while they run, and the live socket and the pen wait only so long, so a longer run would be discarded whenever the pen is used meanwhile.

**Background runs (headless drawings only).** A run that will take longer than a call should, starts as a background job:

The `script` call takes `background: true` and `max_seconds: 180` beside `id`, `revision`, `on_error: "keep"` and `code`. The program in `code`:

```js
const parts = ['head', 'body', 'legs'];
const made = [];
for (const name of parts) {
  canvas.shapes({shapes: [{id: name, kind: 'rect', at: [made.length * 200, 0], box: [160, 90], label: name}]});
  made.push(name);
}
return {made, shapes: canvas.ids().length};
```

The call answers at once with `{"status": "running", "job": "<drawing>", ...}`. The job id is the drawing's id. Poll it from a service-level run, with no `id`, using `crtalo.wait` (or `crtalo.job({job_id})` for its status alone). A run in a workspace is the other kind of job: its id is the workspace's, it is polled with `crtalo.workspace.status`, and it is described under *Workspaces*:

```js
// Service-level run: wait up to 60 s for the job; call again while the record still says running.
return crtalo.wait({id: '<drawing>', seconds: 60})
```

`crtalo.wait` returns when the job is no longer running (at most 60 seconds per call; call it again if it is still running). The finished job's `result` is the normal script answer: `ok`, `value` (here `{made, shapes}`), `logs`, `warnings`, `revision`, `kept` or `rolled_back`, and `engine_info`. Its `status` is `succeeded` when the program ran to its end, and `failed` otherwise, with `result.error` saying why. A handoff ends a background run the same way: the job `succeeds` and `result.status` is `needs_decision`.

- `max_seconds` is the run's whole limit, from 1 to 300 seconds (default 120); host time counts against it as it does in a call. `timeout_ms` is refused with a background run.
- `preview: true` is refused with a background run: a preview saves nothing to wait for.
- **While it runs**, a `script` program on the drawing takes reads: `canvas.state()`, `canvas.ids()`, `canvas.query()`, `canvas.inspect()` and `canvas.look()` answer from the last saved revision, which does not include the run's edits yet. Such a program runs read-only, like a program that names a stale revision: every write it makes is refused at once, with an error that names the job (`background script job <drawing> is running`), and nothing it runs is saved. The answer has `read_only: true` and `busy_job`. A preview or another background run on the drawing is refused too. Do not retry the write in a loop: wait for the job, or cancel it, and then write from the revision the job left.
- A background run uses one script worker like any run; when all workers are busy it is refused, and nothing changes. A drawing open in a window cannot run one.
- **Cancel:** `{"cancel": "<drawing>"}` (the job id, with no other field) stops the run; a workspace's run is stopped by `{"cancel": "<workspace>"}` the same way. The program stops at its next canvas call, which answers with a "cancelled" error, so the program ends as a failure, and `on_error` decides what is kept, exactly as for any other error: `keep` saves what ran before the cancel, `rollback` restores the drawing. A program that makes no canvas call at all cannot reach its next call, so it is stopped 5 seconds after the cancel and rolled back (on the TypeScript engine; the Rust fallback runs such a program to its limit). Cancelling a job that has already finished is refused.
- A run is saved once, at its end, as one revision, through the same path as any other run. If the service restarts while the run goes, the job is marked failed and nothing from it is saved; run the script again.

### When something fails

- By default (`on_error: "keep"`) an uncaught program error **keeps what ran before it** when the engine can save a consistent checkpoint: the drawing edits, `memory` and, with the TS engine, declarations are saved. The answer has `ok: false`, `kept: true`, the latest `revision` and the error (location and failed call when known). Fix that line and send **only the rest**. A failed library or an engine failure without a checkpoint rolls back instead; always check `kept` versus `rolled_back`.
- `on_error: "rollback"` makes a call all or nothing: an uncaught error undoes everything that call did (`rolled_back: true`, same revision). Use it for a risky change you want to try as a whole.
- `try { ... } catch (e) { ... }` around a call lets a program carry on past a refused call; `e.message` starts with the tool's name and names each wrong argument.

Failures keep their warnings, tagged `when`: `"current"` when the warning still describes the saved drawing (a successful run, or a kept failure), `"historical"` when the run rolled back and the warning describes an attempt that is no longer on the canvas - do not chase historical warnings as if they were present. Tool errors the program caught and carried on past are listed separately in `caught_errors` (with the total in `engine_info.caught_errors`), distinct from `failed_call`, the error that ended the run.

## Work in large chunks, then correct

1. **Build a lot per call.** One script per stage or per group of slides: all the outlines of a picture, or all five slides with their scenes. Keep ids and positions in top-level variables (`const slides = [...]`, `const ids = {}`) so later calls can refer to them.
2. **Look** at the end of the script (`canvas.look(...)`, up to six pictures).
3. **Colour early.** Line art alone is hard to judge; a flat colour pass shows what reads as what.
4. **Correct, do not redraw.** Fix what the look shows with small edits in the next call: `canvas.erase({ ids: ['bucket', 'arm2'] })` or `canvas.erase({ in: [x, y, w, h] })` to rub something out, then draw just that part again; `canvas.revise({ move, scale, rotate, replace, style })` to adjust in place. Erase answers the ids it removed. Colour areas from `fill` are their own elements in the outline's group: erase the **group** (`canvas.erase({ ids: ['dust'] })`) to remove outlines and their colour together; erasing only an outline leaves its colour behind.
5. **If a call fails half way,** read `error.location`, fix that line, and run only what had not run yet.
6. Repeat 2–5 until it looks right, then end the program with `canvas.finish({summary})` and export in a service-level run with `crtalo.export`.

## Check, correct and hand off

A program can check its own drawing, try a layout and undo it, repair what the inspector flags, and ask the model only when it cannot decide. These functions are `canvas.<name>` calls inside a `script` program. They run the same way on the headless service and in an editor or live run; in those, a fix outside the run's claim is skipped, not forced.

| Call | Gives back |
|---|---|
| `canvas.savepoint()` | an id for this point of the run. Cheap. It lives only in this run; at most 64 per run. |
| `canvas.restore(sp)` | puts the draft back to `sp`. The run's warnings and previews are rewound too. Later savepoints are dropped; `sp` stays. |
| `canvas.diff(sp)` | `{added, modified, deleted}`: the element ids changed since `sp` |
| `canvas.applyFixes(findings, {codes})` | applies the `fix` each finding carries: `{applied, skipped, errors}`. `codes` limits it. A failing fix goes to `errors` and the rest still run. |
| `canvas.score({weights})` | `{score, findings, by_severity, by_code, weights}`. Lower is better. Default weights: blocking 10, warning 3, info 1; a finding code in `weights` overrides its severity. |
| `canvas.expect({checks})` | `{passed, checks: [{check, ok, detail}]}` |
| `canvas.spec.set({checks})`, `canvas.spec.get()`, `canvas.spec.check()` | the checklist saved with the drawing. `null` clears it. `finish` refuses while it fails. |
| `canvas.graph()` | `{nodes, edges, open, broken, orphans, cycles, components}` from the shapes and their bound arrows |
| `canvas.texts()` | every label with its element `id`, `kind` and `box` |
| `canvas.pixels({crop, max_px?})` | `{coverage, ink_bounds, colours, blank, contrast, min_contrast, ...}`: statistics of a render, no picture |
| `canvas.validate(tool, args)` | `{ok, problems, warnings}` for one tool call's arguments. Changes nothing. |
| `canvas.help()` / `canvas.help(tool)` | the functions, or one tool's arguments and an example |
| `return canvas.handoff({question, crops, findings, tried})` | ends the run as `needs_decision` (below) |

The checks `expect` and a checklist understand: `ids_exist {ids}`; `arrow {from, to}` (bound at both ends); `no_codes {codes, min_severity?}`; `inside {ids, region: [x, y, w, h]}`; `colours_used {colours}`; `label_contains {id, text}` (case ignored). Each may carry a `name`. An unknown `check` is an error, not a pass.

Savepoints belong to one run. An id from another run, or one a `restore` dropped, is refused with `no savepoint <id> in this run`. A restore does not refund calls: the budget counts every call the run made, and tool errors caught on the way stay in `caught_errors`.

### Try a layout, fall back when it does not fit

```js-example=checks-try-fallback
const sp = canvas.savepoint();
canvas.shapes({ shapes: [{ id: 'title', kind: 'rect', at: [40, 40], box: [300, 60], label: 'A long heading that will not fit in one line', font_size: 36 }] });
let fits = canvas.inspect({ min_severity: 'blocking' }).findings.length === 0;
if (!fits) {
  canvas.restore(sp);
  canvas.shapes({ shapes: [{ id: 'title', kind: 'rect', at: [40, 40], box: [300, 150], label: 'A long heading that will not fit in one line', font_size: 36 }] });
  fits = canvas.inspect({ min_severity: 'blocking' }).findings.length === 0;
}
return { fits, ids: canvas.ids(), changed: canvas.diff(sp) };
```

### Repair a drawing in a bounded loop

Each pass inspects once, takes a savepoint, applies the fixes and scores the result. A pass that made the score worse is undone and the loop stops; so does a pass that changed nothing, and a score that comes back, which means the fixes are undoing each other.

```js-example=checks-repair-loop
canvas.shapes({ shapes: [
  { id: 'tiny', kind: 'rect', at: [40, 40], box: [160, 30], label: 'Quarterly results', font_size: 40 },
  { id: 'note', kind: 'rect', at: [40, 140], box: [160, 30], label: 'Figures are provisional', font_size: 40 },
] });
let best = canvas.score({}).score;
const seen = [best];
let passes = 0;
for (let pass = 0; pass < 5; pass++) {
  const report = canvas.inspect({ min_severity: 'blocking' });
  if (report.findings.length === 0) break;
  const before = canvas.savepoint();
  canvas.applyFixes(report.findings, {});
  const now = canvas.score({}).score;
  passes++;
  if (now > best) { canvas.restore(before); break; }
  if (now === best || seen.includes(now)) break;
  seen.push(now);
  best = now;
}
const left = canvas.inspect({ min_severity: 'blocking' });
return { passes, score: best, blocking_left: left.summary.blocking, crops: left.findings.filter(f => f.rect).slice(0, 4).map(f => f.rect) };
```

### Give a checklist that gates finish

```js-example=checks-checklist
canvas.spec.set({ checks: [
  { check: 'ids_exist', ids: ['title', 'legend'], name: 'title and legend exist' },
  { check: 'no_codes', codes: ['text_clipped', 'shapes_overlap'], name: 'no clipped or overlapping labels' },
  { check: 'label_contains', id: 'title', text: 'quarterly', name: 'the title says what it is' },
] });
return canvas.spec.check();
```

The checklist is saved with the drawing in the same transaction as the run, and a background run saves it the same way. `finish` (`canvas.finish` in a program, or the tool) then answers `finished: false` with a blocking `spec_failed` warning that names each failed check, until they pass. Fix the drawing, or name `spec_failed` in `accept` to keep it on purpose.

### Ask the model when the program cannot decide

A returned `canvas.handoff(...)` ends the run as `needs_decision`. The edits before it are kept. The answer carries `question`, `findings`, `tried`, the number of `crops`, and a picture of each crop only. A background job that hands off stores the same status in its `result`. Call `script` again with the choice.

```js-example=checks-handoff
const report = canvas.inspect({ min_severity: 'blocking' });
if (report.findings.length === 0) return { clean: true };
return canvas.handoff({
  question: 'These labels do not fit. Shrink the text, or make the boxes wider?',
  crops: report.findings.filter(f => f.rect).slice(0, 4).map(f => f.rect),
  findings: report.findings.slice(0, 4).map(f => ({ code: f.code, ids: f.ids, say: f.say })),
  tried: ['applyFixes was not enough: score ' + canvas.score({}).score],
});
```

### Read the drawing's structure without a picture

```js-example=checks-reads
const g = canvas.graph();
const v = canvas.validate('shapes', { shapes: [{ id: 'probe', kind: 'rect', at: [0, 0], box: [80, 40] }] });
return { orphans: g.orphans, cycles: g.cycles, labels: canvas.texts().map(t => t.text), dry_run_ok: v.ok, help: canvas.help('restore').summary };
```

`canvas.help()` lists every function and tool with a line each. `canvas.help('shapes')` gives its arguments as JSON Schema and an example, so a call can be checked before it is made.

## Workspaces: an uncommitted slice of the drawing

A workspace is a copy of part of a drawing that you build up over as many `script` calls as you need. Its changes stay in the workspace until `crtalo.workspace.commit` applies them all as one revision. Until then the drawing file does not change, and other people's direct edits and other workspaces cannot write into the area you hold.

Use one when the work is large or risky: a diagram you will check before it lands, a repair that might not fit, or a part of the drawing several agents share. A single edit does not need one.

**The workflow.** Each block below is one `script` call, in order. The first and last are service-level runs (no `id`); the middle ones run on the drawing with the workspace named. In the blocks, `<drawing>` is the drawing's id and `<workspace>` is the id `begin` answered.

1. Begin a workspace on a slice. Its area is locked for as long as it is open, so a direct edit into it is refused by name.

```js-workspace=begin
return crtalo.workspace.begin({id: '<drawing>', region: [0, 0, 600, 400], ttl_minutes: 30, lock: true})
```

2. Build, check and correct over several calls. Send each call as `script {id: '<drawing>', workspace: '<workspace>', code}`; no `revision` is needed. A call sees the whole drawing with the workspace on top, and can only change what its area allows.

```js-workspace=run
const made = [];
for (let i = 0; i < 3; i++) {
  canvas.shapes({shapes: [{id: 'step' + i, kind: 'rect', at: [40 + i * 180, 120], box: [150, 80], label: 'Step ' + (i + 1)}]});
  made.push('step' + i);
}
canvas.shapes({arrows: [{id: 'go1', from: 'step0', to: 'step1'}, {id: 'go2', from: 'step1', to: 'step2'}]});
return {made, blocking: canvas.inspect({min_severity: 'blocking'}).findings.length};
```

Savepoints, `inspect`, `canvas.look` and every other drawing function work as they do on the drawing. A failed call with the default `on_error: "keep"` keeps what it did before the error, in the workspace only; `on_error: "rollback"` undoes the whole call.

3. Say what must be true, then check it. The checklist is the workspace's; its commit checks it on the drawing as it will be.

```js-workspace=check
canvas.spec.set({checks: [
  {check: 'ids_exist', ids: ['step0', 'step1', 'step2'], name: 'all three steps exist'},
  {check: 'arrow', from: 'step0', to: 'step1', name: 'step 1 leads to step 2'},
]});
return canvas.spec.check();
```

Look at the workspace before committing it. `status` shows its area, the time left, how many elements it changed, any conflict with the drawing, and its background job.

```js-workspace=status
return crtalo.workspace.status('<workspace>')
```

4. Commit when the checks pass. The commit refuses, and leaves the workspace open, when the drawing changed what the workspace changed (or something in its area) since it began, or when the checklist fails. The refusal names what failed. A checklist you mean to keep failing is accepted by name: `{workspace: '<workspace>', accept: ['spec_failed']}`.

```js-workspace=commit
return crtalo.workspace.commit('<workspace>')
```

If another part of the drawing needs work, begin a smaller workspace there. Several agents can each hold a different region of one drawing at the same time; the commits are independent.

**Rules that hold for every workspace**

- **Areas.** `region: [x, y, width, height]` is a rectangle; `scene: 'id'` is a scene element's rectangle; `elements: ['a', 'b']` is the selection and the padded box around it, and a workspace may change only the elements it owns; `region: 'whole'` is the whole drawing, and the only area that may change masters, tokens or named styles. Two locked workspaces cannot overlap: the second begin is refused, and the refusal names the first. `lock: false` shares the area with others; its commit still checks for conflicts.
- **Time.** `ttl_minutes` (default 30, at most 1440) is how long the workspace lasts without a call. Every call on it renews the time. When it runs out the workspace and its lock go, and a later call on it says so.
- **Limits.** A drawing holds at most eight open workspaces. A workspace's record may hold 64 MiB (its base drawing, its changes, its session and memory); a drawing over 48 MiB as JSON cannot be the base of one.
- **Its own script state.** A workspace starts with copies of the drawing's library and memory, and with no declarations. Its library, memory, declarations and checklist stay with it: they are not the drawing's after the commit, and they are gone when the workspace is discarded or expires.
- **Direct runs.** A `script` call on the drawing that would change a leased area is refused, naming the workspace, and nothing it did is saved. A shared definition (a master, token or named style) cannot change while any area is leased. `get_state` lists the leases under `other_claims`.
- **A window.** A window that has the drawing open shows each lease as a dashed frame captioned `workspace <short id>` with how long it has left, and lists it, with a Release button, in the AI panel's Workspaces list. The window refuses the person's edits inside the area, and an AI job's or a chat's result there, naming the workspace; edits elsewhere work. It reads the leases about every two seconds, and again before a drag starts on a leased area. `crtalo.open_in_editor` answers with a `warnings` entry that names the drawing's leases. A drawing open in a plain window can begin a workspace, and its scripts run while the window is open. Its commit waits until the window closes, because the window owns the drawing's file, and the workspace stays open meanwhile. A drawing open for live chats (`crtalo.open` with `live: true`) still refuses a begin.
- **Release.** The person can release a lease in the window. The area is then free: the drawing and other workspaces may change it. The workspace's next call and its commit are refused with "The person released this lease in the window", and nothing from them is saved. Its `status` shows `released: true` and `holds: false`. A run paused inside a released workspace cannot resume: the resume is refused with that message before the program runs, and its `runs.list` entry shows `last_refusal.code` `workspace_released`. The run stays cancellable (`script {cancel: run}`). A released workspace stays open until you discard it with `crtalo.workspace.discard`.
- **Background runs.** `script {id, workspace, code, background: true, max_seconds}` runs the program as a job that holds only that workspace. The drawing and the other workspaces stay open. Poll it with `crtalo.workspace.status(ws)`, which shows `job.status` (`running`, `succeeded` or `failed`) and, when it ends, the job's answer. Cancel with `script {cancel: ws}` or `crtalo.jobs.cancel(ws)`, which are the same. `crtalo.jobs.list` lists it while it runs and until the workspace ends. A commit or discard of a busy workspace is refused until the job ends.
- **Restarts.** A restart keeps every open workspace, its lease and its script state. A background run the restart interrupted is marked `failed`, and nothing from it is saved.
- **Previews.** `preview: true` does not combine with a workspace: a workspace is already unsaved until it is committed.

## Effort: minimal, standard, polished

Stages set the minimum; effort sets how much more you add. A hand drawing's required stages are contour, detail and colour (when it is coloured), each in its own program with a look between them, then a look before `finish`. Those are never dropped to fit a budget. Optional stages (construct, shade, highlights) and extra fix passes are what the level adds or removes. If the required stages do not fit the level's budget, exceed the budget and say so, rather than omit a required stage.

Use the level named by the person or orchestrator; **standard** is the default. These are planning budgets, not server parameters. Meet the brief and required safety/contour looks first; if that cannot fit, explain rather than silently omit requirements. Count `canvas.look` calls as looks too.

| Level | Script / look budget | Stop rule |
|---|---|---|
| **Minimal** | Up to 3 scripts and 1–2 looks | Every requested element is present and legible; accept cosmetic flaws. |
| **Standard** | Up to 6 scripts and 2–4 looks | Nothing obviously wrong at normal size; correct the biggest visible defects, then stop. |
| **Polished** | Up to 12 scripts and 3–6 looks | Refine composition and details until the result is satisfying, or the budget is reached; avoid endless tiny fixes. |

For freehand work, still look between stages and before finishing at every level. Prefer correcting a few consequential flaws over redrawing the whole work.

## Keep helpers and data between scripts

**Each drawing has its own session.** With the default engine, what a program declares at its top level (`function`, `const`, `let`, `class`) is still there in the next `script` call on the same drawing, like a REPL. Define a helper once and call it from every later program:

When later stages reuse a palette, positions, ids or drawing primitives, define them in the first TS call and reuse them rather than copying the same definitions into every call. Do not invent a helper merely to exercise the session; self-contained calls are fine when nothing needs sharing.

```js
// first call
function dot(id, x, y, r, color) {
  const d = 'M' + (x - r) + ' ' + y + ' a' + r + ' ' + r + ' 0 1 0 ' + 2 * r + ' 0 a' + r + ' ' + r + ' 0 1 0 ' + -2 * r + ' 0 Z'
  return { id, d, fill: color, fill_style: 'solid' }
}
const made = []
// a later call
canvas.draw({ group: 'eyes', strokes: [dot('glint1', 410, 300, 6, '#ffffff'), dot('glint2', 470, 300, 6, '#ffffff')] })
made.push('glint1', 'glint2')
```

- The session is saved with the drawing after every call, including a failed one that kept its work (`kept: true`). With `on_error: "rollback"` a failed call leaves both the drawing and the session as they were.
- A top-level `const` or `function` may be declared again in a later call; the new one replaces it.
- `reset: true` starts a fresh session (the library, if any, runs again).
- The answer says `engine: "ts"` and `session: true`. If it says `engine: "rust"` (no JavaScript runtime on this computer), declarations do not carry over: use `library` and `memory` below.

Three kinds of script state, three lifetimes (headless drawings):

| State | Persists between calls | Survives `reset: true` | Cleared by `clear: [...]` | On the Rust engine |
|---|---|---|---|---|
| Top-level declarations (`let`/`const`/`function`/`class`) | TS only, per drawing | No - a fresh session starts and a saved `library` runs again | `"declarations"` | Nothing persists; every call is fresh |
| `library` (saved helper source) | Runs when a session is built: first call, after `reset`, when replaced, and on every Rust call | Yes - it reruns | `"library"` | Runs every call, so helpers written for it work on both engines |
| `memory` (JSON, `memory.get/set/delete/all`, at most 256 KiB) | Both engines | Yes | `"memory"` | Same |

Write programs that run on either engine unless you check `engine`/`session` first: a helper needed later belongs in `library`, data in `memory`, and only TS-only convenience state in declarations. `reset: true` is exactly `clear: ["declarations"]` - it keeps `memory` and the saved `library` (which reruns). All three follow the run's checkpoint: a successful or kept run saves them, a rolled-back run saves none of them, and an error inside `library` itself (`error.in: "library"`) rolls back.

**Sidecars do not travel with the drawing file.** `library`, `memory` and the TS session live in the service's private job folder for that drawing (`script-library.js`, `script-memory.json`, `script-session.bin`), not inside the `.rune-canvas.json`. Copying, moving or exporting the drawing file alone loses them; the next session on a fresh job starts empty (a saved `library` is only replayed when it is in that job folder).

Two more things are kept with the drawing whatever the engine:

- **`library`**: send `{id, revision, library: "function brick(x, y) {...}"}` (with or without `code`). It starts a fresh session and runs first; it is kept with the drawing and runs again whenever a session has to be rebuilt. Send a new `library` to replace it, or `clear: ["library"]` to drop it (an empty `library` is absent, so it leaves the saved one as it is). An error inside the library has `error.in: "library"`.
- **`memory`**: `memory.set(key, value)`, `memory.get(key)` (`null` when missing), `memory.delete(key)`, `memory.all()`. Any JSON, up to 256 KB, kept with the drawing.
- **`clear`**: `{clear: ["memory", "library", "declarations"]}` clears those saved pieces with the run's checkpoint (a rolled-back run clears nothing, and the answer echoes `clear_persisted`). Code may be omitted for a clear-only call. A run that changes only sidecars keeps the revision. An older preview refuses to apply once its library, memory or checklist has changed since; a changed session alone does not refuse it (the drawing keeps its newer session). A paused run merges its library, memory and checklist the same way (see *Pause and ask*).
- **Failures keep their warnings**: a failed answer carries the run's `warnings` (tagged `when: "current"` for a kept or successful run, `"historical"` for a rolled-back one) and `caught_errors` for tool errors the program caught. Every answer carries `engine_info` (engine and API versions, run and queue durations, call counts, session and memory sizes, and every budget). At most the latest six `canvas.look` pictures are retained during a run.
- **`preview: true`**: dry-runs the program and saves nothing (drawing, sidecars, review and preview images all unchanged); the answer carries added/modified/deleted ids, warnings, before/after pictures and a `preview_token`. Apply that exact result with `crtalo.preview.apply({id, preview_token})` in a service-level run (or a `script` call with only `apply_preview` set to the token): it runs no code again, works once, and is refused as stale once the drawing, its file or its script sidecars have moved. A preview needs `on_error: "rollback"`.

  ```js
  // script with preview: true and on_error: "rollback" - revision unchanged, nothing saved
  canvas.shapes({ shapes: [{ id: 'pv1', kind: 'rect', at: [1150, 800], box: [80, 40], label: 'Previewed' }] });
  // reply: {preview: true, revision: <current>, after_revision: <current + 1>, added: ['pv1'], preview_token: '...', ...}
  // then, in a service-level run (no code runs again):
  // crtalo.preview.apply({id: '<drawing>', preview_token: '<token from the reply>'})  ->  new revision = after_revision
  ```

  Tokens live 15 minutes, at most four per drawing, apply exactly once to their own drawing, and go stale (and are discarded) if the revision, file bytes or sidecars move first; `discard: true` deletes one without applying. Every TypeScript run re-saves the session, so a run in between does not make a preview stale: the preview applies, the drawing keeps its newer session, and the answer carries `session_kept_newer`. A run that changed the library, memory or checklist does make it stale (it is refused, and nothing is applied): preview again. Applying needs no `CRTALO_SCRIPT`, but creating a script preview does.
- **Drawings open in a window, and the editor Ask AI agent**: a `script` call on a drawing open in a window keeps its `id` (and `revision`, when given) at the gateway, which is what routes the call to that window; the program inside still takes no `id`. It then runs on that window's scoped runner; agent runs there (Ask AI, live chats) script by default and are turned off only by an explicit off value (`CRTALO_SCRIPT=0`, `false` or `off`) in the window process - the headless service listing the tool is not enough on its own, and a turned-off window refuses at once, never queues. The editor Ask AI agent lists no direct tools: `script` is its only tool. Its programs get `canvas.*` (including `canvas.set_mode`, `canvas.generate_image` and `canvas.finish`, which is the last call) and `crtalo.skill(file)`; generation is for the editor agent's own run only, as its direct tool was. Scoped runs take no drawing `id`, check `revision` only when one is given, default to `on_error: "rollback"` (stricter than headless), and keep `library`/`memory`/declarations in memory for that job only - they die with the job and are never written to sidecars. Files cannot be read inside a scoped script, and there is no export, open, background job or recursive `script`. `preview: true` and `apply_preview` on a window drawing are refused at the headless gate instead of delegated (previews are headless-only).

### Worked session and recovery

Open an 800 × 600 drawing. Send these as **separate** `script` calls for the same `id`; use the latest returned `revision` each time. This example requires `engine: "ts"` and `session: true`. On Rust, put the helper in `library` instead and use `memory` for data.

First call, define a palette and helper, then draw one card:

```js
const palette = {fill: '#b8dce8', stroke: '#23465a'};
function card(id, x, label) {
  return {id, kind:'rect', at:[x,180], box:[200,100], label,
          fill:palette.fill, color:palette.stroke};
}
canvas.shapes({shapes:[card('one',80,'First')]});
```

Second call: reuse the helper without defining it again, and look:

```js
canvas.shapes({shapes:[card('two',350,'Second')]});
canvas.look({crop:'page'});
```

To see recovery on a disposable drawing, this third call deliberately fails after drawing `three`:

```js
canvas.shapes({shapes:[card('three',80,'Third')]});
canvas.revise({delete:['missing']}); // fails: no such element
canvas.shapes({shapes:[card('four',350,'Fourth')]}); // not reached
```

If the failure says `kept: true`, use its **new revision** and run only the remaining operation. `three` and the session helper already exist; do not replay them:

```js
canvas.shapes({shapes:[card('four',350,'Fourth')]});
return {palette, ids:canvas.ids()};
```

If it says `rolled_back: true`, the third call saved nothing: correct the failed operation and rerun the necessary work with the unchanged revision. (Each successful `card` shapes call above is one mutating inner call, so each moves the revision by exactly one.) In this example `three` and `four` intentionally overlap the first two cards so the recovery is easy to see in `ids`; move them to different positions for a finished layout. Finish with `canvas.finish({summary})` in a program, and export with `crtalo.export` in a service-level run.

## Background jobs from a script

A service-level run (a `script` call with no `id`) can start, poll and stop a background job. A drawing's job is the one `script` with `"background": true` starts, so `crtalo.wait` polls it and the drawing's rules apply: while it runs the drawing takes reads and refuses writes, and it is saved once, at its end. A workspace's job is the one `script` with `workspace` and `background: true` starts: it holds only that workspace, and its status is polled with `crtalo.workspace.status`.

- `crtalo.jobs.script({id, revision, code, ...})` starts the run and answers `{job, status: "running"}`. The job id is the drawing's id. With `workspace` (an id from `crtalo.workspace.begin`) in place of `revision`, it starts a workspace's run instead, and the job id is the workspace's id. Every argument goes to `script` unchanged, so `max_seconds`, `on_error`, `clear` and any argument a later version reads reach the job as written. `background` is always true here, and a `timeout_ms` is refused by the background rule (use `max_seconds`).
- `crtalo.wait({id: job, seconds})` polls it, as above, until it is no longer `running`.
- `crtalo.jobs.cancel(job)` stops it, exactly as `{"cancel": job}` does for `script`, for a drawing's job or a workspace's.
- `crtalo.jobs.list({id?})` answers `{jobs: [{job, status, stage, error?, ok?}]}`, newest first. A drawing's job stays listed with its answer until the drawing is saved again, when `wait` no longer shows that answer either. A workspace's run is listed as `{job, workspace, id, status, ok?, error?}` (no `stage`): it stays listed until the workspace is committed or discarded. With `id`, the list holds that drawing's job and its workspaces' runs.

Starting and cancelling change the state of the service, so a drawing run refuses them by name. Listing is a read, and a drawing run may call it.

```js
// Service-level run: start a long job, then poll it for up to 60 seconds.
const started = crtalo.jobs.script({id: '<drawing>', revision: 4, max_seconds: 180, code: "for (let i = 0; i < 40; i++) { canvas.shapes({shapes: [{id: 'p' + i, kind: 'rect', at: [i * 40, 0], box: [30, 20]}]}); } return 40"});
return crtalo.wait({id: started.job, seconds: 60})
```

To stop it, run `crtalo.jobs.cancel('<drawing>')` in a service-level run, then poll with `crtalo.wait` once more for the final answer. For a workspace's run, cancel with `crtalo.jobs.cancel('<workspace>')` and poll with `crtalo.workspace.status('<workspace>')`.

Which call polls each kind of job, and which one stops it:

| Job | Started by | Poll | Stop, or drop |
|---|---|---|---|
| A drawing's background run | `script` with `background: true`, or `crtalo.jobs.script` | `crtalo.wait({id: drawing})`; its status alone: `crtalo.job({job_id})` | `crtalo.jobs.cancel(drawing)`, or `script {cancel: job}` |
| A workspace's background run | `script` with `workspace` and `background: true`, or `crtalo.jobs.script` with `workspace` | `crtalo.workspace.status(ws)` | `crtalo.jobs.cancel(ws)`, or `script {cancel: ws}` |
| A recipe run | `crtalo.recipes.run` (a drawing, or with `workspace` a workspace) | `crtalo.wait` on the drawing; `crtalo.workspace.status` for a workspace | as for the run it started |
| A video or GIF export | `crtalo.export` with `format: 'mp4'` or `'gif'` | `crtalo.wait({id: drawing})` | none: it renders to the end |
| A drawing made from a plan | `crtalo.create_drawing({plan})` | `crtalo.wait({id})`, then `crtalo.job({job_id})` for its answer | none |
| A paused run | `await crtalo.ask` in a drawing, workspace or background run | the waiting answer is the answer; a background run's `crtalo.wait` returns `status: "waiting"` | `script {resume: run, answer}` continues it; `script {cancel: run}` drops it |

## Pause and ask

A drawing program can stop at a decision, ask the model, and continue from the answer on the same line with its variables, its helpers and its position intact. Both script engines do this: the TypeScript engine (the default) and the Rust fallback, each saving the run in its own format. A run that paused on one engine resumes on that engine only: resuming it on the other is refused by name, and the run keeps waiting.

```js-pause=run
// Drawing run (id and revision): draw a label, check it, and ask the model only when the check finds problems.
canvas.shapes({shapes: [{id: 'label', kind: 'rect', at: [300, 40], box: [120, 80], label: 'A label that is too long to fit the box'}]});
const report = canvas.inspect({min_severity: 'blocking'});
let a = {action: 'keep'};
if (report.findings.length > 0) {
  a = await crtalo.ask({
    question: `The label has ${report.findings.length} blocking problems. Shrink the text, or skip the label?`,
    crops: report.findings.filter((f) => f.rect).slice(0, 4).map((f) => f.rect),
    findings: report.findings.slice(0, 4).map((f) => ({code: f.code, ids: f.ids, say: f.say})),
    options: ['shrink', 'skip'],
  });
  if (a.action === 'skip') canvas.erase({ids: ['label']});
}
return {action: a.action, blocking: report.findings.length};
```

```js-pause=loop
// Drawing run: ask until the model says it is done. Each answer is one more note, and the helper and the total survive every pause.
function addNote(n) {
  canvas.shapes({shapes: [{id: 'note' + n, kind: 'rect', at: [40 + n * 140, 300], box: [120, 60], label: 'Note ' + n}]});
}
let made = 0;
let answer;
while (!(answer = await crtalo.ask({question: 'Add another note?', options: ['add', 'done']})).done) {
  made += 1;
  addNote(made);
}
return {made};
```

`examples/paused-run.json` runs this flow as four calls: open the drawing, the drawing run that asks, the `resume` with the model's answer, and the export of the saved drawing. The bench replays it on both engines.

How it works over MCP:

1. `script {id, revision, code}` runs the program. When it reaches `crtalo.ask`, the run stops and the answer is `{"status": "waiting", "run": "r_...", "question": ..., "findings": ..., "options": ..., "crops": <count>, "expires_at": ..., "saved": false}`, with the crop pictures. Nothing is saved: the drawing file, its revision and its sidecars are as they were.
2. The model decides from the question, the pictures and the findings.
3. `script {"resume": "r_...", "answer": <JSON>}` continues the same program. The answer is what `await crtalo.ask(...)` returns. A resumed run takes no code, library or time limit: its program was written when it started.
4. The run either asks again (another waiting answer) or ends. An ended run is saved the way a normal run ends: one revision, rebased on the drawing as it is then. As with any run, a run that changed only its saved session, memory or checklist keeps the revision; only a change to the drawing moves it.
5. `script {"cancel": "r_..."}` drops a waiting run and its draft. `crtalo.runs.list()` shows the waiting runs.

```json
{"resume": "r_0123456789abcdef0123456789abcdef-0123456789ab", "answer": {"action": "shrink"}}
```

Rules:

- **The draft waits, uncommitted.** A drawing run's changes wait in a workspace the run owns (the whole drawing, not locked, and not listed by `crtalo.workspace.list`). A workspace run's changes wait in that workspace, and its commit refuses until the run ends or is cancelled. Nothing reaches the drawing file while a run waits.
- **Changes outside the run are rebased.** If someone else changes other parts of the drawing while the run waits, the resumed run is saved on top of them. If someone changes something the run changed, the resume is refused by name and the run keeps waiting (cancel it, or run the script again). A change made while the resumed program is still going is refused at its final save, with the same rule: nothing is saved, and the run keeps waiting.
- **The script state is merged, not refused.** At its final save a drawing run's library, memory and checklist are merged onto the drawing's current ones. A part the run did not change keeps the drawing's value. Memory merges key by key: a key only the run changed takes the run's value, and a key another run changed meanwhile keeps that run's value. A part both changed differently is refused by name: `library_conflict`, `memory_conflict` (naming the keys) or `checklist_conflict`.
- **The session: the drawing's newer one is kept.** On TypeScript the run's top-level declarations (its functions and variables) are saved only when no other run saved the drawing's session while it waited. Every run re-saves the session, so a read in between counts. When the session moved, the drawing keeps its newer session, the run's declarations are not saved, and the answer carries a `session_kept_newer` warning. The session is one saved state, so the warning does not list the names. A helper the run needs later belongs in the `library`, which is merged as above.
- **Refusals change nothing, and say so.** A refused resume or final save (a failing checklist with code `spec_failed`, a `conflict`, a library, memory or checklist conflict, or `workspace_released` when the person released the run's workspace lease in the window) saves nothing and leaves the run waiting. Its answer carries `code`, `message`, `run` and `last_refusal` (`{code, message, at}`), and the same `last_refusal` shows on the waiting answer and in `crtalo.runs.list`. To proceed: resume it again with `accept: ["spec_failed"]` to keep a failing checklist on purpose, or cancel it with `script {"cancel": "r_..."}` and run the script again on the drawing as it is now.
- **Time.** A waiting run lasts `ttl_minutes` (default 30, at most 1440) from its last pause, and each resume starts that again. Expiry and cancel drop the run and its draft; a drawing run's implicit workspace goes with it. At most 8 runs may wait on one drawing.
- **Replay.** A call that finished before the pause is not run again. The program continues from the `await`. Only the `crtalo.ask` itself is pending while the run waits, so no drawing edit is ever replayed.
- **Time limit.** The run's `timeout_ms` counts the time it ran, summed across its resumes; the time it waited does not count. `engine_info.active_ms` and `engine_info.resumes` report it.
- **What a pause does not keep.** Savepoints from before the pause are gone after it: `canvas.restore` of one is refused by name. The final answer's `warnings` and `pictures` are those of the last segment; its `logs` (kept in the saved state) and `calls` cover the whole run.
- **Restarts.** A waiting run survives a restart of the service, and a fresh engine process resumes it. A run saved by another build of the engine (an update) cannot resume: the service removes it at its start and logs it, and a resume that finds it says "the engine was updated" and cleans it up. Run the script again.
- **Engines.** Each waiting run is pinned to the engine that paused it. The TypeScript build pin is its bundle, and the Rust one is the psychoscript version and the crtalo commit. A resume on the other engine (for example with `CRTALO_SCRIPT_ENGINE=rust` set after a TypeScript pause) is refused by name, and nothing runs.
- **Where it cannot pause.** `crtalo.ask` is refused by name in a service-level run, in an editor or open-window run, in a preview, in a run with a stale revision (it reads only), and in a library. The refusal is a catchable error at the `await`, so a program can fall back: `try { await crtalo.ask(...) } catch (e) { ... }`.
- **Background runs.** `script {id, revision, background: true, code}` with an ask ends its job as `waiting` with the run id; `crtalo.wait` returns it (with the question, options and crop pictures), and `script {resume}` continues it like any other run.
- **Errors can wait too.** In a drawing, workspace or background run, `on_error: "pause"` turns an uncaught error into a waiting run with `status: "waiting"`, `kind: "error"`, the `error` (message, location), `failed_call` and a picture of the drawing; nothing is saved. `script {resume: run, answer: {retry: true}}` re-runs the failed statement, and `{skip: true}` continues past it with undefined. Same ttl, cancel and rebase rules as an ask.

Arguments of `crtalo.ask`: `question` (required, at most 1,000 characters), `crops` (rectangles, ids or keywords such as `drawing`, at most four are rendered), `findings` and `options` (short lists, shown as given), and `ttl_minutes`.

## Worked example: open, stage, reflect, pivot

This loop keeps each outside effect in its own tiny run and each drawing stage in a drawing run. Read the style first: `crtalo.style()` returns an object `{slug, name, markdown, ...}`, not a string, so read its `markdown` field.

```js
// 1. Tiny service-level run: one outside effect, return immediately. Never put fragile code after open:
// if it fails, the drawing already exists and the answer lists it in effects (reuse its id).
const style = crtalo.style().markdown; // an object, not a string
const d = crtalo.open({title: 'Bakery', brief: 'a bakery counter diagram', mode: 'diagram', folder: '/abs/project'});
return {id: d.id, revision: d.revision, style_slug: crtalo.style().slug};
```

```js
// 2. Drawing run (id + revision): one stage; helpers declared at top level stay in the TS session.
function box(id, x, y, label) {
  return {id, kind: 'rect', at: [x, y], box: [140, 70], label};
}
canvas.shapes({shapes: [box('counter', 40, 160, 'Counter'), box('oven', 360, 160, 'Oven')]});
return canvas.look({crop: 'page'});
```

```js
// 3. Drawing run at the end of a stage: reflect on the picture before going on.
await crtalo.ask({question: 'Does this layout read left to right?', crops: ['drawing'], options: ['yes', 'adjust']});
return canvas.ids();
```

```js
// 4. Long work as a background job: progress is visible through crtalo.wait; cancel with on_error keep.
//    Start: script {id, revision, background: true, max_seconds: 240, on_error: 'keep', code}
crtalo.progress({note: 'placing 30 labels', look: true});
for (let i = 0; i < 30; i++) {
  canvas.shapes({shapes: [box('item' + i, 40 + (i % 6) * 170, 300 + Math.floor(i / 6) * 90, 'Item ' + i)]});
  if (i % 10 === 0) crtalo.progress({note: 'placed ' + i});
}
return {placed: 30};
//    Poll from a service-level run: return crtalo.wait({id: '<drawing>', seconds: 30});
//    Its answer carries progress {step, note, at, revision, look} and the look picture as an image.
//    Stop with script {cancel: '<drawing>'}; on_error keep preserves what was drawn.
```

```js
// 5. Pivot in a workspace on a separate region (service-level begin, then drawing runs with workspace).
return crtalo.workspace.begin({id: '<drawing>', region: [0, 520, 520, 260]});
// script {id, workspace, code}: build the alternative in that copy, then crtalo.workspace.commit({workspace}).
```

```js
// 6. Retry instead of losing the run: on_error: 'pause' waits on the uncaught error with a picture.
//    Resume with script {resume: run, answer: {retry: true}} (re-run the failed statement)
//    or {skip: true} (continue past it with undefined). The draft is not saved while it waits.
canvas.revise({move: [{ids: ['counter'], by: [10, 0]}]});
```

```js
// 7. Finish only when inspect is clean (or the warning is accepted on purpose).
const report = canvas.inspect({min_severity: 'blocking'});
if (report.findings.length > 0) return {blocking: report.findings, done: false};
return canvas.finish({summary: 'Bakery counter'});
```

## Recipes

A **recipe** is a validated program the person keeps, with a small parameter schema, to run on any drawing. Recipes are kept in the Automation panel's recipes folder, so the panel lists them beside its own. A recipe is validated before it is kept; a run of one is a normal drawing run.

**Save** with `crtalo.recipes.save({name, description, params, code, test, replace})`, in a service-level run:

- `params` maps each parameter name to `{type, default, description, options, min, max}`. `type` is `string`, `textarea`, `number`, `integer`, `boolean`, `select` (with `options`, a list of text) or `color` (`#rrggbb`). `default` is required; `min` and `max` apply to `number` and `integer`. A key or type it does not know is refused by name.
- The program must parse and compile on the engine that will run it. That is checked without running anything, and a refusal names the engine and the problem.
- With `test: '<drawing>'`, the program also runs once on that drawing as a preview with its defaults. It must succeed, and it changes nothing: the test drawing is as it was. A failing test refuses the save. A test is a preview, so it runs even where the drawing has a workspace's lease; the lease is checked when a preview is applied, and a test never applies one.
- A name that is already taken is refused unless `replace: true`. A recipe made in the Automation panel is never replaced by a script, and a built-in recipe's name is refused.
- The answer is `{name, id, params, saved, replaced, engine, tested}`.

**Read and delete** with `crtalo.recipes.list()` (`{recipes: [{name, description, params}], warnings}`), `crtalo.recipes.get(name)` (the parameters in schema form, and `code`) and `crtalo.recipes.delete(name)`.

**Run** on a drawing with a `script` call that names the recipe instead of giving `code`:

Name the recipe on the `script` call instead of giving `code`: `recipe: 'Row of boxes'` and `params: {count: 3}`, with `id` and `revision`.

The program reads its parameters from the global `params`. Parameters left out take their defaults. A value that is unknown, or of the wrong type or out of range, is refused by name before anything runs (`count: must be at most 5`). The run's answer is the program's normal answer; `on_error`, `timeout_ms`, `background` and `reset` apply as they do to `code`. A recipe with `code`, or `params` without a recipe, is refused.

From a service-level run, `crtalo.recipes.run({id, revision, name, params})` starts the recipe as a background job and answers `{job, status}`. Poll it with `crtalo.wait`, as for any drawing job. With `workspace` in place of `revision`, the recipe runs on that workspace's copy instead, and its job is polled with `crtalo.workspace.status`.

On a workspace, a foreground run is the same call with `workspace`, and no `revision` is needed:

On a workspace, the same call names `workspace: '<workspace>'` in place of `revision`: `id`, `workspace`, `recipe: 'Row of boxes'` and `params: {count: 3}`.

```js
// Service-level run: save a recipe, and test it on a drawing before it is kept.
return crtalo.recipes.save({
  name: 'Row of boxes',
  description: 'Boxes in a row',
  params: {count: {type: 'integer', default: 2, description: 'How many', min: 1, max: 5}, prefix: {type: 'string', default: 'box'}},
  code: "for (let i = 0; i < params.count; i++) { canvas.shapes({shapes: [{id: params.prefix + i, kind: 'rect', at: [i * 100, 0], box: [80, 50], label: params.prefix + i}]}); } return params.count",
  test: '<drawing>',
})
```

A recipe with no parameters is a program too: give `params` as `{}` or leave it out. The program then reads `params` as an empty object.

## Merge another drawing into this one

A drawing run can bring another drawing's changes in. `canvas.merge.begin({from, mode, auto_apply})`
reads a drawing from the import folder (`from: {path}`, by the same rules as `crtalo.import_copy`, so the
service needs `--import-root`) or a drawing by id (`from: {drawing}`), and merges it against this one.
`mode` is `"auto"` (the default: three-way when the drawings share a base, two-way when they match by
content, separate placement when unrelated), `"separate"` (place theirs beside ours as one framed
group), or `"compare"` (show the difference; it cannot be applied). `auto_apply` defaults to `true`:
when this drawing is blank, the drawings are unrelated, or the merge has no conflicts or overlaps
(`disposition` not `review-required`), begin applies it at once and answers `merged: true`,
`pending: false`. Pass `auto_apply: false` to keep the result pending for inspection, and resolve and
apply it yourself; a compare merge always stays pending.

The answer is the summary: `merge` (the source), `mode`, `kind` (`three-way`, `two-way`, `matched` or
`unrelated`), `disposition` (`adopt-blank`, `place-separate`, `clean-auto-apply` or `review-required`),
`applied` and `changes`, `conflicts` (both sides changed the same thing), `overlaps` (two additions in
the same place, kept by default), `unresolved` (conflict numbers without a choice), `assets_needed`,
and whether it was `merged` or is `pending`. Each hunk has its `hunk` number, `kind` (`conflict` or
`overlap`), `reason`, `ids`, `fields`, `area`, `non_spatial` (a drawing-setting or library conflict with
no box on the canvas), `extra`, `resolved`, and its `base`, `ours` and `theirs` elements by id.

- `canvas.merge.look({hunk})`: a picture of base, ours and theirs side by side, cropped to the hunk,
  captioned Before (or "No shared history"), Ours and Theirs.
- `canvas.merge.resolve({hunk, take})`: `take` is `"ours"`, `"theirs"` or `"both"`. Or
  `{hunk, elements}` with the elements that replace the hunk. Elements must stay inside the hunk's
  `area`: an agent changes only inside the box.
- `canvas.merge.status()`: the same summary for the pending merge.
- `canvas.merge.apply({unresolved})`: commits the merge as one revision and records it in the
  drawing's lineage (the other drawing's id and label). It is refused while conflicts are open unless
  `unresolved: "ours"` or `"theirs"` takes one side for the rest; the answer has `merged: true`,
  `unresolved_side`, and `assets_copied` / `assets_missing`. A `mode: "compare"` merge cannot be applied.
- `canvas.merge.abort()`: drops the pending merge; the drawing is left as it was.

One merge is pending per drawing, and it is kept with the drawing across runs (`meta.lineage.pending`);
a second `begin` is refused until it is applied or aborted. A change to the drawing while a merge is
pending ends it: abort, then begin again. A window that opens the drawing resumes the pending merge as
its review, and clears it if the drawing changed since it began.
`crtalo.merge.analyze({ours, theirs})` says what a merge would be (`kind`, `disposition`,
`same_drawing`, `applied_count`, `conflicts_count`, `overlaps_count`) without starting one; each
argument is a drawing id or an absolute path to a `.rune-canvas.json` file inside the import folder.
To ask the person about a hunk, pause the run with `crtalo.ask` and resolve with the answer.

```js
const pick = await crtalo.ask({ question: 'Keep ours or take theirs for hunk 1?', options: ['ours', 'theirs'] })
canvas.merge.resolve({ hunk: 1, take: pick.action === 'theirs' ? 'theirs' : 'ours' })
return canvas.merge.status()
```

## Worked examples

Every example is a JavaScript program for the `script` tool. Each one starts from `return crtalo.open({...})` (a service-level run) at the size given, then runs as one drawing `script` call with the returned `id` and `revision`.

### (a) Five-step flowchart with bound arrows

Open it with `crtalo.open({title: 'Fulfilment', mode: 'diagram', size: [1200, 800]})`.

```js
const steps = ["Order received", "Check stock", "Pack", "Ship", "Delivered"];
const slots = layout.row({ count: steps.length, at: [40, 320], size: [160, 90], gap: 80 });
const shapes = steps.map((label, i) => ({ id: "step" + i, kind: "rect", at: slots[i].at, box: slots[i].box, label }));
const arrows = steps.slice(1).map((_, i) => ({ id: "link" + i, from: "step" + i, to: "step" + (i + 1) }));
canvas.shapes({ shapes, arrows });
return { shapes: shapes.length, arrows: arrows.length };
```

### (b) Four-slide presentation

Open it with `crtalo.open({title: 'Deck', size: [5600, 800]})`, so the four 1280 by 720 frames fit with their gaps.

```js
const titles = ["Why now", "The plan", "Costs", "Next steps"];
const bullets = [
  ["Customers ask for faster quotes", "Two competitors already offer it"],
  ["Pilot with one team", "Measure quote time each week"],
  ["Licence: a fixed monthly fee", "Setup: two weeks of work"],
  ["Approve the pilot", "Name one owner"],
];
const slots = layout.row({ count: 4, at: [0, 0], size: [1280, 720], gap: 160 });
const shapes = [];
slots.forEach((s, i) => {
  const [x, y] = s.at;
  shapes.push({ id: "slide" + i, kind: "frame", at: s.at, box: s.box, label: "Slide " + (i + 1) });
  shapes.push({ id: "s" + i + "_title", kind: "text", at: [x + 80, y + 60], box: [1120, 80], label: titles[i], font_size: 48 });
  bullets[i].forEach((text, j) => shapes.push({ id: "s" + i + "_b" + j, kind: "text", at: [x + 80, y + 200 + j * 90], box: [1120, 70], label: "• " + text, font_size: 28 }));
});
canvas.shapes({ shapes }); // one call for the whole deck, not one call per slide
canvas.scenes({ set: slots.map((s, i) => ({ id: "scene" + i, at: s.at, box: s.box, label: titles[i] })) });
const look = canvas.look({ crop: "all" });
return { slides: slots.length, revision_note: look.note };
```

### (c) Architecture: lanes and a database, from a data array

Open it with `crtalo.open({title: 'Architecture', mode: 'diagram', size: [1280, 800]})`. Lanes come first, so they sit behind their children.

```js
const tiers = [
  { id: "lane_web", label: "Web", y: 40 },
  { id: "lane_app", label: "Services", y: 260 },
  { id: "lane_data", label: "Data", y: 480 },
];
const nodes = [
  { id: "browser", kind: "rect", lane: "lane_web", at: [260, 100], label: "Browser" },
  { id: "api", kind: "rect", lane: "lane_app", at: [260, 320], label: "API" },
  { id: "worker", kind: "rect", lane: "lane_app", at: [560, 320], label: "Worker" },
  { id: "orders_db", kind: "database", lane: "lane_data", at: [560, 500], label: "Orders DB" },
];
const lanes = tiers.map((t) => ({ id: t.id, kind: "lane", orientation: "horizontal", at: [40, t.y], box: [1200, 190], label: t.label }));
const boxes = nodes.map((n) => ({ id: n.id, kind: n.kind, at: n.at, box: n.kind === "database" ? [170, 90] : [180, 80], label: n.label, parent: n.lane }));
const arrows = [
  { id: "a_ui", from: "browser", to: "api", label: "HTTPS" },
  { id: "a_queue", from: "api", to: "worker" },
  { id: "a_db", from: "worker", to: "orders_db", label: "writes" },
];
canvas.shapes({ shapes: [...lanes, ...boxes], arrows });
return { nodes: nodes.map((n) => n.id) };
```

Check the picture with `look` afterwards: lanes can overlap their children, and an arrow can cross a box.

### (d) Read, then edit every match

Find every match with `canvas.query` - never by filtering `canvas.state({detail: "full"})`, whose answer is paged and can silently omit matches on a large drawing. `query` matches the draft directly and pages internally, so no match is lost to a response cap. Chunk the edits: each `revise` is +1 revision, so one style call per 100 ids is both fast and auditable.

```js
const pending = canvas.query({ kind: "rect", label_prefix: "Pending", projection: "ids" });
for (let i = 0; i < pending.length; i += 100) {
  canvas.revise({ style: [{ ids: pending.slice(i, i + 100), fill: "#112233" }] });
}
const still = canvas.query({ kind: "rect", label_prefix: "Pending", style: { fill: "#eeebff" }, projection: "ids" });
return { changed: pending.length, stillPending: still.length }; // e.g. {changed: 600, stillPending: 0}
```

Other filters (`group`, `scene`, `parent`, `text`, `style`, `region`/`inside`, `hidden`/`locked`/`visible`, `bound_to`/`related_to`, `has_flow`) combine with AND; omit `limit`/`offset` to get every match as one list (brief entries by default), or pass them for one page object (`elements`, `total`, `next_offset`, ...). See `docs/features/query.md` for the full filter table.

## Tips for weak models

- Build from data: an array of objects and `map`, not one copy-pasted call per shape. Batch up to each tool's per-call cap (200 shapes or strokes), then chunk - one batched call is one revision and measurably faster than one call per shape.
- For bulk edits, query first (`canvas.query` with `projection: "ids"`), then revise in chunks of about 100 ids, then query again to prove none is left. Do not filter a paged full-state answer.
- Give every element an `id`. Arrows and later calls need them. Names such as `step0` are fine.
- Return a small summary, such as the ids you made. Do not return the whole state.
- One program per logical step: build, then style, then look.
- If a program fails, read `error.message` and `error.location`, fix that line, and send only the part that had not run (with `kept: true` the rest is already there).
- Read `warnings` in every answer, and `look` before you `finish`.


### Presentation slide introductions

Use `canvas.scenes({slides:{intro:true,intro_duration:3,intro_speed:2,intro_pencil:true}})` to configure drawing-wide presentation intros. The intro duration is the base duration divided by speed, clamped to 0.35–12 seconds; values default to `intro:false`, 3 seconds, 1×, visible pencil. Existing drawings therefore retain their normal still-slide behavior. The `slides` object also accepts `show_for`, `auto_advance`, `loop`, `controls`, `show_notes`, `narration`, `transition`, `transition_direction`, and `transition_duration`.
