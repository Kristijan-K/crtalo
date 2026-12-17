# Typography and words

Use this reference whenever a drawing carries words: labels, titles, notes, slide text, callouts or hand lettering. For function mechanics see `hand-drawing.md` (hand lettering), `diagrams.md` (shape labels) and `charts.md` (chart titles). Write words only when the request asks for them; unrequested words raise `unasked_label`.

The look of words (how many sizes, which size is the title, alignment, wording style) comes from the active style. Read it first with `crtalo.style()`, the default style the person chose, or the style the person or prompt names (`crtalo.styles.list()` lists them); the request wins where it differs.

## Which text function

| Need | Function | Notes |
|---|---|---|
| Words in a hand drawing, lettered by hand | `canvas.letter` | Font `hand` only; `size` is the letter height. Box includes ascenders, descenders and pen width. |
| A label inside a diagram box, sticky or card | shape `label` in `canvas.shapes` | Centred by default. Make the box wide enough; a narrow `text` shape cuts its label with an ellipsis. |
| A heading, caption or paragraph standing alone | `text` shape in `canvas.shapes` | `box` grows downwards to fit. Set `align` (`left` or `center`) and `font_size`. |
| A note beside a mark on a picture | `canvas.letter` or a `text` shape | Placed beside the mark, not over what it explains. See `annotate.md`. |
| Card contents (Markdown, code, tables) | `canvas.place` once, then `canvas.edit_content` | Do not retype a card with lettering. |

`font` choices for typeset text are `sans`, `serif`, `mono` and `hand`. `canvas.letter` accepts `hand` only; `sans`, `serif` and `mono` are refused there. The retired brush value is in `hand-drawing.md`: use only `ink`, `pencil`, `marker` and `highlighter` for strokes.

## Fitting words in boxes

- A `text` shape with a long label in a narrow box is cut with an ellipsis. Shorten the label or widen the box; an ellipsis is never accepted where the reader needs the text.
- Measure before you place. In a program, `layout.measureText` uses the renderer's own metrics — the same measurement behind `text_clipped` warnings — so a box sized from it does not clip:

```js
const m = layout.measureText({ text: 'Node a label', size: 14, width: 60 });
canvas.shapes({ shapes: [{ id: 'a', kind: 'rect', at: [0, 0], box: [200, m.height + 8], label: 'Node a label' }] });
```

  `layout.measureText({text, size, font, weight, width})` defaults mirror a shape label (size 14, `sans`, weight 550) and wrap at `width` exactly as the renderer does; it returns `{width, height, lines, wrapped}`. Before you have a program to measure with, estimate roughly (characters per line ≈ box width / (0.55 × font size) for sans text), then `canvas.look`. If the estimate needs more lines than the box height allows, widen the box, shorten the text, or split it into a second box.
- Numbers keep one format within a picture. Put a unit in the axis, title or subtitle once (see `charts.md`), not on every value.
- Line spacing comes from separate `text` boxes at a steady step (see the slide example in `scripting.md`), not from squeezing one box. Give each line its own box when lines must align across slides.

## Lettering by hand

- Use plain letters. The hand has no letterform for some characters; those draw as boxes and raise `missing_glyphs`. Avoid symbols, accented letters and emoji in hand lettering even when typeset text would carry them.
- `canvas.letter` anchors at `align`: `left` (default), `center` or `right` at the top. `size` is letter height.

Example (typeset heading and body in one slide frame):

```js
canvas.shapes({ shapes: [
  { id: 's0_title', kind: 'text', at: [80, 60], box: [1120, 80], label: 'Why now', font_size: 48, align: 'left' },
  { id: 's0_b0', kind: 'text', at: [80, 200], box: [1120, 70], label: 'Customers ask for faster quotes', font_size: 28, align: 'left' },
] });
```

Example (hand lettering):

```js
canvas.letter({ text: 'Fig. 1', at: [90, 720], size: 28 });
```

In the editor and live profiles the same functions take no `id` or `revision` — see `live-editing.md`. Always `canvas.look` after words: check fit, contrast against the fill behind the text (`text_color`), and that no label sits on an arrow or over the thing it names.
