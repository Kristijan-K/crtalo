# Diagrams

Use this reference for flowcharts, sequence diagrams, boxes and arrows, and UI wireframes. Start with `canvas_open` and `mode` `diagram`, then add `shapes` (boxes) and `arrows` in one or more `shapes` calls. Swimlanes, databases and ERD tables are in `architecture.md`.

Copy from `examples/login-sequence.json` (sequence) and `examples/login-wireframe.json` (wireframe).

## Shapes

A `shapes` call takes two lists, `shapes` and `arrows`. Each shape:

- `id`: give one whenever an arrow or a later call will refer to it.
- `kind`: `rect`, `ellipse`, `diamond` (decisions), `text` (a label with no frame), `sticky`, `frame` (a slide, in presentations), `line`, `lane`, `database`, `erd_table`, `ui_button`, `ui_input`, `ui_card`, `ui_modal`, `ui_navbar`.
- `at` is the top-left point `[x, y]`. `box` is `[w, h]`.
- `label` is the text. A `text` shape with a long label gets a narrow box and the label is cut with an ellipsis, so give it a `box` wide enough.
- `color` (outline), `fill` (`#rrggbb` or `transparent`), `fill_style`, `text_color`, `font_size`, `hand` (diagram mode uses `clean` by default), `group`.

Each arrow:

- `from` and `to`: a shape id (the arrow stays attached when the shape moves), a point `[x, y]` for a free end, or for ERD tables `{"id": "table", "field": "field_id"}`.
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

- `sticky` notes and `frame` slides exist. Use them only when the request asks for them.
- `place` adds one source per call: `mermaid` (for example a flowchart or an ER diagram), `svg`, `sql` (CREATE TABLE statements), `table` (CSV or Markdown), `code`, or `image`. The tool description says Mermaid, SVG, SQL and tables are not yet available; they were placed without error on the headless service when this skill was written, so use them and check the result with `look`.
- Imported Mermaid can extend past the `at` point (one test placed some shapes at negative x). `look` first, then move the result with `revise` `move`.

## Checks before you finish

- `look` the whole diagram, with `grid` on when you need exact positions.
- Fix `shapes_overlap` (move the shapes apart with `revise` or `layout_align`), `off_canvas` (move the element onto the page, or open a larger page with `size`), arrows that cross boxes, and labels that do not fit.
- Call `get_state` with `detail` `full` to check the kinds and ids of what you made, then `finish`.
