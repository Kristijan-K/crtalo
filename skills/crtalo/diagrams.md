# Diagrams

Use this reference for flowcharts, sequence diagrams, boxes and arrows, and UI wireframes. Start with `crtalo.open({title, mode: 'diagram', folder})` in a service-level run, then add the boxes (`canvas.shapes` `shapes`) and the arrows (`canvas.shapes` `arrows`) in one or more drawing runs. Swimlanes, databases and ERD tables are in `architecture.md`.

The colours, spacing and layout of a diagram come from the active style. Read it first with `crtalo.style()`, the default style the person chose, or the style the person or prompt names (`crtalo.styles.list()` lists them); the request wins where it differs.

Copy from `examples/login-sequence.json` (sequence) and `examples/login-wireframe.json` (wireframe).

## Shapes

A `canvas.shapes` call takes two lists, `shapes` and `arrows`. Each shape:

- `id`: give one whenever an arrow or a later call will refer to it.
- `kind`: `rect`, `ellipse`, `diamond` (decisions), `text` (a label with no frame), `sticky`, `frame` (a slide, in presentations), `line`, `lane`, `database`, `erd_table`, `ui_button`, `ui_input`, `ui_card`, `ui_modal`, `ui_navbar`, `shape`, `uml_class`.
- `at` is the top-left point `[x, y]`. `box` is `[w, h]`.
- `label` is the text. A `text` shape with a long label gets a narrow box and the label is cut with an ellipsis, so give it a `box` wide enough. A `text` box grows downwards to fit its label, and `align` sets its alignment; labels are centred by default.
- `color` (outline), `fill` (`#rrggbb` or `transparent`), `fill_style`, `text_color`, `font_size`, `hand` (shapes are `clean` by default in every mode; name a hand only for a hand-drawn diagram), `group`.

Each arrow:

- `from` and `to`: a shape id (the arrow stays attached when the shape moves), a point `[x, y]` for a free end, `{id, port}` for a named connection point, `{id: 'table', field: 'field_id'}` for ERD tables, or `{id: 'chart_or_tl', mark: 'mark_id'}` for chart data points and timeline milestones.
- `label`, `color`, `dash` (`solid`, `dashed`, `dotted`), `route` (`straight`, `curved`, `elbow`), `corner_radius` (rounds elbow corners).
- `smart_grid: true` routes the arrow orthogonally on the smart grid and implies `route: 'elbow'`; setting `route` to `straight` or `curved` turns `smart_grid` off. Smart-grid options: `grid_step` (0 uses the document grid), `line_spacing` (space between parallel routes), `clearance` (distance kept from shapes and other routes), `avoid_crossings`, `pinned_segment: [[x1, y1], [x2, y2]]` (a horizontal or vertical nonzero segment in world coordinates; `[]` clears an existing pin), and `line_jump` (`none`, `bridge`, `gap`) for crossings. Change them later without redrawing: `canvas.revise({ style: [{ ids: ['rel'], smart_grid: true, pinned_segment: [], line_jump: 'bridge', corner_radius: 16 }] })`.
- `head` is the arrowhead at the `to` end; `tail` is the one at the `from` end. Values: `arrow`, `none`, `triangle`, `triangle_open`, `dot`, `bar`, `diamond`, `diamond_open`, `one`, `many`, and the cardinality marks `0..1`, `1`, `0..*`, `1..*`. Hollow heads (`triangle_open` for generalization/realization, `diamond_open` for aggregation) are drawn as outlines filled with the paper colour.
- `relation` names a UML relationship and writes its preset dash and heads: `association`, `directed`, `generalization`, `realization`, `dependency`, `aggregation`, `composition`, `include` (adds «include»), `extend` (adds «extend»), `transition`. `none` clears the meaning without changing the line style, and later hand changes to `head`, `tail` or `dash` keep the relation. `start_label` and `end_label` place multiplicity or role text beside the `from` and `to` ends (double-click an end label in the app to edit it).
- If you leave out an arrow's `id` the service names it (for example `s1`). Name the arrows you will refer to.
- In the editor, elements with named ports (pack stencils and component instances) and regular shapes with default anchor points show snap dots while you drag a connector end; the end snaps to a port within 12 screen pixels and the binding keeps a fractional anchor through resizes. Hold Alt while placing the end to skip port snapping and bind to the edge.

Crtalo also ships **60 curated hand-drawn shapes in 4 bundled packs** for diagrams: **Tech & Cloud** (`network`, 24 shapes), **Process** (`bpmn`, 14 shapes), **UML** (`uml`, 12 shapes) and **Flowchart** (`flowchart`, 10 shapes). Each stencil is a unit-box vector drawing with a category, keywords, default size, label placement, style and named ports (`n`, `e`, `s`, `w` or shape-specific); shapes with slanted edges carry ports on the real outline. See `docs/features/shape-packs.md` for the pack contents, format and `crtalo pack` command line; the script API for stencils is below. In the app, the **Elements drawer** (Insert ▾ > **Browse Elements & Shapes…**, `/` then `S`, `Shift+S`, or command palette **Shapes…**) searches enabled packs live, has pack chips, Recent/Favourites, a virtualized path/icon grid, armed click-to-place (`Esc` stops) or drag-to-drop, favourite stars, an icon Picture/Ink toggle and a pack manager (enable, install from file, remove user packs); **Change shape…** swaps a selected shape or icon in place keeping its label, size, style, group, parent and connections. In the UML pack, system boundary and package insert as frames that adopt children, activity partition tiles insert lanes, and use-case connectors list Include/Extend first. Icon packs place either in a faithful **Picture** look or a hand-drawn **Ink** look with a translucent marker wash of the icon's dominant colour; **Change look** (right-click or command palette) swaps a placed icon in place, keeping its size, label, ports and bindings.

- **Stencils from a program:** look them up first with `canvas.stencils({query: 'gateway'})` (or `pack`/`category`), then place with `kind: 'shape', stencil: 'bpmn/gateway-exclusive'` (size, ports and style from the pack unless given) or raw `parts` for a one-off path shape. Icons take `look: 'picture'` or `'ink'`; omit it for the Settings default. Unknown stencils are refused with the five closest matches. `crtalo.packs()` lists installed packs.
- **Ports:** bind arrows with `from: {id, port: 'e'}` / `to: {id, port: 'n'}`; set ports with `canvas.revise({ports: [{ids, ports}]})`, or swap a shape in place with `canvas.revise({stencil: [{ids, stencil}]})` (keeps label, size, group, parent and bindings; ports rebind by name then nearest then edge). Prefer Ink for hand-drawn styles and Picture for user-built official icon packs; use a pack's stencil instead of inventing vendor icons with freehand strokes.

```js
canvas.shapes({
  shapes: [
    { id: 'client', kind: 'rect', at: [60, 200], box: [180, 80], label: 'Client', color: '#1971c2', fill: '#d0ebff' },
    { id: 'check', kind: 'diamond', at: [330, 190], box: [160, 100], label: 'Valid?', color: '#9c36b5' },
    { id: 'ok', kind: 'rect', at: [580, 200], box: [160, 80], label: 'Continue' },
  ],
  arrows: [
    { id: 'send', from: 'client', to: 'check', label: 'submit' },
    { id: 'yes', from: 'check', to: 'ok', label: 'yes' },
    { id: 'no', from: 'check', to: 'client', label: 'no', route: 'elbow', dash: 'dashed' },
  ],
});
```

## Layout

- Read left to right, or top to bottom. Keep a gap between boxes large enough for their arrows and labels.
- Make each box wide enough for its label (see `typography.md`).
- Connected things on the same row or column let arrows run straight. A route that leaves a shape beside another shape can run back through that shape; move the box, or change the route to `elbow` and check it with `canvas.look`.

## Spacing and alignment: layout_align

`canvas.layout_align` takes `ids`, `mode` and `gap`:

- `row` places the ids in a row with equal gaps. `column` stacks them with equal gaps. `grid` snaps them to the grid.
- `gap` is the space between the boxes, from 0 to 1000 (default 24).
- Use it for siblings. Do not use it on a lane together with its children (see `architecture.md`).

`canvas.tidy` is the deterministic alternative to choosing a layout: give exact `ids` or a `region` `[x, y, w, h]`, and it grids, levels, spaces rows and columns of three or more, and straightens loose connectors. It never moves lanes, frames or pictures on its own and skips locked and rotated elements. It is not the AI Tidy and does not redraw anything; use an AI Tidy mode for that.

## Placing a whole diagram: auto_layout

When the boxes already exist but their places fight the arrows, `canvas.auto_layout` places them with a deterministic engine instead of nudges: `flow` (layered ranks), `graph` (dependency ranks, cycles become reported back edges), `tree`, `mindmap`, `radial`, `swimlane`, `erd`, `sequence` (participants in one row), `grid` and `masonry`, or `auto` to infer one from lanes, ERD tables and edges. Scope it with `ids`, a `region`, `scope` `selection` or `drawing`, or the whole drawing; then `direction`, `gap`/`h_gap`/`v_gap` (0–1000, default 48), `columns` (grid and masonry), `root` (tree root, mind-map or radial centre, first sequence participant) and `at` shape the result. Send `preview: true` first: it returns `positions`, connector `routes`, `moved`/`rerouted` and `layout_warnings`, and changes nothing, spending no revision. Run the identical call without `preview` to move the boxes and reroute bound connectors orthogonally around them in one revision; repeating it on its own output changes nothing. Locked and rotated elements never move (they are obstacles), lane and frame children stay inside their parent, groups keep their spacing, and bindings, labels and styles are preserved. Copy the pattern from `examples/auto-layout-diagram.json`. In the editor the same engines are the Layout panel (**Alt+Shift+L**), which previews on the canvas and applies as one undo step, and **Alt+Shift+R** reroutes bound connectors alone without moving any box.

## Combining closed shapes (editor)

Two or more closed shapes — rectangle, ellipse, diamond or closed freehand, including an earlier result — combine in the app into Union, Intersect, Subtract or XOR (selection-bar buttons, context menu, or Alt+Shift+U / I / S / O). The first selected shape is the subject: the rest cut away from it in Subtract, and its style and label carry to the result, one editable closed freehand piece per connected part, holes kept as holes. From a program the same ops are `canvas.revise({boolean: [{op: 'subtract', ids: ['c', 'd']}]})`, so treat such a piece as an ordinary closed freehand outline.

## Sequence diagrams

The pattern in `examples/login-sequence.json`:

1. Participants along the top, one `rect` each.
2. A dashed lifeline from each participant: an arrow from `[x, 100]` to `[x, 730]` with `head: 'none'` and `dash: 'dashed'`.
3. Each message is an arrow from one lifeline point to another at its own height, for example `{from: [140, 170], to: [360, 170], label: 'enter email and password'}`. Give each message its own height, below the one before it.
4. A reply is the same arrow with `dash: 'dashed'`, pointing back.

## Flowcharts

- `rect` for steps, `diamond` for a decision with two labelled arrows (for example `yes` and `no`), `ellipse` for the start and end.
- Route a loop back with `elbow`, or use `smart_grid: true` for an orthogonal route that stays clear of boxes; check the result with `canvas.look`.
- For animated direction and emphasis in presentations or video exports, arrows support `flow` (`dots`, `dashes`, `comet`, `pulse`, `surge`, `beam`, `chevrons`, `tracer`, `glow`, with optional `end_color` gradient and `width_pulse`), and non-scene elements support `effect` (Tier A `orbit`, `ripple`, `glow`, `sheen`, `vortex`, `highlight`; Tier B `trace`, `boil`, `breathe`, `float`; triggers `always`, `enter`, `arrival`, `click`). Pair a flowing connector with an `arrival` `ripple` on its target to pulse the destination when flow arrives. See `architecture.md` and `function-reference.md`. Still exports never draw flows or effects.

## UI wireframes

The pattern in `examples/login-wireframe.json`:

- A `ui_navbar` across the top, with `box` set to the page width and a short `label`.
- A `ui_card` for the content. At the size used there, its own label was not shown, so put a `text` heading inside the card with a `box` of its own width.
- `ui_input` for fields (the `label` shows inside the field) and `ui_button` for the action.
- `text` for links such as "Forgot password?".
- Stack the controls with `canvas.layout_align`, `mode: 'column'`, `gap: 24`.

## Stickies, frames and pasted content

- `sticky` notes and `frame` slides exist. Use them only when the request asks for them. A frame made by `canvas.shapes` has no tag unless it is given a `label`.
- `canvas.place` adds one source per call: `mermaid` (flowchart, sequence, state, class, ER, `pie` or `xychart-beta`), `svg`, `sql` (CREATE TABLE statements), `table` (CSV or Markdown), `chart`, `timeline`, `markdown`, `code`, `compose`, `openapi`, `excalidraw`, `image` or `stamp`. An import comes out as editable shapes, arrows and tables. `at` is its top-left corner and `box` its size; check the result with `canvas.look`.
- To keep an import on the page, give `at` and `box`: `at` is where its top-left corner goes, and `box` is the width it is scaled to (for a wide flow, `box` 900 or so).

## Diagram blocks (Mermaid and D2)

A **Diagram block** keeps its Mermaid or D2 source as one element and draws ordinary shapes, labels and arrows from it. Supported Mermaid sources are flowchart, sequence, state, class, ER, pie and xychart; D2 covers the subset below. Use a block when the diagram is owned by text — for example it is mirrored in a README or Markdown file, edited over time, or should re-lay out when the text changes. Use loose shapes when the layout is heavily art-directed, when you need elements from other kinds mixed in, or when the importer's result needs per-node styling and hand placement; **Convert to shapes** (or `canvas.diagram_edit({convert: 'shapes'})`) replaces a block with the loose shapes a paste would make in one step.

### In the editor

Insert one with the Insert menu (`/` then `G`, or `Shift+G`) or paste the source; the paste chooser offers **Diagram block** by default and **Shapes** beside it for the loose import. A Mermaid `classDiagram` or `sequenceDiagram` paste also offers its native reading explicitly: **UML classes** (native `uml_class` elements and UML relationship connectors with multiplicities) and **UML sequence** (one `uml_sequence` element). Mermaid class diagrams expand to `uml_class` children with hollow-triangle/diamond relationships and end labels, sequence diagrams use the native UML sequence renderer (fragments, activations, top-to-bottom replay), state diagrams use the bundled UML pack shapes with transition relations, and D2 `shape: class` expands to `uml_class`. Copy as Mermaid prints selected `uml_class` elements and relations as `classDiagram` and a `uml_sequence` as its own source. The source is editable: double-click the block or press Ctrl+E, with a debounced live preview while typing and parse errors shown in the editor. The block bar switches direction, re-lays out dragged nodes, fits the box to the diagram, converts between Mermaid and D2 source with the printers (one undo step, keeping dragged positions; charts are refused), copies source text, shows warnings and converts to loose shapes in one undo step. With a block selected, click a node inside it to drag or arrow-nudge that node; placed positions survive source edits and external arrows bind with `{id: block, mark: node id}`. In the Layers list an unlabelled block reads for example `Diagram · Mermaid flowchart`.

### From a program

- **Place a block**: `canvas.place({diagram: {lang: 'mermaid', text}, at, box, element_id})`; D2 uses `lang: 'd2'`. `canvas.place({mermaid: text, keep: true})` is the shorthand for a Mermaid block; without `keep` a `mermaid` import is still loose shapes. `at` is the top-left corner; `box` is `[w, h]` or a width (the height follows the diagram's natural aspect).
- **Edit it**: `canvas.diagram_edit({element_id, text?, lang?, direction?, relayout?, place?, convert?})`. `text` replaces the source (a parse error names its line and changes nothing); `lang` without `text` converts between Mermaid and D2, keeping node positions where ids match; `direction` is `down`, `right`, `up` or `left` (`auto` clears the override); `relayout: true` clears dragged positions; `place` is `{node id: [x, y]}` fractions of the block's box; `convert: 'shapes'` replaces the block with the loose import in one undo step. One call is one revision. Editing keeps the block's id, position and width; the height follows the new natural aspect, and removing a node an arrow or pin is bound to is refused with the arrow or pin id.
- **Read it**: `canvas.diagram_source({ids | element_id, lang})` prints a block or loose selection as Mermaid or D2 without changing anything. `canvas.get_state({detail: 'full'})` and `canvas.query({projection: 'full'})` report the block's `diagram` with `lang`, node and edge counts and `warnings`.
- **Marks**: an arrow or callout can bind to a node inside a block with `{id: block, mark: node id}`; it follows the node when the block re-lays out or the node is dragged.

### D2 subset

| D2 construct | Result |
|---|---|
| `a`, `a: Label`, `"a b": Label` | Node |
| `a -> b`, `a <- b`, `a <-> b`, `a -- b`, chains, `a -> b: label` | Edges, arrowheads by operator |
| `a.b` and `a: { b; c -> d }` | Containers, as clusters |
| `direction: right/down/left/up` (root or container) | Layout direction |
| `x.shape: rectangle/square/circle/oval/diamond/hexagon/cylinder/queue/page/document/parallelogram/cloud/person/package/step/callout/stored_data/text` | Node shape; an unknown shape falls back to rectangle with a warning |
| `x.shape: sql_table` with columns `col: type {constraint: primary_key}` | ERD table node with fields |
| `x.shape: class` with fields and methods | Native UML class (`uml_class`) inside a diagram block |
| `x.shape: sequence_diagram` | Sequence model (participants and messages; spans ignored with a warning) |
| `style.fill`, `style.stroke`, `style.stroke-dash`, `style.stroke-width`, `style.font-color`, `style.bold`, `style.opacity` | Node or edge style |
| `x.label`, `vars`, `classes` | Applied |
| `x.tooltip`, `x.near` | Ignored |
| `x.link`, `x.icon`, `layers`, `scenarios`, `steps` | Ignored with a warning (`layers`/`scenarios`/`steps`: use scenes) |

Comments start with `#`; block strings `|md … |` and `|…|` become plain text labels. Errors carry a line number; unsupported constructs are warnings, not errors.

## Checks before you finish

- `canvas.look` the whole diagram, with `grid` on when you need exact positions.
- Fix `shapes_overlap` (move the shapes apart with `canvas.revise` or `canvas.layout_align`), `off_canvas` (move the element onto the page, or open a larger page with `size`), arrows that cross boxes, and labels that do not fit.
- Read the kinds and ids of what you made with `canvas.state({detail: 'full'})`, then `return canvas.finish({summary})`.
