# Charts: bar, line, pie, plots and more

Proposal, 2026-12-05. Based on `main` at `483bc89`, built on branch `feat/charts`.

**Decisions (2026-12-05):**

1. "Normal graph" is an XY function plot (`chart plot`).
2. A chart made from a table stays **live-linked** to it: `data_from <table id>` in the source (§5.4).
3. Charts support **both looks**: `look clean` (default for inserted charts) or `look hand` (follows the
   element's `hand`), switchable in the chart bar and by MCP.
4. The `timeline_edit` schema bug in §6 was fixed separately on `main` (c5e9225); it is not part of this work.

## 1. The decision

Add one new element kind, `chart`, built **exactly like the timeline**:

- The document stores only the **source text**: `Element.chart: Option<ChartData { text }>`.
- `chart::parse(text)` gives a model, `chart::layout(model, w, h)` places it, and
  `chart::expand(e, reveal) -> Vec<Element>` turns it into **ordinary elements** (rects, ellipses,
  freehand paths, lines, text).
- Render (`render/mod.rs`), SVG/PDF export (`export/mod.rs`), `look`, and replay draw those
  children with their existing code. The timeline already works this way
  (`timeline::expand`, `render/mod.rs:505`, `export/mod.rs:889`).

Why this and not a picture or a separate renderer:

| Option | Verdict |
|---|---|
| Render charts to an image (Mermaid-style picture) | No. Not editable, no hand styles, no replay, blurry when zoomed. |
| Import as many loose shapes (like a Mermaid flowchart) | No. Editing a value would mean moving 40 shapes. Resizing breaks the chart. |
| **One element, source text, expanded on draw** | **Yes.** One undo step per edit, resize relays out, every hand/brush/theme works, export and replay come for free. This is proven by the timeline. |

A nice result is that a chart drawn with `hand: sketch` and `fill_style: hatch` becomes a
hand-drawn chart (xkcd style), because its bars are ordinary rects drawn by the ink engine.

## 2. Chart types

| Type | `chart` word | Data | Phase |
|---|---|---|---|
| Bar / column, grouped or stacked, vertical or horizontal | `bar` | category + 1..n series | 1 |
| Line, multi-series, optional markers, step, smooth | `line` | category or numeric x + series | 1 |
| Area, stacked or 100% | `area` | as line | 1 |
| Pie and donut | `pie`, `donut` | label + value | 1 |
| Scatter / bubble | `scatter` | x, y, optional size, series, label | 1 |
| **XY plot ("normal graph")**: axes through the origin, functions `y = f(x)`, points, lines | `plot` | `fn` and `point` lines | 2 |
| Combo (bars + line, second y axis) | `bar` with `series … line axis right` | as bar | 2 |
| Histogram, waterfall, funnel, radar, heatmap, gauge | own words | own blocks | 3 |

"Normal graph" is read here as a maths-style XY plot (axes, gridlines, function curves, points).
Network graphs already exist as Mermaid flowcharts. A normal-distribution curve is then just
`fn exp(-x^2/2)/sqrt(2*pi)`. If you meant something else, this is the row to change.

## 3. Source format

One small, line-based format, like the timeline. The header holds options; the `data` block is
plain CSV, so a dropped CSV file, a pasted spreadsheet range and the table grid all map one-to-one.

```text
chart bar
title Revenue by quarter
x Quarter
y Revenue (k€) min 0 format 0k
stack
legend bottom
labels values
series 2026 #1971c2 hatch
series Target #e03131 line dashed axis right
data
Quarter,2025,2026,Target
Q1,120,140,130
Q2,135,160,150
Q3,128,171,165
Q4,150,190,180
```

```text
chart pie
title Traffic sources
donut 0.55
labels percent
data
Source,Visits
Search,4200
Direct,2100
Social,900
```

```text
chart plot
title Two functions
x x from -6.28 to 6.28 step pi/2
y y from -2 to 2
grid
fn sin(x) #1971c2 sin
fn 0.25*x^2 - 1 #e03131 dashed
point 0 0 Origin
point 1.57 1 Peak
```

Rules:

- **Header words**: `title`, `subtitle`, `x`/`y`/`y2` (title, `min`, `max`, `log`, `format`,
  `from … to … step`), `stack` / `stack 100`, `horizontal`, `legend top|right|bottom|none`,
  `labels values|percent|none`, `palette #… #…`, `grid`, `smooth`, `markers`, `donut <hole>`,
  `replay grow|pen|none`.
- **`series <name> …`** overrides one column by its header name: colour, `solid|hatch|marker`
  fill, `line|bar|area`, `dashed|dotted`, `axis right`, `hidden`.
- **`data`** starts the CSV. The first row is the header; the first column is the category
  (or x). Quoting follows the existing `import/table.rs` parser, which is reused, not copied.
- **`fn <expr>`** (plot only) uses a small safe evaluator (`chart/expr.rs`): numbers, `x`, `pi`,
  `e`, `+ - * / ^`, parentheses, `sin cos tan asin acos atan exp ln log sqrt abs floor ceil min max`.
  No variables or loops. It is sampled at a fixed number of points per element width, and
  undefined points break the curve.
- **Data-point ids** are stable for marks, callouts and arrows: `<category>` for one series,
  `<series>/<category>` otherwise, a slugged label for pie slices, `#<row>` for scatter rows without
  a label column, and `fn1`, `fn2` and point labels for plots.
- **Errors** name the line, as `timeline::parse` does. A chart that does not parse draws an
  error card in its box (the timeline's `error_parts`) and keeps its source.

Limits: 100,000 characters (checked in `scene.rs` validation, as for timelines), then 50 series,
2,000 categories, 20,000 data cells, 20 functions, 512 samples per function. The parser enforces
the count limits, so a chart over them keeps its source and shows the error card, as any other
parse error does.

## 4. Code layout

| File | What |
|---|---|
| `src/chart/mod.rs` | `ChartModel`, `parse`, `EXAMPLE` per type, `expand`, `marks`, `final_mark_point`, `hit` |
| `src/chart/layout.rs` | Scales, "nice" ticks (1-2-5), number formats, legend and label placement, collision avoidance (reuse the timeline's name-clash approach) |
| `src/chart/draw.rs` | Per-type drawing into ordinary elements, honouring `reveal` |
| `src/chart/expr.rs` | Expression parser and evaluator for `plot` |
| `src/chart_source.rs` | The edit engine (`Op` list), shared by the UI and MCP, like `timeline_source.rs` |
| `src/import/chart.rs` | CSV/TSV/JSON rows → chart source, type guess; Mermaid `pie` and `xychart-beta` → chart |
| `src/scene.rs` | `ChartData { text, #[serde(skip)] reveal: Option<f32> }`, `Element::new("chart")` default size and example, validation |
| `src/render/mod.rs`, `src/export/mod.rs` | One `"chart"` arm each that draws `chart::expand` children (copy the timeline arms) |
| `src/geometry.rs` | Charts ignore rotation (as timelines do); bounds = box |
| `src/replay.rs` | `chart_parts` (§7) |
| `src/app/chart.rs`, `src/view/chart_panel.rs` | Editor state and panel (§5) |
| `src/canvas_api/chart_edit.rs`, `schema.rs`, `place.rs`, `state.rs` | MCP (§6) |
| `src/canvas_api/guide.md`, `skills/opendraw/*` | Teach models the format with two short examples |

Memoize `parse` + `layout` on `(text hash, w, h, theme)`, as the render memo already does per element.

## 5. Drop and edit

### Getting a chart onto the canvas

| Path | Behaviour |
|---|---|
| **Toolbar → Insert → Chart** | Inserts a bar chart with `EXAMPLE`, selects it and opens the editor (same as `insert_timeline`, `app/edit.rs:177`). |
| **Drop a `.csv`/`.tsv`/`.json`/`.xlsx`\* file** | Today `paste.rs:482` makes a table. Keep that default, but show the **paste chooser** beside it with *Table · Bar · Line · Pie · Scatter*. One click swaps the reading in place as one undo step. |
| **Paste CSV / spreadsheet cells** | `import/detect.rs` already finds `Format::Table`. When at least one column is numeric, add `Format::Chart` as a second reading in the chooser, with the type guessed (§5.3). |
| **Paste Mermaid `pie` / `xychart-beta`** | Today these are `Kind::Other`. Convert them to a native chart element instead. |
| **Selected table → "Chart this"** | Makes a chart from the table's rows beside it. It is a copy in phase 1 (see open question 2). |
| **MCP `place {chart: …}`** | §6. |

\* `.xlsx` only in phase 3, first sheet, values only (needs a crate such as `calamine`).

### Type guess (`import/chart.rs`)

- 2 columns, text + positive numbers, ≤ 8 rows → `pie`.
- First column dates or ordered numbers → `line`.
- Two numeric columns and no text column → `scatter`.
- Otherwise → `bar`. Stacked when the header row says "share" or "%" and rows sum to about 100.

The guess is only the first reading; the chooser offers the rest.

### Editing details

When one chart is selected, a **chart bar** appears above it (as `view/timeline_panel.rs::bar`
does), with a type switcher and buttons for *Data*, *Series*, *Axes & labels* and *Source*.

| Editor | Does |
|---|---|
| **Type switcher** | bar ↔ line ↔ area ↔ pie ↔ scatter. It changes the `chart` word only, so data and series styles survive. Types that cannot show the data (pie with 3 series) show which series they use. |
| **Data grid** | Spreadsheet-style grid of the `data` block: edit cells, add or remove rows and columns, paste a range, Tab/Enter to move. Built on the same row and cell operations as `content::edit_table`. |
| **Series panel** | Per column: name, colour (document palette), fill style solid/hatch/marker, mark type bar/line/area, dash, right axis, hide. |
| **Axes & labels** | Title, subtitle, axis titles, min/max/log, number format, legend position, value labels, gridlines, stack mode, donut hole. |
| **Source** | The whole text in the existing source editor (`Modal::Text`). Invalid source keeps the editor open with the parse error, as for timelines (`app/edit.rs:299`). |

**On the canvas:**

- Hovering a bar, slice or point shows its id and value. Clicking it sub-selects it, and the data
  grid scrolls to its cell. `chart::hit(e, world) -> Option<DatumId>` comes from the same layout.
- Double-clicking the title or an axis title opens an inline text box over it on the canvas; Enter
  saves through the source as one undo step, Escape cancels. Double-clicking a legend entry opens
  that series in the series panel.
- *Phase 3:* drag a bar's top or a line point vertically to change its value. Values snap to the
  axis tick step, and Shift turns snapping off. One drag is one undo step.
- Resizing the element relays out (ticks, label rotation, legend wrap). Nothing is stretched.
- Style panel: `hand`, `stroke_width`, font and text colour apply to the whole chart. Fill
  colours come from the palette and series lines.

Every edit goes through `chart_source::apply(text, &[Op])`. It returns new text only when every step
parses, so a refused edit leaves the source and the undo history alone (the same contract as
`timeline_source` and `content.rs`).

### 5.4 Live link to a table

- A chart whose source has `data_from <table id>` (instead of a `data` block) reads its rows from that
  ordinary table at draw time: row 0 is the header, the first column the category. ERD tables are refused.
- Editing the table (cells, rows, `edit_content`) redraws the chart: the chart's render memo hashes the
  linked table's rows.
- The data grid edits the **table** when the chart is linked (one undo step), and says so ("Linked to table t3").
- **Unlink** copies the current rows into a `data` block. Deleting the table unlinks the chart first, in the
  same undo step, so the chart keeps its last data. Copy/paste or duplicate of only the chart unlinks the copy.
- Replay, export and `look` resolve the link the same way; `get_state` reports `data_from`.
- "Chart this" on a table creates a linked chart; the MCP JSON form accepts `"data_from":"t3"`.

### 5.5 Look: clean or hand

- `look clean` draws crisp shapes with solid fills regardless of the element's hand.
- `look hand` (the default when the chart's element `hand` is not clean) passes the element's hand, brush and
  fill style to every expanded child, so bars can be hatched or marker-filled and lines wobble.
- Replay defaults follow the look: `clean` → `grow`, `hand` → `pen` (§7), unless `replay` says otherwise.

## 6. MCP

### Placing

`place` gains `chart`, which accepts **either** source text **or** a JSON object that is converted
to source text before storing:

```json
{"chart":"chart bar\ntitle Sales\ndata\nMonth,Sales\nJan,10\nFeb,14","at":[80,80],"box":[640,400]}
```

```json
{"chart":{"type":"line","title":"Latency","x":{"title":"Day"},"y":{"title":"ms","min":0},
  "categories":["Mon","Tue","Wed"],
  "series":[{"name":"p50","values":[12,14,11]},{"name":"p99","values":[80,95,70],"colour":"#e03131","dash":"dashed"}]},
 "at":[80,80]}
```

Models write JSON reliably. The document keeps one format (text), so the source editor, the
diffs and the UI all agree.

### Editing: `chart_edit`

```json
{"element_id":"c1","ops":[
  {"op":"set_type","type":"line"},
  {"op":"set_value","series":"2026","category":"Q3","value":175},
  {"op":"add_category","category":"Q5","values":[160,200,190]},
  {"op":"add_series","name":"2027","values":[150,170,180,200],"colour":"#2f9e44"},
  {"op":"set_series","name":"Target","dash":"dotted"},
  {"op":"remove_series","name":"2025"},
  {"op":"set_option","key":"stack","value":"100"},
  {"op":"set_data","csv":"Quarter,A,B\nQ1,1,2"}
]}
```

…or `{"element_id":"c1","source":"…"}` to replace the whole source. As with `timeline_edit`, steps
run in order and a failing step changes nothing. The element keeps its id, box, style, group and
the arrows bound to its data points. A step that would remove a datum with an arrow bound to it is
refused and names the arrow (`timeline::attached_arrow`). `set_data` refuses a linked chart: edit
the table, or replace the source to unlink it. Text values (title, labels, series names) may not hold a
line break or control character; the error names the key.

> The `timeline_edit` headless schema conflict noted in the first draft is fixed on `main` (c5e9225). `chart_edit` follows the same convention: the drawing is `id`, the chart is `element_id`.

### Reading

- `get_state` (full) returns, for a chart, the parsed summary next to the source: type, categories,
  series with min/max and values (capped), axis ranges, and datum ids. This saves the model from
  parsing CSV to answer "what is Q3?".
- `look` needs nothing new.

### Annotating data

- Generalise `Anchor::Mark(String)` so that it also resolves on charts: `chart::final_mark_point`
  beside `timeline::final_mark_point` in `geometry.rs:430` and `callouts.rs:390`.
- Then these work without new tools:
  `callouts {on:"c1", mark:"2026/Q3", note:"Record quarter"}`, `pins {on:"c1", mark:"2026/Q3"}`, and
  `shapes` arrows `{to:{id:"c1", mark:"Search"}}`. `pins` take a `mark` field, checked the same way as callouts.
- The callout, arrow and pin all move with the data: if Q3 changes from 171 to 210, the arrow follows
  the bar top, and a pin placed with `mark` keeps that mark as its own anchor (`geometry::resolved_pin`),
  resolved at draw time the same way an arrow's bound end is. Dragging a pin onto a mark in the app
  binds it the same way. Moving a bound pin on purpose (dragging it in the app, or `revise`'s `move`
  naming the pin itself) frees it from the mark (`geometry::detach_pin`), drawn from where it was;
  moving the pin's host instead (the chart or timeline, carrying the pin along as its descendant)
  leaves the binding and the pin keeps following. Removing a milestone or data point a pin sits on is
  refused the same as for an arrow's bound end, naming the pin (`timeline::attached_to`). Refused
  marks: an unknown id, a hidden one, or `pins` without `on`.

### Tool description

Update the `place` description:
"…timeline (…); chart (bar, line, area, pie, donut, scatter, plot; source text or JSON; replays
growing)."

## 7. Replay

Charts get their own choreography, chosen by the source's `replay` word. The default depends on the hand:

| Mode | Default when | What the viewer sees |
|---|---|---|
| `grow` | `hand: clean` | Presentation style: the axes and gridlines draw, then the data animates in, then labels are written and the legend appears. |
| `pen` | sketch, careful, loose, mine | Drawn like a person at a whiteboard: each expanded child is traced by the ink engine in a fixed order (axes → ticks → bar outlines → hatch fills → labels). This reuses `element_parts` unchanged. |
| `none` | requested | Pops in whole, like a card. |

### `grow`, per type

| Type | Animation (the pen tip follows the growing edge) |
|---|---|
| bar | Bars rise from the baseline, staggered by category (left to right) and then by series, with an ease-out. Stacked segments rise in stack order. Value labels are written when their bar finishes. |
| line / area | Each series is traced left to right. Markers pop as the head passes them, and the area fill follows the head beneath the line. Series run one after another. |
| pie / donut | Slices sweep clockwise from 12 o'clock, one at a time. A percent label is written when its slice closes. |
| scatter | Points pop in x order (or row order), in about 1.5 s whatever the count. |
| plot | Axes and grid first, then each function is traced as a pen stroke along its samples, then the points pop. |

### Implementation (mirrors the timeline clock)

- `ChartData.reveal: Option<f32>` (0..1) is `#[serde(skip)]`. It is set only by replay, like
  `TimelineData.until`.
- `chart::expand(e, Some(p))` draws the state at progress `p`. The layout is always the final one,
  so nothing moves during the replay (the same promise the timeline makes).
- `replay.rs` gets `chart_parts(e, i)`: one or more `clock`-style parts whose **samples follow the
  growing edge** (bar tops, the line head, the slice rim, the function curve). The existing pose →
  nib logic then puts the pen tip on the thing being drawn, and the existing test
  `assert_nib_on_every_frame` covers it.
- `ReplayPlan::moment` sets `reveal` from the pose, just as `with_until` does for timelines
  (`replay.rs:1403`). An unparsable chart has no parts and is shown whole.
- Duration: 0.6 s for the axes, plus 0.25 s per category (capped at 4 s for the data), plus label
  writing at the usual pace. It is deterministic, and it runs in the same time for the window
  replay bar, `export mp4/gif` and MCP `export`.
- `pen` mode simply skips `chart_parts` and lets `plan()` replay `expand(e, None)` children in
  order, tagged with the chart's id so `--only` filtering still works (`tag_source`).

Later: replaying a *data change* (revision A → B bars morph) for presentations; reveal on slide
entry in presentation mode.

## 8. Tests

| Area | Tests |
|---|---|
| Parse | Every header word; line numbers in errors; CSV quoting; limits; the expression evaluator (precedence, domain errors, no hangs). |
| Layout | Nice ticks (0–173 → 0, 50 … 200), negative values, log axes, horizontal bars, label collision, legend wrap, tiny boxes. |
| Render / export | Golden PNGs per type × clean/sketch × light/dark (`tests/golden_render.rs`, opt-in). SVG and PDF contain the text labels as text. |
| Edit engine | Each op, refused steps leave the text unchanged, ids survive type switches, an arrow-bound datum cannot be removed. |
| App | Insert → editor opens; drop CSV → table, then the chooser turns it into a chart in one undo; a grid edit is one undo; the type switch keeps the series styles; a resize relays out. |
| MCP | `place` with text and with JSON; `chart_edit` ops/source; `get_state` summary; callout on `mark`; schema has no duplicate `required` (covers the `timeline_edit` bug). |
| Replay | Absent before its clock and whole at the end; `reveal` only grows; each moment is deterministic; the nib is on the growing edge; `pen` mode equals the ordinary element replay; mp4 decodes. |

## 9. Phases

1. **Element and rendering**: `ChartData`, parse, layout, bar/line/area/pie/donut/scatter in
   clean and hand styles, render and export, `place {chart}` (text and JSON), `chart_edit source`,
   and the `get_state` summary.
2. **Drop and edit**: the chart bar, data grid, series panel and axes panel, CSV drop/paste chooser
   readings, "Chart this" from a table, Mermaid `pie`/`xychart` import, `chart_edit ops`, and
   `plot` with functions.
3. **Replay and annotation**: `grow` and `pen` replay, marks on data points (callouts, pins, arrows).
4. **More**: combo/second axis, histogram, waterfall, funnel, radar, heatmap, drag-to-edit values,
   `.xlsx` drop, and the optional live table link.

**Phase 2 status.** Done: the chart bar, the Data, Series and Axes panels, the CSV drop and paste
readings, "Chart this", Mermaid `pie` and `xychart` import, `chart_edit ops`, and `plot`. A table edit that
would stop a linked chart reading is refused (in the app and over MCP), and a repair that makes it read
again goes through. Deleting a table is refused when its linked chart could not keep the rows, in the
app, over MCP patches and in `revise`.
The data grid builds 200 rows at a time, with a button for the next page. Tab/Shift+Tab/Enter move the
open cell and Escape cancels it; pasting a tab- or comma-separated range fills cells from the open one
rightwards and downwards, growing rows and series (or a linked table) as needed, as one undo step. A
double-click on a legend entry opens that series in the Series panel, and a pie or donut with more than
one series names the series it uses. The title and each axis title open an inline text box on a
double-click, saving through the source as one undo step; Escape cancels. The donut hole has a control
in the Axes panel.

Not done yet, to follow up: a click on a mark selecting it and scrolling the grid to its cell; dropping a
`.json` file (only `.csv` and `.tsv` are read as tables).

## 10. Open questions

Resolved; see the decisions at the top.
