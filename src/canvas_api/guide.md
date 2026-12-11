# Drawing with Crtalo

Coordinates are world units: x grows right, y grows down. The page is usually 1200 × 800. Strokes are given in world coordinates; boxes are measured for you.

The crtalo skill (`crtalo://skill/SKILL.md`) has the full workflow, diagrams, architecture and worked examples.

## The order of work

In short: sketch, ink, colour, then shade and highlights.

1. **Plan** the pose and the big masses: where they sit, which way they face, which part is nearer. The drawing should span 60–90% of the page width or height.
2. **construct** (optional): a few light grey pencil ovals and axes (`#8d8f98`, `brush` `pencil`, `size` 2–2.6). They stay faintly visible under the ink, as real construction lines do.
3. **contour**: the silhouette first, big masses before small ones, far things before near things. Do not draw lines that a nearer part hides.
4. **look**, then fix proportions with `revise` while it is cheap.
5. **detail**: eyes, ears, folds, texture that follows the form.
6. **colour**: marker passes over each region, under its lines (see Colour below).
7. **shade**: one light source; a darker marker pass on the far side of each mass, and a loose pencil scribble for the cast shadow.
8. **highlights** (optional, stage `finish`): a few short white strokes (`#ffffff`, `brush` `brush`, `size` 2–3) on the lit side.
9. **look** again, fix the two or three worst things, `finish`.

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
- Brushes: `ink` lines, `pencil` construction and shading, `brush` bold outlines, `marker` colour areas, `highlighter` emphasis.
- Hands: pen strokes start `sketch`; shapes start `clean` (exact); `careful`/`loose` sit between; `mine` is the calibrated hand (Settings).
- Stamps: `stamps` lists the person's saved stamps by name; `place` with `{"stamp":"name","box":300,"at":[x,y]}` puts one down whole. Use one only when the person asks for it.
- Markdown: `place` with `markdown` makes a card; `edit_content` changes existing cards and ordinary tables in place. ERD uses `diagram`.

## Colour

Two ways to colour, and they do different things:

- **Stroke-level fill**: a closed stroke with `"closed":true` and `"fill":"#rrggbb"`. Use it when the shape is one closed outline you are drawing now.
- **The `fill` tool**: colours a region already drawn: a group, stroke ids, or an SVG path. Use it for shapes made of several strokes, or to colour a finished outline after the fact.

Choose the look with `fill_style`:
- `marker`, the default in a hand drawing: passes of felt marker, streaky and deeper where they overlap.
- `hatch` for pen hatching.
- `solid` only when a flat colour is asked for.
- `none` for no fill.

Fills lie under the ink, so outlines drawn earlier stay visible. Colour and shade stages are painted under the ink too.

To fill a shape made of several strokes, pass its group name (`"region":"head"`) or all its stroke ids. The strokes must meet end to start: a gap over 40 units means nothing is filled, and the warning names the strokes and the gap. Fix that by extending one stroke, or pass one closed path or an SVG path that traces the region. A path takes the group whose strokes it lies inside or matches; with none, it gets a new group, named in the result.

## Words

Write only what was asked for. Do not name the parts of a picture nobody asked to have named. Letter boxes include ascenders, descenders and the pen width.

## Working with the tools

- Give every object a `group` name ("tail", "left wing"). `revise`, `look`, `fill` and `export` accept group names wherever they take ids.
- `duplicate`, `group`, `flip` and `match` manage objects; locked ones accept only `unlock`.
- Results carry measured bounds, coverage and warnings. Act on the warnings. `finish` repeats every warning that is still true.
- Coverage is the larger of the drawing's share of the page width and of its height. Under 55%, scale it about its centre: `revise` with `{"scale":[{"ids":["…"],"by":1.3}]}`. The centre of the ids is the default.
- Wrong input changes nothing and lists every problem at once with its path.
- Change what is wrong with `revise`; do not draw over it. `style` sets `font`, `font_size`, `align`, `text_color`, `corner_radius`, `route`, `dash` and `fill_angle`.
- Every `look` returns a picture or an error. `crop` is `[x,y,w,h]`, `"drawing"`, `"page"`, `"all"`, an id or a group. Content crops include painted ink, rotated objects and labels.
- `export` png, svg or pdf crops to the drawing with a margin. For a tour, number the chapters with `scenes` and export with `camera: "scenes"`. Use `"crop":"page"` for the whole page. It returns the file's url and its local path. Video with `show_tip` uses a wider crop for the moving pen and shadow. Video replays the drawing (not a screen recording); `chrome` frames it, `ui_script` scripts it.

## Example

```json
{"stage":"contour","group":"head","color":"#3a241a","strokes":[
  {"d":"M610 300 C600 240 640 190 700 185 C760 182 800 215 806 262","size":5},
  {"d":"M806 262 C830 285 850 300 858 318 C840 338 800 342 770 336","size":4.5},
  {"d":"M640 205 C632 160 640 120 655 100 C678 122 690 152 694 184","size":4}]}
```

## Annotating

Leave the picture alone. Circle or arrow the exact spot, keep marks off what they explain, write short notes beside it, and use one contrasting colour. Marks and `pins` attach to what is under them and move with it.

## Diagrams

Use `shapes` with bound `arrows` (`from` and `to` take ids). Read left to right or top to bottom, keep equal gaps of 60–120 units, one idea per box, short labels. Colour by meaning, with at most four hues.

For swimlanes use separate `lane` shapes with `orientation` `horizontal` (rows, flow left to right) or `vertical` (columns, flow top to bottom). Give them names with `label`, place them behind their contents, and set each content shape's `parent` to the lane ID. A lane can be resized or moved; `revise` moves its children too. Connect shapes across lanes directly; do not parent the connecting arrow to either lane. To change membership, use `diagram` with `parents: [{"id":"node","lane":"lane_id"}]`; use `null` to detach.

For a database use `kind: "database"`. For an ERD use `kind: "erd_table"`, `label` for its spanning title, and `fields` with stable `id`, `name`, `type`, and `key` (e.g. `PK` or `FK`). Use an arrow end `{"id":"table_id","field":"field_id"}`. Set `head` or `tail` to `"0..1"`, `"1"`, `"0..*"`, or `"1..*"` (strings) for optionality; the legacy `"one"` and `"many"` keep their old marks. To change an existing connector without detaching it use `revise` `style` with `head` and/or `tail`. Mermaid ER import preserves optionality. To edit fields, get full state first, then use `diagram` with `tables: [{"id":"table_id","title":"...","fields":[...]}]`. In full state `table.rows[0][0]` is the title, and each later `rows[i]` is `[name,type,key]` with its ID in `row_ids[i]`. Retain IDs when editing or reordering: relationships follow them. Removing a referenced field is refused until the relationship is detached or deleted. New fields may omit an ID; get full state to read the generated ID.

`tidy` is the deterministic Region Tidy (not AI Tidy): exact `ids` or a `region` `[x,y,w,h]`; it grids, levels, spaces and straightens, skips locked and rotated elements, never moves a lane or frame on its own, keeps parents, field IDs and bindings, and an empty region changes nothing. Use `layout_align` to choose a row, column or gap yourself. Move a lane with its children, not both in one `layout_align` call; selection-only Tidy changes selected elements only.

## Charts

`place` takes `chart` as source text or a JSON object (bar, line, area, pie, donut, scatter, plot). Example: `{"chart":{"type":"bar","categories":["Q1","Q2"],"series":[{"name":"2026","values":[120,135]}]},"at":[80,80]}`. Edit with `chart_edit`. `callouts`, arrows and `pins` take a data point with `on` the chart and `mark` the id. A hand-styled chart replays with the pen unless it says `look clean`. See `charts.md`.

Presentation intros can be configured through `scenes` without adding camera scenes: `canvas.scenes({slides:{intro:true,intro_duration:3,intro_speed:2,intro_pencil:true}})`. The effective intro duration is the base duration divided by the speed multiplier, clamped to 0.35–12 seconds. Defaults are intro off, 3 seconds, 1× and visible pencil. The assigned slide elements animate transiently; auto-advance begins the full `show_for` hold only after the intro.
