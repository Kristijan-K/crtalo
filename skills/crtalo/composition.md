# Composition

Use this reference for the mechanics of placing things: auto-layout, combining closed shapes, and the checks the tools run on placement. It applies to hand drawings, diagrams, charts, annotations and slides. Function mechanics are in the other references.

What the picture should look like (the focal point, margins, how much of the page it fills, balance and reading order) comes from the active style. Read it first with `crtalo.style()`, the default style the person chose, or the style the person or prompt names (`crtalo.styles.list()` lists them), and follow it; the request wins where it differs.

## Auto-layout

For a large or tangled diagram, stop nudging boxes one by one and let the deterministic `canvas.auto_layout` function place them: `flow`, `graph`, `tree`, `mindmap`, `radial`, `swimlane`, `erd`, `sequence`, `grid`, `masonry`, or `auto` (the default) to infer one from lanes, ERD tables and edges. Scope it with `ids`, a `region`, a `scope` (`selection`, `drawing`) or the whole drawing; set `direction`, `gap`/`h_gap`/`v_gap`, `columns` for grid and masonry, `root` for a tree, mind map, radial centre or first sequence participant, and `at` for where the layout starts. Always preview first: `canvas.auto_layout({preview: true, ...})` returns `positions` and connector `routes` and changes nothing, spending no revision. Then run the identical call without `preview`. Bound connectors are rerouted orthogonally around the boxes (`route_connectors`, on by default) with their bindings, labels and styles preserved, and repeating a layout on its own output changes nothing. Locked and rotated elements never move and act as obstacles other nodes are pushed around; lane and frame parents keep their children inside them, and groups keep their internal spacing. In the editor, the Layout panel (**Alt+Shift+L**, or the Layout button beside Tidy) previews the same engines on the real canvas and **Apply** commits as one undo step; **Alt+Shift+R** reroutes bound connectors without moving any box. See `layout.md` for spacing by hand and `diagrams.md` for choosing between them.

## Combining closed shapes (editor)

In the app, two or more closed shapes (rectangle, ellipse, diamond, closed freehand) can be combined with Union, Intersect, Subtract or XOR — selection-bar buttons, the context menu, or Alt+Shift+U / I / S / O. The first selected shape is the subject: the others cut away from it in Subtract, and its style and label carry to the result, which is one editable closed freehand element per connected piece, holes included. From a program the same ops are `canvas.revise({boolean: [{op: 'union', ids: ['a', 'b']}]})` (ops union, intersect, subtract, xor; atomic per call). An agent should treat such a piece as an ordinary closed freehand outline (it can be filled, moved and combined again), not redraw it as the shapes it came from.

## Checking the placement

After the contour or after placing shapes, `canvas.look` the whole drawing, then check the faults the tools measure:

- `off_canvas`: ink or a shape touches or crosses the page edge. Move it onto the page, or open a larger page with `size`.
- `small`: the drawing spans under 55% of the page (coverage below 0.55). Scale about the centre with `canvas.revise` `scale`.
- `overlapping_outlines`: outlines of different things cross where they should stop. Draw far to near, or accept a crossing that is a real join, with a reason.
- `spacing_tight` (top-level shapes under 6 units apart), `spacing_uneven` (a row or column of three or more whose gaps differ widely), `shapes_overlap` and `connector_crosses_shape` name the placement faults that `canvas.inspect` finds.

Fix placement with `canvas.revise` moves, scales and `canvas.layout_align` (see `layout.md`), not by drawing over the top. Correct the worst two or three things, then look again — see `quality-review.md`.
