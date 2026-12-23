# Function reference

This is the detailed reference for the functions called inside the single `script` tool. Drawing functions are `canvas.<name>(args)` in a drawing run, with the drawing's `id` and `revision` supplied on the `script` call; service functions are `crtalo.<name>(args)` in a service-level run. Each section uses the name a program actually calls and says which kind of run it needs. `script` itself is documented at the end.

Argument names are exact: an unknown name is a problem, and so is a wrong type or a value that is not listed. Every argument below is in the schema. See `scripting.md` for how a program is written, and `functions.md` for every function's signature and a runnable example.

Contents: [Rules for every call](#rules-for-every-call) · [Limits](#limits) · [Errors and what to do](#errors-and-what-to-do) · [Warnings](#warnings) · [Functions](#functions): `crtalo.open`, `canvas.get_state`, `canvas.draw`, `canvas.fill`, `canvas.letter`, `canvas.shapes`, `canvas.stencils`, `canvas.diagram`, `canvas.edit_content`, `canvas.look`, `canvas.revise`, `canvas.pins`, `canvas.callouts`, `canvas.scenes`, `canvas.timeline_edit`, `canvas.chart_edit`, `canvas.diagram_edit`, `canvas.uml_edit`, `canvas.sequence_edit`, `canvas.diagram_source`, `canvas.place`, `canvas.picture`, `canvas.stamps`, `crtalo.stamps`, `crtalo.stamp_add`, `canvas.layout_align`, `canvas.tidy`, `canvas.auto_layout`, `canvas.inspect`, `canvas.components`, `canvas.finish`, `crtalo.export`, `crtalo.voices`, `crtalo.narration_plan`, `crtalo.workspace.begin`, `crtalo.workspace.commit`, `crtalo.workspace.discard`, `crtalo.workspace.list`, `crtalo.workspace.status`, `crtalo.share.create`, `crtalo.share.list`, `crtalo.share.link`, `crtalo.share.pause`, `crtalo.share.resume`, `crtalo.share.revoke`, `crtalo.share.disable_web`, `crtalo.wait`, `crtalo.list`, `crtalo.open_in_editor`, `crtalo.create_drawing`, `crtalo.job`, `crtalo.import_copy`, `crtalo.packs`, `script`, `crtalo.preview.apply`, `crtalo.preview.discard`, `crtalo.help`, `crtalo.progress`, `crtalo.style`, `crtalo.styles.list`, `crtalo.styles.create`, `crtalo.styles.open`, `crtalo.styles.compile`, `crtalo.styles.set_default`, `crtalo.templates.list`, `crtalo.templates.create`, `crtalo.templates.open`, `crtalo.templates.delete`, `crtalo.documents.inspect`, `crtalo.documents.status`, `crtalo.documents.prepare`, `crtalo.documents.discard`, `canvas.documents`, `crtalo.merge.analyze`, `canvas.merge.begin`, `canvas.merge.look`, `canvas.merge.resolve`, `canvas.merge.status`, `canvas.merge.apply`, `canvas.merge.abort`, `crtalo.jobs.script`, `crtalo.jobs.cancel`, `crtalo.jobs.list`, `crtalo.recipes.save`, `crtalo.recipes.list`, `crtalo.recipes.get`, `crtalo.recipes.delete`, `crtalo.recipes.run`, `crtalo.ask`, `crtalo.runs.list`, `canvas.savepoint`, `canvas.restore`, `canvas.diff`, `canvas.applyFixes`, `canvas.score`, `canvas.expect`, `canvas.spec.set`, `canvas.spec.get`, `canvas.spec.check`, `canvas.graph`, `canvas.texts`, `canvas.pixels`, `canvas.handoff`, `canvas.validate`, `canvas.help`.


## Rules for every call

- `id` is the drawing's id, from `crtalo.open` (or the job id from `crtalo.create_drawing`). It is required on every function except `crtalo.open` (for a new drawing), `crtalo.create_drawing`, `crtalo.list`, `crtalo.stamps`, `crtalo.packs`, `crtalo.import_copy` and `crtalo.job`, which takes `job_id`. `crtalo.wait` and `crtalo.open_in_editor` take the drawing or job id as `id`.
- An element id and a group name cannot be the same word. A change that would make one is refused with a message that says so; a clash the drawing already had is left as it is.
- `revision` is required on every edit: `canvas.draw`, `canvas.fill`, `canvas.letter`, `canvas.shapes`, `canvas.diagram`, `canvas.edit_content`, `canvas.revise`, `canvas.pins`, `canvas.callouts`, `canvas.scenes`, `canvas.place`, `canvas.picture`, `canvas.timeline_edit`, `canvas.chart_edit`, `canvas.diagram_edit`, `canvas.uml_edit`, `canvas.sequence_edit`, `canvas.components`, `canvas.layout_align`, `canvas.tidy`, `canvas.auto_layout`. It is optional on `canvas.finish`. It is not used by read-only functions such as `canvas.stencils`. Use the `revision` from the newest answer: `crtalo.open`, or the last edit, or `canvas.look`.
- A refused `canvas.<name>` call throws a catchable error: `e.message` starts with the function's name and names each wrong argument, and nothing it would have changed is saved. A `script` error can keep preceding operations; check `kept` versus `rolled_back` and use the returned revision before continuing. See `scripting.md`.
- Any editing function and `script` accept `preview: true` to dry-run: nothing is saved (no drawing, sidecar, review, preview image or asset-cache change), and the answer adds `added`, `modified`, `deleted`, `warnings`, before/after pictures and a `preview_token` (also `commit_id`). Apply that exact result with `crtalo.preview.apply`; see its section. This includes mutating `components` ops directly (not only via `script`): preview a master/token/style change headlessly, read the before/after, then apply the token. `preview: true` is refused on functions that save nothing (`canvas.look`, `canvas.get_state`, `canvas.inspect`, `canvas.finish`) and on drawings open in a window, so a live/editor agent previews nothing — it makes the change in its draft and finishes as one undo step.
- Warnings come in the `warnings` list of an answer. Each has a `code`, a `say` sentence, and where it helps the `ids`, `at`, `groups` or `coverage` involved.
- Coordinates are world units, with x to the right and y down. Numbers may be negative and must stay within ±100,000.
- `folder` is given to `crtalo.open` (for a new drawing, or with `file`), `crtalo.create_drawing` and `crtalo.list`. Other calls use the `id`; the drawing keeps its folder, so it is not repeated.

## Limits

| Limit | Value |
|---|---|
| Strokes per `draw` call | 200 |
| `d` string per stroke | 20,000 bytes |
| Points per stroke | 4,000 |
| `export` `scale` | 0.05 to 8 |
| `export` `width` and `height` | 16 to 4096 pixels; one is enough and the other follows the target's aspect ratio |
| `export` and `wait` `seconds` | 2 to 300 for export (default 8), 0 to 60 for wait (default 20) |
| `export` `speed` | 0.25 to 10; 1 is natural hand pace. Not with `seconds`. A video longer than 60 s whose length comes from its pace gets a note in the answer, which says `seconds` fixes the length |
| `script` `timeout_ms` | A call's run time limit: 1 to 120,000 ms, default 20,000 (editor and live runs: at most 20,000) |
| `script` `max_seconds` | A background run's limit: 1 to 300 seconds, default 120; `background: true` only |
| `export` `scene_hold` | Seconds each scene rests: after drawing (`style` draw, 0 to 30, replaces each scene's own hold) or on screen (`style` slides, 0.5 to 120) |
| `list` `limit` | 1 to 200 (default 50) |
| `stencils` `limit` | 1 to 100 (default 20) |
| Shape `parts` | at most 64 parts and 200,000 path characters per shape; paths use `M L H V C Q Z` in a unit box; at most one `outline` part, first |
| `crtalo.open` `size` | 50 to 20,000 on each side (default: the monitor's size in pixels, or `[1200, 800]` where no display size is known) |
| `layout_align` `gap` | 0 to 1,000 (default 24) |
| `tidy` `ids` | 1 to 500 elements or group names, or one `region` |
| `auto_layout` `ids` | 1 to 500 elements or group names, one `region`, the `selection`, or the whole drawing |
| `timeline_edit` `ops` | 1 to 200 steps |
| `chart_edit` `ops` | 1 to 100 steps |
| UML class | 500 members, 500 characters per name, stereotype or member |
| UML sequence | 100,000 characters, 100 participants, 2,000 messages |
| `components` `parameters` | 1 to 64 parameter definitions on `create` |
| `components` `library` | at most 16 MiB of JSON on `import_library` |
| `scenes` `set` | 1 to 50 scenes per call; `hold` 0 to 30 s; `speed` 0.25 to 10; `show_for` 0.5 to 120 s; `transition_duration` 0.15 to 1.5 s; `notes` and `narration` up to 4000 characters |
| `place` `box` | 4 to 20,000 |
| Redactions on one picture | 1,000 |
| `edit_content` edits | 1 to 200 per call |
| Ordinary table | 2,000 rows and 200 columns |
| `create_drawing` plan | 1 to 500 elements |
| `create_drawing` `video` `duration_seconds` | 2 to 300 |
| Jobs running at once | 4; a fifth export is refused until one finishes |

## Errors and what to do

| Message (part of) | Cause | Do |
|---|---|---|
| `revision is required for edits` | An edit call had no `revision` | Add the `revision` from the newest answer |
| `The drawing is at revision N, not M` | The drawing changed since that revision | Call `look` and repeat the call with the new `revision` |
| `N problems; nothing was changed` | One or more arguments are wrong | Fix every `path` listed, then send the call again |
| `has 201 items; send at most 200 per call` | Too many strokes in one `draw` | Split the strokes over several calls |
| `must be at most 20000 bytes`, `has 4500 points` | A stroke is too large | Split it into several strokes |
| `no element or group named "x"` | An id, group or `region` does not exist | Read the names with `get_state` |
| `Field x is used by relationship y` | A field is in use by an arrow | Delete the arrow first, then edit the field |
| `milestone @x is the end of arrow y` | A `timeline_edit` would remove or rename a milestone an arrow uses | Keep the milestone, or detach the arrow first |
| `member m_… of Order is used by arrow y` | A `uml_edit` or class text edit would remove a member an arrow or pin binds to | Keep the member, or detach the arrow or pin first |
| `message "m:2" is the end of arrow y` | A `sequence_edit` would remove a participant or message mark an arrow or pin binds to | Keep that participant/message, or detach it first |
| `step N (op): …` | A `timeline_edit` step is wrong, so none were applied | Fix that step and send the corrected call |
| `This is an ERD table; edit its rows in its own editor` | `edit_content` was sent a table with stable field ids | Use `diagram`, which keeps the field ids and relationships |
| `The drawing is busy`, `The drawing is still being prepared` | A `crtalo.create_drawing` job or an export is running | Call `crtalo.wait` with the job id, then retry |
| `Unknown drawing` | The `id` is wrong or the drawing was removed | Call `crtalo.list` to find it |
| `folder` refused (the message says why) | The folder is not absolute, is not an existing directory, has a hidden part, is one of Crtalo's own folders, is not yours, or `.crtalo`, `drawings` or `export` is a link | Pass your working directory as an absolute path, or leave `folder` out |
| `file` refused (the message says why) | Not a plain name ending `.rune-canvas.json`, or no regular file of that name in `<folder>/.crtalo/drawings` | Check the name with `list` and `folder` |
| `folder` given with `id` or `live` | Reopening and live calls do not take `folder`, and `file` cannot go with them either | Leave `folder` out, or use `folder` with `file` and no `id` |
| `This drawing is open in a Crtalo window (…)` | A window has the drawing open, so a change here would fight it | Open it with `crtalo.open` and `live: true` to draw in that window, or ask the person to close it there. Reads (`get_state`, `look`, `export`) still work. |
| `That image path is not allowed` | A hidden folder, or a folder of Crtalo itself | Send the picture as base64 with `{"data": …}` |
| `No window currently allows drawing from chats` | `live` is `true` but no window allows it | Omit `live`, or ask the person to allow chats in Settings |
| `Several windows allow drawing; specify window` | More than one window allows it | Pass `window` with an id from `list` |
| `Too many active jobs; retry later` | Four jobs are running | `crtalo.wait` for one, then retry |
| `this tool takes no arguments` (`canvas.stamps`) | `canvas.stamps` lists the saved stamps and needs no `id` | Call `canvas.stamps({})` |
| `No stamp called x. The saved stamps are: …` | The name given to `place` `stamp` is not a saved stamp | Use a name from `stamps` |
| `A Mermaid Gantt chart cannot become shapes` | A Mermaid kind other than flowchart, sequence, state, class, ER, pie or xychart | Draw it with shapes, or send it as `code` |
| `Choose either seconds or speed, not both` | `export` received both `seconds` and `speed` | Pass either `seconds` or `speed` |
| `Voice is off. Choose a local program or speech server` | `export` with narration on has no engine in Settings > AI & models | Set up an engine in Settings > AI & models, or pass `narration: false` |
| `Narration text would be sent to HOST, which is not allowed` | Speech server on a non-loopback host has not been allowed | Allow that host in Settings > AI & models, or use a loopback server |
| `no scene has narration to speak` | `export` passed `narration: true` but no scene has narration text | Add narration with `canvas.scenes` `set[].narration`, or omit `narration` |
| `Narration needs the camera on the scenes. Choose camera Scenes.` | `export` asked for narration with a fixed camera (or a scope that forces one) | Use `camera: 'scenes'` (or `auto` with scenes), or pass `narration: false` for a silent video |
| `narration applies to mp4 and gif videos, not stills` | `export` passed `narration: true` or `subtitles` with a still format | Use `mp4` or `gif`, or remove the narration options |
| `Scene hold needs an MP4 or GIF replay that follows scenes` | `scene_hold` passed without scenes or on a still format | Add scenes and export `mp4`/`gif` with `camera: "scenes"` (or `auto`) |
| `No CREATE TABLE definitions found` | The `sql` source has no CREATE TABLE statement | Send the CREATE TABLE statements |

## Warnings

| Code | Meaning | Fix |
|---|---|---|
| `no_look` | The drawing changed since the last `look` | `look` |
| `small` | The drawing spans under 55% of the page | `revise` `scale` about the centre, to 60–90% |
| `open_region` | A fill cannot close (a gap over 40 units), or a gap was joined with a straight line | Extend a stroke, or pass a closed path |
| `overlapping_outlines` | Outlines of different things cross | Draw far to near, stop the far line, or fill the near thing; an attached part can be accepted |
| `over_lines` | A colour lies over an outline already on the canvas | Lower `opacity` below 0.6, or use the `highlighter` brush |
| `covers_ink` | A solid colour hides colour areas or pen strokes drawn before it (more than three, or any on a fill that covers half the page) | Give the fill `style` `marker` or an `opacity` below 0.6, or fill the background first so it lies under them |
| `straight_lines` | Long dead-straight runs | Add curves or points every 15–30 units |
| `few_points` | A long curve has too few points | Use `d` with `C` or `Q` |
| `marker_clip_budget` | A marker outline is too intricate to clip | Give the region fewer points |
| `missing_glyphs` | A character has no letterform in the hand | Use plain letters |
| `unasked_label` | Words drawn that the request did not ask for | Remove them, or name them in `brief` |
| `default_colour` | No colour set, but the request names one | Set `color` |
| `missing_colour` | The request names a colour nothing has | Colour the part it belongs to |
| `off_canvas` | An element is partly outside the page | Move or scale it, or open a larger page |
| `shapes_overlap` | Shapes partly cover each other | Move them apart with `revise` or `layout_align` |
| `on_top` | Marks could not go behind existing elements, so they are on top | Send them to the back with `revise` `back` if they should sit below |
| `box_ignored` | `x`, `y`, `w` or `h` were given to strokes, which ignore them | Use `d` or `points` in world coordinates |
| `import` | A `place` import note (the `say` text says what) | Read it and check the result with `look` |

## Functions

Every function below is called inside a `script` program. Each heading names the function a program calls; where a function has both a drawing and a service form, both names are listed.


### `crtalo.open`

Service-level run: `crtalo.open(args)`. Its arguments are below; it answers the `id` and `revision`.

Opens a new drawing, or continues one. The answer gives the `id` and `revision` to use from now on (`0` for a new drawing).

| Argument | Meaning |
|---|---|
| `id` | Continue this drawing: a saved drawing's id, or the job id of a `crtalo.create_drawing` plan. Do not combine with `live`. |
| `title` | Name in `list` and in the document (default "Untitled drawing"). |
| `brief` | The person's request. Colours and words are checked against it. |
| `folder` | Your working directory: an absolute path to an existing folder. The drawing and its exports are saved in `<folder>/.crtalo/drawings`. A missing folder is refused with a clear message (create it first, `mkdir -p`); it is not created silently. Not with `id` or `live`; with `file` it is required. Without it the drawing stays in Crtalo's private folder and the answer has a warning. |
| `file` | With `folder`: the name of a drawing already in `<folder>/.crtalo/drawings`, such as `fox.rune-canvas.json`. A plain name ending `.rune-canvas.json`, with no slash, no `..` and no leading dot, and it must be a regular file. Opens it for editing. If that file was opened before, its id comes back. Not with `id` or `live`. |
| `style` | The slug of a style for this drawing's agent to follow: `default`, or a person's style. Nothing is stored on the drawing; the answer names it with `crtalo.style('<slug>')` to read. An unknown slug is refused before anything opens, with the list of styles. |
| `template` | The slug of a saved template to pre-populate a new drawing with (cannot combine with `id`, `file`, or `live:true`; composes with `style`). |
| `size` | `[width, height]` of the page, 50 to 20,000 (default: the monitor's size in pixels, or `[1200, 800]` where no display size is known). With `id` it resizes the page of an existing drawing from its top left (requires `revision`), without moving anything; the answer then has `resized: true`. |
| `paper` | Paper colour, `#rrggbb`. Changing it on an existing drawing requires `revision`. |
| `theme` | `light` or `dark`. |
| `mode` | `draw` (pen strokes, default), `annotate`, `diagram`, or `tidy`. With `id`, a `mode` switches the saved drawing to that mode (requires `revision`, saved with it) and the answer gives it as `mode`. Without `mode`, the saved mode stands. |
| `live` | `true` draws in an open window that allows chats to draw. Use only when the person has allowed it. |
| `window` | Which window, an id from `list`, when several allow drawing. |
| `scope` | Live only. The part of the window's canvas this chat draws in: `"whole"`, `{"region":[x,y,w,h]}`, `{"scene":"id"}` or `{"elements":["id", ...]}`. Give exactly one. Default: the region the person marked, else the whole canvas. |
| `wait` | Live only. Accepted for compatibility, but the window does not queue: a busy area is refused at once, ask again for a free region shortly. `wait:true` without `live:true` is refused; `wait:false` without `live` is accepted as a no-op. |
| `accept_external` | Conflict recovery only. After the owner confirms, `true` adopts the validated editable file rather than merging it with the record. Requires `id`, the recorded `revision` and the exact `external_digest` from the error. The old record and a reopenable copy (with images embedded) are backed up; the file itself is not overwritten. |
| `revision` | Recorded revision from the conflict (required with `accept_external:true`), and also required when changing `size`, `paper`, or `mode` on an existing drawing. |
| `external_digest` | The exact 64-character digest from the conflict error, required with `accept_external:true`. It binds the approval to the reviewed bytes. If the file changed, the call is refused, reports the new digest, and the owner must confirm again. |

Answer: `id`, `revision`, `title`, `canvas` (`[x, y, w, h]`), `document_path`. For a project drawing it also gives `folder`.

**Project folders.** With `folder`, the drawing is saved in `<folder>/.crtalo/drawings/`: the editable `<name>.rune-canvas.json`, with its images embedded inside it, and its exports in `export/`. No `<name>.assets/` folder is made. The name comes from the title: lowercase letters and digits, so `Fox` becomes `fox`, then `fox-2` if that is taken. Revision records, baselines, previews and locks stay in the private job folder. The folder must be an absolute path to an existing directory that belongs to the user running the service, with no part of its path starting with a dot, and not one of Crtalo's own folders. `.crtalo`, `drawings` and `export` must be real folders, not links. A refused folder changes nothing, and the message says why.

**No folder.** A drawing made without `folder` stays in Crtalo's private job folder, and the result carries this warning: `Saved in Crtalo's private folder. Pass folder (your working directory) to keep drawings and exports in <folder>/.crtalo/drawings.`

Every MCP drawing is a single file with its images embedded, so copying just its `.rune-canvas.json` keeps its images. A job made before this change switches to a single file on its next edit.

**Opening a project file.** `crtalo.open` with `folder` and `file` opens a drawing already in `<folder>/.crtalo/drawings`, for example one that came with a clone of a repository. Its images and exports are used as they are, and nothing is moved. A legacy version 2 file with a `<name>.assets` folder keeps that folder, and it is saved as a single file on its next edit.

With `live`, `scope` names the part of the window's canvas you may draw in. Several chats can draw in one window at once, each in its own scope; a scope that overlaps work already running is refused and the refusal says what blocks it (the window does not queue). Your scope is also your limit: a change outside it is refused. The answer's `you_may` says what you may change, and `get_state` reports your `claim` and the `other_claims` held by others. Check `get_state` before you draw near an area someone else holds.

If the editor saved the file, headless reads and edits report a conflict rather than silently
replacing it. Ask the owner which version to keep; `open_in_editor` and Save As preserve the file.
Keep `canvas.json` and any
`baseline-<revision>-<digest>.rune-canvas.json` copies as well. A drawing is one file with its images inside, so that file is enough. Only a legacy version 2 drawing keeps images in a `drawing.assets` folder beside it, and that folder must be kept too. If the owner chooses the editable
file, use `accept_external` with the `revision` and `external_digest` from the conflict, then use
the new revision. The digest is proof that the owner reviewed those exact bytes: an A→B change is
refused with B's digest, so ask again. This is explicit conflict recovery, not live two-way
synchronization. Invalid or missing files/assets cannot be accepted.
Each recorded version keeps a self-contained baseline with its images embedded, so it survives an
editor pruning the shared image cache. An interrupted headless save can also leave
`drawing-before-save-<id>.rune-canvas.json` in the job folder: that is the exact previous file,
including its images. Only a legacy version 2 backup needs its `drawing.assets` folder copied to
`drawing-before-save-<id>.assets` beside it before it opens. Run one service per data folder. Stop or quiesce any
older service or editor build that does not take the shared document lock before upgrading; a
non-cooperating writer is only detected afterwards as a conflict, never merged.

### `canvas.get_state`

Drawing run: `canvas.get_state(args)`, without `id` and `revision`.

Reads the drawing without changing it.

| Argument | Meaning |
|---|---|
| `id` | The drawing. |
| `detail` | `summary` (default) or `full`. |
| `ids` | Element ids or group names to describe. With `full`, they come back as full elements with their world lines. |
| `region` | `[x, y, w, h]`: the elements in that rectangle. |
| `pictures` | `true` includes the attached pictures. |
| `query` | Filters for the page: `kind`/`type`, `group`, `scene` (id, number or `none`), `parent`, `style` (stroke, fill, ...), `text`, `label_prefix`, `hidden`/`locked`/`visible`, `region`/`bounds`, `inside`, `bound`, `bound_to`, `related_to`, `has_flow`, `has_effect`, `effect_kind`; null group/parent/scene means none. `brief` reports `flow` and `effect` when present. See docs/features/query.md (in the repo) for the full list. |
| `offset` | Page offset into the matched elements, in document order. |
| `limit` | Most elements in one page, 1 to 1000 (default 200). |
| `projection` | `ids`, `brief` or `full`: how much of each matched element comes back. |

Answer: `canvas` (`content` bounds, `elements`, `groups`, `kinds`, `scenes`, `total`), `mode`, `revision`, `selected`, `view`, `slides` (the drawing slide preferences with defaults filled in), and `capabilities` (build `version`, `profile`/`connection_profile` and `mode`, the advertised tool list (`script`) with its `fingerprint`, scripting gates (`enabled`/`usable`, `gateway_enabled`, `window_enabled`, `blocked_by`, `executor`), `engine`/`runtime`, `session_lifetime` (`file-sidecar` headless, `job` editor/live, `none` Rust), `bound_tools`/`allowed_tools`/`extras` and its `api_version`, `persistence`, and `limits`). Compare `capabilities.mcp.fingerprint` with your cached `tools/list`: a mismatch means the advertised list changed and the chat needs a reload (only a server change moves it: the list is `script` whatever the scripting gate says). With `full` (or `ids`/`region`/`query`/paging), `full_elements` lists one page of the matched elements and `page` says `total`, `offset`, `limit`, `returned`, `next_offset`, `has_more`, `bytes` and `oversized`: a page carries at most `limit` elements and 120000 serialized bytes, and one element too big for the budget comes whole on its own page, named in `page.oversized`, so following `next_offset` reaches every match with none dropped. With a `query` and no `projection`, elements come back in the `brief` projection. An ERD table shows as kind `table` with `table.rows` and `table.row_ids`; a chart includes `chart_summary` (`type`, `title`, `categories`, `series`, `axes`, `data_from`, `datums`, `datum_count`, `datums_truncated`). In a script, `canvas.query(filters)` applies the same filters directly against the draft and returns every match at once (see scripting.md).

### `canvas.draw`

Drawing run: `canvas.draw(args)`, without `id` and `revision`.

Adds pen strokes in order. Each stroke is an SVG path or a list of points in world coordinates. Closed strokes can carry a fill.

| Argument | Meaning |
|---|---|
| `id`, `revision` | Required, as for every edit. |
| `strokes` | The strokes, 1 to 200 per call. Each one is listed below. |
| `stage` | `construct`, `contour`, `detail`, `colour`, `shade` or `finish` (the stage of every stroke in the call). |
| `group` | Group name for every stroke in the call (a stroke can set its own). |
| `brush` | `ink`, `pencil`, `marker` or `highlighter`. The highlighter is a see-through band behind the ink; `marker` is a solid, even stroke on top. |
| `color` | Outline colour, `#rrggbb`. |
| `size` | Line width, 1 to 6 for ink. |
| `hand` | `clean`, `careful`, `sketch`, `loose` or `mine`. |
| `behind` | Stack the new strokes behind this element or group. |
| `on` | This element or group owns the new marks: they move with it. |

Each stroke (in `strokes`) takes one of `d` or `points`, and optionally `closed`, `fill`, `fill_style` (`solid`, `none`, `hatch`, `marker`), `id`, `brush`, `color`, `size`, `opacity`, `group`, `pressure` (per-point widths), `label` and `effect` (`true`, `false`, or `{kind, trigger, speed, intensity, color, end_color, scenes, delay}`; see `canvas.shapes`). `d` is an SVG path such as `M100 200 C120 150 180 150 200 200`. `points` is `[[x, y], …]`. A stroke has `d` or `points`, never both.

Answer: `revision`, `elements` (each id with its `[x, y, w, h]`), `counts` (per stage), `total`, `bounds`, `coverage`, `groups`, and `warnings`.

### `canvas.fill`

Drawing run: `canvas.fill(args)`, without `id` and `revision`.

Colours a region that is already drawn.

| Argument | Meaning |
|---|---|
| `id`, `revision` | Required. |
| `region` | A group name, a list of stroke or element ids (which must meet within 40 units), or an SVG path string. |
| `color` | Colour, `#rrggbb`. |
| `style` | `marker` (default look), `hatch` or `solid`. |
| `angle` | Hatch direction in degrees. |
| `opacity` | Opacity of the colour. |
| `size` | Fill line width, 0.1 to 100. |
| `hand` | `clean`, `careful`, `sketch`, `loose` or `mine`: the hand of the colour area. |
| `d` / `points` | Trace the region with an SVG path or an outline instead of naming strokes. |
| `group` | Group name for the new colour area. |
| `id` | Id for the new colour area. |
| `element_id` | Alias of `id`: names the new colour area (use this name inside scripts, where top-level `id` is the drawing). |
| `stage` | The stage of the fill, for example `colour` or `shade`. |
| `fills` | Several fills in one call, each with its own `region`, `color`, `style`, `angle` and `opacity`. A `color`, `style`, `angle`, `size`, `opacity` or `hand` given beside `fills` is the default for every item that does not set its own. |

Use either the top-level `region` and `color`, or `fills`. A path region takes the group whose strokes it lies inside or matches; with none, the answer names the new group.

Colour areas stack by size: a fill lies under every larger colour area and over every smaller one, whatever order they were drawn in. A window filled inside a building lies on top of it, in the same call or a later one. A background (sky, ground) can be filled last: it goes behind the colour it contains instead of covering it. Every fill lies under the ink it colours, and never covers a pen stroke (colour stage, highlighter) drawn before it, so ink lines always show. A `marker` fill is translucent and lets what lies under it show through; `solid` is opaque and hides colour areas and pen strokes under it inside its region, which raises `covers_ink`. A fill cannot hide ink lines: to show an object in front of a patterned surface, keep the pattern strokes out of that object's area.

Answer: as for `draw`. Warnings include `open_region` when a region does not close.

### `canvas.letter`

Drawing run: `canvas.letter(args)`, without `id` and `revision`.

Writes editable text. Use it for words the request asks for, or a short note in annotate mode.

| Argument | Meaning |
|---|---|
| `id`, `revision` | Required. |
| `text` | The words. |
| `at` | The anchor point. With `align` `left` it is the top-left; with `center` the top centre; with `right` the top right. |
| `size` | Letter height. |
| `color` | Colour, `#rrggbb`. |
| `font` | Only `hand` (or leave it out). `sans`, `mono` and `serif` are refused: for typeset text, make a `shapes` item with `kind` `text`, then `revise` with `style` `{ids, font}`. |
| `width` | Wrap the text at this width. |
| `hand` | `clean`, `careful`, `sketch`, `loose` or `mine`: the handwriting hand. |
| `stage` | The stage of the lettering, for example `detail`. |
| `align` | `left`, `center` or `right`. |
| `group` | Group name. |
| `on` | This element owns the text: it moves with it. |
| `element_id` | An id for the new text, so later calls can refer to it. |

Answer: as for `draw`.

### `canvas.shapes`

Drawing run: `canvas.shapes(args)`, without `id` and `revision`.

Adds boxes, lanes, databases, ERD tables, UML classes, UI pieces and vector stencil shapes, and the arrows between them.

| Argument | Meaning |
|---|---|
| `id`, `revision` | Required. |
| `shapes` | The shapes, in order. Each one is listed below. |
| `arrows` | The arrows, in order, after the shapes they use. Each one is listed below. |
| `on` | An existing element or group that the whole call belongs to. |

Each shape: `id`, `kind` (`rect`, `ellipse`, `diamond`, `text`, `sticky`, `frame`, `line`, `lane`, `database`, `erd_table`, `ui_button`, `ui_input`, `ui_card`, `ui_modal`, `ui_navbar`, `shape`, `uml_class`), `at` (top-left), `box` (`[w, h]`), `label`, `parent` (a lane id; the shape moves with it), `orientation` (lanes: `horizontal` or `vertical`), `fields` (ERD: `{id, name, type, key}` items, with `key` `PK`, `FK`, `PK/FK` or blank), `uml` (UML class data: `name`, `kind` (`class`, `abstract`, `interface`, `enum`, `record`), `stereotypes`, `attributes`, `operations`, `literals` (lists of member text such as `'- id: OrderId'`; `{static}`/`{abstract}` flags allowed) and `hide_empty`), `color`, `fill` (`#rrggbb` or `transparent`), `fill_style`, `text_color`, `font_size`, `align`, `hand`, `group`, `x`/`y`/`w`/`h` (in place of `at`/`box`), `rotation`, `corner_radius`, `points` (for lines), `ports` (named connection points: `{name, at}` fractions, `"box"` or `"none"`; allowed on shape, image, rect, ellipse, diamond, database, sticky, frame and UML kinds), `link` (`{kind: "web", url, label?}` or `{kind: "file", path, line?, column?, end_line?, label?}`), and `effect` (`true`, `false`, or `{kind, trigger, speed, intensity, color, end_color, scenes, delay}`; refused on `scene`).

A `uml_class` shape needs `uml`; its width comes from `box` (default 220) and its height always follows the members. Member ids are generated (`m_` plus 8 hex characters) and returned in the answer's `ids` map keyed `<class id>.<member name>` (for example `{"Order.place": "m_…"}`), with duplicate names keyed by member id. Arrow ends can bind a class member by `{"id": class_id, "field": "place"}` (member name or id) or by `{"id": class_id, "mark": "m_…"}`; deleting a bound member is refused. See `uml.md`.

A `shape` item is either a pack stencil, `stencil: 'pack/id'` (search with `canvas.stencils`), or a hand-made shape with `parts`: up to 64 items `{d, paint, dash, width, fill_rule}` where `d` is a unit-box `M L H V C Q Z` path, `paint` is `outline` (first at most once), `stroke`, `ink` or `fill`, `dash` is `dashed`/`dotted`, `width` multiplies the stroke width and `fill_rule` is `nonzero`/`evenodd`. A stencil takes its `size`, default style (`paper`/`ink`/pack `$token` colours resolved against the drawing's tokens, else the pack's; pack shapes default to transparent / no fill unless overridden) and `ports` from the pack unless given; `keep_aspect`, `label_at` (`inside`, `below`, `above`, `right`, `none`) and `label_box` work on either form. An icon stencil takes `look: 'picture'` (an image element plus a grouped text label) or `'ink'` (a hand-drawn shape with a marker wash); omitted uses the Settings default. Unknown stencils are refused with the five closest `pack/id` matches. `align` is `left`, `center` or `right`, as in `revise` style. A `text` label is centred by default. A `text` box grows downwards to fit its words, so its label is never lost. A label taller than its box gets a `text_clipped` warning, whose `boxes` list gives each `id` and the `height` it needs. A frame's `label` is drawn as a small tag above the frame and shows only when a label is given: a frame made without one has no tag.

Each arrow: `id`, `from` and `to` (a shape id; `[x, y]`; `{"id", "port"}` for a named connection point — including virtual default anchor names like `top`, `right`, `bottom`, `left` on regular shapes; `{"id", "field"}` for an ERD field or UML class member; or `{"id", "mark"}` for a timeline milestone, chart data point, diagram block node or UML participant/message mark, see `timeline.md`, `charts.md`, `diagrams.md` and `uml.md`), `label`, `route` (`straight`, `curved` or `elbow`), `corner_radius` (rounds elbow corners), `smart_grid` (boolean; implies elbow — see the smart-grid paragraph below), `head` (the end at `to`) and `tail` (the end at `from`), `relation` (`association`, `directed`, `generalization`, `realization`, `dependency`, `aggregation`, `composition`, `include`, `extend`, `transition`, or `none`), `start_label` and `end_label` (text beside the `from` and `to` ends, at most 200 characters), `color`, `dash` (`solid`, `dashed` or `dotted`), `via` (points the arrow passes through), `flow` (`true`, `false`, or `{look, speed, spacing, direction, color, end_color, width_pulse, size, scenes, delay}`; look is `dots`, `dashes`, `comet`, `pulse`, `surge`, `beam`, `chevrons`, `tracer` or `glow`; direction is `forward`, `reverse` or `both`), `link`, and `effect` (`true`, `false`, or `{kind, trigger, speed, intensity, color, end_color, scenes, delay}`). Arrowheads: `arrow`, `none`, `triangle`, `triangle_open`, `dot`, `bar`, `diamond`, `diamond_open`, `one`, `many`, `0..1`, `1`, `0..*`, `1..*`. A `relation` writes its preset dash and heads unless the same call gives `head`, `tail` or `dash`; hand edits later keep the relation meaning.

Connector flow (`flow`): for a new arrow, `true` uses the defaults, `false` or omitting it leaves the connector still, and an object takes any of `look` (`dots` default, `dashes`, `comet`, `pulse`, `surge`, `beam`, `chevrons`, `tracer`, `glow`), `speed` (5–1000 world units per second, default 90), `spacing` (8–2000, default 36; `pulse` ignores it), `direction` (`forward` default, `reverse`, `both`), `color` (`#rrggbb` or a `$token`; default the connector's stroke colour), `end_color` (`#rrggbb` or a `$token` for a start-to-end gradient), `width_pulse` (`0`–`1` sinusoidal width modulation), `size` (1–6, a multiple of the stroke width, default 2.2), `scenes` (up to 64 scene ids, each at most 128 characters) and `delay` (0–60 seconds, default 0). Unknown fields are refused with the list. In `revise` `style`, false removes flow and omitting `flow` leaves it unchanged. Flow animates in the editor, presentations and replays/videos; still exports and `canvas.look` never draw flows or effects. In the editor every flow runs from the window clock and ignores `scenes` and `delay`. In presentations and scene replays/videos a flow with `scenes` runs only while one of those scenes is current, starting `delay` seconds after the scene's cue; without `scenes` it runs for the whole show after `delay`. A document replay starts a connector's flow after its pen reveal finishes, plus `delay`. Deleting a scene removes its id from flows, and a dangling scene id is dropped with a warning on save. In the app, **Flows in this scene…** on a selected Scenes panel row edits `flow.scenes` (empty means every scene; at least one scene must remain), and **Animate connector flow** freezes the editor and live presentations without changing live replays or video exports. `canvas.query` filters with `has_flow`, and `get_state` reports `flow` on connectors that have it.

Element effect (`effect`): attachable to any non-scene element (`scene` is refused). `true` uses defaults (`glow`), `false` removes it, and an object takes `kind` (Tier A overlay: `orbit`, `ripple`, `glow`, `sheen`, `vortex`, `highlight`; Tier B live transform: `trace`, `boil`, `breathe`, `float`), `trigger` (`always` default, `enter`, `arrival` to react when an incoming flowing connector pulse arrives, `click`), `speed` (0.1–5.0), `intensity` (0.1–2.0), `color` and `end_color` (`#rrggbb` or `$token`, or `"auto"`/`""` to clear), `scenes` (up to 64 scene ids) and `delay` (0–60 seconds). `canvas.query` filters with `has_effect` and `effect_kind`, and `get_state` reports `effect` when present. Still exports and `canvas.look` never draw effects.

Smart grid (`smart_grid`): `true` on an arrow implies `route: 'elbow'` and routes the connector orthogonally on a grid around shapes, with shared lanes for neighbouring routes. Options on the arrow (and in `canvas.revise` `style`): `grid_step` (0 uses the document grid; otherwise world units), `line_spacing` (space between parallel routes), `clearance` (distance kept from shapes and other routes), `avoid_crossings` (boolean), `pinned_segment` (`[[x1,y1],[x2,y2]]`, a horizontal or vertical segment in world units; `[]` clears an existing pin in `revise`; a manual drag releases it), and `line_jump` (`none`, `bridge` or `gap` — how an unavoidable crossing is distinguished). Setting `route` to `straight` or `curved` turns `smart_grid` off; editing, moving or undo/redo reroutes it automatically. This is connector routing only — it never moves boxes (use `canvas.auto_layout` for that).

Every shape and arrow is `clean` by default, in every mode; give `hand` on the call or on one shape for a hand-drawn diagram.

Answer: as for `draw`.

### `canvas.stencils`

Drawing run: `canvas.stencils(args)`, without `id` and `revision`.

Searches the installed, enabled shape packs for path stencils and icons. Read-only: the drawing's revision does not change and nothing is saved.

| Argument | Meaning |
|---|---|
| `query` | Words matched against name, keywords, category and pack name; empty lists everything (default). |
| `pack` | Only shapes from this pack id, such as `bpmn` or `network`. |
| `category` | Only shapes in this category id. |
| `limit` | Most results to return, 1 to 100 (default 20). |

Answer: an array of `{stencil, name, pack, category, type, size, ports, keywords}`. `stencil` is `pack/id`, ready for a `shape` item or `canvas.revise`; `type` is `path`, `icon` or `component`; `ports` lists `{name, at}` fractions. Example: `canvas.stencils({ query: 'gateway', pack: 'bpmn', limit: 5 })` returns the BPMN gateways.

### `canvas.diagram`

Drawing run: `canvas.diagram(args)`, without `id` and `revision`.

Edits ERD fields and lane membership together, so relationships stay attached.

| Argument | Meaning |
|---|---|
| `id`, `revision` | Required. |
| `tables` | Each `{id, title, fields}`: the table's new title and its whole field list. Fields keep their `id` to keep relationships. |
| `parents` | Each `{id, lane}`: moves a shape into a lane. `lane` `null` detaches it. |
| `lanes` | Each `{id, position}`: moves a swimlane to a 0-based position in its stack; its children and the lanes it passes move with it. |

Answer: as for `draw`. Refused with a path when a removed field is in a relationship, or when an id does not exist.

### `canvas.edit_content`

Drawing run: `canvas.edit_content(args)`, without `id` and `revision`.

Changes the text of existing Markdown cards, code cards and ordinary tables in place. Ids, positions, styles, parents and bindings stay as they are. An ERD table is refused: its rows have stable field ids, so edit it with `diagram`.

| Argument | Meaning |
|---|---|
| `id`, `revision` | Required. |
| `summary` | What the edit does, for the undo history. |
| `edits` | One to 200 edits, each changing exactly one element. |
| `markdown` | The element's new Markdown source. |
| `code` | Any of `text`, `lang`, `title`, `highlight` (line numbers) and `start_line`; fields left out keep their value, and an empty `lang` or `title` clears it. |
| `table` | `ops`: one or more cell, insert-row, delete-row or whole-source steps, applied in order. A new row needs the table's current number of cells; columns cannot be added or removed here. |

For `table`, `{"cell":{"row":1,"column":0,"text":"5"}}` changes a cell, `{"insert_row":{"at":2,"cells":["a","b"]}}` inserts a row, `{"delete_row":{"at":0}}` removes one, and `{"source":"| H |\n| --- |\n| x |"}` replaces the whole ordinary table while keeping its column count. A table keeps at least one row. The first row is the header, and the `---` line goes below it.

Answer: `edited` (the ids changed) and `operation_id`. Nothing changes when any edit is refused.

### `canvas.look`

Drawing run: `canvas.look(args)`, without `id` and `revision`.

Returns a picture of the drawing (or part of it), so you can see what is there.

| Argument | Meaning |
|---|---|
| `id` | The drawing. |
| `crop` | `drawing` (default: the ink), `page`, `all`, an element id or group name, a scene id (the scene's rectangle exactly), or `[x, y, w, h]`. |
| `scale` | Pixels per world unit. |
| `grid` | `true` draws a labelled coordinate grid. |
| `ids` | Draw only these elements. |
| `beside` | A picture to show beside it: an image id, base64, or an absolute path. |
| `crops` | Up to 8 specs in one call, one picture each: a crop value, or `{crop, label, scale, size, max_px, ids}` overriding the defaults for that view. `crop` also accepts a list of specs. |
| `size` | Exact output `[width, height]` in pixels (export resolution); not with `scale`. Aliases `px` and `"1920x1080"`. |
| `max_px` | Long-side pixel cap for scale-based looks (default 1000, up to 4096), so a small crop can be judged at full size. |
| `max_bytes` | Per-picture byte limit (default 1,200,000); all pictures in one call share 3,000,000. |
| `before` | Compare against a prior state: `"base"` (or `true`) for the document this run started from, an image (id, base64 or path), or `{document}` for an explicit prior document. Not with `beside`. |
| `compare` | `side_by_side` (default), `overlay`, or `diff`; giving it without `before` implies `before: "base"`. |
| `contact_sheet` | `true`: one labelled grid picture of the scenes (replay order, frames when there are no scene elements; at most 12). Not with `crop`, `crops`, `problems`, `before` or `beside`. |
| `columns` | Contact-sheet columns, 1 to 6. |
| `scenes` | Scene ids for a contact sheet's subset, in the given order. |
| `highlight` | Element ids or groups to outline in every view, or `"changed"`. |
| `highlight_changed` | `true`: outline everything that differs from the base (or explicit `before`) document. |
| `highlight_color` / `highlight_width` | Outline colour `#rrggbb` (default `#e03131`) and width in pixels, 1 to 16 (default 3). |
| `problems` | One crop per problem area (at most 8): element ids/groups, keywords, scenes, `[x, y, w, h]` zones, or `{id, label, code, severity}` objects (inspector findings pass through). `true` crops each id in `ids`. Aliases: `issues`, `outline`, `comparison`, `scene_ids`, `max_pixels`, `px`. |
| `theme` | `light` or `dark`. |

Answer: a `note` (how pixels map to world coordinates), `revision`, `shows` (`pixels`, `scale`, `world` as `[x, y, w, h]`), and the picture. Multi-view calls add `views` (per view: label, shows, requested vs actual pixels/mime/bytes, `resized`, `scale_reduced`, per-view `error`/`warnings`, plus `highlighted`, `problem` or contact-sheet cell details when asked), `bytes_total` and `byte_budget`; a failed view warns instead of failing the call. If no picture was made, the answer says so, and suggests a smaller crop.

### `canvas.revise`

Drawing run: `canvas.revise(args)`, without `id` and `revision`.

Changes what is already there, without drawing it again. Every change is in one call, and the whole call applies or none of it does.

| Argument | Meaning |
|---|---|
| `id`, `revision` | Required. |
| `move` | Each `{ids, by}` or `{ids, to}`: move by `[dx, dy]`, or so that the centre of `ids` is at `[x, y]` (`to` is a centre, not a top left). Moving a lane moves its children. |
| `scale` | Each `{ids, by, about}`: scale by a factor, about the centre of `ids` unless `about` is given. |
| `rotate` | Each `{ids, degrees, about}`. A moved, scaled or turned outline takes its colour areas (from `fill`) along. |
| `recolor` | Each `{ids, colors}`: `colors` maps a stamp palette entry name (such as `Colour 1` or `Brand`) to a `#rrggbb` colour. The elements of `ids` tagged with that entry (their fill, outline or text colour, and an SVG picture's colour drawn under it) take the colour. Only those elements change, and the stamp file does not. A name the elements do not have is refused, and the error lists the names they have. Use it to recolour a placed stamp's copy. |
| `style` | Each `{ids, …}` with any of `fill`, `fill_style`, `label`, `font`, `font_size`, `align`, `text_color` (label colour), `corner_radius`, `route` (connector), `smart_grid` (connector; `true` implies elbow, `false`/omitting leaves it off; see the smart-grid paragraph under `canvas.shapes`), `grid_step`, `line_spacing`, `clearance`, `avoid_crossings`, `pinned_segment`, `line_jump` (connector smart-grid settings), `dash`, `fill_angle`, `flow` (lines and arrows only; `true`, `false` or the same settings object as an arrow in `shapes`, refused on other kinds), `effect` (non-scene elements; `true`, `false` or `{kind, trigger, speed, intensity, color, end_color, scenes, delay}`, refused on `scene`), `head`, `tail` (connector ends), `relation` (connector; `none` clears it), `start_label`, `end_label` (connector end text; empty clears), `brush`, `color`, `size`, `hand`, `opacity`, `stage`, `group`, `link` (`{kind: "web", url, label?}`, `{kind: "file", path, line?, column?, end_line?, label?}`, or `null` to clear). |
| `replace` | Each `{id, d, points, closed, color, size, label, at, box, pressure, style}` (also `stencil` and `look` to change the shape as above): a new path or points for the same id. `box` `[w, h]` resizes a shape, and `at` `[x, y]` moves its top left, so a `text` or box can be resized without redrawing it. `pressure` gives per-point widths for a new line; `style` takes the look fields (`brush`, `color`, `size`, `hand`, `fill`, `fill_style`, `fill_angle`, `opacity`, `dash`, `stage`, `group`, `closed`). A colour area that filled exactly this closed outline takes its new shape; one filled from several strokes gets a `stale_fill` warning naming it, so delete it and fill again. |
| `ports` | Each `{ids, ports}`: sets the named connection points of those elements. `ports` is a list of `{name, at}` fractions, `"box"` or `"none"` (empty clears); only shape, image, rect, ellipse, diamond, database, sticky, frame and UML kinds accept them. Connectors bound to a changed port are re-synced to its new fraction. |
| `stencil` | Each `{ids, stencil, look?}`: replaces the elements' shape or icon with the stencil `'pack/id'`, like Change shape…; keeps position, size (or aspect-fits when the new shape keeps aspect), label, style overrides, group, parent and bindings. A bound end with a port name is rebound to the same-named new port, else the nearest, else the edge. `look` selects `picture` or `ink` for an icon stencil. |
| `delete` | Element ids or group names to delete. |
| `duplicate` | Each `{ids, by, children, group}`: copies the elements, and their children unless `children` is false, by `by` (default `[20, 20]`). Copies get fresh ids and groups; a binding between copies points at the copies, and an end left outside them is dropped. `group` puts the copies in one named group. |
| `group` | Each `{ids, name}`: puts the elements in one group. Without `name` a fresh name is made, and at least two ids are needed; with a name, one element may be added to an existing group. |
| `ungroup` | Group names or element ids: clears every named group, or the group an element belongs to. |
| `lock` / `unlock` | Ids or groups. A locked element refuses every change, including hiding, except `unlock`, and only when the request's scope covers it. Unlock it in one call, then change it in the next. |
| `hide` / `show` | Ids or groups. A locked element must be unlocked first. Hidden elements stay in `get_state` with `hidden: true`. |
| `flip` | Each `{ids, axis, about, children}`: mirrors horizontally or vertically about the centre of `ids`, or about the point `about`. Children follow unless `children` is false. Points, paths, tilt and rotation mirror together. |
| `match` | Each `{ids, of, width, height}`: gives the other elements the reference's width, height, or both. The reference is `of`, or the first id. Without either flag both sizes are matched. |
| `forward` / `backward` | Ids or groups: moves them one layer up or down. In a live or editor request, elements already on the canvas keep their place, as with `front` and `back`. |
| `front` | Ids or groups to bring to the front. |
| `back` | Ids or groups to send to the back. |
| `boolean` | Each `{op, ids}`: combine closed shapes (rect, ellipse, diamond, closed freehand, including earlier results). `op` is `union`, `intersect`, `subtract` or `xor`. `ids` are in operand order: the first shape is the subject (its style and label survive; for `subtract` it is what the rest cut away from). Locked, hidden or non-shape operands refuse the whole call. Connectors and pins bound to an operand are rebound to the result piece they attached to. |

Answer: as for `draw`, plus `duplicated` (each old id to its new id) when `duplicate` was used, and `boolean` (`[{op, results, removed, area}]`) when `boolean` was used.

### `canvas.pins`

Drawing run: `canvas.pins(args)`, without `id` and `revision`.

Drops numbered pins on anything: a picture, code card, table, shape, lane or the blank canvas. A pin belongs to what it is on and moves and deletes with it. Pins on a picture count on their own; all other pins count 1, 2, 3 across the drawing.

| Argument | Meaning |
|---|---|
| `id`, `revision` | Required. |
| `pins` | One to 50 pins, each `{"at":[x,y], "on":"id", "note":"text", "color":"#rrggbb"}`, or `{"on":"chart", "mark":"id", ...}` in place of `at`. One of `at` and `mark` is required. |
| `at` | The pin's centre. Without `on`, the pin belongs to the topmost element under `at` that can hold a pin, or to the canvas. |
| `on` | An element id to pin to instead. Lines, arrows, strokes, text and other pins cannot hold a pin. |
| `mark` | A milestone of the timeline `on`, a data point of the chart `on`, or a participant/message mark of a UML class or sequence `on` (class member ids; sequence `p:<id>` and `m:<n>`). The pin keeps that mark as its own anchor and follows later data changes, the same as a bound arrow. Moving the pin with `revise` frees it from the mark; removing a mark a pin sits on is refused. Needs `on`, and cannot be combined with `at`. An unknown or hidden mark is an error. See `charts.md` and `uml.md`. |
| `note` | Text beside the pin, up to 500 characters. It is a text element in the pin's colour, on the same host and in the same group. |
| `color` | The pin's colour, `#rrggbb`. Default `#e03131`. |
| `renumber` | Picture ids, or `"canvas"` for the drawing series, to renumber after placing. Another element id also means the drawing series. |

Answer: as for `draw`, plus `pins`: one `{"id", "number", "host", "series"}` per pin. `host` is null on the canvas; `series` is `"drawing"` or the picture id.

### `canvas.callouts`

Drawing run: `canvas.callouts(args)`, without `id` and `revision`.

Callouts on anything: an arrow from a spot on a picture, code line, table row, shape or the canvas to a note box placed beside it automatically, or to another element such as a screenshot. Callouts move with what they start on. Example: `canvas.callouts({callouts: [{on: 'shot1', at: [0.3, 0.6], note: 'Error appears here'}, {on: 'code1', line: 2, to: 'shot1'}]})`

| Argument | Meaning |
|---|---|
| `id`, `revision` | Required. |
| `callouts` | One to 30 callouts, each as below. |
| `on` | The element the arrow starts on. Without `on`, `point` finds the element under it. |
| `at` | `[fx,fy]`, a fraction of `on`'s box. On a picture the spot stays on its pixel through crops. |
| `line` / `row` | A code line, counted from 1, or a table row, counted from 0. Only on a code card or table. |
| `mark` | A milestone id of the timeline `on`, a data point id of the chart `on`, a node id of the diagram block `on`, or a UML participant/message mark of the sequence `on` (`get_state` lists them). The arrow starts on the milestone, point, node or mark and the note goes beside it. Not with `at`, `line`, `row` or `point`. An unknown id is an error. See `charts.md`, `diagrams.md` and `uml.md`. |
| `point` | A world point. With `on` it is the start; alone it starts on what is under it, or on the canvas. |
| `note` | Text for a new note box, up to 300 characters. Exactly one of `note` and `to`. |
| `to` | An element id the arrow ends on. No note is made. It cannot be the start's own element. |
| `color` | `#rrggbb` for the arrow and the note's outline. Default `#1971c2`. |

Answer: as for `draw`, plus `callouts`: one `{"arrow", "note", "host", "anchor"}` per callout. `note` is null for `to`; `host` is null on the canvas; `anchor` is the start, such as `{"spot":[fx,fy]}`, `{"line":2}`, `{"row":1}` or `{"at":[fx,fy]}`.

### `canvas.scenes`

Drawing run: `canvas.scenes(args)`, without `id` and `revision`.

Numbered scenes: invisible camera areas that a replay visits in order (`export` with `camera: "scenes"`), and that a presentation follows. A scene is never painted, exported or counted as content. It only tells the camera where to go, in what order and for how long. Example: `{"set":[{"at":[40,40],"box":[480,300],"label":"Ink"}]}`

| Argument | Meaning |
|---|---|
| `id`, `revision` | Required. |
| `set` | Up to 50 scenes, each `{"id", "at", "box", "label", "notes", "narration", "hold", "speed", "show_for", "transition", "order"}`. Without `id`, or with a new one, it creates a scene; with the id of an existing scene it changes the fields given. `at` (top left) and `box` (`[w,h]`, both above 0) are required for a new scene. `label` is up to 80 characters, default `Scene N`. `notes` is private speaker notes (up to 4000 characters; empty string clears them; never exported or drawn on the slide). `narration` (aliases `voiceover`, `voice_over`) is the spoken narration text for narrated videos (up to 4000 characters; empty string clears it; unlike notes it is exported). `hold` is 0 to 30 seconds, default 0.6. `speed` is 0.25 to 10, a drawing pace for this scene (1 is natural). `show_for` is 0.5 to 120 seconds on screen as a slide (Slides style and auto-advance); without it the drawing's default applies, then 5 seconds. `transition` is `glide` (default), `cut`, `slide` or `fade` (Slide/Fade run in presentations; MP4/GIF exports currently render them as cuts). `order` sets the number before the scenes are renumbered; 1 is the first scene. An id that names something other than a scene is an error. |
| `slides` | The drawing's slideshow settings, `{show_for, auto_advance, loop, controls, intro, intro_speed, intro_pencil, intro_duration, show_notes, transition, transition_direction, transition_duration, narration}`: `show_for` 0.5 to 120 seconds for every scene that sets none (default 5); `auto_advance` and `loop` are booleans (off by default); `controls` is `full`, `pages`, or `none`; `intro` enables per-slide draw-in (off by default) with `intro_duration` (`0.5–12` s, default 3; the effective duration after dividing by `intro_speed` is clamped to `0.35–12` s), `intro_speed` (`0.25–4.0`, default 1) and `intro_pencil` (boolean, default true); `show_notes` shows speaker notes during presentation (off by default); `transition` (`slide`, `fade`, `glide` or `cut`) updates the deck transition and every scene (a per-scene `set[].transition` in the same call overrides it); `transition_direction` (alias `direction`: `left`, `right`, `up` or `down`, default `left`) sets the forward Slide push direction; `transition_duration` (`0.15–1.5` s, default `0.35` Slide/Fade, `0.5` Glide) sets the transition length. `narration` is `{voice, rate, lead_in, tail}` for the drawing: `voice` is a voice id for the configured engine (`""` or `"default"` clears back to the saved default voice), `rate` is 0.5 to 2.0 (default 1.0), `lead_in` is 0 to 5 seconds of silence before a scene's speech (default 0.4), `tail` is 0 to 5 seconds after it (default 0.6). Only the fields given change. |
| `order` | Scene ids in replay order. They get 1 to k; the other scenes follow in their current order. |
| `delete` | Scene ids to remove. The rest are renumbered. Other elements are not deleted here; use `revise`. |
| `suggest` | `preview` proposes areas from content not already inside an existing scene (shifting suggested frames clear of existing scenes) and changes nothing. `apply` adds them after the existing scenes. |
| `aspect` | Width over height of suggested areas. Default 1.6 (1280 by 800). |

Answer: `revision`, and `scenes`, one `{"n", "id", "label", "notes", "narration", "at", "box", "hold", "speed", "transition", "show_for", "members"}` per scene (`show_for` is the time it stays on screen as a slide, after the drawing default; `notes` and `narration` are null when empty). Also `slides`: `{show_for, auto_advance, loop, controls, intro, intro_speed, intro_pencil, intro_duration, show_notes, transition, transition_direction, transition_duration, narration}` for the drawing. `members` is how many elements the scene holds. `preview` adds `proposals`, each `{"n", "at", "box"}`. `warnings` has `camera_only` for a scene with no members, and `outside_scenes` when elements lie outside every scene. A replay draws those in the closing overview. Each call is one revision and one undo step.

### `canvas.timeline_edit`

Drawing run: `canvas.timeline_edit(args)`, without `id` and `revision`.

Edits a timeline's lanes, tracks and events in place. Its id, box, style and the arrows bound to its milestones stay as they are. The steps are applied in order and checked as they go: a step that would leave the timeline invalid refuses the whole call and changes nothing.

| Argument | Meaning |
|---|---|
| `id`, `revision` | Required. `id` is the drawing; in-editor calls take the timeline's id as `id`. |
| `element_id` | Required for headless calls: the id of the timeline to edit. |
| `source` | A whole new source, instead of `ops`. See `timeline.md`. |
| `ops` | Up to 200 steps, each as below. |
| `op` | `add_lane`, `set_lane`, `remove_lane`, `add_track`, `set_track`, `remove_track`, `add_event`, `set_event` or `remove_event`. |
| `id` | A lane or track id, for the lane and track steps. |
| `label` | A lane or track label. An event's label is part of its statement. |
| `colour` | A track colour, `#rrggbb`. On `set_track`, leave it out to keep the current colour. |
| `statement` | An event line, starting with its time, such as `2008 move ana work First job`. |
| `line` | For `set_event` and `remove_event`: the event's 1-based line in the source as the call began. |

`set_lane` and `set_track` keep any part they are not given. A milestone that an arrow is attached to cannot be removed or renamed; detach the arrow first. Example: `canvas.timeline_edit({element_id: 'tl1', ops: [{op: 'add_lane', id: 'club', label: 'Club'}, {op: 'add_event', statement: '2001 start ivo club Joins'}]})`

Answer: as for `draw`, plus `timeline` with the new `source`, its `lanes`, `tracks`, the number of `events` and `moves`, and the `milestones` still present.

### `canvas.chart_edit`

Drawing run: `canvas.chart_edit(args)`, without `id` and `revision`.

Edits a chart's type, categories, series, options and data in place. Its id, box, style and the arrows bound to its data points stay as they are. The steps are applied in order and checked as they go: a failing step refuses the whole call and names its number.

| Argument | Meaning |
|---|---|
| `id`, `revision` | Required. `id` is the drawing; in-editor calls take the chart's id as `id`. |
| `element_id` | Required for headless calls: the id of the chart to edit. |
| `source` | A whole new source, instead of `ops`. |
| `ops` | Up to 100 steps, each with an `op` and what it needs (below). |
| `set_type` | `type`: bar, line, area, pie, donut, scatter or plot. |
| `set_value` | `series`, `category` and `value` (a number, or `null` for an empty cell). |
| `add_category` / `remove_category` | `category`; `values` lists one value per series for an add. |
| `add_series` / `set_series` / `remove_series` | `name`; `values`, `colour` for an add; `colour`, `fill` (solid, hatch, marker), `trace`, `dash`, `axis` (right or left) and `hidden` for a set. |
| `set_option` | `key` and `value`: title, subtitle, x_title, y_title, y2_title, x_min, x_max, y_min, y_max, y2_min, y2_max, x_from, x_to, x_step, x_format, y_format, y2_format, x_log, y_log, y2_log, stack, horizontal, legend, labels, palette, grid, smooth, markers, donut, replay or look. |
| `set_data` | `csv`: the whole data block. |

A chart linked to a table (`data_from`) takes its data from that table, so data steps are refused there. A data point that an arrow, callout or pin is attached to cannot be removed. Example: `canvas.chart_edit({element_id: 'c1', ops: [{op: 'set_value', series: '2026', category: 'Q2', value: 150}, {op: 'set_option', key: 'legend', value: 'bottom'}]})`

Answer: as for `draw`, plus `chart` with the parsed type, categories, series, datum ids and the new `source`.

### `canvas.diagram_edit`

Drawing run: `canvas.diagram_edit(args)`, without `id` and `revision`.

Edits a diagram block in place: its Mermaid or D2 source, language, layout direction or dragged node positions, or converts it to the loose shapes a paste of the same source makes. One call is one undo step and one revision. The block keeps its id, position and width; a source edit takes the new natural aspect for its height, keeps dragged positions for nodes that remain, and refuses removing a node an arrow or pin is bound to.

| Argument | Meaning |
|---|---|
| `id`, `revision` | Required. `id` is the drawing; in-editor calls take the block's id as `id`. |
| `element_id` | Required for headless calls: the id of the diagram block to edit. |
| `text` (alias `source`) | Whole new Mermaid or D2 source, at most 200,000 characters. A parse error names its line and leaves the block unchanged. |
| `lang` | `mermaid` or `d2`. With `text`, the new source is read in this language; without `text`, an existing block is converted to this language, keeping node positions where ids match. |
| `direction` | `down`, `right`, `up` or `left`; `auto` clears the override and follows the source. |
| `relayout` | `true` clears every dragged node position so the block lays out from its source again. |
| `place` | `{node id: [x, y]}` positions for nodes of a graph block, as fractions of the block's box (each from -1 to 2). Unknown nodes are refused with the block's node ids. |
| `convert` | `shapes`: replace the block with the loose shapes, tables and arrows a paste of its source makes, in its place in the order and as one edit. Cannot be combined with `direction`, `relayout` or `place`. |

Give at least one of `text`, `lang`, `direction`, `relayout`, `place` or `convert`. Example: `canvas.diagram_edit({element_id: 'd1', text: 'flowchart LR\n  A[Start] --> B[End]\n  B --> C[Done]', direction: 'down'})`

Answer: as for `draw`, plus `diagram` with the block's `lang`, node and edge counts, warnings and updated details; with `convert: 'shapes'`, `converted: 'shapes'` and the new element ids in `ids`.

### `canvas.uml_edit`

Drawing run: `canvas.uml_edit(args)`, without `id` and `revision`.

Edits a `uml_class` element in place: adds or removes members, renames the class, changes its kind, or replaces the whole class in the editor text format. Its id, box width, style and the arrows or pins bound to its member marks stay as they are; its height follows the members. A member an arrow or pin uses cannot be removed: the call is refused with the arrow or pin id.

| Argument | Meaning |
|---|---|
| `id`, `revision` | Required. `id` is the drawing; in-editor calls take the class's id as `id`. |
| `element_id` | Required for headless calls: the id of the UML class to edit. |
| `add_attribute` | Attribute text to add, such as `- total: Money`, or a list of them; `{static}` and `{abstract}` flags are allowed at the end. |
| `add_operation` | Operation text to add, such as `+ cancel(): void`, or a list of them; `{static}` and `{abstract}` flags are allowed. |
| `remove` | A member id or name, or a list of them, to remove from attributes, operations or literals. |
| `rename` | New class name. |
| `kind` | `class`, `abstract`, `interface`, `enum` or `record`. |
| `text` (alias `source`) | Whole class text in the editor format (`#n` markers keep member ids; new lines create new members). Give `text` alone, not with other edits. |

Give at least one edit: `add_attribute`, `add_operation`, `remove`, `rename`, `kind` or `text`. A class may have at most 500 members, and names, stereotypes and member text at most 500 characters. Editor text example: `"«entity» Order\nkind abstract\n--\n#1 - id: OrderId\n#2 - lines: List<Line> {static}\n+ total: Money\n--\n#3 + place(): void {abstract}\n"`; `#1`, `#2`, `#3` are the existing members in flat order (attributes, operations, literals), and unmarked lines become new members with fresh ids. Example: `canvas.uml_edit({element_id: 'Order', add_attribute: '- total: Money'})`

Answer: as for `draw`, plus `ids` (`<class id>.<member name>` to member id, for binding arrows) and `uml` (name, kind, stereotypes, member texts and count, `hide_empty`).

### `canvas.sequence_edit`

Drawing run: `canvas.sequence_edit(args)`, without `id` and `revision`.

Edits a `uml_sequence` element or Mermaid sequence `diagram` block in place: replaces its whole Mermaid `sequenceDiagram` source, or appends one message. Its id, box, style and the arrows/pins bound to participant or message marks stay as they are; the box follows the layout's natural size after an edit and scales uniformly when resized. A source edit that removes a participant or message mark an arrow or pin binds to is refused with its id.

| Argument | Meaning |
|---|---|
| `id`, `revision` | Required. `id` is the drawing; in-editor calls take the sequence's id as `id`. |
| `element_id` | Required for headless calls: the id of the UML sequence to edit. |
| `text` (alias `source`) | Whole new Mermaid `sequenceDiagram` source, at most 100,000 characters; instead of `add_message`. A parse error names the reason and changes nothing. |
| `add_message` | One message to append: `{from, to, label?, kind?}`. `from` and `to` are participant ids (declared automatically if new); `label` is the message text; `kind` is `sync` (default `->>`), `reply` (`-->>`), `async` (`-)`) or `lost` (`-x`). |

Give either `text` or `add_message`, not both. Example: `canvas.sequence_edit({element_id: 'seq1', add_message: {from: 'B', to: 'A', label: 'Hi', kind: 'reply'}})`

Answer: as for `draw`, plus `sequence` with `source` (the new text), `participants` (ids in declaration order), `messages` (count), `marks` (participant marks `p:<id>` and message marks `m:<n>`, 1-based) and `warnings`.

### `canvas.diagram_source`

Drawing run: `canvas.diagram_source(args)`, without `id` and `revision`.

Prints the source text of a diagram block or loose shapes as Mermaid or D2 without changing the drawing. The drawing's revision does not advance and nothing is saved.

| Argument | Meaning |
|---|---|
| `ids` | One or more element ids (or group names) of loose shapes or a single diagram block. Give `ids` or the single element argument, not both. |
| `id`, `element_id` | One diagram block or loose shape. `element_id` is the element name inside a drawing run (`id` is the drawing id on a direct headless call; in-editor calls use `id`). |
| `lang` | `mermaid` or `d2`. Omitted: a diagram block keeps its own language, and loose shapes print as Mermaid. |

Answer: `text` (the printed source) and `warnings` (parse or extraction warnings, such as an unsupported Mermaid kind or a bound arrow whose ends are outside the selection). A diagram that does not parse is an error naming the line; the drawing is unchanged. Example: `canvas.diagram_source({ids: ['a', 'b'], lang: 'd2'})` prints two selected shapes as D2 source.

### `canvas.place`

Drawing run: `canvas.place(args)`, without `id` and `revision`.

Puts a picture, code, a Markdown card, a saved stamp, a saved template, a native UML sequence or an import on the canvas. Each call takes one source.

| Argument | Meaning |
|---|---|
| `id`, `revision` | Required. |
| `image` | An absolute path string, `{"path": …}`, or `{"data": "<base64>"}`. |
| `code` | Source text for a code card. |
| `markdown` | Markdown source, at most 200,000 characters, for a card that shows formatted text. The card scrolls with the wheel in the window; exports and replay show its top. |
| `plain` | With `markdown`: show the text exactly as written, without reading Markdown. |
| `lang` | The language of `code`, for colours. |
| `highlight` | Line numbers of `code` to highlight. |
| `title` | The title of a code card. |
| `colors` | With `stamp`: palette entry names to `#rrggbb` colours, for this placed copy only. The stamp file is not changed and other copies keep the stamp's colours. Refused without `stamp`, and a name the stamp lacks is refused with the names it has. |
| `stamp` | A saved stamp, by name (see `stamps`). Use it only when the person asks for that stamp. Placing a stamp is an independent snapshot, not a component instance: the copies keep their look, group and internal connections but no master/style link, even for an older stamp saved from a component instance. Use `components` `insert` when a linked instance is wanted. |
| `template` | A saved template, by slug (see `crtalo.templates.list()`). Pastes fresh copies of the template's elements into the current drawing with new ids, groups, parents and bindings, without changing the template. Works with `at`, `box` and `group`. |
| `mermaid` | Mermaid source. A flowchart, sequence, state, class or ER diagram becomes editable shapes, tables and bound arrows; `pie` and `xychart-beta` / `xychart` become native chart elements. Other kinds (such as a Gantt chart) are refused. With `keep: true` the source stays one editable diagram block instead of loose shapes. |
| `diagram` | A diagram block kept editable as source text: `{lang: 'mermaid' or 'd2', text}`. A parse error names its line; D2 covers the subset in `diagrams.md`. |
| `keep` | With `mermaid`: `true` makes one editable diagram block (a shorthand for `diagram` with `lang: 'mermaid'`); absent or `false` imports loose shapes as before. Refused without `mermaid`. |
| `svg` | SVG markup. Rectangles, ellipses, lines and paths become editable elements, and text stays text. Scripts and external references are refused; images and gradients are skipped with a warning. |
| `sql` | CREATE TABLE statements: one ERD table per statement, with its keys, and a bound arrow for each reference. |
| `table` | CSV or Markdown: an editable table. |
| `timeline` | Timeline source: a first line `timeline`, then lane, track and event lines. A bad line is refused with its number. See `timeline.md`. |
| `chart` | Chart source text, or a JSON object (or that object encoded as a string, as some clients send it) with `type`, `title`, `subtitle`, `x`, `y`, `y2`, `categories`, `series`, `stack`, `horizontal`, `legend`, `labels`, `palette`, `grid`, `smooth`, `markers`, `donut`, `replay`, `look`, `data_from`, or `functions` and `points` (plot). A bad source is refused with its line. Bar, line, area, pie, donut, scatter and plot; see `charts.md`. |
| `uml_sequence` | Mermaid `sequenceDiagram` source for one native, editable `uml_sequence` element: participants/actors, boxes, create/destroy, sync/reply/async/lost messages, activations, notes, autonumber, self-messages and combined fragments (`alt`/`else`, `opt`, `loop`, `par`/`and`, `critical`, `break`, `rect`). Unsupported lines become warnings; bad sources are refused. See `uml.md`. |
| `compose` | Docker Compose YAML (alias `docker_compose`): services and their dependencies, as editable shapes and arrows. |
| `openapi` | OpenAPI or Swagger, JSON or YAML: the HTTP operations, grouped by their first tag. |
| `excalidraw` | Excalidraw scene JSON: its shapes, text and arrows, translated into Crtalo elements. External images are not loaded. |
| `at` | The top-left corner, for every source. Without `at`, the content is centred on the page. |
| `box` | The width, or `[w, h]`: the content is scaled to that width, or to fit that box. A picture keeps its shape when given one number. A code card or a chart given one number is that width, with its natural height (one row per line of code) or its default shape (640 by 420). A diagram block given one number is that width with its natural diagram aspect; with no box it keeps 640 wide and takes its natural height. A `uml_sequence` given one number is that width and keeps the natural diagram aspect; with no box it takes its natural size; two numbers give the box exactly. A Markdown card defaults to 520 wide, and as tall as its text up to 640. |
| `alt` | Alt text for a picture. |
| `group` | A group name for the placed element or elements, so they move together. |
| `hand` | The hand the element is drawn with (see `hand-drawing.md`). |
| `element_id` | An id for the placed element. A picture, code card, Markdown card, timeline, chart, diagram block, `uml_sequence` or an import of one element keeps it; otherwise the ids are generated and listed in `ids`. |

Answer: as for `draw`, plus `placed` (the kind of source), `ids` (the id of each placed element, up to 200; `ids_omitted` counts any more) and `bounds` (`[x, y, w, h]` of the new content). An import may add an `import` warning; an `element_id` warning says the id was not kept because several elements were placed.

A picture may also come from the drawing's own project folder, `<folder>/.crtalo/drawings`, so an export can be placed and annotated. That path is allowed even though `.crtalo` is a hidden folder; no other hidden folder is.

### `canvas.picture`

Drawing run: `canvas.picture(args)`, without `id` and `revision`.

Crop, redact, blur, pixelate, spotlight, trace or reset one picture, in draw mode. A redaction is stored on the picture, and SVG, PDF, PNG and MP4 exports draw its area black. A blurred or pixelated region is also stored on the picture and processed in those exports, but it hides things from a casual look only and is not a redaction. The source image file is unchanged, and `reset` can bring the area back, so this is not secure deletion.

| Argument | Meaning |
|---|---|
| `id`, `revision` | Required. |
| `picture` | The id of a picture on the drawing. |
| `action` | `crop`, `redact`, `blur`, `pixelate`, `remove_redact`, `remove_obscure`, `spotlight`, `trace` or `reset`. |
| `rect` | `[x,y,w,h]` in world units for `crop`, `redact`, `blur`, `pixelate` and `spotlight`. It must lie inside the visible picture, at least 1 unit on a side. |
| `index` | `remove_redact` and `remove_obscure` only: 0-based index of the region to remove while keeping crop, spotlight and all other regions. |
| `on` | `trace` only: `true` (default) traces, `false` restores the picture. |
| `strength` | `blur` and `pixelate` only: `light`, `medium` (default), `strong` or a number from 0.006 to 0.08. |

Answer: as for `draw`, plus `picture`: `id`, `action`, `changed`, the current `crop`, `redactions` count, `obscured` count, `spotlight`, `traced` and `locked`, and `source_file` (`unchanged`). A locked picture refuses every action except restoring its own trace.

### `canvas.stamps` and `crtalo.stamps`

Drawing run: `canvas.stamps({})`. The service function `crtalo.stamps()` lists them in a service-level run too.

Lists the saved stamps on this computer, by name and size. Stamps belong to the computer, not to one drawing, so the call takes no arguments: send `{}`. Place one with `place` and `stamp`. A placed stamp is a snapshot copy: it retains the visible look, the group and connections between its own elements, but not any master or named-style link — including a stamp saved (possibly by an older build) from a component instance. Later master/token/style edits do not affect it. For a linked, updatable copy use `components` `insert` instead.

| Argument | Meaning |
|---|---|
| (none) | Send `{}`. An `id` is refused. |

Answer: `stamps`, sorted by name; each has `name`, `size` (`[w, h]`), `kind` (`image`, `shape` or `drawing`), `detail` (for example `Shape · Rect`, `Image · PNG` or `Drawing · 14 elements`) and `palette` (the colours it was saved with, as `{name, color}` entries, possibly empty). An empty list means there are no saved stamps.

### `crtalo.stamp_add`

Service-level run: `crtalo.stamp_add(args)`, with `id` in the arguments.

Saves elements of this drawing as a reusable stamp, only when the person asks for one. It is the same save as the Save-as-stamp dialog (Ctrl+Alt+K): the kind is detected from the elements (one image, one shape, or a drawing of anything else), and the colours they paint are captured as a palette named "Colour 1", "Colour 2"… (heaviest first, near-identical colours merged, at most 12). An SVG picture contributes the colours it is drawn in, with its colour changes applied, and each is named too, so a recoloured SVG keeps its colours as the stamp's default. The drawing does not change and no revision is spent, so no `revision` is sent.

| Argument | Meaning |
|---|---|
| `id` | The drawing's id, required. |
| `ids` | Element ids or group names to save, required, as for a selection. |
| `name` | The stamp's name, required. A taken name gets a new file (`crate-box-2`). |
| `palette` | Optional list of `{from, name, color?}`. `from` is a colour captured from the selection (`#rrggbb`); `name` renames that entry; `color` is a default colour the saved stamp uses in its place. A `from` the selection does not use is refused, and the error lists the captured colours. |

Answer: `name`, `slug`, `kind`, `detail`, `size` and `palette`, as `stamps` lists them. It is `crtalo.stamp_add({id, ...})`: it saves a file outside the drawing, so a drawing program refuses it and it runs in a service-level script. `stamps` lists the saved stamps and is callable from a script as `canvas.stamps` and `crtalo.stamps`. A stamp keeps the palette it was saved with. Saving the same elements again makes a new stamp; it never changes an existing one.


### `canvas.layout_align`

Drawing run: `canvas.layout_align(args)`, without `id` and `revision`.

Lines elements up: on the grid, in a row or column with equal gaps, on an edge or centre, or spaced evenly. A lane or frame moves with its members; naming a container and one of its members is refused.

| Argument | Meaning |
|---|---|
| `id`, `revision` | Required. |
| `ids` | The elements (or groups) to align. |
| `mode` | `grid`, `row`, `column`; `left`, `right`, `top`, `bottom`, `center_h` (`centre`), `center_v` (`middle`); or `distribute_h`, `distribute_v` (at least three elements). |
| `gap` | The space between the elements in `row` and `column`, 0 to 1,000 (default 24). |

Answer: as for `draw`.

### `canvas.tidy`

Drawing run: `canvas.tidy(args)`, without `id` and `revision`.

Runs the app's deterministic Region Tidy, not the AI Tidy. It snaps sizes and corners to the grid, levels boxes that are nearly in a row or column, gives rows and columns of three or more equal gaps, and straightens nearly horizontal or vertical loose lines and arrows. It needs no model and the same input always gives the same drawing.

| Argument | Meaning |
|---|---|
| `id`, `revision` | Required. |
| `ids` | Exact element ids or group names to tidy. Mutually exclusive with `region`. |
| `region` | `[x, y, w, h]` in world units: tidy what is mostly inside it, as the Region tool does. Mutually exclusive with `ids`. |

Give exactly one of `ids` or `region`. Locked, hidden and rotated elements are skipped; lanes, frames and pictures keep their own geometry, and parents, field ids, labels and bound endpoints are kept. An empty `region` changes nothing and is not the whole canvas. A scope error leaves the drawing untouched and spends no revision. Use `layout_align` when you want to choose the row, column, gap or grid yourself; use the AI Tidy mode when a sketch should be redrawn rather than regularised.

Answer: as for `draw`, plus `changed` (how many elements the engine changed) and `tidy` (`engine` and `scope`). A no-op answers `changed` 0 and a `note`.

### `canvas.auto_layout`

Drawing run: `canvas.auto_layout(args)`, without `id` and `revision`.

Runs a deterministic native layout engine over existing elements — no model, and the same input always gives the same positions. Engines: hierarchical `flow`, left-to-right dependency `graph`, `tree`, `mindmap`, `radial`, `swimlane`, `erd`, `sequence`, `grid` and `masonry`, or `auto` (the default) to infer one from lanes, ERD tables and edges. Elements stay editable shapes; nothing is flattened.

| Argument | Meaning |
|---|---|
| `id`, `revision` | Required. |
| `ids` | Exact element ids or group names to lay out. Mutually exclusive with `region`. |
| `region` | `[x, y, w, h]` in world units: lay out what is mostly inside it, starting at its top-left. Mutually exclusive with `ids`. |
| `scope` | `selection`, `ids`, `region` or `drawing` (the whole drawing; the default when neither `ids` nor `region` is given). |
| `kind` | `auto`, `flow`, `graph`, `tree`, `mindmap`, `radial`, `swimlane`, `erd`, `sequence`, `grid` or `masonry`. `graph` cycles are drawn as back edges, never looped. |
| `direction` | `tb` (top-down, the default for `flow` and `tree`), `lr`, `rl` or `bt`; `graph` and `erd` default to `lr`. For `mindmap`, `tb` (default) balances branches left and right, `lr` places all branches right, and `rl` places all branches left. |
| `gap` | Gap on both axes, 0 to 1,000 (default 48), when `h_gap` and `v_gap` are absent. |
| `h_gap` | Horizontal gap, 0 to 1,000. |
| `v_gap` | Vertical gap, 0 to 1,000. |
| `columns` | Grid and masonry column count, 1 to 100; otherwise derived from `width`, then the element count. |
| `at` | `[x, y]` top-left the layout starts at. |
| `width` | Target width used to derive grid and masonry columns. |
| `root` | One element id: the centre of a `mindmap` or `radial`, the root of a `tree`, or the first participant of a `sequence`. |
| `preview` | Plan only: return `positions` and connector `routes` without changing anything or spending a revision. |
| `route_connectors` | Reroute connectors bound to laid-out elements orthogonally around boxes (default true). |

Locked and rotated elements never move and act as obstacles; lane and frame parents keep their children inside them (a lane or frame is resized only when it is itself in scope), element groups keep their internal spacing, and bindings are preserved. An empty `region` changes nothing. Use `tidy` to regularise what is already nearly placed and `layout_align` to choose a row, column or gap yourself.

Answer: as for `draw`, plus `changed`, `preview`, `kind`, `direction`, `moved`, `rerouted` and `layout_warnings`. A preview answers `preview` true with `positions`, `routes` and `bounds` and changes nothing. Repeating a layout on its own output answers `changed` 0.

### `canvas.inspect`

Drawing run: `canvas.inspect(args)`, without `id` and `revision`.

Checks the whole drawing deterministically and changes nothing: clipped or awkward text (measured as the renderer places it), overlapping shapes and labels, connector crossings, tight or uneven spacing, low contrast, off-page content, unassigned scene members, broken bindings, and detail that vanishes at export size. Call it before `finish`; `finish` refuses around its blocking findings (see there). In a program, `canvas.inspect` is the same read-only call for the drawing as the earlier calls left it, and spends no revision; its `fix` suggestions are never applied for you.

| Argument | Meaning |
|---|---|
| `id` | The drawing. |
| `limit` | Findings per page, 1 to 200 (default 50). |
| `offset` | Findings to skip, to page through the rest. |
| `codes` | Keep only these finding codes, e.g. `["text_clipped"]`. |
| `min_severity` | `info`, `warning` or `blocking`: drop everything milder. |
| `ids` | Element ids or groups: keep only findings involving them. |
| `region` | `[x, y, w, h]` in world units: keep only findings in it. |
| `export_width`, `export_height` | The export pixel size the detail checks assume (default: a 1600px long-side still). |
| `theme` | `light` or `dark`: judge contrast in that look. Absent follows the drawing. |

Answer: `page`, `export_scale`, `elements_checked`, `blank`, `summary` (`total`, `blocking`, `warning`, `info`, `by_code`, `truncated`, `advisory_truncated`), `findings`, `returned`, `offset`, `limit` and `next_offset` (null when nothing follows). Each finding has `code`, `severity`, `ids`, `at`, `rect`, `say`, `fix` and `details`. A `fix` is a ready tool call (`{"tool": "revise", ...}` with ordinary arguments minus `id` and `revision`, or a `scenes` or `layout_align` call) or `{"action": "..."}` in words. Findings sort by severity, code, then place.

### `canvas.components`

Drawing run: `canvas.components(args)`, without `id` and `revision`.

Reusable masters (saved definitions, not on the canvas), linked instances (concrete clones that follow their master), parameters, connection points (ports), design tokens and named styles, plus the shared project library as data-only JSON. Masters, tokens and styles live in this one drawing only — there is no automatic cross-drawing sync; `export_library`/`import_library` is a manual snapshot exchange, after which the copies evolve independently. One `op` per call; a call that fails changes nothing and spends no revision. `list`, `get` and `export_library` are read-only and spend no revision either. Mutating ops take `preview: true` on a headless drawing (see Rules) to dry-run and then commit with `apply_preview`. In scripts this is `canvas.components` in both the TypeScript and Rust engines, with the same arguments and scope rules.

| Argument | Meaning |
|---|---|
| `id`, `revision` | Required (the drawing id, and for element ops `element_id` names the element). Editor/live direct calls may use `id` for the element; scripts always use `element_id`. |
| `preview` | Headless only, mutating ops only: dry-run — save nothing; the reply carries added/modified/deleted ids, `library_changes`, warnings, before/after pictures and a `preview_token` to commit with `apply_preview`. |
| `op` | `list`, `get`, `create`, `insert`, `update`, `set_param`, `reset`, `detach`, `adopt`, `rename_master`, `delete_master`, `add_port`, `rename_port`, `move_port`, `remove_port`, `bind_port`, `define_token`, `set_token`, `rename_token`, `delete_token`, `define_style`, `update_style`, `apply_style`, `remove_style`, `clear_style`, `propagate`, `export_library`, `import_library`. |
| `master` | Master id or name: `insert`, the port ops, `rename_master`, `delete_master`, `get` by master, and names in `masters` for export. |
| `name` | By op: the new component name (`create`), a parameter name (`set_param`), a port name, a token name, or a style name (`define_style`). |
| `ids` | Element ids or group names: sources for `create`, instances for `update`/`detach`, elements for `apply_style`/`clear_style`. |
| `element_id` | One element: an instance element (`get`, `set_param`, `reset`, `adopt`), a connector (`bind_port`), or a style id or name (`update_style`, `remove_style`). |
| `parameters` | For `create`: each `{name, kind?, default?, template_id?, property?}`. Kinds: `text`, `number`, `bool`, `color`; inferred from `property` when omitted. Properties: `label`, `stroke`, `fill`, `text_color`, `visible`, `width`, `height`. No `template_id` drives the master root (width/height drive the whole instance). At most 64. |
| `params` | For `insert`: parameter values by name, text, number or boolean. |
| `at` | `insert`: the centre `[x, y]` to place the instance at. Port ops: `[x, y]` fractions (0 to 1) of the template element. |
| `value` | `set_param`: the new parameter value. `set_token`: the new token value (colours may be `$other-token`). |
| `replace` | `create` only: also replace the source elements, in place, with a linked instance. Sources are locked-checked either way. |
| `target`, `end`, `port` | `bind_port`: the element to bind to, which end of the connector (`start` or `end`), and the master's connection point name on that element. Omit `port` to bind the nearest edge and clear any port name. |
| `template_id` | `add_port`: the template element the point sits on (see `list` for template ids). |
| `old`, `new_name` | `rename_port` / `rename_token`: the name to rename and its replacement. |
| `kind` | `define_token`: `color` (default) or `text`. |
| `stroke`, `fill`, `text_color`, `stroke_width`, `corner_radius`, `opacity`, `font_size`, `dash`, `fill_style`, `font`, `align` | Named-style fields (`define_style`, `update_style`). Colours are `#rrggbb` or a `$token` reference. Absent fields stay unset (define) or unchanged (update). |
| `style` | Named style id or name (`apply_style`, `update_style`, `remove_style`). |
| `masters` | `export_library`: master ids or names to include; empty or absent exports every master, plus the tokens and styles they reference. |
| `library` | `import_library`: the library JSON object exactly as `export_library` returned it. `text` accepts the same JSON as a string. At most 16 MiB. Nothing is read from or written to a file path. |
| `conflict` | `import_library`: `rename` (default, Keep both; fresh ids and suffixed names), `replace` (same-id masters only: a compatible same-id master is swapped and its instances update safely; a same-name, different-id master is refused unchanged — retry with `rename` or `skip`), or `skip` (Keep existing). Token/style clashes follow the same three words. |

Semantics worth knowing:

- `create` keeps the source elements; with `replace: true` they are replaced in place by one instance and connectors and parents are rebound. A master gets side and centre ports on its root automatically.
- `insert` answers `ids`, `group` and `root_id`. Updating an instance re-derives it from the master; ids may be refreshed, so re-read them with `list`/`get` afterwards.
- Editing an instance element by hand changes only that instance. On the next `update` — and on a token/style propagation that re-derives it — pending manual edits are first captured as per-element overrides (see `get`, which lists them), so they are not lost; fields a parameter or a token drives still flow from the master unless an override covers them. Only `adopt` writes an instance back into its master (and then updates every instance of it); `set_param` values are per-instance. `reset` is the deliberate exception: it clears overrides and explicit parameters. `detach` keeps the concrete elements and drops the links; `delete_master` detaches its instances the same way and never deletes content.
- `set_token` re-resolves every style and instance that uses the token (overrides still win, and pending local edits are preserved as above) and answers `re_resolved`; `propagate` does the same re-resolution without a token change. `update_style` likewise re-resolves the elements carrying the style.
- Scope and locks are enforced as for every tool, and the scope is never silently widened to make a call fit: named elements outside the request scope, and any locked element a propagation would touch, refuse the whole call unchanged. Split by reach — instance-local ops (`insert`, `set_param`, `reset`, `detach`, `update` of named instances, `bind_port` inside the claim) may run in a live/editor request when every affected element is in its scope; shared-definition ops (`create`, `rename_master`, `delete_master`, `adopt`, port definitions, `define_token`/`set_token`/`rename_token`/`delete_token`, style definitions and updates, `import_library`, bare `update` of every instance) need a whole-drawing claim in a live/editor request and are refused in a narrowed one — ask for a whole scope, do not broaden the selection/region yourself. On a headless drawing there is no window claim, so the full tool applies subject to the same scope/lock accept check. Typical flow: `list`/`get` to find the instance root, master, parameters and overrides; `preview: true` (headless) to inspect a mutating op, then `apply_preview`; re-read with `get` afterwards because ids may be refreshed.
- The library is data only: `export_library` answers `{library}` and `import_library` takes that value back. No filesystem path is accepted or needed, and the JSON does not carry image bytes — a master that uses pictures keeps their asset names, so the pictures themselves must travel by the editor's library file (JSON plus sibling `.assets` folder) or be placed separately. Importing creates independent local masters; nothing syncs back to the source drawing.
- A stamp is not an instance: `place` with `stamp` drops master/style links and places a snapshot (see `stamps`), even for an older component-origin stamp. Use `insert` when the placed copy must stay linked.

Answer: as for `draw`, plus the op's fields (`master_id`, `ids`, `root_id`, `group`, `updated`, `elements`, `detached`, `re_resolved`, `report`, `library`, …). `list` answers `masters` (with templates, ports and parameters), `tokens`, `named_styles` and `instances`. `get` by element answers the instance, its master, `effective_params` and its elements with `overrides`; `get` with `master` answers that master's definition.
### `canvas.finish`

Drawing run: `canvas.finish(args)`, without `id` and `revision`.

Checks the drawing and reports what still needs attention. In a headless run it is only a check: you can still look at, export or change the drawing afterwards, and finish again. In an editor or live run it is terminal: it ends the run as one undo step, and the drawing refuses further scripts ("already finished"). Resolve its findings before you call it there.

| Argument | Meaning |
|---|---|
| `id` | The drawing. |
| `revision` | Optional. A stale value is refused. |
| `summary` | A short description of the drawing. |
| `accept` | Warning codes you keep on purpose, such as `["off_canvas"]` for a sky that bleeds off the page. They are listed under `accepted` and do not stop `finished`. |

Answer: `finished` (true only when no warnings remain), `revision`, `counts`, `warnings` (the ones still true), and `say`. Fix or accept the warnings, then finish again.

### `crtalo.export`

Service-level run: `crtalo.export(args)`, with `id` in the arguments. It is an outside effect, so a drawing run refuses it.

Writes a file of the drawing. `png`, `svg` and `pdf` finish at once; `mp4` and `gif` run as a job, so poll it with `crtalo.wait` next.

| Argument | Meaning |
|---|---|
| `id` | The drawing. |
| `format` | `png`, `svg`, `pdf`, `mp4` or `gif`. |
| `crop` | `drawing` (default), `page`, `all`, an element id, a group name, or a scene id (the scene's rectangle exactly). |
| `scope` | `everything` (default), `scenes`, `outside`, or a scene id. `scenes` draws only the elements a scene holds, as a presentation shows them; `outside` draws only the elements no scene holds; a scene id draws only that scene's elements, framed to its rectangle. |
| `scale` | Pixels per world unit (0.05 to 8). Default: the longer side is 1600 pixels (a wide still picture gets up to 4096 so its short side is about 540). Not with `width`/`height` or `chrome`. |
| `width`, `height` | An exact output size in pixels, 16 to 4096 on each side. The target is fitted into it, never distorted. Give one of them and the other follows the target's shape. |
| `theme` | `light` or `dark`. |
| `paper` | A colour, or `none` for a transparent background. |
| `seconds` | Length of a replay, 2 to 300 (default 8), for `mp4` and `gif`. Not with `speed`. |
| `speed` | `mp4` and `gif`: drawing speed from 0.25 to 10, where 1 is natural hand pace and 2 draws twice as fast. The length follows the drawing; give either `seconds` or `speed`, not both. A short drawing may then be shorter than 2 seconds. |
| `scene_hold` | With `camera` `scenes`: seconds to hold on every scene, 0 to 30 in `style: 'draw'` (replacing each scene's own hold) or 0.5 to 120 in `style: 'slides'` (replacing each scene's `show_for`). |
| `camera` | `mp4` and `gif`. `auto` (default): scenes when the drawing has scenes or frames, otherwise `fixed`. `scenes`: the camera glides from scene to scene, and needs scenes or frames; `crop` does not frame it. `fixed`: the whole drawing or `crop` in one frame. |
| `captions` | `true` labels each scene on screen while the camera is on it. Needs `camera` `scenes` (or `auto` with scenes). Off by default. |
| `rest` | With scenes: `overview` (default), `first` or `skip`, for elements that no scene holds. Not for `pdf`. |
| `pages` | `pdf` only. `one` (default): one page. `scenes`: one page per scene, each as presentation shows it, in scene order, bookmarked by scene label. Needs scenes or frames, the whole drawing (`scope` `everything`, default `crop`), not `chrome`, and at most 30 scenes. See `export-and-replay.md`, "Slide deck PDF". |
| `style` | `draw` (default) or `slides`, for `mp4` and `gif` with scenes. `slides` shows the finished drawing and glides (or cuts) between scenes, each on screen for its slide time, with nothing drawn (`slide`/`fade` transitions currently render as cuts, 0 s, in MP4/GIF video export); it needs scenes, refuses `speed`, and `scene_hold` (0.5–120) becomes the time on screen. See [Slideshow video](export-and-replay.md). |
| `flow` | `mp4` and `gif` only (default `true`): animate connector flow. `false` turns it off; still formats never draw particles and refuse `flow` with "flow only moves in videos". |
| `show_tip` | `true` shows the moving pen in a replay, and widens the crop to take it in. |
| `chrome` | Off by default. `true` draws the app window frame with its toolbar and panels (1280×800) for `png`, `mp4` and `gif`. Not with a crop other than `drawing`, or with `scale`/`width`/`height`. A drawn frame, not a screen recording. |
| `ui_script` | With `chrome`: up to 300 synthetic clicks, drags and keys replayed on a copy of the app, not recorded from a person. See `export-and-replay.md`. |
| `narration` | `mp4` and `gif`: speak scene narration. Default on when the drawing has scene narration and Settings > AI & models has an engine (or when `voice` is given), otherwise off; `false` leaves the video silent. `true` with no narrated scene is an error; with no engine or an unallowed remote speech host the export is refused before rendering. The export must follow scenes (a fixed camera, or a single-scene/outside scope that forces a fixed camera, is refused with "Narration needs the camera on the scenes. Choose camera Scenes." before any synthesis or speech-server request). |
| `subtitles` | `mp4` and `gif` narration: a list containing any of `burned` (caption cue burned into frames; the default when narration is on), `track` (`mov_text` subtitle stream in the MP4) and `files` (`.srt` and `.vtt` beside an MP4). Pass `[]` for none. Track and files apply to MP4 only; a GIF has no sound and can burn captions only. Refused on stills. |
| `voice` | Voice for this export, understood by the configured engine in Settings > AI & models. Omit (or `""`) to inherit the drawing's voice (else saved `default_voice`, else engine default); `"default"` (case-insensitive) to explicitly use the saved `default_voice` (ignoring the drawing's voice); or a specific voice id. Refused on stills and with `narration: false`. |

Answer for `png`, `svg` and `pdf`: `status` `succeeded`, and `export` with `file`, `format`, `scope`, `path` (absolute) and `frame` (`pixels`, `scale`, `world`). For a project drawing it also gives `relative_path`, such as `.crtalo/drawings/export/fox-drawing-001.png`, counted from `folder`. Answer for `mp4` and `gif`: `status` `running`, `stage` `exporting` and `flow`; `notes` lists any initial notes (such as a GIF having no sound). In videos, flowing connectors animate during their scene's cue in scene replays/slideshows (or after each connector is drawn in a document replay) and keep moving through the finished hold; `flow: false` keeps them still, and still formats never draw particles. A narrated video's job answer adds `narration` (`scenes`, `seconds`, `engine`, `voice`, `leaves_machine`) and, with `files`, `srt_path` and `vtt_path`; while speaking, `progress` reads `"speaking 2/5"`. When narration makes a video requested with `seconds` run longer, the finished job's `notes` includes `Narration needs X s; the video is X s, not Y s.`

### `crtalo.voices`

Service-level run: `crtalo.voices()` (no arguments; read-only). Also works read-only in headless drawing runs.

Answers the configured narration voice engine: `engine` (`none`, `command` or `http`), `default_voice` (the saved default voice id, or `null`), `voices` (the engine's voice ids, possibly empty; the command engine has none) and `leaves_machine` (the remote host narration text would be sent to, or `null` for local programs and loopback servers). With engine `none` it answers `{engine: "none", default_voice: ..., voices: [], leaves_machine: null}`. A missing program, unset key or unallowed remote host is an error that says what to fix; an unallowed remote host refuses before any voice-list request, so allow it in Settings > AI & models first. Voices come from the engine's optional voice-list program for a local program, or `GET {base_url}/audio/voices` for a speech server.

### `crtalo.narration_plan`

Service-level run: `crtalo.narration_plan({id, voice?})` (read-only); `id` is the drawing, `voice` is optional (`""`/omitted inherits the drawing's voice, `"default"` uses the saved `default_voice`, or a specific voice id). Also works read-only in headless drawing runs.

Checks narration timing without rendering. Answers per narrated scene `{id, order, label, chars, seconds, cached, start}` in scene order, plus `count`, `chars`, `seconds` (total spoken seconds), `cached`, `duration` (natural Draw plan length), `starts` (scene id to start seconds), `engine`, `voice` (resolved voice id or `null`), `default_voice` and `leaves_machine`. `seconds` is the cached clip length when the clip is cached and an estimate at 15 characters per second otherwise; `cached` is true only when every narrated scene's clip is cached, so an empty drawing reads false. `start`/`starts` are from the natural Draw plan at speed 1 with the overview rest, where each clip starts when the camera has arrived plus the drawing's `lead_in`. If the voice settings are invalid, the answer also carries `engine_error`; nothing is spoken or sent.

### `crtalo.workspace.begin`, `crtalo.workspace.commit`, `crtalo.workspace.discard`, `crtalo.workspace.list`, `crtalo.workspace.status`

Service-level run: `crtalo.workspace.begin`, `commit`, `discard`, `list` or `status`, each with its arguments; the `op` argument below is the operation's name.

An uncommitted copy of part of a headless drawing that scripts build up over many calls and that one commit applies as one revision. Scripts reach it as `crtalo.workspace.<op>(args)` in a service-level run; this tool takes the same arguments with the operation named in `op`. `begin` answers the workspace's id (`workspace`), its `base_revision`, its `region` as `[x, y, width, height]` (null for the whole drawing) and `expires_at`. Its area is one of `region` (a rectangle `[x, y, width, height]`, or `"whole"` for the whole drawing), `scene` (a scene element's id) or `elements` (a list of ids, with the padded box around them). `lock` (default true) holds the area against other locked workspaces and direct edits; `ttl_minutes` (default 30, at most 1440) is how long the workspace lasts without a call. `commit` takes `workspace` and applies its changes as one revision, refusing and leaving the workspace open when the drawing changed what it changed or the checklist fails; `accept` (for example `["spec_failed"]`) keeps a failing checklist on purpose. `discard` drops the workspace. `status` reports one workspace (its area, `job` and `conflict`), and `list` the open workspaces of one drawing, given as `id`, or of all. A script in a workspace is `script` with `id` and `workspace`; the guide's "Workspaces" section has the workflow. Example: `crtalo.workspace.begin({id: '<drawing>', region: [0, 0, 800, 600]})`, in a service-level run.

### `crtalo.share.create`, `crtalo.share.list`, `crtalo.share.link`, `crtalo.share.pause`, `crtalo.share.resume`, `crtalo.share.revoke`, `crtalo.share.disable_web`

Service-level runs only: `crtalo.share.<fn>(args)` with no drawing `id` on the `script` call. `create`, `link`, `pause`, `resume`, `revoke` and `disable_web` are outside effects, so a drawing run refuses them by name; `list` is read-only and may run in a drawing run, but then only for that run's own drawing. No argument takes a file path, an owner secret or a stop-all control: every call names one saved drawing by its service `id`, and an optional `link` must name a link of that drawing.

Persistent Live Share links for that drawing, answered by the same service host as the Share UI and `crtalo share create`.

| Argument | Meaning |
|---|---|
| `id` (create, list, link and the stop calls) | The drawing's id, required. The drawing must be saved; an unknown id is refused before anything is created. |
| `access` (create) | `view_only` (the default) or `can_edit`, the native guests' access. `can_edit` only when given explicitly, and a reused link's access is never changed: revoke it first (`revoke`), then create. |
| `web` (create) | `true` enables the browser (web) link, served by the bundled viewer from the service's loopback listener. Always view-only, whatever else is asked; local only until `tunnel` is also `true`. |
| `tunnel` (create) | `true` (with `web`) publishes the web address through OpenTunnel, which the service offers by default with zero setup — the UI's **Publish** is the same explicit opt-in, and nothing is exposed before it. With `CRTALO_WEB_PROVIDER=off` on the service, or when the tunnel cannot attach, there is no public address: `web_status` reads `unavailable`. All published drawings share the one host profile and hostname (each web link keeps its own separate secret); the tunnel disconnects once the last published link is unpublished, paused, expired or revoked, and the host computer must stay awake with the service running. |
| `lifetime` (create) | `1d`, `7d` or `30d` (default). |
| `label`, `max_guests` (create) | A link label, and the guest limit (1 to 64, default 8). Apply to a new link. |
| `reuse` (create) | Default `true`: the drawing's one active link is answered again instead of a second one being made, so a retry is safe. `false` always creates a new link. |
| `link` (link and the stop calls) | A link id of this drawing, as `create` answered (`link_id`) or `list` names. Without it: `link` takes the one active link (or its only link), `pause` the one active, `resume` the one paused, `disable_web` the one web-enabled, and `revoke` its only link. Ambiguity is refused with the ids listed. |
| `wait_ms` (create, link) | Poll up to this many milliseconds (0 to 120000) until a tunnel-published web address reports ready, retrying a failed attach; then answer either way with the status. |

Answers describe the link: `link_id`, `drawing_id`, `label`, `access` (`view_only` or `can_edit`), `state`, `status`, `web_enabled`, `web_access` (always `view_only`), `web_tunnel`, `web_status` (`off`, `loopback`, `starting`, `ready` or `unavailable`), `web_origin`, `expires_unix_ms`, `lifetime_days`, `max_guests`, `rotation` and `participants`. Only `create` and `link` add the credentials, once: `link` (the native `crtalo://join/…` address) and `web_url` (the concrete browser address — a ready tunnel's `https://…` origin, a configured origin, or the loopback listener — or `null` while a tunnel is not ready, with a `hint` saying so). `list` and the stop replies never carry `link`, `web_url` or any secret. `create` also answers `reused`. `revoke` answers `{revoked, drawing_id}`. `disable_web` turns browser access off and forgets its secret; the native link keeps working.

Example: `crtalo.share.create({id: '<drawing>', web: true, tunnel: true, wait_ms: 30000})` in a service-level run answers the native link and the public web link; `crtalo.share.link({id: '<drawing>', wait_ms: 30000})` retrieves the web address once the tunnel is ready. `web: true` without `tunnel: true` answers only the loopback address — local to the host computer. A drawing run refuses every mutating call above by name; run them in a service-level run.

### `crtalo.wait`

Service-level run: `crtalo.wait(args)`.

Waits for a job (an export, or a `crtalo.create_drawing` plan) and returns it.

| Argument | Meaning |
|---|---|
| `id` | The drawing or job id. |
| `seconds` | How long to wait, up to 60 (default 20). Returns earlier when the job is no longer running; a long render can still be `running` when it returns, so call `crtalo.wait` again. |
| `preview` | `true` (default) includes the preview picture when there is one. |

Answer: the job: `id`, `status`, `stage`, `error`, `document_path`, `png_path`, `mp4_path`, `gif_path`, `notes` (when any: initial export notes plus a narrated video's longer-length note, such as `Narration needs 3 s; the video is 3 s, not 2 s.`), and `progress` (the latest `crtalo.progress` step: `step`, `note`, `at`, `revision`, `look`; a narrated export reads `"speaking 2/5"` while it synthesizes). A narrated video also carries `narration` (`scenes`, `seconds`, `engine`, `voice`, `leaves_machine`) and, when files were asked for, `srt_path` and `vtt_path`. A background job that paused at `crtalo.ask` (or `on_error: "pause"`) answers `status: "waiting"`, `kind`, `run`, `question`, `options`, `findings`, `error`, `failed_call` and its crop/error pictures as image content items; continue it with `script {resume: run, answer}`. A job with a `look: true` progress snapshot carries that picture as an image content item too.

### `crtalo.list`

Service-level run: `crtalo.list(args)`.

Lists saved drawings, newest first, and the live windows that allow chats to draw.

| Argument | Meaning |
|---|---|
| `query` | Only drawings whose title contains this text (case-insensitive). |
| `limit` | How many to return, 1 to 200 (default 50). |
| `folder` | Your working directory, an absolute path. Lists that project's drawings from `<folder>/.crtalo/drawings`, each with `folder` and `document_path`, plus the files there that no job has opened yet. Checked as for `canvas_open`. |

Answer: `drawings` (each with `id`, `title`, `revision`, `status`) and `windows` (each with `window` and `title`). With `folder`, a file that nobody has opened yet is listed with its `file` name and the status `not opened`, and every project drawing carries `folder` and `document_path`.

### `crtalo.open_in_editor`

Service-level run: `crtalo.open_in_editor({id})`.

Opens a drawing in the Crtalo app (`crtalo.open_in_editor({id})`). It needs a desktop session. Use it only when the person asks to see or edit the drawing.

| Argument | Meaning |
|---|---|
| `id` | The drawing. |

Answer: `opened`, `pid`, `path`.

### `crtalo.create_drawing`

Service-level run: `crtalo.create_drawing(args)`.

Builds a whole simple diagram or hand drawing from one plan, in one call. The drawing is made as a job; the answer is the job, with its `id`. The job id is also the drawing id, so `crtalo.open({id})` continues the drawing once it is ready.

| Argument | Meaning |
|---|---|
| `plan` | `{title, elements}`. `elements` is a list of 1 to 500 items, each with `id`, `kind`, `x`, `y`, `w`, `h`, and optionally `label`, `points`, `d`, `style` (`stroke`, `fill`, `stroke_width`, `corner_radius`) and `bindings` (`start_id`, `end_id`). |
| `folder` | Your working directory, an absolute path, as for `crtalo.open`. The drawing is saved in that project's `.crtalo/drawings` folder. Without it the result warns (see `crtalo.open`). |
| `video` | `{duration_seconds, show_tip, chrome, camera, captions, rest}`: makes a reconstructed replay video when given. `duration_seconds` is 2 to 300. `camera` is `auto`, `fixed` or `scenes`; `captions` labels scenes; `rest` is `overview`, `first` or `skip`. `chrome` (off by default) draws the app window frame, with its toolbar and panels, around the replay; it is not a screen recording. |

Element kinds: `rect`, `ellipse`, `diamond`, `arrow`, `line`, `text`, `freehand`, `sticky`, `frame`, `ui_button`, `ui_input`, `ui_card`, `ui_modal`, `ui_navbar`. `points` are local to `x` and `y`; an arrow or line needs at least two. Arrows, labelled boxes, frames, sticky notes and UI kinds make a clean diagram; plain shapes and freehand strokes are a hand drawing. There is no fill unless `style.fill` is set.

Answer: the job (`id`, `status` `queued`, `stage`), and `warnings` when a freehand stroke has no style. Call `crtalo.wait` with the id until the job succeeds, then `crtalo.job`.

### `crtalo.job`

Service-level run: `crtalo.job({job_id})`.

Reads a job. Use it after `crtalo.create_drawing` or an export.

| Argument | Meaning |
|---|---|
| `job_id` | The job id. |
| `include_preview` | `true` adds the preview picture when it is at most 2 MB. |

Answer: the job, as for `crtalo.wait` (including its `progress` field), and the preview picture when asked for; a `look: true` progress snapshot is an image content item too.

### `crtalo.import_copy`

Service-level run: `crtalo.import_copy(args)`.

Makes a new drawing from a COPY of a `.rune-canvas.json` file in the folder the operator started the service with (`--import-root`). Without that flag the tool refuses. The original is only read: it is never written, moved or replaced, and the copy has no link to it, but it is a fork of that file (its drawing id and content as its base), so it can merge back three-way. Images stay embedded in the copy. For a legacy version 2 drawing, linked images are copied from `<stem>.assets`. The answer gives the new `id`, `revision` 0, `title`, `document_path`, `source` (`copy`) and how many `elements` and `images` it kept.

| Argument | Meaning |
|---|---|
| `path` | Absolute path of a `.rune-canvas.json` file inside the import folder. Links, `..` parts, files over 64 MiB and images that do not match their names are refused. |

### `crtalo.packs`

Service-level run: `crtalo.packs()`. Also readable in drawing runs; takes no arguments.

Lists the installed shape packs, bundled and user, with their licence, whether each is enabled, and shape count. Packs are local files; nothing is downloaded.

Answer: `{packs, broken}`. Each pack has `id`, `name`, `version`, `description`, `license` (`name`, optional `url` and `attribution`), `enabled`, `source` (`bundled` or the user `pack.json` path) and `shapes` (the shape count). `broken` lists user packs that failed validation with `id`, `path` and `error`.

### `script` tool

The tool itself. Each `script` call runs one program, with `id` and `revision` or `workspace` for a drawing, or none for a service-level run.

The only tool the server lists. Runs a JavaScript program against one drawing, with the drawing tools as functions on `canvas` and the services as `crtalo.<name>` functions. Scripting is on unless `CRTALO_SCRIPT` is set to an off value; then every call fails with that reason. Time: `timeout_ms` sets one call's run time limit (a whole number from 1 to 120000 ms; the default is 20000, and anything else is refused by name). `background` set to `true` (not with `preview`, and not for a drawing open in a window) starts the run as a job and answers at once with `status: "running"` and `job` (the drawing's id); its limit is `max_seconds` (1 to 300; default 120). Poll it in a service-level run with `crtalo.wait({id: job})`: its final answer is the job's `result`. A run in a workspace (`workspace` in place of `revision`) is polled with `crtalo.workspace.status` instead, and cancelled with `cancel` (the workspace id), as its own job. While it runs, reads answer from the last saved revision and every write is refused, naming the job. `cancel` (a job id, or a waiting run's `r_...` id, and no other field) stops the job, following its `on_error`, or drops the waiting run. In a drawing, workspace or background run, `await crtalo.ask({question, crops, findings, options, ttl_minutes})` pauses the program until `script {resume, answer}` continues it with the answer as the value `await` returns; `crtalo.runs.list({id?})` lists the waiting runs. Both script engines pause: the Rust engine saves a paused run with psychoscript's suspend, and each run resumes on the engine that paused it. See `scripting.md`, "Pause and ask". See `scripting.md`, "Time limits and background runs". Its edits are saved together with one new revision. After an uncaught error what ran before it is kept by default (`on_error: "keep"`); `on_error: "rollback"` makes the call all or nothing; `on_error: "pause"` waits at the failed statement (`status: "waiting"`, `kind: "error"`, `error`, `failed_call`, a picture) with nothing saved, and `script {resume, answer}` continues with `{retry: true}` (re-run the statement) or `{skip: true}` (continue past it with undefined). `canvas.erase({ids})` or `canvas.erase({in: [x, y, w, h]})` deletes by id, group or rectangle. `canvas.components({...})` is available in both the `ts` and `rust` engines with the same ops and scope rules as the direct tool (see `components`); Boolean is `canvas.revise` in both. See `scripting.md` for the API and examples.

| Argument | Meaning |
|---|---|
| `id`, `revision` | Required. The drawing, and the `revision` from the newest answer. A stale one is refused. |
| `resume` | A waiting run's id (`r_...`), as its waiting answer gave it. Continues the program that paused at `crtalo.ask` or `on_error: "pause"` with `answer`; it takes no `code`, `library`, `id` or time limit. See `scripting.md`, "Pause and ask". |
| `answer` | With `resume`: the JSON the waiting `crtalo.ask` call returns, or `{retry: true}` / `{skip: true}` for a run waiting at an uncaught error. |
| `workspace` | The id of a workspace (`crtalo.workspace.begin`) on this drawing, in place of `revision`: the run edits the workspace's copy, not the drawing, and nothing is saved until the workspace is committed. Not with `preview` or `apply_preview`. See `scripting.md`, "Workspaces". |
| `code` | The program, JavaScript, at most 200,000 characters. |
| `on_error` | `keep` (default) saves a consistent checkpoint when available; `rollback` makes a failed run all-or-nothing; `pause` waits at an uncaught error in a drawing, workspace or background run, and resuming with `{retry: true}` re-runs the failed statement or `{skip: true}` continues past it with undefined. |
| `reset` | `true` starts a fresh session for this drawing. |
| `clear` | A list naming saved pieces to clear with this run's checkpoint: `"memory"`, `"library"`, `"declarations"`. Code may be omitted for a clear-only call. A rolled-back run clears nothing; the answer echoes `clear` with `clear_persisted`. |
| `library` | JavaScript helpers stored with the drawing and run when a session is built. `clear: ["library"]` drops them; an empty string is absent and changes nothing. |
| `recipe` | The name of a saved script recipe (`crtalo.recipes.save`) to run in place of `code`: its program runs with its parameters as the global `params`. Drawing and workspace runs; not with `code`. |
| `params` | The recipe's parameter values by name; a parameter left out takes its default. An unknown or mistyped value is refused by name before anything runs. Only with `recipe`. |
| `preview` | `true` dry-runs the program and saves nothing (requires `on_error: "rollback"`, the preview default). The answer adds `preview_token`/`commit_id`, `added`, `modified`, `deleted`, `before_revision`, `after_revision`, `before_image` and `after_image`; `revision` stays the current one. A failed previewed run reports the error with `rolled_back: true` and no token. |
| `apply_preview` | A `preview_token` to apply without running any code; cannot combine with `code` or `library`. With `discard: true` it deletes the preview instead. |
| `discard` | With `apply_preview`, delete the preview without applying it. |
| `timeout_ms` | One call's run time limit in ms (1 to 120000; default 20000). Anything else is refused by name. A service-level run takes it too. |
| `background` | `true` runs the program as a job and answers at once with `status: "running"` and `job` (the drawing's id). Not with `preview`, and not for a drawing open in a window. |
| `max_seconds` | With `background`: the job's time limit, 1 to 300 seconds (default 120). |
| `cancel` | A job id or a waiting run's id (`r_...`), and no other field: stops the job, following its `on_error`, or drops the waiting run and its draft. |

Answer on success: `ok` true, `value`, `logs`, `calls`, `warnings` and `revision`. `engine` identifies `ts` or `rust`; `session: true` indicates a persistent TS session. Top-level declarations persist between TS calls for the same drawing. Both engines have `library` and JSON `memory`; see `scripting.md`. Every answer also carries `engine_info`: engine and API versions, `duration_ms` and `queue_ms`, call counts, `session_bytes`, `memory_bytes`, worker pid and peak RSS when a TS worker ran, `pictures_dropped`, and every budget. A run retains at most the latest six `canvas.look` pictures, dropping older ones as it goes.

Answer on failure: `isError` true, `ok` false, and `error` with `kind` and `message`; `location` (`line`, `column`), `failed_call`, `warnings` and `caught_errors` (tool errors the program caught) are included when known. Each warning is tagged `when`: `"current"` when it still describes the saved drawing (success or `kept`), `"historical"` when the run rolled back. With `kept: true` the work before the error was saved; use the returned `revision`. With `rolled_back: true` nothing was saved and `revision` is unchanged. A service-level run includes `effects`: every outside-effect call that succeeded with its `{name, result}`. When a program fails after one of those, `rolled_back` is false and `say` tells you to reuse the results (drawing ids, paths) rather than repeating them. A read-only run never answers `kept: true`: it saved nothing, so it adds `saved: false` and reports `rolled_back: true`.

A program cannot call `script` itself. The session and job actions (`canvas_open`, `export`, `wait`, `list`, `import_copy`, `open_in_editor`, `create_drawing`, `get_drawing`, `apply_preview`) are `crtalo.open`, `crtalo.export`, `crtalo.wait`, `crtalo.list`, `crtalo.import_copy`, `crtalo.open_in_editor`, `crtalo.create_drawing`, `crtalo.job` and `crtalo.preview.apply` in a service-level run; `finish` and `stamps` are callable inside a drawing program (`canvas.finish`, `canvas.stamps`). The workspace, background job and recipe functions are service-level too: `crtalo.workspace.begin`, `commit`, `discard`, `list` and `status`; `crtalo.jobs.script`, `cancel` and `list`; `crtalo.recipes.save`, `list`, `get`, `delete` and `run`. Those that change state are refused by name in a drawing run. A drawing open in a live window runs through that window's scoped runner instead (when scripting is enabled in the window process too): no sidecars are read or written, and `preview: true` / `apply_preview` on it are refused rather than delegated. A run that changes only the saved sidecars (library, memory or session) keeps the revision, so an edit based on it still applies; a preview made against the old sidecars is refused as changed.

### `crtalo.preview.apply` and `crtalo.preview.discard`

Service-level run: `crtalo.preview.apply(args)`, or `crtalo.preview.discard(args)` for `discard: true`.

Commits exactly the edit a preview returned, without running the tool or script again. In a script it is `crtalo.preview.apply({id, preview_token})` in a service-level run, and `crtalo.preview.discard({id, preview_token})` for `discard: true`. Give the `preview_token` from the preview reply (the same value as `commit_id`); the stored draft — and, for a script preview, its library, memory and session — is saved as previewed, and the answer is the normal edit reply with the new `revision`. A token applies once, only to its own drawing, for 15 minutes, and only while the drawing's revision, editable file and script sidecars are unchanged since the preview; a stale, drifted or expired token is discarded, and an already-applied one is refused. At most four previews are kept per drawing. `discard: true` deletes a preview without applying it. Applying works whether or not the script tool is enabled.

| Argument | Meaning |
|---|---|
| `id` | Required. The drawing the preview was made on. |
| `preview_token` | Required. The commit id a preview returned. |
| `commit_id` | Alias of `preview_token`. |
| `token` | Alias of `preview_token`. |
| `discard` | `true` deletes the preview without applying it. |

### `crtalo.help`

Any run (drawing or service-level): `crtalo.help()` or `crtalo.help(name)`.

Lists every function a program can call, or describes one function's arguments and example. Works in service-level runs as well as drawing runs; `canvas.help()` is the drawing-run spelling.

| Argument | Meaning |
|---|---|
| name | Optional tool or function name, as text or `{tool}` / `{name}`: a canvas tool such as `shapes`, a toolkit function such as `applyFixes`, or a service function such as `crtalo.wait`. |

### `crtalo.progress`

Any run: `crtalo.progress({note, look})`.

In a background script job it records the latest progress on the job record, which `crtalo.wait` and `crtalo.job` return. With `look: true` it also saves a PNG snapshot of the current draft, returned as an image content item by `wait` and `crtalo.job`. In a foreground run or a service-level run it is a no-op that answers `ok`.

| Argument | Meaning |
|---|---|
| `note` | Short text describing the current step. |
| `look` | `true` to snapshot the draft as the progress picture; default false. |

Answer: `ok: true`, `progress: true` in a background job (`step`, `note`, `at`, `revision`, `look`, and `image` when a snapshot was saved), or `progress: false` as a no-op. `look_error` is included when the snapshot could not be rendered; the step is still recorded.

### `crtalo.style`, `crtalo.styles.list`, `crtalo.styles.create`, `crtalo.styles.open`, `crtalo.styles.compile` and `crtalo.styles.set_default`

Styles are written look guides (`styles.md`). `crtalo.style` and `crtalo.styles.list` are read-only and work in any run (headless, editor and live); `create`, `open`, `compile` and `set_default` are service-level runs.

| Function | Arguments | Effect |
|---|---|---|
| `crtalo.style` | optional slug as text or `{slug}`; omitted returns the default style | Returns `{slug, name, builtin, markdown}`. |
| `crtalo.styles.list` | none | Lists built-in and user styles with `slug`, `name`, `summary`, `compiled`, `stale`, `by`, `compiling`, `error`. |
| `crtalo.styles.create` | `name` (required), optional `from` (`'default'` or another style's slug) | Creates a style board and opens it as a drawing. |
| `crtalo.styles.open` | `slug` (required; refuses `default`) | Opens an existing user style board as a drawing. |
| `crtalo.styles.compile` | `slug` (required; refuses `default`), optional `ai` (bool; `false` skips the AI pass) | Compiles the style board into `style.md` (rules pass always runs; AI pass runs in the background unless `ai: false`). |
| `crtalo.styles.set_default` | `slug` (required) | Sets the default style returned by `crtalo.style()`. |

### `crtalo.templates.list`, `crtalo.templates.create`, `crtalo.templates.open` and `crtalo.templates.delete`

Reusable full-canvas starter boards (`templates.md`). `crtalo.templates.list` is read-only and works in any run; the other three are service-level runs.

| Function | Arguments | Effect |
|---|---|---|
| `crtalo.templates.list` | none | Lists saved templates (`slug`, `name`, `summary`, `elements`). |
| `crtalo.templates.create` | `name` (required), optional `from` (slug), `summary` | Creates a template board (blank or copied from `from`) and opens it as a drawing. |
| `crtalo.templates.open` | `slug` (required) | Opens an existing template board as a drawing to edit. |
| `crtalo.templates.delete` | `slug` (required) | Deletes a template folder (refused while held by an active job or editor). |

### `crtalo.documents.inspect`, `crtalo.documents.status`, `crtalo.documents.prepare` and `crtalo.documents.discard`

Smart Import document workflow. Start the service with `--import-root <folder>` (without it these return `import_disabled`). `inspect`, `prepare` and `discard` are service-level runs; `status` is read-only. Supports `.pptx`, `.pdf`, `.xlsx`, `.drawio`, `.vsdx`, `.docx`, `.odp`, `.ods`, `.excalidraw`, `.html`/`.htm`, `.json`, `.ipynb` and Marp `.md` (up to 64 MiB).

| Function | Arguments | Effect |
|---|---|---|
| `crtalo.documents.inspect` | `id` (drawing id), `path` (absolute file inside `--import-root`) | Admits the document and starts probing; returns a `ticket`. |
| `crtalo.documents.status` | `ticket`, optional `offset`, `limit` (1–100) | Returns state, issues, capabilities, units page and ready `plan` id. |
| `crtalo.documents.prepare` | `ticket`, `selection` (1-based unit ordinals), optional `options` (`conversion`, `scenes`, `notes`) | Freezes the selected units' automatic conversion into a `plan` for `canvas.documents`. |
| `crtalo.documents.discard` | `ticket` | Releases a ticket and its plans. |

### `canvas.documents`

Drawing run: `canvas.documents(args)`. Imports a prepared Smart Import plan into the current drawing or inspects a unit's reference picture.

| Argument | Meaning |
|---|---|
| `op` | `'reference'` (`plan`, `unit`) returns a unit's reference picture and objects when one was rendered; `'import'` adds the prepared plan as one undoable edit (whole-drawing run required when adding scenes). |
| `plan` | Plan id returned by `crtalo.documents.prepare`. |
| `unit` | 1-based unit ordinal (with `op: 'reference'`). |
| `at`, `columns`, `on_frames` | Optional placement controls with `op: 'import'`. |

### `crtalo.merge.analyze`

Service-level read-only run: `crtalo.merge.analyze({ours, theirs})`.

Reports what merging `theirs` into `ours` would be without modifying anything: `kind` (`three-way`, `two-way`, `matched` or `unrelated`), `disposition` (`adopt-blank`, `place-separate`, `clean-auto-apply` or `review-required`), `same_drawing`, `applied_count`, `conflicts_count` and `overlaps_count`.

| Argument | Meaning |
|---|---|
| `ours`, `theirs` | Required. Each is a drawing id or an absolute path to a `.rune-canvas.json` file inside `--import-root` (paths need `--import-root`). |

### `canvas.merge.begin`, `canvas.merge.look`, `canvas.merge.resolve`, `canvas.merge.status`, `canvas.merge.apply` and `canvas.merge.abort`

Drawing-run three-way / two-way merge workflow. Clean, blank-canvas and unrelated merges auto-apply when `auto_apply` is `true` (default); conflicts stay pending until resolved and applied.

| Function | Arguments | Effect |
|---|---|---|
| `canvas.merge.begin` | `from` (`{path}` inside `--import-root` or `{drawing}` id), optional `mode` (`auto`, `separate`, `compare`), `auto_apply` (bool, default `true`) | Starts a merge against this drawing. |
| `canvas.merge.look` | `hunk` (1-based hunk number) | Returns a side-by-side base/ours/theirs crop picture of the hunk. |
| `canvas.merge.resolve` | `hunk`, plus `take` (`ours`, `theirs`, `both`) or `elements` (replacement elements inside the hunk's box) | Resolves one conflict hunk. |
| `canvas.merge.status` | none | Reports the pending merge source, unresolved hunks and summary. |
| `canvas.merge.apply` | optional `unresolved` (`ours` or `theirs`) | Commits the pending merge as one revision and records lineage (refused while hunks are open unless `unresolved` is set). |
| `canvas.merge.abort` | none | Drops the pending merge and leaves the drawing unchanged. |

### `crtalo.jobs.script`, `crtalo.jobs.cancel` and `crtalo.jobs.list`

Service-level background script jobs.

| Function | Arguments | Effect |
|---|---|---|
| `crtalo.jobs.script` | `id` (drawing id), `revision` or `workspace`, `code` or `recipe`, plus optional `script` args | Starts a background script run and answers `{job, status}`. |
| `crtalo.jobs.cancel` | job id as text, or `{job}` | Cancels a background drawing or workspace script run. |
| `crtalo.jobs.list` | optional `id` (drawing id) | Read-only; lists up to 20 background script runs, newest first. |

### `crtalo.recipes.save`, `crtalo.recipes.list`, `crtalo.recipes.get`, `crtalo.recipes.delete` and `crtalo.recipes.run`

Service-level saved script recipes. `list` and `get` are read-only; `save`, `delete` and `run` are outside-effect service calls.

| Function | Arguments | Effect |
|---|---|---|
| `crtalo.recipes.save` | `name` and `code` (required), optional `description`, `params` (schema), `test` (drawing id), `replace` (bool) | Validates and stores a reusable recipe. |
| `crtalo.recipes.list` | none | Lists saved script recipes by name. |
| `crtalo.recipes.get` | recipe name as text, or `{name}` | Returns a recipe's parameters and source code. |
| `crtalo.recipes.delete` | recipe name as text, or `{name}` | Deletes a saved recipe. |
| `crtalo.recipes.run` | `name`, `id` and `revision` (or `workspace`), optional `params` and `script` args | Starts a saved recipe as a background job. |

### `crtalo.ask` and `crtalo.runs.list`

Pause a drawing, workspace or background run to request a decision, then resume with `script {resume, answer}`.

| Function | Arguments | Effect |
|---|---|---|
| `crtalo.ask` | `question`, optional `crops`, `findings`, `options`, `ttl_minutes` | Pauses the run with crop pictures and nothing saved until `script {resume, answer}` returns the answer to `await crtalo.ask(...)`. Refused in service-level, editor/live, preview and stale-revision runs. |
| `crtalo.runs.list` | optional `id` (drawing id) | Read-only; lists paused runs with `run`, `id`, `kind`, `engine`, `workspace`, `question`, `created_at`, `expires_at`, `resumes`, `active_ms`, `last_refusal`, `count` and `max_paused_per_drawing`. |

### `canvas.savepoint`, `canvas.restore`, `canvas.diff`, `canvas.applyFixes`, `canvas.score`, `canvas.expect`, `canvas.spec.set`, `canvas.spec.get`, `canvas.spec.check`, `canvas.graph`, `canvas.texts`, `canvas.pixels`, `canvas.handoff`, `canvas.validate` and `canvas.help`

Drawing-run validation and self-correction toolkit functions.

| Function | Arguments | Effect |
|---|---|---|
| `canvas.savepoint` | none | Marks the run's draft and returns a savepoint id valid within this run. |
| `canvas.restore` | `sp` (savepoint id) | Reverts the draft to that savepoint (dropping later savepoints). |
| `canvas.diff` | `sp` (savepoint id) | Returns `{added, modified, deleted}` element ids since the savepoint. |
| `canvas.applyFixes` | `findings` (from `canvas.inspect`), optional `{codes}` | Applies each finding's suggested fix; a failing fix does not stop the rest. |
| `canvas.score` | optional `{weights}` | Returns one numeric quality score (lower is better) plus counts by code and severity. |
| `canvas.expect` | `checks` (list of declarative checks) | Evaluates `ids_exist`, `arrow`, `no_codes`, `inside`, `colours_used`, `label_contains`; returns `{passed, checks}`. |
| `canvas.spec.set` | `checks` (or `null` to clear) | Saves a checklist with the drawing; `canvas.finish` refuses until it passes. |
| `canvas.spec.get` | none | Returns the saved checklist, or `null`. |
| `canvas.spec.check` | none | Runs the saved checklist and returns `{passed, checks}`. |
| `canvas.graph` | none | Returns diagram topology: nodes, edges, open/broken connectors, orphans, cycles and components. |
| `canvas.texts` | none | Returns every label and text with its element id and bounding box. |
| `canvas.pixels` | `crop`, optional `max_px` | Returns image statistics of a crop (ink coverage, bounds, colours, blank areas, contrast) without returning a picture. |
| `canvas.handoff` | `question`, optional `crops`, `findings`, `tried` | Return from the program to end the run as `needs_decision` with pictures and context. |
| `canvas.validate` | tool name and its arguments | Dry-runs one tool call on a copy of the draft and returns `{ok, problems, warnings}`. |
| `canvas.help` | optional tool or function name | Lists callable functions, or returns one function's arguments and example. |
