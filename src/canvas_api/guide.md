# Drawing with Crtalo

Coordinates are world units: x grows right, y grows down. The page is usually 1200 × 800. Strokes are given in world coordinates; boxes are measured for you.

**Style first.** This guide describes the built-in `default` style. Before the first drawing run, read the active style with `crtalo.style()`, or the one the person or prompt names. Where the active style differs from this guide on line, colour, light, words or composition, the style wins; the request wins over both. The stages below still apply under any style.

The crtalo skill (`crtalo://skill/SKILL.md`) has the full workflow, diagrams, architecture and worked examples. `crtalo://skill/functions.md` lists every function with its arguments and a runnable example.

Every drawing change is a JavaScript program run through the `script` tool. Tools below are `canvas.<tool>(args)` calls inside a program, with the same arguments minus `id` and `revision`. Opening, exporting and reading lists are `crtalo.<name>(args)` calls in a program with no drawing.

## The order of work

In short: sketch, ink, colour, then shade and highlights.

1. **Plan** the pose and the big masses: where they sit, which way they face, which part is nearer. The drawing should span 60–90% of the page width or height.
2. **construct** (optional): a few light grey pencil ovals and axes (`#8d8f98`, `brush: 'pencil'`, `size` 2–2.6). They stay faintly visible under the ink, as real construction lines do.
3. **contour**: the silhouette first, big masses before small ones, far things before near things. Do not draw lines that a nearer part hides.
4. **look**, then fix proportions with `canvas.revise` while it is cheap.
5. **detail**: eyes, ears, folds, texture that follows the form.
6. **colour**: marker passes over each region, under its lines (see Colour below).
7. **shade**: one light source; a darker marker pass on the far side of each mass, and a loose pencil scribble for the cast shadow.
8. **highlights** (optional, stage `finish`): a few short white strokes (`#ffffff`, `brush: 'ink'`, `size` 5–6) on the lit side.
9. **look** again, fix the two or three worst things, then `return canvas.finish({summary})`.

Realistic counts: a simple animal is 15–60 strokes, an object 10–40, a person 30–60. More strokes do not make it better; fur is clumps at the turns of the form, not a fringe everywhere.

## Silhouettes that curl

- Draw the whole silhouette as one or two long strokes first, with `d` curves, before any inner line. Curled and organic shapes (a sleeping cat, a fish, a tail) read only when the outline is continuous.
- Then add inner lines: ears, eye, limbs, folds. Each inner line is its own stroke.
- Use `d` with C and Q curves for anything organic. With `points`, give one every 15–30 units where the line bends.
- Straight lines only where the thing is straight. Symmetric, evenly spaced and parallel reads as a machine.

## Strokes

- One stroke is one pull of the pen. An outline is several strokes that meet end to start, not one endless loop.
- A stroke has `d` or `points`, never both.
- Vary `size`: 4–6 for the silhouette, 2–3 for inner lines, 1–1.5 for texture.
- Brushes: `ink` (lines, bold outlines), `pencil`, `marker`, `highlighter`. Never send retired `brush` values.
- Skill references: `composition.md`, `typography.md`, `layout.md`, `presentations.md`, `automation.md`, `quality-review.md`, `live-editing.md`, `performance.md`.
- Stamps: `canvas.place({stamp: 'name', box: 300, at: [x, y]})` puts a saved stamp down whole, only when asked; `canvas.stamps({})` lists them.
- Markdown: `canvas.place({markdown, at, box})` makes a card; `canvas.edit_content({edits: [...]})` changes existing cards and ordinary tables in place. ERD tables use `canvas.diagram`.

## Colour

Two ways to colour, and they do different things:

- **Stroke-level fill**: a closed stroke with `closed: true` and `fill: '#rrggbb'`. Use it when the shape is one closed outline you are drawing now.
- **The `canvas.fill` function**: colours a region already drawn: a group, stroke ids, or an SVG path. Use it for shapes made of several strokes, or to colour a finished outline after the fact.

Choose the look with `fill_style`:
- `marker`, the default in a hand drawing: passes of felt marker, streaky and deeper where they overlap.
- `hatch` for pen hatching.
- `solid` only when a flat colour is asked for.
- `none` for no fill.

Fills lie under the ink, so earlier outlines stay visible.

To fill a shape made of several strokes, pass its group name (`region: ['head']`) or all its stroke ids. The strokes must meet end to start: a gap over 40 units means nothing is filled, and the warning names the strokes and the gap. Fix that by extending one stroke, or pass one closed path or an SVG path that traces the region. A path takes the group whose strokes it lies inside or matches, else a new named group.

## Words

Write only what was asked for, and do not name parts nobody asked to have named. Letter boxes include ascenders, descenders and the pen width.

## Working with the functions

- Give every object a `group` (`'tail'`). `canvas.revise`, `canvas.look`, `canvas.fill` and `crtalo.export` accept group names as ids.
- `canvas.revise` also duplicates, groups, flips and matches objects; locked ones accept only `unlock`.
- Results carry measured bounds, coverage and warnings. Act on them; `canvas.finish` repeats every one still true.
- Coverage is the larger of the drawing's share of the page width and of its height. Under 55%, scale it about its centre: `canvas.revise({scale: [{ids: ['…'], by: 1.3}]})`. The centre of the ids is the default.
- `await crtalo.ask({question, crops})` pauses a run on either engine; `script {resume: run, answer}` continues it. See `crtalo://skill/scripting.md`.
- A program that fails changes nothing for that function, and the error lists every problem at once with its path. Earlier functions in the same program may have been kept: check `kept` or `rolled_back` in the answer.
- Change what is wrong with `canvas.revise`; do not draw over it. `style` sets `font`, `font_size`, `align`, `text_color`, `corner_radius`, `route`, `dash` and `fill_angle`.
- Every `canvas.look` returns a picture or an error. `crop` is `[x, y, w, h]`, `'drawing'`, `"page"`, `'all'`, an id or a group. Content crops include painted ink, rotated objects and labels.
- `crtalo.export` with `format: 'png'`, `'svg'` or `'pdf'` crops to the drawing with a margin. For a tour, number the chapters with `canvas.scenes` and export with `camera: 'scenes'`. Use `crop: "page"` for the whole page. It returns the file's path. Video replays the drawing, not a screen recording; `show_tip` widens the crop for the pen.

## Annotating

Leave the picture alone. Circle or arrow the exact spot, keep marks off what they explain, write short notes beside it, and use one contrasting colour. Marks and `canvas.pins` attach to what is under them and move with it.

## Diagrams

Use `canvas.shapes` with bound `arrows` (`from` and `to` take ids). Read left to right or top to bottom, keep equal gaps of 60–120 units, one idea per box, short labels. Colour by meaning, with at most four hues.

For swimlanes use separate `lane` shapes with `orientation: 'horizontal'` (rows, flow left to right) or `'vertical'` (columns, flow top to bottom). Give them names with `label`, place them behind their contents, and set each content shape's `parent` to the lane id. A lane can be resized or moved; `canvas.revise` moves its children too. Connect shapes across lanes directly; do not parent the connecting arrow to either lane. To change membership, use `canvas.diagram({parents: [{id: 'node', lane: 'lane_id'}]})`; use `lane: null` to detach.

For a database use `kind: 'database'`; for an ERD use `kind: 'erd_table'` with `label` and `fields` (`id`, `name`, `type`, `key`: `PK` or `FK`). Bind arrow ends with `{id: 'table_id', field: 'field_id'}`. Cardinalities: `'0..1'`, `'1'`, `'0..*'`, `'1..*'` (legacy `'one'` and `'many'` also work). Mermaid ER import preserves optionality. Edit fields with `canvas.diagram({tables: [{id: 'table_id', title: '...', fields: [...]}]})`. In full state, `table.rows[0][0]` is the title; later rows are `[name, type, key]`, with ids in `row_ids`. Retain ids so relationships follow; referenced fields cannot be removed until detached.

`canvas.tidy` is the deterministic Region Tidy (not AI Tidy): exact `ids` or a `region` `[x, y, w, h]`; it grids, levels, spaces and straightens, skips locked and rotated elements, never moves a lane or frame on its own, keeps parents, field ids and bindings, and an empty region changes nothing. Use `canvas.layout_align` to choose a row, column or gap yourself. Move a lane with its children, not both in one `canvas.layout_align` call; selection-only Tidy changes selected elements only.

## Charts

`canvas.place` takes `chart` as source text or an object (bar, line, area, pie, donut, scatter, plot), and `canvas.chart_edit` edits it. `canvas.callouts`, arrows and `canvas.pins` take a data point with `on` the chart and `mark` the id. See `charts.md`.

Configure slide intros with `canvas.scenes({slides: {intro, intro_duration, intro_speed, intro_pencil}})`. They default off; the transient animation precedes the full `show_for` hold.
