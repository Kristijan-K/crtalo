# Drawing with OpenDraw

Coordinates are world units: x grows right, y grows down. The page is usually 1200 × 800. Strokes are given in world coordinates; boxes are measured for you.

## The order of work

1. **Plan** the pose and the big masses in your head: where they sit on the page, which way they face, which is nearer. Fill 50–80% of the page.
2. **construct** (optional): a few light pencil ovals and axes, `size` 1, `opacity` 0.3. Delete them later.
3. **contour**: the silhouette, big masses first, far things before near things. Do not draw lines that a nearer part hides.
4. **look**, then fix proportions with `revise` while it is cheap.
5. **detail**: eyes, ears, folds, texture that follows the form.
6. **colour**: `fill` regions under their lines. Always colour when colours were asked for.
7. **shade**: pick one light source and hatch or marker the far side of each mass, plus a cast shadow.
8. **look** again, fix the two or three worst things, finish.

## Lines that look drawn

- Use `d` with C and Q curves for anything organic. With `points`, give one every 15–30 units where the line bends.
- One stroke is one pull of the pen. An outline is several strokes that meet, not one endless loop.
- Vary `size`: 4–6 for the silhouette, 2–3 for inner lines, 1–1.5 for texture.
- 30–90 strokes for an animal or a person; 15–40 for an object. Fur is clumps at turns of the form, not a fringe everywhere.
- Straight lines only where the thing is straight. Symmetric, evenly spaced and parallel reads as a machine.
- Brushes: `ink` lines, `pencil` construction and shading, `brush` bold outlines, `marker` colour areas, `highlighter` emphasis.
- Hands: `sketch` (default), `careful`, `loose`, `clean` (exact, for diagrams), `mine` (the person's own: if they taught OpenDraw their hand under Settings, it draws in that hand; otherwise it is the sketch hand).
- Stamps: the person may have saved drawings. `stamps` lists them by name and size; `place` with `{"stamp":"name","box":300,"at":[x,y]}` puts one down whole (box is optional and fits it in). Use a stamp when the person asks for something they keep drawing; it is not a substitute for drawing what was asked.

## Words

Write only what was asked for. Do not name the parts of a picture nobody asked to have named.

## Working with the tools

- Give every object a `group` name ("tail", "left wing"). `revise`, `look` and `fill` accept group names wherever they take ids.
- Results carry measured bounds, coverage and warnings. Act on the warnings.
- Wrong input changes nothing and lists every problem at once with its path.
- Change what is wrong with `revise`; do not draw over it and do not start again.

## Example

```json
{"stage":"contour","group":"head","color":"#3a241a","strokes":[
  {"d":"M610 300 C600 240 640 190 700 185 C760 182 800 215 806 262","size":5},
  {"d":"M806 262 C830 285 850 300 858 318 C840 338 800 342 770 336","size":4.5},
  {"d":"M640 205 C632 160 640 120 655 100 C678 122 690 152 694 184","size":4}]}
```

## Annotating

Leave the picture alone. Circle or arrow the exact spot, keep marks off what they explain, write short notes beside it, and use one contrasting colour. Marks attach to what is under them and move with it.

## Diagrams

Use `shapes` with bound `arrows` (`from` and `to` take ids). Read left to right or top to bottom, keep equal gaps of 60–120 units, one idea per box, short labels. Colour by meaning, with at most four hues.
