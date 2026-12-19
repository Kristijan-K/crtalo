# Quality review and QA workflow

Use this reference for the checking loop every drawing goes through before `finish` and export, whatever its kind. Warnings are the tool telling you what to fix: each answer lists them with a `code`, a `say` sentence and the ids involved. The deterministic `canvas.inspect` function (and its editor panel, Alt+I) measures the drawing the way the renderer draws it and reports coded findings with a suggested fix; `canvas.finish` revalidates through it. Fix the warnings and findings that matter; accept the rest with a reason in `canvas.finish({accept})`, then finish again.

## The loop

1. **Build a stage sized chunk** — contour, a group of boxes, one slide, one chart (see `automation.md`).
2. **`canvas.look`** — the whole drawing (`crop: 'drawing'` or `'page'`) after the outline or placement, and again before finishing. Use `crop` on an id or group to inspect a part, `grid: true` when you need exact world positions, and `crop` on a scene id for each scene of a presentation. A `look` answer maps pixels back to world: `world = origin + pixel / scale`, with `shows.world` and `shows.scale`. One call can check more than one view: `crops` returns up to 8 labelled pictures at once (each described in `views[]`), `size` renders at an exact pixel size and `max_px` raises the long-side cap (default 1000, up to 4096) so small text can be judged at export size, `problems` crops each inspector finding area (at most 8; inspector findings pass straight through), `highlight` and `highlight_changed` outline named elements, or everything that changed since the run started, over the picture, and `before` with `compare` (`side_by_side`, `overlay` or `diff`) shows what your edits changed against the starting document, a picture, or an explicit `{document}`. The plain single-crop call is unchanged. Full arguments are in `function-reference.md` under `canvas.look`.
3. **Read every warning, then `canvas.inspect`.** `no_look` means the drawing changed since the last look — look before adding detail. The full warning code list with fixes is in `function-reference.md`. Then run `canvas.inspect` (below) before finishing.
4. **Fix the worst two or three things** with `canvas.revise` (move, scale, replace, restyle, delete, front or back), `canvas.layout_align` or `canvas.tidy` for spacing, `canvas.diagram` for ERD fields and lane membership — not by drawing over them. Overlaid strokes stack up and make warnings worse.
5. **Look again.** Repeat only while a visible defect remains; stop at the effort budget (`automation.md`) rather than chasing tiny fixes.

`canvas.finish` repeats every warning that is still true and finishes only when none remain (or all remaining are accepted). In a headless drawing, fixing after a first finish is normal: finish again. In an editor or live run, `finish` is terminal, so inspect and look until the drawing is right before you call it.

## The inspector: `canvas.inspect` and Alt+I

`canvas.inspect` is read-only and deterministic: it checks clipped or awkward text (measured as the renderer places it), overlapping shapes and labels, hidden shapes, connector crossings and connectors through boxes, tight or uneven spacing, low contrast, content off the page, elements in no scene and empty scenes, broken bindings and orphan parents, and detail that vanishes at export size. Call it with no arguments for the first page (50 findings, at most 200 per page; page with `limit`, `offset` and `next_offset`), or narrow it with `codes`, `min_severity` (`info`, `warning` or `blocking`), `ids`, `region`, and `export_width` and `export_height` (default a 1600 px long-side still) for the detail checks. Each finding carries `code`, `severity`, `ids`, `at`, `rect`, `say`, `fix` and `details`. The `fix` is either a ready call (`canvas.revise`, `canvas.scenes` or `canvas.layout_align`, with ordinary arguments minus `id` and `revision`) or `{action: '…'}` in words when no call expresses it. Apply the ready fixes, then inspect again until the finding is gone. `canvas.look` with `problems` accepts these findings directly to crop each area.

`canvas.finish` revalidates the actual document through the same inspector: blocking findings (for example `text_clipped`, `shapes_overlap` at half the smaller shape, `off_canvas`, a missing connector end) keep the drawing unfinished until they are fixed or named in `accept`, as in `accept: ['text_clipped', 'off_canvas']`. Advisory findings are capped (2,000 over the first 5,000 elements for pair checks); blocking findings are never capped, but when pair checks could not cover everything the summary says `truncated` and `finish` refuses a clean finish unless you accept `inspection_incomplete`. In an editor or live run only elements the run added or changed are finish-blocking; `canvas.inspect` itself always reports the whole document.

In the app, **Alt+I** (or the **Inspect** button beside AI, which then shows the blocking count) opens the same engine as a panel: scope it to Full, Selection or Region (mark a region with `Z` first), cycle the assumed export size under **Detail at…**, and filter by severity and category without rescanning (Refresh rescans). Clicking a finding — or **Alt+J / Alt+K** to walk the filtered list while the panel is open — selects and focuses it clear of the panel. **Apply fix…** previews the exact change first and only commits on **Confirm apply**, revalidating the finding and landing as one undo step; locked, claimed, read-only or version-preview refusals are named in the panel, and advice-only findings show their remedy in words with nothing to apply. Large reports page 50 findings at a time behind **Show more** and say so when the engine cap truncated them.

Inspector codes are not the same list as the ordinary tool warnings in `function-reference.md`: a drawing can finish with no warnings and still have a blocking `text_clipped`, and the reverse. Check both before reporting.

## Checks by kind

Apply the loop, then the row for your drawing:

| Kind | Must be true before finish |
|---|---|
| Hand drawing | Silhouette reads before detail; coverage 60–90% (not `small`); far lines stop under near parts; every colour named in `brief` is used (`missing_colour`); fills closed (no `open_region`); one light source; no fringe of identical hairs. See `hand-drawing.md`. |
| Diagram or wireframe | Reading order left-to-right or top-to-bottom; no `shapes_overlap` or `off_canvas`; no arrow crosses a box or hides a label; labels fit their boxes (no ellipsis the reader must read past). See `diagrams.md`, `layout.md`, `typography.md`. |
| Architecture or ERD | Lanes behind contents, children parented, arrows never children of lanes; relationships bound to the intended fields (`canvas.state({detail: 'full'})` shows ends and `row_ids`); cardinalities use `0..1`, `1`, `0..*` or `1..*`. See `architecture.md`. |
| Chart | Title, subtitle and axis titles or units present; `y` starts at 0 for bars unless the brief says otherwise; legend and labels match series; no data point annotation points at the wrong mark. See `charts.md`. |
| Timeline | Lanes and tracks named, events in time order, milestone arrows bound (edit with `canvas.timeline_edit`, which refuses to remove a used milestone). See `timeline.md`. |
| UML | Class boxes wide enough that no label clips, relationships with the right preset heads and multiplicities, no inheritance cycles or two composition owners, sequence participants/messages readable and bound marks kept when editing. See `uml.md`. |
| Annotation | The picture is untouched; every mark is on the exact spot (use `canvas.look` with `grid`), notes sit beside their mark and off what they explain, one contrasting colour. See `annotate.md`. |
| Presentation | Every scene looked at by id (or one `contact_sheet` look, then each problem scene); no clipped title or neighbour-slide edge; labels in order tell the story; nothing unintended outside all scenes; speaker-note visibility deliberate (off by default, never in an export). See `presentations.md`. |
| Card (Markdown, code or table) | Contents edited in place with `canvas.edit_content`; ERD tables go through `canvas.diagram`, not `canvas.edit_content`. |

## Adversarial checks

- **Squint test:** at a glance, what is the subject and what is the second thing? If the answer is "everything equally", fix hierarchy (`composition.md`) before detail.
- **Export test:** would this still read at the exported size (`crtalo.export` default longer side 1600 px, up to 4096 for wide stills)? Small captions and thin lines that vanish are defects now, not export surprises. `canvas.look` at the exported PNG before reporting.
- **Crop test:** if the request crops to one element or scene, look at that crop — framing defects hide in whole-drawing looks.
- **Words test:** every word was asked for or is a necessary label; nothing is cut with an ellipsis; hand lettering has no `missing_glyphs` boxes.
- **Binding test:** arrows still end where they should after moves (bound ends follow shapes; a free point end does not). For ERD and lane parents, confirm with `canvas.state({detail: 'full'})` rather than by eye alone.
- **Inspector test:** run `canvas.inspect` and read its severities, not only the tool warnings. A blocking `text_clipped` or `off_canvas` that no warning named still blocks `finish`; fix it (its `fix` is usually a ready `canvas.revise` call), accept `inspection_incomplete` only when you have looked at the uncovered part yourself, and inspect again to prove the finding is gone.
- **Change test:** after a revise or restyle, `canvas.look` with `highlight_changed` (or `before` and `compare: 'diff'`) to confirm only the intended elements moved, and that nothing else did.

## Reporting back

Give the drawing `id`, the absolute `path` of each export (and `mp4_path` or `gif_path` for videos after `crtalo.wait` succeeds), and each warning you accepted, with its reason. Never invent a file path: report the path the tool returned. If you could not fix something, say what remains instead of presenting warnings as success.
