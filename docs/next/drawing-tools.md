# Drawing tools: brushes, shape defaults, connectors, label editor, Enter to save, callouts, picture bar

Seven fixes from one review session (2026-12-08). Design only; nothing built.

# A. Brushes: fewer, and different by behaviour

Status: design, not built (2026-12-08). Follows the user's review of the Pen ▸ brush flyout:
"they look very similar; the marker goes over things like the highlighter; ink and brush are more
or less the same". Proposed rule: the pen is opaque and on top of whatever was drawn before it,
the highlighter goes behind, and only one of Ink and Brush stays.

User's clarification (2026-12-08): the duplicate is the highlighter. It is offered both in the Pen's
brush picker and as the button right next to it, and the Marker brush behaves the same way (behind,
see-through). "Pen" means the Pen tool's brushes: opaque and on top in drawing order.

## What is wrong today (measured)

Audit sheets drawn headless with the installed build, dark and light paper, `auto` and red ink,
thin lines drawn before and after each brush.

| Brush | Look opacity | Painted | Width range | Taper | Grain |
|---|---|---|---|---|---|
| Pencil | 0.42 | drawing order | 0.50–1.05 | 0.6 | 0.55 (jittered 2nd pass) |
| Ink | 0.97 | drawing order | 0.26–1.14 | 1.0 | 0.05 |
| Brush | 0.78 | drawing order | 0.07–1.45 | 1.9 | 0.12 |
| Marker | 0.60 | **behind everything** (`render::is_wash`) | 0.88–1.05 | none | 0.14 |
| Highlighter | 0.38 × element opacity | **behind everything** | chisel | none | 0 |

1. **Brushes differ mainly in opacity, and a translucent `auto` colour is just a lighter grey.**
   Pencil (0.42) and Marker (0.60) render as two greys of the same thick round line; Ink (0.97)
   and Brush (0.78) as two near-whites. The width/taper differences are swamped once the hand
   (Sketch by default) adds its own tapers.
2. **Marker is a wash.** `is_wash` returns true for `Brush::Marker | Brush::Highlighter`, and
   `paint_order` paints washes first. A marker stroke drawn after a line ends up under that line,
   exactly like the highlighter. This is the "goes over things like a highlighter" effect.
3. **Blend modes are dead code in the app.** `BrushLook::blend` / `blend_on()` (Multiply on light
   paper, Screen on dark) are read only by `src/ink/proof.rs`, the SVG proof sheet. The canvas,
   PNG, PDF and MP4 all paint plain source-over. `BrushLook::pool` is read nowhere. The
   2026-12-07 "make brushes distinct" commit (5ee6764) changed the proof and opacities only, so the
   Marker tooltip "overlaps deepen the colour" is not true on screen.
4. **The highlighter has three opacities and no colour of its own.** The M tool caps element
   opacity at 0.55 (0.21 effective), the Pen ▸ Highlighter flyout item leaves it at 1.0 (0.38),
   and MCP `draw` defaults it to 0.35 (0.13). With the stroke `auto` it paints white or black,
   which on dark paper is a faint grey band; even explicit yellow at 0.13–0.38 over dark paper
   is olive-brown. The yellow is only in the icon.
5. Side effect: because no brush is fully opaque and grainless, `render::ink::append_freehand`
   (the batched tile path) never runs. Every ink stroke is its own node.

## Proposal

Four brushes. Each differs in how it behaves, not only in how grey it is:

| Brush | Opacity | Painted | Character | Tooltip |
|---|---|---|---|---|
| Pencil | 0.42 (unchanged) | drawing order | thin, grainy, light | "Light, grainy line; what is under it shows through" |
| Ink | **1.0**, grain **0** | drawing order, covers what is under it | tapers with the hand | "Solid line that tapers; drawn on top" |
| Marker | **1.0**, grain **0** | drawing order, covers what is under it | flat even width, blunt ends | "Solid, even felt-tip line; drawn on top" |
| Highlighter | 0.40 light / 0.60 dark paper | **always behind** all ink, shapes and text | chisel, yellow by default | "See-through colour that always sits behind your drawing" |
| ~~Brush~~ | retired | | renders as Ink | |

Rules:

1. **Only the highlighter is a wash.** Drop `Brush::Marker` from `is_wash`. Marker *fills*
   (`FillStyle::Marker`) and the colour/shade stages stay washes; they are a different thing.
2. **Ink and Marker are opaque.** `INK` and `MARKER` get `opacity: 1.0, grain: 0.0`. Overlaps
   no longer change shade; the newest stroke wins. Only the Pencil and Highlighter are see-through.
3. **Keep Ink, retire Brush.** Ink is the default, the MCP and skill default for lines, and the
   tutorials' baseline. Brush's 0.07 minimum width makes stroke starts disappear and its 0.78
   opacity is the source of the confusion. `Brush::Brush` stays in the enum so old files load
   (serde would reject an unknown name), but `look()`, `response()`, `motion::plan` pace and
   `lean_widen` treat it as Ink, and it is no longer offered anywhere.
4. **One highlighter, in one place.** Today it is offered twice, side by side in the toolbar: as
   the last item of the Pen ▸ brush flyout and as its own Highlighter button (M) right after it.
   The two make different strokes: the flyout item sets the *Pen's* brush to Highlighter at full
   element opacity (0.38 effective), while the Pen button keeps its pen icon and the Highlighter
   button stays unlit; the M tool caps opacity at 0.55 (0.21 effective). Keep the **Highlighter
   button (M)** as the only entry point, because it behaves differently from the pens (behind,
   own colour). Remove Highlighter from the flyout: it lists Pencil, Ink, Marker only. The style
   panel hides the brush row while the Highlighter tool is active (the tool forces the brush anyway).
   The tool and MCP stop scaling element opacity (element opacity stays 1.0; the look supplies the
   translucency). When the stroke is `auto`, a highlighter stroke is committed in highlight yellow
   `#f2c94c` (the icon's colour), and the pen's colour and the highlighter's colour are remembered
   separately.
4b. **The Pen button shows the brush in use.** It always draws the generic pen glyph today, so
   after picking Marker in the flyout nothing on the toolbar says so. Draw the active brush's glyph
   (`brush-pencil` / `brush-ink` / `brush-marker`) on the Pen button, and its name in the tooltip
   ("Pen · Marker  P").
5. **Paper-aware highlighter opacity** replaces the unused blend modes: `BrushLook::opacity_on(dark)`
   gives 0.60 on dark paper and 0.40 on light. Because the highlighter is painted under every line
   it does not need to be faint to keep text readable. Tune both numbers with a `look` while building.
6. **Delete the dead parts.** Remove `Blend`, `blend_on`, `pool` and the proof's blend handling.

## Changes by file

- `src/ink/brush.rs`: new `INK`/`MARKER` values; `look()`/`response()` map `Brush::Brush` to Ink;
  `opacity_on(dark)`; remove `Blend`/`pool`. Replace `brush_opacities_are_clearly_apart` with
  behaviour tests (below).
- `src/render/ink.rs`: marker *fill* passes (`Brush::Marker` at line ~232 and
  `look(Brush::Marker).opacity` at ~325) get their own `MARKER_PASS` look (today's 0.6, grain 0.14),
  so `FillStyle::Marker` keeps its streaks. **This must land with rule 2 or every marker fill turns
  solid.** Use `opacity_on(theme dark)` where the stroke layer is painted.
- `src/render/mod.rs`: `is_wash` matches only `Brush::Highlighter`. Update its doc comment.
- `src/ink/motion.rs`: Brush pace → Ink's.
- `src/scene.rs`: add `Brush::OFFERED = [Ink, Pencil, Marker, Highlighter]`; keep `ALL`/`NAMES`
  for parsing.
- `src/canvas_api/schema.rs`, `args.rs`, `draw.rs`: advertise `OFFERED`; accept `"brush"`,
  `"paintbrush"`, `"paint"` as aliases for `ink`; drop the `Brush::Brush` size row;
  `default_opacity` returns 1.0 for every brush.
- `src/app/gesture.rs` (`Pen::element`): drop the `min(0.55)` highlighter cap; `auto` stroke →
  remembered highlighter colour, default `#f2c94c`.
- `src/app/style.rs` / `Defaults`: a `highlight` colour, used while the Highlighter tool is
  active (swatches write to it then).
- `src/view/toolbar.rs`: `BRUSHES` → Pencil, Ink, Marker (Highlighter removed from the flyout; the
  `tool-highlighter` button stays); the Pen button's glyph and tooltip follow `brush_value()`;
  marker icon drawn solid (today it is `alpha(0.35)`, a mini highlighter); remove `brush-brush`.
- `src/view/style_panel.rs`: three brush buttons and new tooltips; `Tool::Highlighter` wants no brush row.
- `src/tutorial_demo.rs`, `docs/tutorials.md`, README ("Tilt widens pencil and brush strokes"):
  drop Brush, describe the new marker/highlighter rule.
- `skills/crtalo/hand-drawing.md` + `function-reference.md`: `brush` → `ink` (size 5–6 for bold outlines and
  for the finish-stage white highlights); `marker` = "solid flat line, on top"; colour areas use
  `fill` with style `marker` (unchanged) or `highlighter`.
- `tests/golden_render.rs`: drop `brush` from `BRUSHES`; regenerate with `CRTALO_UPDATE_GOLDEN=1`
  and inspect the new pictures by eye.

## Compatibility

- Old `"brush":"brush"` strokes load and render as Ink: solid, the normal taper. The file is not rewritten.
- Old user marker strokes (no stage) move from "behind everything" to their drawing order and
  become opaque. AI colour passes are unaffected because they are in the colour/shade stages,
  which stay washes. Accepted: no per-file versioning.
- Older Crtalo builds open new files unchanged (no new enum values).

## Tests

- A marker drawn after an ink line covers it; a highlighter drawn after an ink line stays under it
  (`paint_order` + a pixel probe at the crossing).
- `is_wash`: highlighter yes; marker, ink, pencil no; `FillStyle::Marker` and colour stage still yes.
- A marker fill still paints translucent streaked passes (pixel variance inside the region).
- `Brush::Brush` parses, renders identically to Ink, and is absent from the schema and the flyout;
  MCP `brush:"brush"` creates an `ink` stroke.
- Toolbar: the Pen button's glyph changes with the brush.
- Highlighter: the flyout has no Highlighter entry; the M tool and MCP give the same effective opacity; `auto` commits
  `#f2c94c`; picking a swatch with the Highlighter active does not change the pen colour.
- **Batching:** Ink and Marker now pass `can_batch_vector`, so `append_freehand` runs for the first
  time. Add a pixel-equality test (batched tile vs `render_element_into_tile`) for ink with each
  hand, closed and open, before relying on it. If it is not exact, exclude freehand ink from
  batching and keep the per-node path.

## Not in this change

- Separate remembered widths per brush (a wider default for the marker/highlighter).
- Real blend modes in Rune.
- Renaming Ink to "Pen" in the flyout.


# B. Shape defaults: clean, no fill, thinner, and not inherited from the pen

## What happens today

Seen in the user's recovery drawing: the ellipse, diamond and line all have `stroke_width`
16.14, the width they had set on the Pen for the brush test. Hand is `sketch` and fill style `none`
(the code defaults), but the shapes come out as thick as the pen strokes.

1. **One shared `Defaults` bag** (`src/app/command.rs`). With nothing selected, the style panel
   writes `width`, `hand` and `stroke` into it whatever the tool (`style_panel.rs` width slider
   `d.width = width`, `set_hand` → `defaults.hand`). A thick pen makes thick boxes and arrows. Picking
   Clean for the pen makes the next boxes clean.
2. **The FILL row has no "none" swatch.** With fill style None the panel still rings `#eeebff` and
   Hex says `eeebff`, so an unfilled shape looks filled in the panel. "No fill" exists only as the
   first FILL STYLE icon.

## Fix

- **Per-family defaults.** Split `Defaults` into what each kind of tool remembers:

  | Family | Width | Hand | Other |
  |---|---|---|---|
  | Pen | 2.0 | Sketch | brush Ink |
  | Highlighter | 18 | — | colour `#f2c94c` (part A) |
  | Shapes (rect, ellipse, diamond) | **1.5** | **Clean** | fill style **None**; fill colour kept for when fill is turned on; dash; radius |
  | Connectors (line, arrow) | **1.5** | — | dash, route, arrowheads |
  | Text | — | — | font, size, align |

  The stroke colour stays shared (a red pen then red arrows is expected). With nothing selected
  the panel edits the family of the active tool; `Defaults::element(kind)` reads the family for
  that kind. Still not saved across restarts (unchanged).
- **"Slightly less width":** shapes and connectors start at 1.5 instead of 2.0; the pen stays 2.0.
- **A None swatch** first in the FILL row (crossed square). It is the ringed one whenever fill style
  is None, and Hex shows `none`. Picking it sets fill style None and keeps the fill colour in memory;
  picking a colour turns Solid on (exists in `set_fill`).

- **2026-12-09:** the user asked for the clean tool to be the default for all shapes. Shapes now
  start Clean (the pen keeps Sketch); Sketch, Careful, Loose and Mine stay one click away in the
  HAND row, and the MCP `shapes` tool follows the same default.

## Tests

- Changing the width or hand with the Pen active does not change the next rect, ellipse, diamond or arrow.
- A new rect/ellipse/diamond from every editor path (toolbar click, toolbar drag, Insert) has hand
  Clean, fill style None, width 1.5; a new arrow has width 1.5. The MCP `shapes` tool gives its
  shapes and arrows Clean too, in every mode, unless the call names a hand.
- The FILL row rings None for a default shape and for any shape with fill style None.

# C. Line and Arrow tools stay active after drawing one

## Today

`commit_connector` (`src/app/gesture.rs`, both drag and click-click) selects the new connector and
sets `tool = Tool::Select`, so every arrow needs the tool picked again.

## Fix

- Keep the Line/Arrow tool active after a connector is committed. The new connector stays
  selected, so its handles show and the panel edits it.
- While a creation tool is active, a panel edit to the element it just made also updates that
  family's defaults, so the next arrow matches (`AppState::apply` in `src/app/style.rs` writes
  both when `tool != Select`).
- With the Arrow tool, a press on the selected arrow's end handle starts a new arrow from there
  (chaining); moving an end stays a Select-tool job.
- Esc: cancels a half-made click-click connector (exists), then deselects (exists), then returns to
  the Select tool. V still switches directly.
- Shapes keep returning to Select after one is placed, so the label can be typed straight away.
  The same rule can be extended to them later.
- Tests: two arrows drawn in a row without re-picking the tool; Esc order; panel edit updates
  both the arrow and the next one. Update the existing "the tool returns to Select" assertions
  that cover connectors (`src/view/panel_tests.rs`, `src/app/tests.rs`).

# D. The double-click label editor opens where the label will be, in the label's colour

## Today

`src/view/inline_text.rs` (`inline_text`) puts the input at the element's **top-left**
(`world_to_screen(target.x, target.y)`), width `max(w, 120)`, size 20 by default, text coloured
with the **stroke** (`auto` → theme ink, white on dark paper) and an accent (orange) caret.

The renderer places and colours the finished label differently:
- `render::text::place` centres a shape's label both ways (a sticky's sits top-left, inset by its
  padding), shrinks it to fit, and sizes it with `geometry::font_size`.
- `Theme::label(e)` picks black or white for the fill: `on(fill)` gives `#282839` on light fills and
  white on dark ones; unfilled shapes use the theme ink.

So on a yellow sticky on dark paper you type white text with an orange caret at the top, and on
commit it jumps and turns dark.

## Fix

- **One placement for both.** Refactor `text::place(e)` into `place_text(e, content)` and build the
  editor from it with the live text (empty → one blank line, so the caret sits where the first
  line will go). Same font, size after fitting, weight, align and wrap width. Connectors use
  `place_on_line` (the middle of the line).
- **One colour for both.** Text colour = `Theme::label(e)` (the view builds the same `Theme` the
  canvas uses); the caret uses that colour too, since the accent orange vanishes on yellow. The
  selection highlight is that colour at 25% alpha.
- **Stickies: centre the text** both ways, as Miro and FigJam do (decided 2026-12-08). Change the
  sticky branch of `text::place`: keep the inset as the wrap width, and centre the block vertically
  and horizontally. The default align for a sticky becomes Center. The editor follows automatically.
  Existing stickies re-flow to the centre (no migration).
- Out of scope: the editor is not rotated for rotated elements (as today).
- Tests: the editor's box equals the placed label box for rect, ellipse, diamond, sticky and text;
  colour is `#282839` on a yellow sticky and white on an unfilled rect on dark paper; the label does
  not move between the last keystroke and the commit.

# E. Enter saves text, Shift+Enter starts a new line

## Today

The inline editor (`src/view/inline_text.rs`) turns Return into a new line (`on_submit` inserts
`"\n"`) and saves only on Ctrl/Cmd+Enter or a click outside (`editor_key`).

## Fix

- **Labels and text elements** (shapes, stickies, connector labels, the Text tool, chart and axis
  titles): Enter saves, Shift+Enter inserts a new line. Ctrl/Cmd+Enter also saves, Esc cancels and
  a click outside saves (unchanged). In `editor_key`: plain Enter → `finish_text(false)`; Shift+Enter
  → `s.edit.insert("\n")`.
- **Source editors keep Enter for new lines**: code cards, Markdown, table, ERD and timeline source
  are multi-line by nature and already say "Ctrl+Enter saves" in their hints. Unchanged.
- **IME:** while a composition is open (`s.edit.preedit().is_some()`), Enter belongs to the input
  method and must not save. `on_input_key` runs before the field, so the guard has to be in
  `editor_key`.
- The field's accessible label becomes "Text · Enter saves, Shift+Enter new line". Update the
  module doc comment and any tutorial or README text that says Enter adds a line.
- Tests: Enter saves a label; Shift+Enter then Enter saves a two-line label; Ctrl+Enter still saves;
  Enter during an IME composition does not save; Enter in a code card adds a line.

# F. Callouts: no fill, readable text, connector width

## Today

Seen in the user's current drawing (recovery file): the first callout's arrow is 16.14 wide (the
pen width again), its note box is filled `#ffffff` with fill style Solid (the `Style` default) and
outlined in `auto`, and it has no label. The second one ("asdasd") reads well only because the user
set fill style None and width 6.37 by hand.

- `annotate::note_box` (`src/app/annotate.rs`) hard-codes `fill: #ffffff` and leaves fill style Solid.
- `finish_callout` and `add_callout` give the arrow `defaults.width`, so it follows the pen; the box keeps 2.0.
- **Invisible text:** the box sets no text colour, so the inline editor types in the stroke colour
  (`auto` → white on dark paper) on a white box: white on white while typing (part D). After saving
  the renderer would pick dark text (`Theme::label` → `on(white)`), but you can't see what you type.
- AI callouts (`src/canvas_api/callouts.rs` `note_element`) are white cards with a fixed dark text
  colour `#1f2328`, readable on any paper but a different look from the UI ones.

## Fix

- **No fill by default.** `note_box` gets fill style None (fill colour remembered as `#ffffff` for
  when fill is turned on) and stroke `auto`. Its text then uses the theme ink via `Theme::label`:
  white on dark paper, dark on light paper. With part D the editor types in that same colour.
- **One exception, pictures:** when the note box itself lands on a picture (screenshot
  annotation), it gets a solid fill in the paper colour so the text stays readable over the image.
  On the canvas that looks like no fill.
- **Width from the connector family** (part B, 1.5) for both the arrow and the box outline, never
  the pen's width. The dot at the start and the arrowhead scale with it as today.
- **AI callouts match:** `note_element` uses the same rule (no fill, no fixed text colour, paper fill
  only on a picture), so UI and AI callouts look the same.
- Tests: a new callout's box has fill style None and no text colour; its label colour is white on
  dark paper and dark on light paper; the editor colour equals the rendered label colour; a callout
  ending on a picture gets the paper fill; arrow and box widths are the connector width after the
  pen width has been changed; MCP `callouts` produces the same style.

# G. Picture bar: picture edits only; everything else uses the normal tools

## Today

The bar over a selected picture (`src/view/image_tools.rs`) has nine buttons: Crop, Redact, Trace,
Steps, Callout, Spotlight, Lock, Reset, Renumber. Several duplicate normal tools:

| Bar button | Normal tool that already does it |
|---|---|
| Steps (`Mode::Steps`) | Pin tool (N): pins on a picture already count on their own |
| Callout (`Mode::Callout`, `add_callout`) | Callout tool (K): already anchors to the picture, crop-safe |
| Trace (`Action::Trace`) | the Pen draws over a picture anyway; opacity is in the style panel |
| Lock (`Action::Lock`) | right-click ▸ Lock, Layers |
| Renumber | belongs to pins, not to the picture |

Trace and Lock also cause a dead end: both set `locked = true`, a left click goes through
`unlocked_hit`, so the picture can't be clicked again and the bar that would undo them never
comes back. The user's picture is in this state (traced: `locked: true`, opacity 0.35).
Right-click still selects it (`open_context_menu` ignores the lock), which is the only way back.

## Fix

- **The bar keeps only what edits the picture itself:** **Crop · Redact · Spotlight**, plus
  **Reset**, shown only when the picture has a crop, redaction or spotlight. Mode buttons show which
  is on; the hint line says what to do ("Drag over the area to hide", "Drag over the area to keep lit",
  "Enter applies the crop · Esc cancels").
- **Removed from the bar:** Steps, Callout, Trace, Lock, Renumber. Delete `Mode::Steps`,
  `Mode::Callout`, `add_callout` and their gesture branches. Pins, callouts, drawing over and moving
  a picture use the Pin, Callout, Pen and Select tools like anywhere else.
- **Renumber** moves to the right-click menu when a pin, or a picture with pins, is selected
  ("Renumber pins", `renumber_pins_selected`).
- **Locking is the normal lock**: right-click ▸ Lock / Unlock, or Layers. A locked picture is
  click-through like any locked element; no special case.
- **Traced pictures** (existing ones, and AI ones from MCP `picture` `trace`, which stays): the
  right-click menu gets **Stop tracing**, which restores the saved opacity and lock
  (`annotate::toggle_trace`). That is how the user's current picture gets back to normal.
- **Spotlight less opaque:** the dim outside the lit area goes from black at 0.55 to **0.35**. It is
  set in two places that must stay equal, `render/cards.rs` (picture window) and
  `export/mod.rs` `spotlight_dim`; make it one shared constant. Redaction stays solid black: it
  hides the pixels in exports.
- MCP `picture` keeps crop, redact, spotlight, trace and reset unchanged.
- Tests: the bar shows exactly Crop, Redact, Spotlight (+ Reset when there is something to
  reset); the Pin and Callout tools on a picture give the same result the bar modes gave (pin series
  per picture, callout anchored and crop-safe); right-click ▸ Stop tracing restores opacity and
  lock; right-click ▸ Renumber pins; spotlight dim is 0.35 on screen and in PNG/SVG/PDF exports
  (update `export/picture_tests.rs` `spotlight_dims_the_picture_outside_its_lit_area`).
