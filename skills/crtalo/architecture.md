# Architecture, databases and ERD diagrams

Use this reference for swimlanes, the database cylinder, ERD tables with fields and cardinalities, the `canvas.diagram` function for editing them, `canvas.layout_align` for siblings, `canvas.tidy` for the app's deterministic region tidy, and importing Mermaid, SQL, SVG or tables. Copy from `examples/cloud-architecture.json` (lanes and databases), `examples/orders-erd.json` (four tables, cardinalities, and a field edit) and `examples/import-diagrams.json` (imports).

Crtalo also bundles **60 curated hand-drawn shapes in 4 packs** for architecture and diagram work: **Tech & Cloud** (`network`, 24 shapes), **Process** (`bpmn`, 14 shapes), **UML** (`uml`, 12 shapes) and **Flowchart** (`flowchart`, 10 shapes). Every stencil is a unit-box vector drawing with ports and label placement; see `docs/features/shape-packs.md` for contents, format and `crtalo pack` commands. The script API for stencils is below. In the app, the **Elements drawer** (Insert ▾ > **Browse Elements & Shapes…**, `/` then `S`, `Shift+S`, or command palette **Shapes…**) searches packs live, has pack chips, Recent/Favourites, a virtualized thumbnail grid, armed click-to-place (`Esc` stops) or drag-to-drop, favourite stars, an icon Picture/Ink toggle and a pack manager; **Change shape…** swaps a selected shape or icon in place keeping label, size, style, group, parent and connections. UML system boundary and package insert as frames that adopt children, activity partition tiles insert lanes, and use-case connectors list Include/Extend first. Icon packs place in either the faithful Picture look or the hand-drawn Ink look (a translucent marker wash of the dominant colour, with the current hand and stroke); Change look swaps a placed icon in place, keeping its size, label, ports and bindings.

## Shape packs and stencils

- Look up a stencil first with `canvas.stencils({query: 'queue'})` (or filter by `pack`/`category`); it is read-only and returns matching `pack/id` stencils with their ports and keywords. `crtalo.packs()` lists the installed packs and which are enabled.
- Place a pack stencil with `canvas.shapes({shapes: [{id, kind: 'shape', stencil: 'network/queue', at, box, label}]})`; size, ports and hex style come from the pack unless given. For a one-off vector shape give `parts` instead (unit-box `M L H V C Q Z` paths with `paint` `outline`, `stroke`, `ink` or `fill`).
- Bind arrows to named ports for tidy routing: `from: {id: 'api', port: 'e'}`, `to: {id: 'queue', port: 'w'}`. Ports stay attached to their fractional anchor when elements resize; `canvas.revise({ports: [{ids, ports: [{name, at}]}]})` sets or clears them (`"box"` or `"none"` also work).
- Swap a placed shape with `canvas.revise({stencil: [{ids, stencil}]})`: it keeps the label, position, size (aspect-fit for icons), style overrides, parent, group and bindings, rebinding port-bound ends by name then nearest port then edge.
- Prefer the **Ink** look (`look: 'ink'`) for hand-drawn styles, and **Picture** (`look: 'picture'`) for user-built official icon packs. Never invent vendor icons with freehand strokes when a pack has them.


## Swimlanes

- One `lane` per group: a tier, a team, a stage. `orientation` `horizontal` gives rows that flow left to right; `vertical` gives columns that flow top to bottom. Give each lane a `label` and a `box` (its width and height).
- Put the lanes first in the `shapes` list, so they sit behind their contents.
- Make each child of a lane a shape with `parent: '<lane id>'`. A child moves with its lane.
- A horizontal lane's label sits in a header stripe at its left (about 150 units wide). Start its children to the right of it: a lane at `x` 40 takes children from `x` 260.
- Connect shapes across lanes with arrows whose `from` and `to` are the shape ids. Never make an arrow a child of a lane.
- Choose positions so each cross-lane arrow runs straight: put connected shapes in the same column (or row). An elbow route from a shape that sits beside another box can run back through that box.
- To move a child into another lane, or out of one, call `canvas.diagram` with `parents`: `canvas.diagram({parents: [{id: 'node', lane: 'lane_id'}]})`. `lane: null` detaches it.
- To move a lane, `canvas.revise` its id with `move`. Its children move with it. Do not lay out a lane and its children in the same `canvas.layout_align` call; use `layout_align` for siblings in one lane, as the cloud example does for three stores.

```js
// Lanes first, so they sit behind their children.
canvas.shapes({ shapes: [
  { id: 'lane_web', kind: 'lane', orientation: 'horizontal', at: [40, 40], box: [1200, 190], label: 'Web' },
  { id: 'lane_data', kind: 'lane', orientation: 'horizontal', at: [40, 480], box: [1200, 190], label: 'Data' },
  { id: 'browser', kind: 'rect', at: [260, 100], box: [180, 80], label: 'Browser', parent: 'lane_web' },
  { id: 'orders_db', kind: 'database', at: [260, 500], box: [170, 90], label: 'Orders DB', parent: 'lane_data' },
], arrows: [{ id: 'write', from: 'browser', to: 'orders_db', label: 'writes' }] });
```

## Animated flow

- Use flow on the arrows that carry the story: request paths, data pipelines, money or hand-offs. Keep it to the few arrows that matter; animating every connector makes a diagram restless. `comet` suits a request or data path, `dots` is the quiet default, `dashes` reads as a continuous stream, `pulse` as one periodic job, `surge` as a sweeping wave, `beam` as a luminous ribbon, `chevrons` as directional ticks, `tracer` as a sharp traveling highlight, and `glow` as a softly lit wire. Use `direction: 'reverse'` for a response and `both` for a two-way exchange.
- Set it on arrows in `canvas.shapes`, or on existing lines and arrows with `canvas.revise` `style`. `flow: true` gives the defaults (dots, forward, speed 90, spacing 36, size 2.2, colour the stroke); `flow: false` removes it; an object takes `look` (`dots`, `dashes`, `comet`, `pulse`, `surge`, `beam`, `chevrons`, `tracer`, or `glow`), `speed` (5–1000 world units per second), `spacing` (8–2000; `pulse` ignores it), `direction` (`forward`, `reverse` or `both`), `color` (`#rrggbb` or a `$token`), optional `end_color` (`#rrggbb` or a `$token` for a start-to-end gradient), `width_pulse` (`0`–`1` sinusoidal width modulation), `size` (1–6 times the stroke width), `scenes` (up to 64 scene ids) and `delay` (0–60 seconds). It is refused on anything that is not a line or arrow.
- A flow with `scenes` runs only during those scenes in presentations, scene replays and slideshow videos, starting `delay` seconds after the scene's cue; without `scenes` it runs for the whole show after its delay. A document replay starts each connector's flow after its pen reveal finishes, plus `delay`. In the editor flows always animate and ignore `scenes` and `delay`.
- `canvas.look` and every still export never draw flows or effects, so check flow with `canvas.query({has_flow: true})`, `canvas.get_state` (reports `flow`), or a replay/MP4 video, not with a look picture. `crtalo.export` takes `flow: false` to turn flows and effects off in `mp4` and `gif`. Turn one connector's flow off with `canvas.revise({style: [{ids: ['web-api'], flow: false}]})`; in `revise`, leaving `flow` out keeps the existing flow.
- In the app, the **FLOW** panel offers a **2×5** grid of looks, **Size** (`1.0×`–`6.0×`), start/end hex colours, and **Width pulse**. Select a scene in the Scenes panel and use **Flows in this scene…** to tick which flowing connectors run on that slide (it writes `flow.scenes`; an empty list means every scene, and a flow always keeps at least one scene). **Settings → Drawing & input → Animate connector flow** (also **Toggle connector flow animation** in the command palette) freezes flow in the editor and in live presentations; live replays and MP4/GIF exports keep animating.

## Element effects

- Attachable effects (`effect` / `style.effect`) work on any non-scene element (refused on `scene`). Tier A overlays draw around or across the element: `orbit`, `ripple`, `glow`, `sheen`, `vortex`, `highlight`. Tier B live-transform effects animate the element's own ink/shape: `trace`, `boil`, `breathe`, `float`.
- Triggers: `always` (default), `enter` (when revealed or slide lands), `arrival` (fires when an incoming flowing connector pulse arrives at the element), or `click` (fires on presentation click).
- Options: `effect: true` (defaults to `glow`), `effect: false` (removes), or `{kind, trigger, speed, intensity, color, end_color, scenes, delay}` (`speed` 0.1–5.0, `intensity` 0.1–2.0, `color`/`end_color` `#rrggbb` or `$token`, `scenes` up to 64 scene ids, `delay` 0–60 s). Query with `canvas.query({has_effect: true})` or `canvas.query({effect_kind: 'ripple'})`. Still exports never draw effects.

```js
canvas.shapes({
  shapes: [
    { id: 'web', kind: 'rect', at: [40, 200], box: [120, 60], label: 'Web' },
    { id: 'api', kind: 'rect', at: [220, 200], box: [120, 60], label: 'API' },
    { id: 'db', kind: 'rect', at: [400, 200], box: [120, 60], label: 'DB' },
  ],
  arrows: [
    { id: 'web-api', from: 'web', to: 'api', flow: { look: 'comet' } },
    { id: 'api-db', from: 'api', to: 'db', flow: { look: 'comet', scenes: ['s2'], delay: 0.5 } },
  ],
});
```

## Database

`kind: 'database'` draws a cylinder. It takes `label`, `box`, `color`, `fill` and `parent` like any other shape, and arrows bind to it the same way:

```js
canvas.shapes({ shapes: [{ id: 'orders_db', kind: 'database', at: [260, 600], box: [170, 90], label: 'Orders DB', parent: 'lane_data' }] });
```

## ERD tables

- `kind: 'erd_table'`. `label` is the table title. `box` `[w, h]` sets the width (the height follows the number of fields).
- `fields` is a list of `{id, name, type, key}`. `id` is stable: it keeps the relationships attached when you edit the table. Give every field one. `key` is `PK`, `FK`, `PK/FK`, or blank.
- A relationship arrow has `from` and `to` as `{id: 'table', field: 'field_id'}`. `tail` is the cardinality at the `from` end, `head` at the `to` end.
- Cardinalities are strings: `'0..1'` (zero or one), `'1'` (exactly one), `'0..*'` (zero or many), `'1..*'` (one or many). The older `'one'` and `'many'` still draw their old marks; use the four new values.
- Convention: at the table that owns the key, the "one" side is the `tail` with `'1'`, and the "many" side is the `head` at the table with the foreign key. In the example, `customers.id` to `orders.customer_id` has `tail: '1'` and `head: '0..*'`.
- A relationship's cardinality can be changed without detaching it: `canvas.revise` `style` with `head` and/or `tail`.

A complete table, with a relationship to a customers table:

```js
canvas.shapes({
  shapes: [{ id: 'orders', kind: 'erd_table', at: [420, 120], box: [250, 100], label: 'Orders', fields: [
    { id: 'id', name: 'id', type: 'uuid', key: 'PK' },
    { id: 'customer_id', name: 'customer_id', type: 'uuid', key: 'FK' },
    { id: 'total', name: 'total', type: 'numeric' },
  ] }],
  arrows: [{ id: 'places', from: { id: 'customers', field: 'id' }, to: { id: 'orders', field: 'customer_id' }, tail: '1', head: '0..*' }],
});
```

## UML class elements

For the full UML guide (classes, sequences, use cases, state and activity diagrams, relationships and multiplicities) read `uml.md`.

A native `uml_class` element is a structure box saved as `elements[].uml_class` with `name`, `kind` (`class`, `abstract`, `interface`, `enum` or `record`), `stereotypes`, `attributes`, `operations`, `literals` and `hide_empty`. Each member has a stable `id` (`m_` plus 8 hex characters), `text` (such as `+ find(id: Id): T`) and optional `is_static` / `is_abstract` flags. Members are attributes, operations and enum literals in that order; the element expands to ordinary rects, divider lines, texts and static underlines for render, export, replay and inspect, and its height follows the content while its width is the person's. Abstract class names and abstract members carry the element's regular font with italic styling (real italic/oblique faces in the window, SVG and PDF; default font stays unchanged). Marks are the member ids and sit at the left or right edge midpoint of the member row, based on which side faces the other end; bind arrows with `{id: class_id, mark: "m_..."}`. In `canvas.shapes`, an arrow end `{id: class_id, field: "find"}` resolves a member by its name before binding. The editor's whole-class text format uses `#n` markers for existing member ids, `+`/unmarked lines for new members, `kind ...` and `hide_empty false` header lines, `--` separators between attributes, operations and enum literals, and `{static}`/`{abstract}` flags; deleting a member bound to an arrow or pin is refused. The inspector reports `label_clipped`, `uml_inheritance_cycle`, `uml_composition_two_owners`, `uml_unnamed_class` and `uml_relation_heads_mismatch`.

## UML sequence elements

A native `uml_sequence` element is a text-backed sequence diagram (see also `uml.md`) saved as `elements[].uml_sequence` with `text` holding Mermaid `sequenceDiagram` source (up to 100,000 characters, 100 participants and 2,000 messages). It expands through the source-element dispatcher to ordinary rects, lines, arrows and texts for render, export, replay and inspect: participant/actor boxes in declaration order, dashed lifelines, mirrored footer boxes on tall diagrams (turn off with a Mermaid `mirrorActors: false` config directive), created and destroyed participants, nested activation bars offset 6 px, sync `->>`/reply `-->>`/async `-)`/lost `-x` arrows, self-message loops, folded-corner notes, `autonumber` labels, `box` groups and combined fragment frames (`alt`/`else`, `opt`, `loop`, `par`/`and`, `critical`, `break`, `rect`) with a pentagon operator tag and `[guard]` text. Unsupported lines are reported as warnings. Participants are marks `p:<id>` and messages are marks `m:<n>` (1-based in message order), so arrows and pins bind with `{id: sequence_id, mark: "p:A"}` or `{id: sequence_id, mark: "m:2"}`; deleting a bound mark through the source editor is refused. The editor opens by double-click or Ctrl+E with a debounced live preview; double-clicking a message label edits only that line's label, dragging a message arrow reorders its line keeping the target row's fragment membership, and the sequence bar adds participants and messages (pick two lifelines, then type a label) or toggles autonumber. Replay draws participants and frames/notes first, then each message arrow and label top to bottom, with activation bars growing in segments after their messages. The element's box follows the layout's natural size on source edits and resizes scale uniformly.

## Reading and editing fields: diagram

`canvas.state({detail: 'full'})` shows an ERD table with kind `table`. Its `table.rows` has the title in `rows[0][0]`, and each later row is `[name, type, key]`. `table.row_ids` gives the field id for each row (the title's is `__title`). Read the ids from there before you edit.

`canvas.diagram` edits fields and lane membership in one call:

- `tables`: each entry is `{id, title, fields}` and replaces that table's fields. Send the whole list. A field that keeps its id keeps its relationships, however you reorder or rename it. A new field can leave out its id; read the state afterwards to get the id it was given.
- Deleting a field that a relationship uses is refused with `Field customer_id is used by relationship c_o; detach or delete the relationship first`. Delete the arrow first (`canvas.revise` `delete`), then edit the table.
- `parents`: lane membership, as above.

```js
canvas.diagram({ tables: [{ id: 'orders', title: 'Orders', fields: [
  { id: 'id', name: 'id', type: 'uuid', key: 'PK' },
  { id: 'customer_id', name: 'customer_id', type: 'uuid', key: 'FK' },
  { name: 'status', type: 'text' },
] }] });
```

## Layout for ERDs

- Put tables that share a relationship on one row or column, with 120–160 units between them. The relationship label goes in that gap.
- When a straight relationship would run along a table's edge, use `route: 'elbow'` (the `contains` relationship in the example).
- Use a page of 1280 by 800 or larger for four or more tables: `size` in `crtalo.open`.
- For many tables or components, `canvas.auto_layout` with `kind: 'erd'` (entity layering: left-to-right ranks, hubs first, lone children aligned to their parent) places them deterministically; `kind: 'swimlane'` lays out each lane's members in rank order inside their lane. Preview first (`preview: true` changes nothing and spends no revision), then apply the identical call. See `examples/auto-layout-diagram.json` for the same preview-then-apply pattern on a 29-component architecture.

## Mermaid, D2, SQL, SVG and table import

- **Diagram blocks**: when a diagram should stay owned by its source (mirrored in a README, edited as text, or re-laid out after edits), keep it as one editable block instead of loose shapes: `canvas.place({diagram: {lang: 'mermaid' | 'd2', text}, at, box, element_id})`, or `canvas.place({mermaid: text, keep: true})` for Mermaid. `canvas.diagram_edit` edits its source, language, direction or dragged node positions and can convert it to loose shapes; `canvas.diagram_source` prints source back out; `get_state`/`query` full report its language, node/edge counts and warnings. Choose loose shapes when the layout is heavily art-directed or mixes other elements. See `diagrams.md` for the D2 subset and when to keep a block.
- Mermaid class and sequence pastes default to an editable diagram block drawn as native UML (classes with relationship connectors and multiplicities; sequence with native fragments, activations and replay), and the paste chooser offers **UML classes** / **UML sequence** as explicit native readings and **Shapes** for loose shapes. Mermaid state diagrams draw initial/final states, states, choices and forks with the bundled UML pack shapes and transitions with `relation: transition`; D2 `shape: class` inside a block expands to `uml_class`. Copy as Mermaid/D2 round-trips `uml_class` + relations as `classDiagram`/`shape: class`, and `uml_sequence` as its own Mermaid source.
- `canvas.place` with `mermaid` takes Mermaid source. Flowcharts, sequence, state and class diagrams become editable shapes and bound arrows, and a subgraph becomes a labelled box. An ER diagram (such as `CUSTOMER ||--o{ ORDER : places`) becomes tables with their fields, and its relationships become bound arrows with the cardinalities. Mermaid `pie` and `xychart-beta` diagrams become native chart elements (see `charts.md`). Other Mermaid kinds (such as Gantt) are refused as loose shapes (and as blocks with a message to paste them as a picture).
- `sql` takes CREATE TABLE statements and places one ERD table per statement, with its keys (PK, FK, UQ). Each REFERENCES or FOREIGN KEY becomes a bound arrow. A source with no CREATE TABLE is refused.
- `svg` places rectangles, ellipses, lines and paths as editable elements, and text as text. `table` takes CSV or Markdown and places an editable table.
- Give `at` for the top-left corner and `box` for the width. See `examples/import-diagrams.json`.
- The layout of an import is the importer's, not yours. Check it with `canvas.look`, then move things with `canvas.revise`, `canvas.layout_align`, or an `auto_layout` preview (engines include `erd` for imported schemas and `flow`/`graph` for imported flowcharts; preview changes nothing until you apply it).
- Imported tables may not have stable field ids (the README lists this as a limitation). Read the full state, then use `canvas.diagram` to give the fields ids before you rely on editing them.

## Tidying an existing architecture drawing

When asked to clean up what is already there, without changing what it says:

- Use `canvas.tidy` for the same deterministic pass as the app's Region Tidy: exact `ids`, or a `region` `[x, y, w, h]`. It only grids, levels, spaces and straightens; it skips locked and rotated elements, never moves a lane on its own, and leaves parents, field ids, labels and bound endpoints alone. An empty region changes nothing.
- `canvas.tidy` is not the AI Tidy. If the request needs a sketch redrawn, wording or colours changed, or a judgement about what the drawing should mean, that is an AI Tidy mode, not this function.
- Keep every label, lane parent, connection and field id. Relationship endpoints must stay bound.
- For a layout you choose yourself, use `canvas.layout_align` for even spacing of siblings and `canvas.revise` for nudges. Move lanes, not their contents one by one.
- For a tangled graph, import or hand-built diagram, use `canvas.auto_layout` instead: preview a `flow`, `graph`, `tree` or `erd` layout, read its `positions`/`routes`, then apply the identical call so bound connectors reroute around the boxes in the same step. Locked elements stay put as obstacles.
- Read the elements with `canvas.state({detail: 'full'})` before changing them, then `canvas.look` after. Run `canvas.inspect` for machine-checked faults (`text_clipped` in a table cell counts squeezed rows too, `connector_crosses_shape`, `shapes_overlap`, `broken_binding` for a lost field end) and apply its ready `fix` calls; see `quality-review.md`.
- Keep changes small. Change nothing that is already fine.

## Checks before you finish

- `canvas.look` the whole diagram, with `grid` when you need exact positions.
- Look for crossing arrows, labels that run into boxes, databases or tables that overlap, and anything `off_canvas`.
- Confirm each relationship is bound to the intended field (`canvas.state({detail: 'full'})` shows the arrow ends).
