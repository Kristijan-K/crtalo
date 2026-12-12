# Typography and words

Use this reference whenever a drawing carries words: labels, titles, notes, slide text, callouts or hand lettering. For tool mechanics see `hand-drawing.md` (hand lettering), `diagrams.md` (shape labels) and `charts.md` (chart titles). Write words only when the request asks for them; unrequested words raise `unasked_label`.

## Which text tool

| Need | Tool | Notes |
|---|---|---|
| Words in a hand drawing, lettered by hand | `letter` | Font `hand` only; `size` is the letter height. Box includes ascenders, descenders and pen width. |
| A label inside a diagram box, sticky or card | shape `label` | Centred by default. Make the box wide enough; a narrow `text` shape cuts its label with an ellipsis. |
| A heading, caption or paragraph standing alone | `text` shape | `box` grows downwards to fit. Set `align` (`left` for paragraphs, `center` for titles) and `font_size`. |
| A note beside a mark on a picture | `letter` or a `text` shape | Short, beside the mark, never over what it explains. See `annotate.md`. |
| Card contents (Markdown, code, tables) | `place` once, then `edit_content` | Do not retype a card with lettering. |

`font` choices for typeset text are `sans`, `serif`, `mono` and `hand`. `letter` accepts `hand` only; `sans`, `serif` and `mono` are refused there. The retired brush value is in `hand-drawing.md`: offer and use only `ink`, `pencil`, `marker` and `highlighter` for strokes.

## Hierarchy

- Three sizes are enough: title, body, caption. Make the title roughly twice the body size, and the caption clearly smaller than body — not three almost-equal sizes.
- On a 1280×720 slide frame, a title around 44–52 and body around 24–32 reads well; scale those numbers with the frame, not with the page. Diagram box labels are usually smaller than slide titles; keep one label size per diagram so boxes stay comparable.
- One alignment per block: left for body text that a reader scans line by line, centre only for titles and numbers meant to be seen as a block.
- Line spacing comes from separate `text` boxes or lines at a steady step (see the slide example in `scripting.md`), not from squeezing one box. Give each line its own box when lines must align across slides.

## Fitting words in boxes

- A `text` shape with a long label in a narrow box is cut with an ellipsis. Shorten the label or widen the box; never accept an ellipsis the reader was meant to read past.
- Measure before you place. In a script, `layout.measureText` uses the renderer's own metrics - the same measurement behind `text_clipped` warnings - so a box sized from it does not clip:

      const m = layout.measureText({ text: 'Node a label', size: 14, width: 60 });
      canvas.shapes({ shapes: [{ id: 'a', kind: 'rect', at: [0, 0], box: [200, m.height + 8], label: 'Node a label' }] });

  `measureText({text, size, font, weight, width})` defaults mirror a shape label (size 14, `sans`, weight 550) and wraps at `width` exactly as the renderer does; it returns `{width, height, lines, wrapped}`. Outside a script there is no measurement call, so estimate roughly (characters per line ≈ box width / (0.55 × font size) for sans text) and then `look` - if the estimate needs more lines than the box height allows, widen the box, shorten the text, or split into a second box.
- Keep labels short: a noun phrase in a box (`Checkout API`), a verb phrase on an arrow (`writes`, `approves`), a full sentence only in a note or slide body.
- Numbers keep one format in a picture: same decimals, same unit, same thousand separator. Put the unit in the axis, title or subtitle once (see `charts.md`), not on every value.

## Lettering by hand

- Use plain letters. The hand has no letterform for some characters; those draw as boxes and raise `missing_glyphs`. Avoid symbols, accented letters and emoji in hand lettering even when typeset text would carry them.
- `letter` anchors at `align`: `left` (default), `center` or `right` at the top. `size` is letter height, so a caption is not a title shrunk by a point or two — step it clearly.
- Handwritten words belong at `finish` stage, after the shapes they name exist. Naming parts nobody asked to name is an `unasked_label`.

Example (typeset heading and body in one slide frame):

```json
{"shapes":[
  {"id":"s0_title","kind":"text","at":[80,60],"box":[1120,80],"label":"Why now","font_size":48,"align":"left"},
  {"id":"s0_b0","kind":"text","at":[80,200],"box":[1120,70],"label":"Customers ask for faster quotes","font_size":28,"align":"left"}]}
```

Example (hand lettering, only when asked):

```json
{"id":"<drawing>","revision":0,"text":"Fig. 1","at":[90,720],"size":28}
```

In the editor and live profiles the same calls take no `id`/`revision` where the schema omits them — see `live-editing.md`. Always `look` after words: check fit, contrast against the fill behind the text (`text_color`), and that no label sits on an arrow or over the thing it names.
