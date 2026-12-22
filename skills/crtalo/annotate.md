# Annotating pictures and screenshots

Use this reference when the person wants marks over something that already exists: a screenshot, a photo, a picture, code, or part of another drawing. Annotate mode never changes what it points at. Only the marks are new. Copy from `examples/annotate-screenshot.json`.

## Steps

1. Open the drawing in a service-level run: `return crtalo.open({mode: 'annotate', brief, folder, title})`. Put any words the marks will carry into `brief`, so they are not flagged as unrequested.
2. Place the picture in a drawing run with an `element_id` you will use later: `canvas.place({image, at, box, element_id: 'shot'})`.
   - `image` is an absolute path string, or `{data: '<base64>'}` for a picture you do not have a path for.
   - `at` is the top-left point, and `box` is the width. The height follows the picture's aspect ratio (a 400 by 240 picture placed with `box` 600 is 600 by 360).
   - A path inside a hidden folder (such as `~/.cache`) or inside Crtalo's own folders is refused with "That image path is not allowed". Send base64 instead.
3. `canvas.look({ids: ['shot'], grid: true})`. Read exact positions from the grid, or convert a pixel with the `note` (see below).
4. Mark the spot with `canvas.draw`: `stage: 'finish'`, a contrasting `color` such as `#e03131`, `size` 3–5, and `on` set to the picture's id. A circle is one closed stroke, for example `canvas.draw({on: 'shot', strokes: [{d: 'M205 300 C205 220 300 205 365 205 C430 205 525 220 525 300 C525 380 430 395 365 395 C300 395 205 380 205 300 Z', closed: true, size: 4}]})`. `on` ties the marks to the picture: when the picture moves, they move with it.
5. Write the note beside the picture, not over it. Use a `canvas.shapes` box with a short label such as `1  Dark block`, and an arrow whose `from` is the note and whose `to` is a point on the mark, for example `[525, 300]`. A `canvas.letter` call also works for a short note: give `at`, `size` and `color`.
6. `canvas.look({crop: 'page'})` and check that every mark lands where it should. Correct with `canvas.revise` (`move`, `scale`, `replace`).
7. `return canvas.finish({summary})`, then in a service-level run `return crtalo.export({id, format: 'png', crop: 'page'})`.

## Converting pixels to canvas positions

The `note` returned with each `look` says where a picture pixel is on the canvas: pixel `(px, py)` is world `(x0 + px / scale, y0 + py / scale)`, where `x0`, `y0` and `scale` are in the `shows` field (`world` is `[x0, y0, w, h]`). For a picture placed at `at` and drawn at `box` width, a picture pixel `(px, py)` is at `at + (px, py) * box_width / picture_width`.

## Rules

- Never change, move or delete what you annotate. Only the marks are yours to add.
- One contrasting colour for the marks, size 3–5. Number the steps in reading order.
- Words only when the request asks for them. Keep each note to a few words.
- Keep marks off what they explain: circle the spot, put the note outside the picture, point an arrow at the circle.
- `canvas.look` after the marks, not only at the end: a mark drawn on the wrong pixel is cheap to fix now.

## Crops and steps

- To zoom into a detail, call `canvas.look` with `crop` set to `[x, y, w, h]` in world units, or to an element id. One call can return several labelled crops at once (`crops`, up to 8, each described in `views[]`), and `size` / `max_px` render a small mark at exactly export size so it can be judged properly. `problems` crops each area you name (at most 8), and `highlight` outlines your marks — or, with `highlight_changed`, everything that differs from the document the run started from — over the picture; outlines are drawn on the render only and never change the drawing.
- For numbered steps, use `canvas.pins` (see Pins below). Each pin is numbered on its own host and moves with the picture.
- A callout is a note box with an arrow to the spot, as in the example. Use `canvas.callouts` for several at once: it places each note beside its spot without covering anything.

## Pins

A pin is a numbered circle on anything: a picture, code card, table, shape, lane or the canvas. Use `canvas.pins` for numbered callouts rather than a `letter` and a circle: each pin is one element, and it moves with what it is on. Pins on a picture count on that picture (1, 2, 3); all other pins count 1, 2, 3 across the drawing.

- Give each pin an `on` id when it should belong to a particular element. Without `on`, it belongs to what is under `at`.
- Add a `note` for the words beside the pin. The note is text on the same element, in the pin's colour.
- Pass `renumber` (picture ids, or `"canvas"` for the drawing) to put that series back in order after adding more.
- `canvas.pins` works in annotate, draw and diagram modes.
- On a timeline or chart, a pin can sit on a mark: `on` the timeline or chart with `mark` the milestone's or data point's id. The pin keeps that mark as its own anchor, so it follows the mark the same way a bound arrow does. Dragging a pin onto a mark in the app snaps it there and binds it the same way. Moving a bound pin, by dragging it in the app or with `canvas.revise`'s `move`, frees it from the mark from where it was drawn; moving its host instead leaves the binding and the pin follows as before. Removing a milestone or data point a pin sits on is refused the same as for an arrow's bound end: move or remove the pin first.

## Callouts on anything

A callout is an arrow from a spot to a note. The start can be on anything: a spot on a picture, a code line, a table row, a shape, a lane or the blank canvas. The arrow is bound to what it starts on, so it moves with it.

- Use `canvas.callouts`, not a `letter` and an arrow. Give `on` and one of `at` (a fraction of the element's box), `line` (code cards), `row` (tables), or `point` (a world point, which finds what is under it). Give exactly one of `note` (text in a new box) or `to` (an existing element, such as a screenshot).
- The note goes where it covers nothing: beside the start first, then just outside a large picture or box. Notes from one call keep clear of each other, so send a picture's callouts together in one call.
- A spot on a picture is a fraction of the whole, uncropped picture. An arrow to it stays on the same pixel after the picture is cropped. If a crop cuts the spot away, the arrow meets the nearest visible edge.
- Callouts belong to their start: moving or deleting it moves or deletes the arrow and the note. A picture the arrow points at (`to`) stays.
- Every callout arrow has a dot where it starts, so the spot it points at is visible.
- On a timeline, a callout can start on a milestone: `on` the timeline with `mark` the milestone's id. See `timeline.md`, "Callouts from milestones".
- On a chart, a callout can start on a data point: `on` the chart with `mark` the point's id (`canvas.state()` lists the ids), for example `canvas.callouts({callouts: [{on: 'sales', mark: 'q2', note: 'Best quarter'}]})`. An arrow takes the same `{id, mark}` end and meets the point exactly.

## Crop, redaction and hiding content

Redaction and obscuring change the picture itself, so they are only in draw mode: open the drawing with `mode: 'draw'` when the request includes a crop, redaction, blur, pixelation, spotlight, trace or reset. To change a saved drawing that was made in another mode, reopen it with `crtalo.open({id, mode: 'draw'})`; the mode is saved with it. In draw mode, `canvas.picture` changes one picture. It takes the picture id and one action:

| Action | What it does |
|---|---|
| `crop` | Keeps a rectangle; the picture's box becomes that rectangle and the other pixels stop being shown. |
| `redact` | Draws a rectangle black in SVG, PDF, PNG and MP4 exports of this drawing. |
| `remove_redact` | Removes one redacted region by `index` only (0-based integer; `rect` is rejected). |
| `blur` | Blurs a rectangle in SVG, PDF, PNG and MP4 exports. A casual look only, not a redaction. |
| `pixelate` | Pixelates a rectangle (mosaic) in SVG, PDF, PNG and MP4 exports. A casual look only, not a redaction. |
| `remove_obscure` | Removes one blurred or pixelated region by `index` only (0-based integer; `rect` is rejected). |
| `spotlight` | Dims everything outside a rectangle. It does not hide pixels. |
| `trace` | Makes the picture faint and locked so marks can be drawn over it. `on: false` restores it. |
| `reset` | Removes the crop, redactions, blurs, pixelations, spotlight and brings back the whole picture. |

Give `rect` as `[x, y, w, h]` in world units, inside the visible picture, for `crop`, `redact`, `blur`, `pixelate` and `spotlight`. A locked picture refuses every action except restoring its own trace. For `blur` and `pixelate`, optional `strength` is `'light'`, `'medium'` (the default), `'strong'` or a number from 0.006 to 0.08. For example: `canvas.picture({picture: 'shot', action: 'redact', rect: [420, 180, 160, 24]})` or `canvas.picture({picture: 'shot', action: 'pixelate', rect: [420, 180, 160, 24], strength: 'strong'})`.

Use `redact` for keys, passwords and personal data; `pixelate`/`blur` for faces and incidental detail. Blur and pixelate hide things from a casual look only; they are not a redaction and may be reversible, so do not promise that blurred or pixelated content is gone.

Redaction protects the export, not the source. Crtalo leaves the original image file unchanged, and `reset` can bring the area back, so do not call a redaction secure deletion or promise that the content is gone from the drawing, its images or its history. If the person needs the original destroyed, say that the source picture must be edited outside Crtalo.

A box drawn with `canvas.draw` over a picture covers it in the drawing but is not a redaction: it does not change the image data. Do not report content as redacted when only a box covers it.

## SVG picture colours

An SVG picture can be recoloured in the editor: its inspector's Colours section draws each colour in the file in another colour, and exports draw the change too. The swaps are kept on the picture as `colors`, a list of `{from, to}` hex pairs, which `canvas.state({detail: 'full'})` shows in full detail. A colour the file writes with alpha (`#rrggbbaa`, `rgba()`, `hsl()`) is listed by its opaque hue, and a swap keeps the file's alpha. Recolouring an SVG's colours from a script is not available yet, except through a stamp: a stamp saves each SVG colour under a palette name, so a placed copy can be recoloured by that name with `canvas.place({stamp, colors})` or `canvas.revise({recolor})`. A stamp's SVG colours are captured as they are drawn, and the library's Edit button renames them and changes their defaults. The inspector's Stamp colours section recolours a placed copy's entries, and Reset to stamp defaults restores them. Change the other colours in the editor, or place an SVG that already has the colours you want.
