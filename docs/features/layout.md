# Auto-layout (layout wave)

Deterministic, native layout engines in Rust (`src/canvas_api/auto_layout.rs`) plus the
`canvas.auto_layout` script function (the tool behind the auto-layout panel). The same nodes, edges and options always produce the same
positions: no model, no randomness, ties break by document order. Elements stay exactly
the editable kinds they were; nothing is flattened into a picture.

## Engines (`kind`)

| kind | What it does | Default direction |
|---|---|---|
| `auto` | Infers (below) | per inferred kind |
| `flow` | Hierarchical layered flow by longest-path ranks | `tb` |
| `graph` | Dependency graph by ranks, left to right; cycles become back edges | `lr` |
| `tree` | Tidy rooted tree/forest (org chart top-down) | `tb` |
| `mindmap` | Single centre root, branch subtrees balanced left/right (`tb`), all right (`lr`), or all left (`rl`) | centre (balanced) |
| `radial` | Concentric BFS rings around a centre node | top start angle |
| `swimlane` | Nodes grouped by their lane, in rank order along each lane | lane orientation |
| `erd` | Entity layering: LR ranks, hubs first, lone children aligned to their parent | `lr` |
| `sequence` | Participants in one horizontal row (tall lifelines first) | `lr` (row) |
| `grid` | Row-major grid, nodes centred in cells | - |
| `masonry` | Each node joins the shortest column | - |

`auto` inference, in order: any selected lane or lane child -> `swimlane`; any selected
`table` with stable ERD row ids -> `erd`; edges -> a chain is `flow`, an acyclic
forest (indegree at most 1) is `tree`, anything else is `graph`; no edges -> `flow`
along the axis the centres already line up on, otherwise `grid`.

Cycles: ranks are computed longest-path with a deterministic break (the earliest
remaining node in document order is placed next). Edges that then run against the
ranks, including self-loops, are reported in `back_edges` / `layout_warnings` and
drawn as back edges; the layout never loops.

## Tool API: `canvas.auto_layout`

Called as `canvas.auto_layout({...})` inside a script, in the headless, editor and live
servers (in the editor it is offered in diagram and tidy modes). All fields are optional;
the script call's `id` and `revision` are not part of the arguments:

| field | type | default | meaning |
|---|---|---|---|
| `ids` | string[] | - | Element ids or group names to lay out |
| `region` | `[x,y,w,h]` | - | Only elements mostly inside this rect; layout starts at its top-left with its width |
| `scope` | `selection \| ids \| region \| drawing` | inferred, else `drawing` | `ids`/`region` imply their scope; `drawing` is the whole drawing, `selection` is the current editor selection |
| `kind` | enum above | `auto` | Aliases: `hierarchical`->flow, `layered`/`dag`->graph, `org_chart`->tree, `mind_map`/`mind-map`->mindmap, `lanes`->swimlane, `er`->erd, `sequence_diagram`->sequence |
| `direction` | `tb \| lr \| rl \| bt` | kind default | Aliases: `vertical`/`down`->tb, `horizontal`/`right`->lr, `left`->rl, `up`->bt |
| `gap` | number 0-1000 | 48 | Both gaps when `h_gap`/`v_gap` absent |
| `h_gap` / `v_gap` | number 0-1000 | `gap` or 48 | Horizontal / vertical gaps |
| `columns` | integer 1-100 | derived | Grid/masonry columns; otherwise derived from `width`, then the node count |
| `at` | `[x,y]` | scope anchor | Top-left the layout starts at |
| `width` | number | region width or none | Target width used to derive grid/masonry columns |
| `root` | string | inferred | One element id: tree/mindmap/radial centre, sequence first participant |
| `preview` | boolean | false | Plan only: returns positions/routes, changes nothing, spends no revision |
| `route_connectors` | boolean | true | Reroute bound connectors orthogonally around boxes |

Field aliases follow the house style: `elements` for `ids`, `area`/`rect` for
`region`, `layout`/`engine` for `kind`, `dir` for `direction`, `origin` for `at`,
`center`/`centre` for `root`, `dry_run` for `preview`, `route`/`routing`/
`avoid_collisions` for `route_connectors`, `gap_x`/`gap_y` for the gaps.

Examples:

```json
{"kind":"graph","ids":["web","api","db"],"direction":"lr","preview":true}
{"kind":"swimlane","scope":"drawing"}
{"kind":"grid","region":[40,40,900,600],"columns":3,"gap":32}
{"kind":"mindmap","root":"idea","ids":["idea","a","b","c"]}
{"kind":"flow","scope":"selection","route_connectors":false}
```

Preview result (no revision spent): `preview:true`, `kind`, `direction`, `changed`,
`moved`, `rerouted`, `ids`, `positions` (id -> [x,y]), `routes` (connector id ->
world points), `bounds`, `layout_warnings`, `note`.

Applied result: the usual receipt (`revision`, `elements`, `counts`, `bounds`, plus
off-canvas `warnings` objects) with `changed`, `preview:false`, `kind`,
`direction`, `moved`, `rerouted` and `layout_warnings` (strings). Repeating the same
call on its own output changes nothing (`changed:0`, note "Already laid out").

Scope rules: ids, region, scope and selection are mutually exclusive sources and
conflicting combinations are errors that change nothing. An empty region is a no-op
note, like tidy. In editor/live runs, elements the request may not edit (outside the
selection/scope, or reached only as a carried descendant or rerouted connector) are
restored unchanged and listed in `layout_warnings`; the rest of the layout applies.

## Guarantees

- Locked or rotated elements never move and never resize; they keep their exact
  geometry and act as obstacles other nodes are pushed around.
- Lane and frame parents are respected: children are laid out inside their parent
  (with headroom for the lane title). A lane/frame is resized and moved only when it
  is itself in scope and movable; otherwise its size is kept and overflow is warned.
  Unselected descendants of a moved element (pins, labels, children) are carried by
  the same delta.
- Spatial containment distinguishes compound nodes from structural containers:
  - **Compound nodes**: shapes containing standalone text, icons, pins or
    decorative lines move together as one compound unit (matched using visual
    text bounds so legacy overhanging text boxes still match their enclosing
    box). Compound children are carried with their host and excluded from
    connector routing obstacles.
  - **Structural containers**: large enclosing shapes and unparented `frame`s
    that wrap multi-box sub-diagrams act as containers, laying out their child
    boxes inside while preserving top header text above the laid-out children.
- Element groups in scope keep their internal offsets as one unit.
- Bindings, labels, styles and field ids are copied unchanged; only positions,
  container sizes and rerouted connector points change. Bound connectors keep their
  bindings and become elbow-routed with stored intermediate points, so later manual
  edits still work. Rerouting clears a connector path/pressure data it replaces.
- Connectors are rerouted when they are in scope or bound to a laid-out element;
  their ends attach at the side midpoints elbow connectors use, so a reroute is
  stable when repeated. Routes are orthogonal, avoid box interiors by
  `route_connectors` clearance of 10,
  and never pass through endpoint boxes. Lanes/frames are backgrounds, not obstacles.
  If no route exists in the searched area, a midpoint elbow is kept and the drawn
  points still connect the ends.
- Hidden, scene, pin and freehand elements are not laid out as nodes. Pins and other
  parented marks follow their host by the carried-delta rule.

## Rust interface

Module `crate::canvas_api::auto_layout` (public). Pure, document-free:

- `LayoutKind` (`Auto, Flow, Graph, Tree, MindMap, Radial, Swimlane, Erd, Sequence,
  Grid, Masonry`) with `NAMES`, `name()`, `parse()`.
- `Direction` (`TopDown, LeftRight, RightLeft, BottomUp`) with `tb/lr/rl/bt` names.
- `LayoutOptions { kind, direction: Option<Direction>, h_gap, v_gap, columns:
  Option<usize>, origin: Option<Point>, width: Option<f32>, root: Option<String>,
  lane_order: Vec<String>, route_connectors: bool }`, `Default` = auto/48 gaps,
  and `resolved_direction(kind)`.
- `NodeSpec::new(id,w,h)`, `NodeSpec::in_lane(id,w,h,lane)`,
  `NodeSpec::fixed_at(id,w,h,at)`; `EdgeSpec::new(from,to)`.
- `layout_nodes(nodes, edges, opts) -> LayoutResult { placed: Vec<Placed{id,at,
  rank}>, bounds, back_edges, warnings }` — the entry point behind the
  `layout.graph/flow/tree/...` script helpers. `Auto` here uses the pure rules (lane fields, edges, grid).
- `layered_ranks(nodes, edges) -> (Vec<Vec<usize>>, Vec<EdgeSpec>)`.
- `avoid_collisions(rects, obstacles, push_gap) -> Vec<Rect>` — behind
  `layout.avoidCollisions`: in-order push-down until clear, clean input unchanged.
- `route_orthogonal(start, end, obstacles:&[Rect], clearance) -> Vec<Point>` —
  behind `layout.routeOrthogonal` for connectors.

Document layer:

- `layout_document(document, ids, opts) -> LaidOut { document, moved, rerouted,
  positions, routes, bounds, kind, direction, warnings }` — the whole MCP engine
  without a draft or scope.
- `is_layout_box(kind)`.
- `auto_layout_tool(draft, arguments, host)` and `tool_value(profile)` (schema).

Script surface: `canvas.auto_layout({...})` runs this tool, and the pure helpers
`layout.graph(nodes,edges,opts)`, `layout.flow`, `layout.tree`, `layout.radial`,
`layout.avoidCollisions(rects, obstacles, gap)` and
`layout.routeOrthogonal(a, b, obstacles, clearance)` return the same
`LayoutResult`/points shapes (see [jshelpers.md](jshelpers.md)). UI buttons and palette entries can call
`layout_document` on the editor selection and accept the returned document as one
undo step.

## Limitations

- Ranks use longest path, so a node reachable by a short and a long path sits in the
  long rank; connectors can run backwards only as reported back edges.
- Swimlane members are sequenced by rank inside the lane, not aligned into columns
  across lanes; cross-lane edges still route between the placed boxes.
- Sequence order is participant order only; message arrows are connectors you draw
  or reroute, not nodes (tall lifelines sort first, `root` overrides).
- Container nesting is by direct parent; a locked child inside a moved lane keeps
  its absolute place and its lane may then report overflow.
- Connector routing searches widening areas around the straight-line bounds and
  caps its grid; a fully enclosed end falls back to a midpoint elbow.
