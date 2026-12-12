# Quality review and QA workflow

Use this reference for the checking loop every drawing goes through before `finish` and export, whatever its kind. Warnings are the tool telling you what to fix: each answer lists them with a `code`, a `say` sentence and the ids involved. Fix the warnings that matter; accept the rest with a reason in `finish` `accept`, then finish again.

## The loop

1. **Build a stage sized chunk** — contour, a group of boxes, one slide, one chart (see `automation.md`).
2. **`look`** — whole drawing (`crop: "drawing"` or `"page"`) after the outline/placement, and again before finishing. Use `crop` on an id or group to inspect a part, `grid: true` when you need exact world positions, and `crop` on a scene id for each scene of a presentation. A `look` answer maps pixels back to world: `world = origin + pixel / scale`, with `shows.world` and `shows.scale`.
3. **Read every warning.** `no_look` means the drawing changed since the last look — look before adding detail. The full code list with fixes is in `tools.md`.
4. **Fix the worst two or three things** with `revise` (move, scale, replace, restyle, delete, front/back), `layout_align` or `tidy` for spacing, `diagram` for ERD fields/lane membership — not by drawing over them. Overlaid strokes stack up and make warnings worse.
5. **Look again.** Repeat only while a visible defect remains; stop at the effort budget (`automation.md`) rather than chasing tiny fixes.

`finish` repeats every warning that is still true and is finished only when none remain (or all remaining are accepted). A finished drawing can still be changed afterwards — fixing after a first `finish` is normal, then finish again.

## Checks by kind

Apply the loop, then the row for your drawing:

| Kind | Must be true before finish |
|---|---|
| Hand drawing | Silhouette reads before detail; coverage 60–90% (not `small`); far lines stop under near parts; every colour named in `brief` is used (`missing_colour`); fills closed (no `open_region`); one light source; no fringe of identical hairs. See `hand-drawing.md`. |
| Diagram / wireframe | Reading order left-to-right or top-to-bottom; no `shapes_overlap` or `off_canvas`; no arrow crosses a box or hides a label; labels fit their boxes (no ellipsis the reader must read past). See `diagrams.md`, `layout.md`, `typography.md`. |
| Architecture / ERD | Lanes behind contents, children parented, arrows never children of lanes; relationships bound to the intended fields (`get_state` `full` shows ends and `row_ids`); cardinalities use `0..1`/`1`/`0..*`/`1..*`. See `architecture.md`. |
| Chart | Title, subtitle and axis titles/units present; `y` starts at 0 for bars unless the brief says otherwise; legend and labels match series; no data point annotation points at the wrong mark. See `charts.md`. |
| Timeline | Lanes/tracks named, events in time order, milestone arrows bound (edit with `timeline_edit`, which refuses to remove a used milestone). See `timeline.md`. |
| Annotation | The picture is untouched; every mark is on the exact spot (use `look` `grid`), notes sit beside their mark and off what they explain, one contrasting colour. See `annotate.md`. |
| Presentation | Every scene looked at by id; no clipped title or neighbour-slide edge; labels in order tell the story; nothing unintended outside all scenes. See `presentations.md`. |
| Card (Markdown/code/table) | Contents edited in place with `edit_content`; ERD tables go through `diagram`, not `edit_content`. |

## Adversarial checks

- **Squint test:** at a glance, what is the subject and what is the second thing? If the answer is "everything equally", fix hierarchy (`composition.md`) before detail.
- **Export test:** would this still read at the exported size (`export` default longer side 1600 px, up to 4096 for wide stills)? Small captions and thin lines that vanish are defects now, not export surprises. `look` at the exported PNG before reporting.
- **Crop test:** if the request crops to one element or scene, look at that crop — framing defects hide in whole-drawing looks.
- **Words test:** every word was asked for or is a necessary label; nothing is cut with an ellipsis; hand lettering has no `missing_glyphs` boxes.
- **Binding test:** arrows still end where they should after moves (bound ends follow shapes; a free point end does not). For ERD and lane parents, confirm with `get_state` `full` rather than by eye alone.

## Reporting back

Give the drawing `id`, the absolute `path` of each export (and `mp4_path`/`gif_path` for videos after `wait` succeeds), and each warning you accepted, with its reason. Never invent a file path: report the path the tool returned. If you could not fix something, say what remains instead of presenting warnings as success.
