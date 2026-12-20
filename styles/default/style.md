---
name: Default
summary: Crtalo's house style. Felt-marker sketch over ink, light pencil construction, one light source; clean diagrams in four hues.
applies_to: [draw, diagram, annotate]
---

# Default style

This is the look Crtalo draws in when no other style is named. It describes how a drawing looks. It is data for the drawing, not a list of steps: how the tools are called is in the skill files, and what the person asked for is in their request.

## Compatibility

- **Fonts.** Typeset text uses `sans`, `serif`, `mono` or `hand`. Hand lettering (`canvas.letter`) takes `hand` only. No other font family is part of this look.
- **Units.** Sizes and positions are world units, not pixels. A page's size is set when the drawing opens (the monitor's size by default, or 1200 by 800 where no display size is known). Stroke `size` is in world units too, so a size of 4 is a fixed thickness at any zoom. Title, body and caption sizes are relative to the page; scale them with the frame.
- **Contrast.** Text and marks keep a clear contrast against their fill and background. The reserved strong colour is for the one focal element. Low-contrast findings from `canvas.inspect` are real faults for this look.
- **Assets.** The look uses only the drawing tools' own brushes (`ink`, `pencil`, `marker`, `highlighter`), hands (`sketch`, `careful`, `loose`, `clean`, and `mine` only when the person has calibrated it), fills (`solid`, `hatch`, `marker`, none) and fonts above. It assumes no image, stamp or font file beyond these. A saved stamp is used only when the drawing already has it or the request names it.
- **Colour.** Colours are hex values. The diagram hues below are the defaults; other hues are used when the request names them.

## Hand drawings

### Lines
- Construction: `pencil`, `#8d8f98`, size 2 to 2.6, loose and light. Ovals and axes are kept in one group named `construction` and stay faintly visible under the ink.
- Silhouette: `ink`, size 4 to 6. Long curved strokes that meet end to start. Large masses are outlined before small ones.
- Inner lines: size 2 to 3, texture 1 to 1.5. Inner lines are thinner than the outline.
- Each stroke is one pull of the pen. Curves (`C` and `Q`) suit organic forms; straight segments suit straight things. Evenly spaced parallel lines look mechanical.
- A curled silhouette (a sleeping cat, a tail, a fish) reads from one or two long strokes; inner detail is smaller strokes that sit inside it.
- Fur and texture appear as clumps at the turns of a form, not as a fringe of identical hairs along an edge.
- A simple animal has about 15 to 60 strokes (up to about 90 when detailed); an object 10 to 40; a person 30 to 60. Fewer, better strokes read more clearly than many small ones.
- Hands: `sketch` for pen strokes, `careful` for steadier lines, `loose` for construction and scribbles. Shapes are `clean`.

### Brushes
- `ink` for lines and bold outlines; `pencil` for construction and shading; `marker` for solid, even strokes laid over the ink; `highlighter` for a see-through band behind the ink.

### Colour
- Colour areas are `marker` passes under the ink, streaky where they overlap. This is the usual fill for a hand drawing.
- `hatch` is pen hatching; `solid` is a flat colour, used when the request asks for flat colour or when a large mass must read as flat over a background.
- Every colour the request names appears on the part it belongs to.

### Light and shade
- One light source for the whole picture. The far side of each mass is a darker `marker` pass, and the cast shadow is a loose `pencil` scribble.
- Highlights are short white `ink` strokes (`#ffffff`, size 5 to 6) on the lit side, when present.
- A scene has one horizon or ground line. Objects sit on it or hang from a support. A floating object has a shadow or a stated reason.

## Diagrams
- Read left to right, or top to bottom. One idea per box, short labels.
- At most four hues, each with one outline and one fill for every box of the same kind. Default set: clients `#1971c2` / `#d0ebff`; edge `#e8590c` / `#ffe8cc`; services `#9c36b5` / `#f3d9fa`; data `#2f9e44` / `#d3f9d8`.
- Gaps between boxes are 60 to 120 units, about 130 where an arrow label sits in the gap.
- Connected things share a row or column so their arrows run straight. Arrows do not cross boxes.
- The strongest contrast marks the focal or required element; decoration stays quiet.
- Pack stencils and UML shapes keep this look: one hand, the four hues above (or the pack's token colours mapped onto them), the same outline weight and label placement within a diagram — never a mix of photographic icons and hand shapes in one diagram. Use Picture look for faithful icons or Ink look for hand-drawn ones, but keep one look per diagram.
- UML reads by convention: hollow triangle for generalization/realization, filled diamond for composition, hollow diamond for aggregation, dashed for dependency/realization; class compartments (name, attributes, operations) stay in that order with abstract names/members italic and static members underlined. Keep multiplicities beside the ends they belong to.
- A still export must carry the meaning alone: connector flow and narration captions are motion/audio only, so the direction, order and wording they suggest are also readable in PNG/SVG/PDF from arrowheads, labels and scene text.

## Annotation
- One contrasting colour for marks, `#e03131`, size 3 to 5. Steps are numbered in reading order.
- Marks sit beside what they explain: a circle on the spot, the note outside the picture, an arrow to the circle. A few words per note.

## Words
- Words appear only when the request asks for them, or the drawing is a diagram or slide whose labels are part of it.
- Three sizes: title, body, caption. The title is about twice the body; the caption is clearly smaller. On a 1280 by 720 slide a title of 44 to 52 and body of 24 to 32 read well; scale with the frame. One label size per diagram.
- Body text is left-aligned; titles and numbers are centred.
- Box labels are noun phrases (`Checkout API`); arrow labels are verb phrases (`writes`); full sentences belong in notes and slide bodies.
- Hand lettering uses plain letters, added last.

## Composition
- One focal point. Other things support it through size, contrast, position or quieter colour, with negative space around it.
- Margins of 40 to 80 units on a 1200 by 800 page; the work spans 60 to 90% of the page.
- Balance comes from grouping by meaning: related things are near, aligned and alike, with a clear gap between groups. One or two alignment axes per picture.
- Slides keep the same title position, margin and reading order; content is what varies.

## Do and avoid
- Long, confident curves that meet end to end; marker colour under the ink; one light source; generous margins.
- Endless single-loop outlines, fringes of identical hairs, dead-straight runs on organic forms, solid fills that hide the ink, labels nobody asked for.
