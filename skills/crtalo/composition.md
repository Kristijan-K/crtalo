# Composition

Use this reference to decide where things go before you draw or place a shape. It applies to hand drawings, diagrams, charts, annotations and slides. Tool mechanics are in the other references; this one is only about the picture reading well.

## The first decision

- Name one focal point: the thing the eye must land on first. Everything else supports it by size, contrast, position or quieter colour.
- Decide the reading path: left to right and top to bottom for most Western diagrams and slides; a spiral or diagonal only when the subject is a journey, a cycle or a fall.
- Decide the margin box before any element: keep work inside the page with a breathing edge (roughly 40–80 units on a 1200×800 page). Empty page edge is not wasted space; it is what stops the picture looking cropped by accident.
- Aim for the drawing to span about 60–90% of the page width or height. Under 55% coverage the `small` warning appears: scale about the centre with `revise` scale, do not just add decoration to fill space.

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

## Checking the composition

After the contour or after placing shapes, `look` the whole drawing and ask, in order:

1. Where does the eye land first? Is that the subject?
2. Does anything touch or cross the page edge unintentionally (`off_canvas`)?
3. Are the gaps between related things smaller than the gaps between groups?
4. Do any outlines cross where they should stop (`overlapping_outlines`), and is every accepted crossing a real join?
5. At export size, does the focal still read, or has detail become noise? Shrink the mental image: silhouette first, then masses, then groups, then labels.

Fix composition with `revise` moves, scales and `layout_align` (see `layout.md`), not by drawing over the top. Correct the worst two or three things, then look again — see `quality-review.md`.
