# Charts

A chart is one editable element whose source text holds its data and look. It is laid out and drawn as ordinary elements when shown, so arrows, callouts and pins pointing at its data points stay exact. Copy from `examples/sales-chart.json`.

## Placing a chart

Use `canvas.place` with `chart` set to either source text or a JavaScript object. `at` is the top-left corner, `box` is `[w, h]` (default `[640, 420]`; one number is the width and keeps that shape), and `element_id` names the chart so later calls can edit or annotate it.

Supported chart types: `bar`, `line`, `area`, `pie`, `donut`, `scatter`, and `plot` (mathematical functions and plotted points).

You can also import Mermaid `pie` and `xychart-beta` / `xychart` diagrams through `canvas.place` with `mermaid`: Crtalo turns them into native chart elements.

### Object form

`canvas.place` accepts an object under `chart` (or the same object encoded as a string) and converts it to checked source text. `canvas.chart_edit` takes the same object as its whole `source`:

```js
canvas.place({
  chart: {
    type: 'bar',
    title: 'Sales by quarter',
    subtitle: 'USD thousands',
    y: { title: 'Sales', min: 0 },
    y2: { title: 'Margin %', min: 0, max: 50 },
    categories: ['Q1', 'Q2', 'Q3', 'Q4'],
    series: [
      { name: '2025', values: [120, 135, 128, 150] },
      { name: '2026', values: [140, 160, 171, 190], colour: '#1971c2' },
      { name: 'Margin', values: [24, 28, 31, 34], trace: 'line', dash: 'dashed', axis: 'right', colour: '#e03131' },
    ],
    labels: 'values',
    legend: 'bottom',
    grid: true,
  },
  at: [80, 80],
  box: [680, 440],
  element_id: 'sales',
});
```

Object fields:

- `type`: `bar`, `line`, `area`, `pie`, `donut`, `scatter`, or `plot`.
- `title`, `subtitle`: single-line strings.
- `x`, `y`, `y2`: axis objects with any of `title`, `min`, `max`, `log` (boolean), `format` (such as `0.0` or `#,##0`), and for a `plot`'s x axis `from`, `to`, `step`.
- `categories`: array of category labels (numeric strings or numbers for `scatter`).
- `series`: array of `{name, values, colour, dash, fill, trace, axis, hidden}`. `values` holds numbers or `null` for empty cells; `fill` is `solid`, `hatch` or `marker`; `trace` is `line`, `bar` or `area` (for combo charts); `dash` is `solid`, `dashed` or `dotted`; `axis` is `left` or `right`.
- `stack`: `true` or `"stacked"`, or `"100"`, `"percent"` or `100`.
- `horizontal`, `grid`, `smooth`, `markers`: booleans.
- `legend`: `top`, `right`, `bottom` or `none` (omitted means automatic).
- `labels`: `values`, `percent` or `none`.
- `donut`: inner hole share from `0` to `0.9` (default `0.5` for `donut`).
- `palette`: array of `#rrggbb` colours.
- `replay`: `grow`, `pen` or `none`.
- `look`: `clean` or `hand`.
- `data_from`: id of an ordinary table in the drawing (cannot be combined with `categories` or `series`).
- For `plot`: `functions` (`[{expr, colour, dash, label}]`) and `points` (`[{x, y, colour, label}]`).

### Source text form

The first line is `chart <type>`, followed by one header option per line, and at most one `data` CSV block (or `fn` and `point` lines for `plot`). Pass it as a string to `canvas.place({chart: '…'})`:

```js
canvas.place({ chart: 'chart bar\ntitle Sales by quarter\ny Sales min 0\nlabels values\nseries Target #e03131 line dashed axis right\ndata\nQuarter,2026,Target\nQ1,140,130\nQ2,160,150', at: [80, 80], element_id: 'sales' });
```

Plot example:

```text
chart plot
title Sine and parabola
x x from -6.28 to 6.28 step pi/2
grid
fn sin(x) #1971c2 sin
fn 0.25*x^2 - 1 #e03131 dashed parabola
point 0 0 Origin
```

Header words: `title`, `subtitle`, `x`, `y`, `y2`, `stack` (`stack` or `stack 100`), `horizontal`, `legend` (`top|right|bottom|none`), `labels` (`values|percent|none`), `palette #hex ...`, `grid`, `smooth`, `markers`, `donut <0..0.9>`, `replay <grow|pen|none>`, `look <clean|hand>`, `data_from <table_id>`, `series "<name>" [#hex] [solid|hatch|marker] [line|bar|area] [dashed|dotted] [axis right|left] [hidden]`, `fn <expr> [#hex] [dashed|dotted] [label]`, `point <x> <y> [#hex] [label]`. Quote an axis title if it contains an axis setting word (`min`, `max`, `log`, `format`, `from`, `to`, `step`).

## Editing a chart in place: chart_edit

`canvas.chart_edit` changes a chart's type, data, series styles and options without replacing its id, box or attached callouts, arrows and pins. Pass either `ops` (up to 100 steps applied atomically) or `source` (the whole new source). Name the chart with `element_id`:

```js
canvas.chart_edit({ element_id: 'sales', ops: [
  { op: 'set_value', series: '2026', category: 'Q2', value: 150 },
  { op: 'set_option', key: 'legend', value: 'bottom' },
] });
```

- `set_type`: `type` (`bar`, `line`, `area`, `pie`, `donut`, `scatter`, `plot`).
- `set_value`: `series`, `category`, `value` (number or `null`).
- `add_category` / `remove_category`: `category`, plus `values` on add.
- `add_series` / `set_series` / `remove_series`: `name`, plus `values` and `colour` on add, or `colour`, `fill`, `trace`, `dash`, `axis` and `hidden` on set.
- `set_option`: `key` and `value` (`title`, `subtitle`, `x_title`, `y_title`, `y2_title`, `x_min`, `x_max`, `y_min`, `y_max`, `y2_min`, `y2_max`, `x_from`, `x_to`, `x_step`, `x_format`, `y_format`, `y2_format`, `x_log`, `y_log`, `y2_log`, `stack`, `horizontal`, `legend`, `labels`, `palette`, `grid`, `smooth`, `markers`, `donut`, `replay`, `look`). Send `""` or `null` to clear a text or bound option.
- `set_data`: `csv` (whole data block).

## Live table link (data_from)

A chart with `data_from <table_id>` reads its rows live from an ordinary table in the drawing (not an ERD table). Edit the table's cells with `canvas.edit_content` and the chart updates automatically. Data-editing steps in `canvas.chart_edit` are refused on a linked chart, and edits or deletions that would break the linked chart or drop an anchored data point are refused.

After a `canvas.chart_edit` or a linked-table edit, verify only what should have moved: `canvas.look({highlight_changed: true})` outlines every element that differs from the document the run started from, and `canvas.look({before: 'base', compare: 'diff'})` (or `'overlay'`) shows the change itself with a changed-pixel share. A callout or pin bound to a data point follows it, so its new landing spot is what the diff should show — and nothing else. Run `canvas.inspect` before finishing, as for any drawing; see `quality-review.md`.

## Data points as marks

Each data point of a chart has an id (spaces, `/` and `#` inside names become `-`):

- Single-series bar, line, area, pie or donut: `<category>` (for example `Q2`).
- Multi-series bar, line or area: `<series>/<category>` (for example `2026/Q2`).
- Scatter: `#1`, `#2`, … (single series) or `<series>/#1` (multiple series).
- Plot: function curves are `fn1`, `fn2`, …; points are their label (or `p1`, `p2`, … when unlabelled).

Put the chart id in `on` and the point id in `mark` (read exact ids with `canvas.state({ids: ['sales']})`):

```js
canvas.callouts({ callouts: [{ on: 'sales', mark: '2026/Q4', note: 'Best quarter' }] });
canvas.shapes({ arrows: [{ id: 'a', from: 'note', to: { id: 'sales', mark: '2026/Q4' } }] });
canvas.pins({ pins: [{ on: 'sales', mark: '2026/Q2', note: 'Launch' }] });
```

Rules:

- A mark must be shown. A point drawn outside the chart's box is not shown, and an id the chart does not have is refused. The error lists the chart's data points, up to 20, and says how many more there are.
- A callout, arrow or pin follows its data: when a value changes, it meets the new bar top or vertex. A pin placed with `mark` keeps that mark as its own anchor, the same as an arrow's bound end.
- Moving a bound pin (dragging it in the app, or `canvas.revise`'s `move`) frees it from the mark, drawn from wherever it was; moving the chart instead leaves the pin bound and following.
- Removing a data point that an arrow, callout or pin sits on is refused: move or remove the mark's attachment first.
- A chart linked to a table (`data_from`) reads the table's rows first. If the link is broken, the error says why, rather than reporting missing points.
- `canvas.state({detail: 'full'})` (or `ids: ['sales']`) includes `chart_summary` on each chart element inside `full_elements[]`, with the first 200 data point ids in `datums`, `datum_count` for the total, and `datums_truncated` when partial.

## Replay

A chart replays by its `replay` word in the source, or else by its look:

| Mode | Default when | What the viewer sees |
|---|---|---|
| `grow` | the element has no hand or a `clean` one | The axes draw, then the data grows out of them, then the labels are written. A bar rises from zero (up or right when positive, down or left when negative). Lines and areas are traced, and slices sweep. |
| `pen` | a `sketch`, `careful`, `loose` or `mine` hand | Each part is drawn in turn by the ink engine, as a person would at a whiteboard. The pen follows the edges it draws. |
| `none` | asked for | The chart pops in whole. |

Set the mode with `replay pen` in the source, or with `canvas.chart_edit` `set_option` `replay`.

Upgrade note: a chart with no `look` word follows its element's hand. A sketch-hand chart is therefore drawn by the hand and replays with the pen. To keep it clean and growing, add `look clean` to its source (or place it with `hand: 'clean'`).
