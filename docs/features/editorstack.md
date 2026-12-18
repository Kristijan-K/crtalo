# Finding commands and reviewing drawings

Open the command palette with **Ctrl+Shift+P**. For example, search for
“overlaps” to inspect the drawing, jump to a finding, then search for
“layout” to preview a different arrangement.

## Command palette (Ctrl+Shift+P)

Searchable registry in src/app/action_registry.rs. Newer actions are
registered there with the shortcut they already have, so the palette,
key hints and disabled reasons stay in one place:

- Smart snap: "Toggle smart snap" (View, Alt+Shift+N).
- Boolean: "Union/Intersect/Subtract/XOR shapes" (Arrange,
  Alt+Shift+U/I/S/O); a disabled row says to select at least two
  unlocked closed shapes.
- Inspector: "Quality inspector" (Alt+I), "Next/Previous quality
  finding" (Alt+J/Alt+K); the stepping rows explain when the panel is
  closed or its filter is empty.
- Layout: "Auto-layout panel" (Alt+Shift+L) and "Reroute connectors
  around boxes" (Alt+Shift+R); reroute needs a bound connector.
- Presentation: "Presentation settings" opens the existing
  presentation-settings popover (selected scene preview).
- "Appearance and theme settings" opens Settings and scrolls the
  Appearance section (the theme list) to the top.
- "Export current scene" (File) opens Export scoped to one scene: the
  selected scene, else the presentation-settings preview scene, else
  the first scene. With no scenes the row is disabled.
- "Chart this table" also matches "convert table to chart"; horizontal
  swimlanes, align/distribute, export, inspect-overlaps and theme
  settings were already registered.

For reusable elements, see [Components and libraries](project.md).
For parameterized layouts, see [Recipes](recipes.md).

## Find (Ctrl+F)

Find & replace is the palette's Find mode. Jumping to a hit now fits
the hit element's painted bounds into the unobstructed canvas rect
(AppState::focus_world_rect, which accounts for the AI panel, layers,
style inspector, scenes, history, inspector, layout panel and
minimap) instead of centring at the current zoom, so the hit lands
clear of the panels once the palette closes. focus_world and
focus_world_rect accept Modal::CommandPalette as their one modal
exception; every other modal still blocks them.

## Inspector panel (Alt+I) and headless inspect

The panel (src/view/inspect_panel.rs, src/app/inspect.rs) reads the
same deterministic engine as the headless `canvas.inspect`
(src/canvas_api/inspect.rs, the latest quality version with the
truncated/advisory_truncated caps disclosed in its summary). Findings
navigate with focus_world_rect clear of the panel; fixes are
two-press preview-then-confirm, one undo step, refused for locked or
AI-claimed elements. `canvas.finish` revalidates through the same engine:
a blank drawing or an unaccepted blocking finding (for example
clipped text) finishes false.

## Auto-layout panel (Alt+Shift+L)

Scope chips, all eleven engines from docs/features/layout.md, canvas
preview, one-undo apply, plus the reroute-only command
(Alt+Shift+R) backed by reroute_document. The selection bar keeps its
boolean second row when the selection can combine; the main row
gains the Layout button beside Tidy.

## look

Multi-crop/contact-sheet/compare/highlight/problems fields are
documented next to the tool in skills/crtalo/function-reference.md and in
docs/features/look.md. i_overlay stays pinned for boolean work;
ab_glyph is added for sheet labels.

## Small-window chrome (920x640)

The top toolbar drops to its second row instead of covering the
brand pill or the AI/Inspect/Help/Settings pill. The blank-canvas
quick-start card keeps the classic "empty-hint" key but is no longer
a registered chrome occluder: it exists only on an empty drawing, and
treating the centred card as a panel blocked the canvas centre for
pointer tracking, drops and keyboard inserts. Panels (inspector,
layout, palette) scroll or window their lists at small heights.

For an executable example of detecting and repairing clipped text, see
[inspector-repair.json](../../skills/crtalo/examples/inspector-repair.json).
