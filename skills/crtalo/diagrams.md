# Diagrams

Use this reference for flowcharts, sequence diagrams, boxes and arrows, and UI wireframes. Start with `canvas_open` and `mode` `diagram`, then add `shapes` (boxes) and `arrows` in one or more `shapes` calls. Swimlanes, databases and ERD tables are in `architecture.md`.

Copy from `examples/login-sequence.json` (sequence) and `examples/login-wireframe.json` (wireframe).

## Shapes

A `shapes` call takes two lists, `shapes` and `arrows`. Each shape:

- `id`: give one whenever an arrow or a later call will refer to it.
- `kind`: `rect`, `ellipse`, `diamond` (decisions), `text` (a label with no frame), `sticky`, `frame` (a slide, in presentations), `line`, `lane`, `database`, `erd_table`, `ui_button`, `ui_input`, `ui_card`, `ui_modal`, `ui_navbar`.
- `at` is the top-left point `[x, y]`. `box` is `[w, h]`.
- `label` is the text. A `text` shape with a long label gets a narrow box and the label is cut with an ellipsis, so give it a `box` wide enough. A `text` box grows downwards to fit its label, and `align` sets its alignment; labels are centred by default.
- `color` (outline), `fill` (`#rrggbb` or `transparent`), `fill_style`, `text_color`, `font_size`, `hand` (shapes are `clean` by default in every mode; name a hand only for a hand-drawn diagram), `group`.

Each arrow:

- `from` and `to`: a shape id (the arrow stays attached when the shape moves), a point `[x, y]` for a free end, `{"id": "table", "field": "field_id"}` for ERD tables, or `{"id": "chart_or_tl", "mark": "mark_id"}` for chart data points and timeline milestones.
- `label`, `color`, `dash` (`solid`, `dashed`, `dotted`), `route` (`straight`, `curved`, `elbow`).
- `head` is the arrowhead at the `to` end; `tail` is the one at the `from` end. Values: `arrow`, `none`, `triangle`, `dot`, `bar`, `diamond`, `one`, `many`, and the cardinality marks `0..1`, `1`, `0..*`, `1..*`.
- If you leave out an arrow's `id` the service names it (for example `s1`). Name the arrows you will refer to.

## Layout

- Read left to right, or top to bottom. Leave 60–120 units between boxes, and about 130 when an arrow label sits in the gap.
- Make each box wide enough for its label. One idea per box, short labels; move detail into a second box.
- Colour by meaning, with four hues at most. For example blue for clients, orange for the edge, purple for services, green for data. Use the same `color` and `fill` for every box of one kind.
- Keep arrows from crossing boxes. When a route would run through a box, move the box, or change the route to `elbow` and check it with `look`.
- A route that leaves a shape next to another shape can run back through that shape. Put the two shapes in the same column or row when they are connected, so the arrow runs straight.

## Spacing and alignment: layout_align

`layout_align` takes `ids`, `mode` and `gap`:

- `row` places the ids in a row with equal gaps. `column` stacks them with equal gaps. `grid` snaps them to the grid.
- `gap` is the space between the boxes, from 0 to 1000 (default 24).
- Use it for siblings. Do not use it on a lane together with its children (see `architecture.md`).

`tidy` is the deterministic alternative to choosing a layout: give exact `ids` or a `region` `[x, y, w, h]`, and it grids, levels, spaces rows and columns of three or more, and straightens loose connectors. It never moves lanes, frames or pictures on its own and skips locked and rotated elements. It is not the AI Tidy and does not redraw anything; use an AI Tidy mode for that.

## Sequence diagrams

The pattern in `examples/login-sequence.json`:

1. Participants along the top, one `rect` each.
2. A dashed lifeline from each participant: an arrow from `[x, 100]` to `[x, 730]` with `"head": "none"` and `"dash": "dashed"`.
3. Each message is an arrow from one lifeline point to another at its own height, for example `{"from": [140, 170], "to": [360, 170], "label": "enter email and password"}`. Keep messages about 60 units apart.
4. A reply is the same arrow with `"dash": "dashed"`, pointing back.

## Flowcharts

- `rect` for steps, `diamond` for a decision with two labelled arrows (for example `yes` and `no`), `ellipse` for the start and end.
- Route a loop back with `elbow`, and check the result with `look`.

## UI wireframes

The pattern in `examples/login-wireframe.json`:

- A `ui_navbar` across the top, with `box` set to the page width and a short `label`.
- A `ui_card` for the content. At the size used there, its own label was not shown, so put a `text` heading inside the card with a `box` of its own width.
- `ui_input` for fields (the `label` shows inside the field) and `ui_button` for the action. Controls are about 48 units tall.
- `text` for links such as "Forgot password?".
- Stack the controls with `layout_align`, `mode` `column`, `gap` 24.

## Stickies, frames and pasted content

- `sticky` notes and `frame` slides exist. Use them only when the request asks for them. A frame made by `shapes` has no tag unless it is given a `label`.
- `place` adds one source per call: `mermaid` (flowchart, sequence, state, class, ER, `pie` or `xychart-beta`), `svg`, `sql` (CREATE TABLE statements), `table` (CSV or Markdown), `chart`, `timeline`, `markdown`, `code`, `compose`, `openapi`, `excalidraw`, `image` or `stamp`. An import comes out as editable shapes, arrows and tables. `at` is its top-left corner and `box` its size; check the result with `look`.
- To keep an import on the page, give `at` and `box`: `at` is where its top-left corner goes, and `box` is the width it is scaled to (for a wide flow, `box` 900 or so).

## Checks before you finish

- `look` the whole diagram, with `grid` on when you need exact positions.
- Fix `shapes_overlap` (move the shapes apart with `revise` or `layout_align`), `off_canvas` (move the element onto the page, or open a larger page with `size`), arrows that cross boxes, and labels that do not fit.
- Call `get_state` with `detail` `full` to check the kinds and ids of what you made, then `finish`.
