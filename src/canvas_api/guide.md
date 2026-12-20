# Drawing with Crtalo

Coordinates are world units (x right, y down); the page is usually 1200 × 800. Strokes are world coordinates; boxes are measured for you.

**Style first.** Read `crtalo.style()` before the first run. Style wins over this guide; the request wins over both.

The crtalo skill (`crtalo://skill/SKILL.md`) has the full workflow and examples; `crtalo://skill/functions.md` lists every function with arguments and a runnable example. Every change is a `script` program: `canvas.<tool>(args)` calls (same arguments minus `id`/`revision`); opening/exporting/lists are `crtalo.<name>(args)` with no drawing.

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

- Draw the whole silhouette first as one or two long curved strokes (`d` with C/Q), before inner lines (ears, eye, limbs, folds — each its own stroke). Curled shapes (cat, fish, tail) read only with a continuous outline.
- With `points`, give one every 15–30 units where the line bends. Straight lines only where the thing is straight — even spacing reads as a machine.

## Strokes

- One stroke is one pull of the pen. An outline is several strokes that meet end to start, not one endless loop.
- A stroke has `d` or `points`, never both.
- Vary `size`: 4–6 for the silhouette, 2–3 for inner lines, 1–1.5 for texture.
- Brushes: `ink` (lines, bold outlines), `pencil`, `marker`, `highlighter`. Never send retired `brush` values.
- Skill references: `composition.md`, `typography.md`, `layout.md`, `presentations.md`, `automation.md`, `quality-review.md`, `live-editing.md`, `performance.md`.
- Stamps: `canvas.place({stamp: 'name', box: 300, at: [x, y]})` puts a saved stamp down whole, only when asked; `canvas.stamps({})` lists them.
- Markdown: `canvas.place({markdown, at, box})` makes a card; `canvas.edit_content({edits: [...]})` changes existing cards and ordinary tables in place. ERD tables use `canvas.diagram`.

## Colour

Two ways to colour:

- **Stroke-level fill**: a closed stroke with `closed: true` and `fill: '#rrggbb'` — for one closed outline drawn now.
- **`canvas.fill`**: colours a region already drawn (a group, stroke ids or an SVG path) — for multi-stroke shapes or a finished outline.

`fill_style`: `marker` (default; streaky felt passes, deeper where they overlap), `hatch`, `solid` (only when flat is asked for), or `none`.

For a multi-stroke shape pass its group (`region: ['head']`) or all stroke ids. Strokes must meet end to start: a gap over 40 units fills nothing and the warning names the gap. Extend one stroke, or pass one closed/SVG path tracing the region; a path joins the group it lies in or matches, else a new group.

## Words

Write only what was asked for, and do not name parts nobody asked to have named.

## Working with the functions

- Give every object a `group` (`'tail'`). `canvas.revise`, `canvas.look`, `canvas.fill` and `crtalo.export` accept group names as ids.
- `canvas.revise` also duplicates, groups, flips and matches objects; locked ones accept only `unlock`.
- Results carry measured bounds, coverage and warnings; act on them (`canvas.finish` repeats those still true). Coverage is the larger share of page width/height; under 55% scale about its centre: `canvas.revise({scale: [{ids: ['…'], by: 1.3}]})`.
- `await crtalo.ask({question, crops})` pauses a run; `script {resume: run, answer}` continues it (see `scripting.md`). A failed function changes nothing and lists every problem with its path; earlier functions may be kept — check `kept`/`rolled_back`.
- Fix with `canvas.revise`, never draw over. `style` sets `font`, `font_size`, `align`, `text_color`, `corner_radius`, `route`, `dash`, `fill_angle`.
- Every `canvas.look` returns a picture or an error; `crop` is `[x, y, w, h]`, `'drawing'`, `"page"`, `'all'`, an id or group (content crops include ink, rotation and labels).
- `crtalo.export` `png`/`svg`/`pdf` crops to the drawing with a margin (`crop: "page"` = whole page; `camera: 'scenes'` for a scene tour via `canvas.scenes`). It returns the path. Video replays the drawing, not a screen recording; `show_tip` widens the crop for the pen. Narrated MP4/GIF: set scene `narration` and export `narration`/`subtitles`/`voice` (`crtalo.voices()` lists engines/voices). Headless draws editable art — `canvas.generate_image` is editor Ask AI only, and sharing a saved drawing is `crtalo.share.create({id})` in a service-level run (view-only default; `web: true` alone stays on loopback, and `web: true` + `tunnel: true` publishes through OpenTunnel — available by default, nothing exposed before that explicit opt-in).

## Annotating

Leave the picture alone: circle/arrow the exact spot, keep marks off what they explain, short notes beside it, one contrasting colour. Marks and `canvas.pins` attach below and move with it.

## Diagrams

Use `canvas.shapes` with bound `arrows` (`from` and `to` take ids). Read left to right or top to bottom, keep equal gaps of 60–120 units, one idea per box, short labels. Colour by meaning, with at most four hues.

For swimlanes use separate `lane` shapes with `orientation: 'horizontal'` (rows, flow left to right) or `'vertical'` (columns, flow top to bottom). Give them names with `label`, place them behind their contents, and set each content shape's `parent` to the lane id. A lane can be resized or moved; `canvas.revise` moves its children too. Connect across lanes directly (never parent the arrow to a lane). Membership: `canvas.diagram({parents: [{id: 'node', lane: 'lane_id'}]})`; `lane: null` detaches.

For a database use `kind: 'database'`; for an ERD `kind: 'erd_table'` with `label` and `fields` (`id`, `name`, `type`, `key` `PK`/`FK`). Bind ends with `{id, field}`; cardinalities `'0..1'`, `'1'`, `'0..*'`, `'1..*'` (legacy `'one'`/`'many'` work; Mermaid ER preserves optionality). Edit fields with `canvas.diagram({tables: [...]})` — in full state `table.rows[0][0]` is the title, later rows `[name, type, key]` with ids in `row_ids`. Retain ids so relationships follow; referenced fields cannot be removed until detached.

`canvas.tidy` is the deterministic Region Tidy (not AI Tidy): exact `ids` or a `region` `[x, y, w, h]`; it grids, levels, spaces and straightens, skips locked and rotated elements, never moves a lane or frame on its own, keeps parents, field ids and bindings, and an empty region changes nothing. Use `canvas.layout_align` for a row, column or gap. Move a lane with its children, not both in one align call; selection-only Tidy changes selected elements only.

Shape packs, UML, blocks and routing: `canvas.stencils({query})` searches 333 shapes in 10 packs; place `kind: 'shape', stencil: 'pack/id'` (ports bind with `{id, port}`). Native UML: `canvas.shapes` takes `kind: 'uml_class'` with `uml {...}`; a sequence is separate — `canvas.place({uml_sequence: text, at})` — edited with `canvas.uml_edit`/`sequence_edit`; use-case/state/activity use UML-pack stencils. `canvas.place({diagram: {lang: 'mermaid'|'d2', text}})` keeps one editable Mermaid/D2 block (edit with `canvas.diagram_edit`, print with `canvas.diagram_source`); a plain `mermaid` import is loose shapes. Elbow arrows: `smart_grid: true` (with `grid_step`, `clearance`, `pinned_segment`, `line_jump`) routes around boxes; `flow` animates particles in editor/presentation/replay/MP4/GIF only — stills and `canvas.look` never draw them.

## Charts

`canvas.place` takes `chart` as source text or an object (bar, line, area, pie, donut, scatter, plot), and `canvas.chart_edit` edits it. `canvas.callouts`, arrows and `canvas.pins` take a data point with `on` the chart and `mark` the id. See `charts.md`.

Slide intros: `canvas.scenes({slides: {intro, intro_duration, intro_speed, intro_pencil}})` (default off; the intro precedes the `show_for` hold).
