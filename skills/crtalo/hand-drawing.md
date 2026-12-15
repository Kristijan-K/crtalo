# Hand drawing

Use this reference when the person asks for a drawing rather than a diagram: an animal, a person, an object, a scene, a doodle. The picture is built in stages, and `canvas.look` checks each stage before the next one starts.

Copy from `examples/fox-sleeping.json` (an animal, with two looks, marker colour, shade, a png and a replay mp4) or `examples/teapot-still-life.json` (an object, filled by group name).

## Stages

| Stage | Function | What goes in it |
|---|---|---|
| plan | none | Where the big masses sit, which way the subject faces, which part is nearer. The drawing should span 60–90% of the page width or height. |
| construct | `canvas.draw`, `stage: 'construct'`, `brush: 'pencil'`, `color: '#8d8f98'`, `size` 2–2.6 | Light ovals and axes. They stay faintly visible under the ink. One group called `construction`. |
| contour | `canvas.draw`, `stage: 'contour'` | The silhouette: long curved strokes that meet end to start, big masses before small, far things before near. Leave out every line a nearer part hides. |
| look | `canvas.look` | Check proportions and placement. Fix them with `canvas.revise` now, while it is cheap. |
| detail | `canvas.draw`, `stage: 'detail'` | Eyes, ears, joints, folds, texture that follows the form. Inner lines are thinner than the outline. |
| colour | `canvas.fill`, `stage: 'colour'` | Marker passes over each closed region, under the lines. |
| shade | `canvas.fill`, `stage: 'shade'`; then `canvas.draw` with `brush: 'pencil'` | One light source. A darker marker pass on the far side of each mass, and a loose pencil scribble for the cast shadow. |
| finish | `canvas.draw`, `stage: 'finish'` | Optional highlights: short white strokes (`color: '#ffffff'`, `brush: 'ink'`, `size` 5–6) on the lit side. Small marks the request asks for, such as sleep marks, go here too. |
| check | `canvas.look`, then `canvas.finish` | Fix the worst two or three things, then finish. |

The stage names are the schema's: `construct`, `contour`, `detail`, `colour` (British spelling), `shade`, `finish`.

A stage is one program, or a few: build the stage in one program, then `canvas.look` in the next. Never draw a whole picture in one program with no look.

```js
// contour stage: the fox's silhouette, one group per part
canvas.draw({ stage: 'contour', strokes: [
  { group: 'body', d: 'M 300 420 C 300 330 420 300 520 320 C 600 335 640 380 640 420 C 640 470 600 500 520 500 C 420 500 300 480 300 420 Z', closed: true, size: 5 },
  { group: 'head', d: 'M 600 330 C 600 290 640 270 680 275 C 720 280 735 310 730 340 C 725 370 690 385 660 378 C 625 370 600 355 600 330 Z', closed: true, size: 5 },
] });
return canvas.ids();
```

## How many strokes

- A simple animal takes 15–60 strokes; a detailed one can take up to about 90.
- An object takes 10–40 strokes. A person takes 30–60.
- More strokes do not make a better drawing. Fur is clumps at the turns of the form, not a fringe along every edge.
- One `canvas.draw` call takes at most 200 strokes. Split a long drawing over several calls, one group per object.

## Strokes

- One stroke is one pull of the pen. An outline is several strokes that meet end to start, not one endless loop.
- A stroke has `d` (an SVG path in world units) or `points` (a list of `[x, y]`), never both. A `d` string is limited to 20,000 bytes, and a stroke to 4,000 points.
- Use `d` with `C` and `Q` curves for anything organic. With `points`, put a point every 15–30 units where the line bends.
- Draw a curled silhouette (a sleeping cat, a tail, a fish) as one or two long strokes first. Inner lines come after, one stroke each.
- Straight lines only where the thing is straight. Evenly spaced parallel lines look like a machine.
- Set `size` per stroke: 4–6 for the silhouette, 2–3 for inner lines, 1–1.5 for texture. A call-level `size` applies to every stroke that does not set its own.
- `group` can be set on the call or on each stroke. Put each object in its own group; `canvas.fill`, `canvas.look`, `canvas.revise` and `crtalo.export` take group names wherever they take ids.
- A closed stroke (`closed: true`) can carry its own fill: set `fill` (a colour) and `fill_style` on that stroke in `canvas.draw`. Use this for one outline you are drawing now.

## Brushes and hands

| Field | Values | Use |
|---|---|---|
| `brush` | `ink`, `pencil`, `marker`, `highlighter` | `ink` for lines and bold outlines (`size` 5–6), `pencil` for construction and shading, `marker` for solid, even strokes on top of the ink, `highlighter` for a see-through band behind the ink (colour areas: `fill` with style `marker`, or the highlighter) |
| `hand` | `sketch`, `careful`, `loose`, `clean`, `mine` | Pen strokes use `sketch` by default in draw mode; shapes are `clean` by default in every mode. `careful` is steadier, `loose` suits construction and scribbles. `mine` only when the person has calibrated their own hand (Settings, My hand). |

`hand` is set on a `canvas.draw` or `canvas.place` call, and on each shape in `canvas.shapes`. It is not set per stroke.

## Colour

- Each stroke can set its own `color` (outline colour) and `opacity`.
- `canvas.fill` colours a region that is already drawn. Its `region` is one group name, a list of stroke or element ids, or an SVG path string.
- A list of ids must make a closed region. If two strokes are more than 40 units apart at their ends, nothing is filled and an `open_region` warning names the strokes and the gap. Extend one stroke, or pass a closed path.
- An SVG path region takes the group whose strokes it lies inside or matches. With no such group, the fill is given a new group, and the answer names it.
- `style` (or `fill_style` on a stroke): `marker` is the look of felt-marker passes, streaky where they overlap, and the default for a hand drawing. `hatch` is pen hatching. `solid` only when a flat colour is asked for. `none` is no fill.
- Use every colour the request names. If a colour is named and nothing has it, a `missing_colour` warning is raised.
- Fills lie under the ink, so the outlines you drew earlier stay visible: ink lines always show over colour, whatever order they were drawn in.
- Colour areas stack by size. A fill lies under every larger colour area and over every smaller one, so a window filled inside a building lies on top of it, in the same call or a later one. A background (sky, ground) can be filled last: it goes behind the colour it contains instead of covering it.
- A fill never covers a pen stroke (colour stage, highlighter) drawn before it.
- A `fill` written on a stroke (`fill` and `fill_style` in `canvas.draw`) stays where that stroke is in the drawing order, so it covers what was drawn before it: a tread band's own fill hides wheels drawn earlier. For an area other things sit on (a tread, a mound, a wall), draw the outline, then colour it with `canvas.fill`, whose areas stack by size under the ink.
- A dot (an eye glint, a rivet): a small closed stroke with `fill` and `fill_style: 'solid'`. Without a fill a small closed stroke is a ring.
- A background filled last still shows through translucent fills above it: fill big masses `solid` when they must read as flat colour over a sky.
- A marker fill is translucent, so what lies under it shows through. `solid` is opaque: it hides colour areas and pen strokes under it, and that raises `covers_ink`.
- A fill cannot hide ink lines. To show an object in front of a patterned surface (hatching, stripes), keep the pattern strokes out of that object's area.

Example, from the teapot: `canvas.fill({stage: 'colour', fills: [{region: ['body'], color: '#2c6e8f', style: 'marker'}]})` fills the closed stroke group named `body`.

## look and revise

- `canvas.look` returns a picture and a `note` that maps pixels to world coordinates: `world = origin + pixel / scale`. The `shows` field gives `world` as `[x, y, w, h]` and `scale`.
- `crop` zooms: `'page'` (the whole canvas), `'drawing'` (the ink), an element id, a group name, or `[x, y, w, h]`. `grid: true` draws a labelled coordinate grid for finding exact positions. `crops` checks up to 8 parts (a head, a hand, a shadow) in one call, each returned labelled in `views[]`; `size` or `max_px` (up to 4096) renders a small detail at judging size instead of the default 1000 px long side. `highlight` outlines named groups over the render, and `highlight_changed` outlines everything your last revise moved, added or deleted (deleted parts at their old bounds), so a fix can be checked without hunting for what changed. `problems` crops named groups or zones to their padded ink. All of these only draw on the returned picture; the drawing is unchanged.
- Run `canvas.inspect` before finishing for the coded faults a look leaves to judgement — overlapping or hidden parts, detail that vanishes at export size, off-page ink — and apply its ready `fix` calls; see `quality-review.md`. (The hand-style warnings in the table below, such as `small` and `overlapping_outlines`, remain separate.)
- `canvas.revise` changes what is there: `move` (`by` or `to`), `scale` (`by` a factor; scales about the centre of the ids unless `about` is given), `rotate` (`degrees`), `style`, `replace` (a new `d` or `points` for the same id), `delete`, `front`, `back`.
- Fix a drawn part by revising it, not by drawing over it. Overlaid strokes stack up and make the warnings worse.

## Proportions

- Block the subject in two or three big masses before any outline: a body oval, a head circle, a tail shape. Compare them with each other, not with a memorised ratio.
- Put each limb, ear and part in its own group so it can be moved or scaled alone.
- A curled or sleeping animal reads from its silhouette. Get the outline right before adding eyes and fur.
- For an object, start from a simple solid (a cylinder, a box, an ellipse) and carve it. Draw where it meets the surface before anything else.

## Warnings in a hand drawing

| Code | Meaning | Fix |
|---|---|---|
| `no_look` | The drawing changed since the last look | Call `canvas.look` before more detail |
| `small` | The drawing spans under 55% of the page (coverage below 0.55) | Scale it about its centre with `canvas.revise` (the warning gives a factor), aiming for 60–90% |
| `straight_lines` | Long dead-straight runs | Add curves with `d`, or points every 15–30 units |
| `few_points` | A long curve has too few points and will look angular | Use `d` with `C` or `Q` |
| `open_region` | A fill could not close (a gap over 40 units), or a gap was joined with a straight line | Extend a stroke, or pass a closed path or SVG path |
| `overlapping_outlines` | Outlines of different things cross, so both show | Draw far to near and stop the far line where the near thing covers it, or fill the near thing. A part that joins another (a spout, a handle) crosses by design; accept that one with a reason |
| `over_lines` | A colour lies over an outline already on the canvas | Lower `opacity` below 0.6, or use the `highlighter` brush |
| `covers_ink` | A solid colour hides colour areas or pen strokes drawn before it (more than three, or any on a fill that covers half the page) | Give the fill `style: 'marker'` or an `opacity` below 0.6, or fill the background first so it lies under them |
| `marker_clip_budget` | The marker outline is too intricate to clip | Give the region fewer points or fewer tight turns |
| `missing_glyphs` | The hand has no letterform for a character; it is drawn as a box | Use plain letters |
| `unasked_label` | Words were drawn that the request did not ask for | Remove them, or put the words in `brief` when opening the canvas |
| `default_colour` | No colour was given, but the request names one | Set `color` |
| `missing_colour` | The request names a colour nothing has | Colour the part it belongs to |

The full list, with the other codes (`off_canvas`, `shapes_overlap`, `on_top`, `import`, `box_ignored`), is in `tools.md`. `canvas.finish` repeats each warning that is still true.
