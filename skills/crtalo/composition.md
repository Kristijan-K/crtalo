# Composition

Use this reference to decide where things go before you draw or place a shape. It applies to hand drawings, diagrams, charts, annotations and slides. Function mechanics are in the other references; this one is only about the picture reading well.

## The first decision

- Name one focal point: the thing the eye must land on first. Everything else supports it by size, contrast, position or quieter colour.
- Decide the reading path: left to right and top to bottom for most Western diagrams and slides; a spiral or diagonal only when the subject is a journey, a cycle or a fall.
- Decide the margin box before any element: keep work inside the page with a breathing edge (roughly 40–80 units on a 1200×800 page). Empty page edge is not wasted space; it is what stops the picture looking cropped by accident.
- Aim for the drawing to span about 60–90% of the page width or height. Under 55% coverage the `small` warning appears: scale about the centre with `canvas.revise` `scale`, do not just add decoration to fill space.

## Balance and grouping

- Balance is not symmetry. A large quiet mass on one side can balance a small strong focal on the other. Symmetric, evenly spaced and parallel reads as a machine unless the thing really is a machine.
- Group by meaning: related things are near, aligned and similarly styled; unrelated things are separated by a clear gap. Proximity and alignment do the grouping before colour or boxes do.
- Use one or two alignment axes per picture, not a new axis per element. Shared left edges, shared baselines and shared centres are what make a layout look intentional.
- Leave negative space around the focal point. If every area is equally busy, nothing is the subject.

## Depth and order (hand drawings)

- Block two or three big masses first: body/neck/head, ground/object, far/near. Compare masses with each other, not with a memorised ratio.
- Draw far to near. Stop a far outline where a nearer part covers it; do not draw lines that will be hidden. A near part that joins another (a spout, a handle, a limb) may cross by design — accept that warning with a reason instead of breaking the join.
- One horizon or ground line per scene. Objects sit on it or hang from a stated support; floating objects need a shadow, a connector or a reason.
- One light source for colour and shade. Decide it when you colour, not stroke by stroke.

## Diagrams and slides

- One idea per box; move detail into a second box or a note, not onto an arrow.
- Put connected things on the same row or column where you can, so arrows run straight. A route that leaves a shape beside another shape can run back through that shape.
- Colour by meaning with at most four hues, reused for every element of one kind. Reserve the strongest contrast for the focal or required element, not for decoration.
- For a slide deck, each frame is its own composition inside its scene rectangle: same title position, same margin, same reading order on every slide. Variation between slides should come from content, not from a moving layout.

## When a hand layout fights you: `canvas.auto_layout`

For a large or tangled diagram, stop nudging boxes one by one and let the deterministic `canvas.auto_layout` function place them: `flow`, `graph`, `tree`, `mindmap`, `radial`, `swimlane`, `erd`, `sequence`, `grid`, `masonry`, or `auto` (the default) to infer one from lanes, ERD tables and edges. Scope it with `ids`, a `region`, a `scope` (`selection`, `drawing`) or the whole drawing; set `direction`, `gap`/`h_gap`/`v_gap`, `columns` for grid and masonry, `root` for a tree, mind map, radial centre or first sequence participant, and `at` for where the layout starts. Always preview first: `canvas.auto_layout({preview: true, ...})` returns `positions` and connector `routes` and changes nothing, spending no revision. Then run the identical call without `preview`. Bound connectors are rerouted orthogonally around the boxes (`route_connectors`, on by default) with their bindings, labels and styles preserved, and repeating a layout on its own output changes nothing. Locked and rotated elements never move and act as obstacles other nodes are pushed around; lane and frame parents keep their children inside them, and groups keep their internal spacing. In the editor, the Layout panel (**Alt+Shift+L**, or the Layout button beside Tidy) previews the same engines on the real canvas and **Apply** commits as one undo step; **Alt+Shift+R** reroutes bound connectors without moving any box. See `layout.md` for spacing by hand and `diagrams.md` for choosing between them.

## Combining closed shapes (editor)

In the app, two or more closed shapes (rectangle, ellipse, diamond, closed freehand) can be combined with Union, Intersect, Subtract or XOR — selection-bar buttons, the context menu, or Alt+Shift+U / I / S / O. The first selected shape is the subject: the others cut away from it in Subtract, and its style and label carry to the result, which is one editable closed freehand element per connected piece, holes included. From a program the same ops are `canvas.revise({boolean: [{op: 'union', ids: ['a', 'b']}]})` (ops union, intersect, subtract, xor; atomic per call). An agent should treat such a piece as an ordinary closed freehand outline (it can be filled, moved and combined again), not redraw it as the shapes it came from.

## Checking the composition

After the contour or after placing shapes, `canvas.look` the whole drawing and ask, in order:

1. Where does the eye land first? Is that the subject?
2. Does anything touch or cross the page edge unintentionally (`off_canvas`)?
3. Are the gaps between related things smaller than the gaps between groups?
4. Do any outlines cross where they should stop (`overlapping_outlines`), and is every accepted crossing a real join?
5. At export size, does the focal still read, or has detail become noise? Shrink the mental image: silhouette first, then masses, then groups, then labels.

Fix composition with `canvas.revise` moves, scales and `canvas.layout_align` (see `layout.md`), not by drawing over the top. Correct the worst two or three things, then look again — see `quality-review.md`. For machine-checked spacing, run `canvas.inspect`: `spacing_tight` (top-level shapes under 6 units apart), `spacing_uneven` (a row or column of three or more whose gaps differ wildly), `shapes_overlap` and `connector_crosses_shape` name the composition faults a look makes you hunt for by eye.
