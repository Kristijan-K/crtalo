# Charts

A chart is one element. Its source text holds the data and the look. It is laid out and drawn as ordinary elements when it is shown, so the arrows, callouts and pins that point at it stay exact. Make one with `place` (`chart`), change it with `chart_edit`, and read its data point ids with `get_state`.

## Data points as marks

Each data point of a chart has an id: its category (a bar, a line vertex, a pie slice or a plot point), or its point id for a scatter. Put the chart in `on` and the id in `mark`:

- `{"callouts":[{"on":"sales","mark":"q2","note":"Best quarter"}]}`
- `{"arrows":[{"id":"a","from":"note","to":{"id":"sales","mark":"q2"}}]}`
- `{"pins":[{"on":"sales","mark":"q2","note":"Peak"}]}`

Rules:

- A mark must be shown. A point drawn outside the chart's box is not shown, and an id the chart does not have is refused. The error lists the chart's data points, up to 20, and says how many more there are.
- A callout, an arrow or a pin follows its data: when a value changes, it meets the new bar top. A pin placed with `mark` keeps that mark as its own anchor, the same as an arrow's bound end.
- Moving a bound pin (dragging it in the app, or `revise`'s `move`) frees it from the mark, drawn from wherever it was; moving the chart or timeline instead leaves the pin bound and following.
- Removing a data point a pin sits on, or a milestone, is refused the same as for an arrow's bound end: move or remove the pin first.
- A chart linked to a table (`data_from`) reads the table's rows first. If the link is broken, the error says why, rather than reporting missing points.
- `get_state` lists the first 200 data point ids of a chart. `datum_count` gives the total, and `datums_truncated` says whether the list is partial.

## Replay

A chart replays by its `replay` word in the source, or else by its look:

| Mode | Default when | What the viewer sees |
|---|---|---|
| `grow` | the element has no hand or a clean one | The axes draw, then the data grows out of them, then the labels are written. A bar rises from zero: up or right when positive, down or left when negative. Lines and areas are traced, and slices sweep. |
| `pen` | a sketch, careful, loose or mine hand | Each part is drawn in turn by the ink engine, as a person would at a whiteboard. The pen follows the edges it draws. |
| `none` | asked for | The chart pops in whole. |

Set the mode with `replay pen` in the source, or with `chart_edit` `set_option` `replay`.

Upgrade note: a chart with no `look` word now follows its element's hand. A sketch-hand chart is therefore drawn by the hand and replays with the pen. To keep it clean and growing, add `look clean` to its source.
