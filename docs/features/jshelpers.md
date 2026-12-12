# Script layout helpers (jshelpers)

Real layout arithmetic for PsychoScript programs, in both engines (Rust and
TypeScript) with identical answers. One Rust implementation
(src/canvas_api/script_layout.rs) computes every helper below: the Rust engine
calls it directly and the TypeScript engine forwards each call to Crtalo, whose
graph, collision and routing helpers reuse the native engine in
src/canvas_api/auto_layout.rs (see docs/features/layout.md for the document
engines). layout.measureText measures with the renderer itself
(src/render/text.rs), never an estimate. The older layout.row, layout.column,
layout.grid and layout.center are unchanged and stay local to each engine.

Helpers are pure: they draw nothing, spend no tool call and no revision, and are deterministic --
the same arguments always give the same slots on both engines (verified against a real
binary on TS and Rust, including `measureText` and graph slots). The shapes you then
place with them still obey the normal per-call caps (one `shapes` call carries at most
200 items), so chunk large slot lists the same way as any other batch. Errors are a catchable TypeError
named 'layout.<helper>: <reason>' in both engines. Most helpers take one options
object (the house style); the positional forms noted below take the same arguments
in order. Unknown extra keys are ignored.

Batch first, as everywhere in scripts: compute all slots, then make one
canvas.shapes call carrying them all.

    const slots = layout.row({ count: 5, at: [40, 100], size: [160, 80], gap: 60 });
    canvas.shapes({
      shapes: slots.map((s, i) => ({ ...s, id: 'step' + i, kind: 'rect', label: 'Step ' + (i + 1) })),
    });

## Slots

layout.stack, layout.wrap and layout.distribute return an array of slots
{at: [x, y], box: [w, h]}, one per size, in input order -- the same shape
layout.row/column/grid return, ready to spread into a shapes item. Sizes come
from sizes: [[w, h], ...] (or items, whose entries may be [w, h], {box: [w, h]}
or {w, h}), or from count + size for uniform sizes. at defaults to [0, 0]
and gap (a number or [gx, gy], overridable per axis with h_gap/v_gap) to 0.

- layout.stack({sizes, at, gap, direction}) -- sizes one after another.
  direction is tb (default), lr, rl or bt (vertical/horizontal,
  down/up/left/right also work). Mirrored directions lay the stack out
  backwards from at, so the first item sits at the far end.
  Positional: layout.stack(sizes).
- layout.wrap({sizes, at, gap, width, columns}) -- sizes packed left to right into
  rows no wider than width; each row is as tall as its tallest item. With
  columns instead of width, the width is that many columns of the widest item
  (plus gaps). An item wider than the width is placed anyway, overflowing its row.
- layout.distribute({sizes, at, in, length, direction, gap}) -- sizes spread along
  direction (lr/horizontal by default, tb/vertical, rl, bt) inside
  in: [x, y, w, h] (or length/span/total, or width/height on the axis,
  from at): first at the start, last at the end, equal gaps between, never closer
  than gap. A single size sits at the start; sizes wider than the extent pack from
  the start and overflow.

## One box in an area

- layout.fit({box, in, mode}) -- one slot: box (size works too) scaled into
  in: [x, y, w, h] and centred there. mode is contain (default: whole box
  inside, aspect kept), cover (rectangle covered, aspect kept, may overflow) or
  stretch/fill (exactly the rectangle). Contain/cover refuse a zero box side.

## Graph layouts (pure nodes, no drawing touched)

layout.flow, layout.tree, layout.graph and layout.radial run the native
engines over plain nodes and edges and return:

    { kind, direction, slots: [{id, at, box}], positions: {id: [x, y]},
      bounds: [x, y, w, h], backEdges: [{from, to}], warnings: [string] }

    const g = layout.graph({
      nodes: [{ id: 'api', size: [160, 80] }, { id: 'db', box: [160, 80] }, 'cache'],
      edges: [['api', 'db'], { from: 'api', to: 'cache' }],
      at: [40, 100], gap: 48, direction: 'lr',
    });
    canvas.shapes({ shapes: g.slots.map((s) => ({ ...s, kind: 'rect', label: s.id })) });

- Nodes: nodes (or items) is a list of id strings or objects with id (or
  name) and a size/box or w/h; a missing size defaults to [160, 80]. A
  node with fixed_at: [x, y] (or fixed: true/locked: true with at) keeps
  that place while the rest flow around it; lane is carried for swimlane kinds.
  Duplicate ids keep their first node (reported in warnings).
- Edges: edges (or links) is a list of [from, to] pairs or {from, to}
  objects (source/target and start/end spell the ends too). Edges naming
  unknown nodes are ignored and reported; cycle-closing edges come back in
  backEdges with a warning, never a hang.
- Options: at/origin (default [0, 0]; or the origin of in/area/rect,
  whose width then also bounds grid-like derivations), gap (default 48, unlike
  the slot helpers' 0), direction/dir (tb/lr/rl/bt and aliases; defaults
  are lr for graph and tb for flow/tree), root/center/centre, columns,
  width.
- Positional: layout.graph(nodes, edges, options) (the graph helpers all take
  this form; a lone {from, to} object is one edge).

Kinds: flow hierarchical layered flow (default top-down), tree tidy rooted
tree/forest, graph left-to-right dependency ranks, radial concentric rings
around root (or the best-connected node). For mind maps, swimlanes, ERD,
sequences, document-aware layout (lanes, locked/rotated elements, groups,
bindings) use canvas.auto_layout below, which is the auto_layout MCP tool.

## Measuring text (the renderer's own metrics)

    const m = layout.measureText({ text: 'Node a label', size: 14, width: 60 });
    // m = { width, height, lines, wrapped }  (cut: true only if the renderer cut text)
    canvas.shapes({ shapes: [{ id: 'a', kind: 'rect', at: [0, 0], box: [200, m.height + 8], label: 'Node a label' }] });

- layout.measureText({text, size, font, weight, width}), also
  layout.measureText(text, options) and layout.measureText(text, size).
- Defaults mirror a shape label: size 14 (font_size/fontSize work), font
  sans (sans/hand/mono/serif), weight 550. width (max_width too)
  wraps exactly as the renderer wraps a label; without it, each paragraph is one
  line. Returns the widest line's advance as width, lines * size * 1.3 as
  height, the line count as lines, and the wrapped strings as wrapped. This
  is the same measurement behind text_clipped warnings, so a box sized from it
  (plus the shape's own padding) does not clip.
- Limits: at most 8192 characters (the renderer's wrapper limit); at most 1000
  wrapped lines are returned, with cut: true when text was left out. Empty text
  measures one blank line.

## Collisions and routing

- layout.avoidCollisions({rects, obstacles, gap}), also
  layout.avoidCollisions(rects, obstacles, gap) -- each rect, in order, pushed
  straight down past anything it overlaps (the obstacles, then rects already
  placed), plus gap (default 0). Rects and obstacles may be [x, y, w, h]
  arrays or {at, box} slots (or {x, y, w, h}); the answer keeps each rect's
  own form and extra fields such as id. Rects never move left or up, so clean
  input comes back unchanged.
- layout.routeOrthogonal({from, to, obstacles, clearance}), also
  layout.routeOrthogonal(from, to, obstacles, clearance) -- the native
  obstacle-avoiding orthogonal route between two points (clearance default 10),
  as [[x, y], ...] from from to to with axis-aligned segments only. When no
  route exists in the searched area, a plain midpoint elbow that still connects
  the ends is returned.

## canvas.auto_layout

canvas.auto_layout(args) is the auto_layout MCP tool inside a script, with the
tool's own arguments minus id/revision (ids, region, scope, kind,
direction, gap, at, preview, route_connectors, ...; see
docs/features/layout.md). It spends one counted tool call, respects the run's
scope and permissions exactly like a direct call, and preview: true plans
without changing the drawing or spending a revision. Unlike the pure helpers it
edits the drawing in place: locked/rotated elements stay put, lanes/frames/groups
are respected, and bound connectors are rerouted.

    canvas.auto_layout({ kind: 'graph', ids: ['web', 'api', 'db'], preview: true });
    canvas.auto_layout({ kind: 'flow', scope: 'drawing' });

## Limits

List arguments (sizes, nodes, rects, points) hold at most 5000 entries;
count/columns at most 1000. Argument values must be plain JSON data. Layout
helpers do not count toward the script call cap; canvas.auto_layout does, as a
tool call. Scripting state (sessions, libraries, memory) lives in service
sidecars and does not travel with the drawing file.
