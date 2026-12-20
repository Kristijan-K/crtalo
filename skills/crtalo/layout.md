# Layout, alignment and spacing

Use this reference for where boxes, lanes, frames and text sit relative to each other. Composition (`composition.md`) decides what matters; this reference decides the grid it sits on. Hand-stroke placement is in `hand-drawing.md`.

## The grid

- Page coordinates are world units, x right, y down. A new page fills the monitor in pixels (1200×800 where no display size is known); open a larger `size` with `crtalo.open` for decks and many-table ERDs instead of shrinking everything.
- Keep work inside a margin box: roughly 40–80 units from the page edge, scaled up on larger pages. Nothing important sits half on the edge.
- Pick gaps once, then reuse them: 60–120 units between diagram boxes, about 130 where an arrow label sits in the gap, 120–160 between ERD tables that share a relationship. A gap that changes by a few units per pair reads as carelessness.
- Align connected things: shapes joined by an arrow share a row (left-to-right flow) or a column (top-to-bottom flow) so the arrow can run straight. An elbow from a shape beside another box can run back through that box — move the box, or look and fix the route.

## Choosing the function

| Job | Function |
|---|---|
| Place many equal boxes from data | `canvas.shapes` with computed `at`/`box`, or `layout.row`/`column`/`grid`/`center` slots in the same program (see `automation.md`) |
| Space or align siblings you already placed | `canvas.layout_align` — modes `grid`, `row`, `column`, `left`, `right`, `top`, `bottom`, `center_h`, `center_v`, `distribute_h`, `distribute_v`; `gap` 0–1000, default 24 |
| The same deterministic pass the app runs | `canvas.tidy` with exact `ids` or one `region` — grids, levels, spaces rows/columns of three or more, straightens loose connectors; never moves a lane, frame or picture on its own; skips locked and rotated elements |
| Compute slots for many boxes from data | `layout.row/column/grid/center/stack/wrap/distribute/fit` slots, then one batched `canvas.shapes` call (see `scripting.md`) |
| Lay out plain nodes/edges by an algorithm | `layout.flow/tree/graph/radial` slots (pure, drawing untouched) or `layout.measureText` to size text before placing it |
| Re-lay-out elements already in the drawing (lanes, locks, groups and bound connectors respected) | `canvas.auto_layout`; `preview: true` plans without spending a revision |
| Move, scale, rotate or restyle specific elements | `canvas.revise` |
| Move a lane (its children follow) or change lane membership | `canvas.revise` `move` on the lane; `canvas.diagram` `parents` for membership, `lanes` for stack order |
| Route elbow arrows orthogonally around boxes and separate parallel runs | `smart_grid: true` on `canvas.shapes` arrows or `canvas.revise` `style` (`grid_step`, `line_spacing`, `clearance`, `avoid_crossings`, `pinned_segment`, `line_jump`: `none`/`bridge`/`gap`) |

Rules that prevent most layout damage:

- Never put a lane and its children in one `canvas.layout_align` call: align siblings inside one lane. A lane moves its members, so moving both double-counts.
- `canvas.tidy` is not a redraw and not the AI Tidy. If wording, colours or meaning must change, that is editing, not tidying.
- An empty `canvas.tidy` region changes nothing. Give exact `ids` for the elements you mean.
- After any bulk layout, `canvas.look` the whole drawing: alignment tools can push an arrow across a box or a label off its box.

Example — three boxes in a row with bound arrows, then aligned exactly:

```js
canvas.shapes({
  shapes: [
    { id: 'step0', kind: 'rect', at: [40, 320], box: [160, 90], label: 'Order received' },
    { id: 'step1', kind: 'rect', at: [280, 320], box: [160, 90], label: 'Check stock' },
    { id: 'step2', kind: 'rect', at: [520, 320], box: [160, 90], label: 'Pack' },
  ],
  arrows: [
    { id: 'link0', from: 'step0', to: 'step1' },
    { id: 'link1', from: 'step1', to: 'step2' },
  ],
});
canvas.layout_align({ ids: ['step0', 'step1', 'step2'], mode: 'row', gap: 80 });
```

## Lanes, frames and scenes

- Lanes come first in a `canvas.shapes` list so they sit behind their contents. Every child sets `parent` to its lane id; arrows are never children of a lane.
- A horizontal lane's label sits in a header stripe about 150 units wide at its left. Start children to the right of it (a lane at x 40 takes children from about x 260). See `architecture.md`.
- Frames and scenes are containers for presentation, not decoration: keep each slide's title, body and any graphic inside its frame rectangle with the same margins on every slide (see `presentations.md`). Do not let a slide's content spill into the gap between frames.
- Spatial containment and frame adoption: moving a frame or lane carries the elements placed inside it (unlocked shapes fully contained in a frame move with it unless detached). Place containers behind their contents and keep arrows unparented so cross-container routes stay free.
- An element belongs to the lowest-numbered scene containing its centre. Keep centres well inside their scene and scenes apart, or elements will be assigned to the wrong slide.

## Final alignment pass

1. `canvas.look` the whole drawing (crop `page` or `drawing`).
2. Fix `shapes_overlap` and `off_canvas` by moving or scaling the named elements (`canvas.revise`, then `canvas.layout_align` for siblings).
3. Check every arrow: does it cross a box, run along a table edge, or hide its label? Move a box or change `route` to `elbow` before adding crossings.
4. Check labels fit their boxes (`typography.md`) at the size they will be exported.
5. `canvas.state({detail: 'full'})` only when you need ids, lane parents, ERD field ids or arrow bindings — the summary is enough for ordinary alignment work.
