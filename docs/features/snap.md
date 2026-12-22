# Smart snapping (editor)

Smart snapping helps pointer drags land on neighbouring shapes. It is on by default and
can be turned off permanently (below) or bypassed for one drag.

## What snaps

- **Moving** a selection (single or multi-select): the selection box's left, centre and
  right edges snap to a neighbour's left, centre or right, and likewise top/centre/bottom.
  Alignment wins per axis. On an axis with no alignment, **equal spacing** applies: a box
  between two overlapping neighbours snaps so the two gaps are equal, and pink segments
  with end ticks show both gaps while it does.
- **Resizing** with a handle (unrotated selection, no constraint held): the dragged
  edge/corner point snaps to a neighbour edge or centre. Side handles snap only their own
  axis; their other coordinate is the selection centre and never moves.
- **Drawing a shape** (rectangle, ellipse, diamond, frame, lane, ...): the dragged corner
  snaps the same way while the shape is being drawn.

The tolerance is 6 screen points at any zoom (`6 / zoom` world units), so zooming in
shrinks the world-space reach and zooming out grows it, while the on-screen feel stays
constant. Guides are shown during the drag: accent lines for alignment, pink segments
for equal spacing. They clear on release, on Escape/cancel, and when the modifier that
produced them changes.

## Modifiers that bypass or replace it

| Drag | Modifier | Effect |
|---|---|---|
| Move | Ctrl/Cmd held | Grid snapping replaces smart snapping (existing behaviour; keeps working while smart snap is off) |
| Move | Alt pressed *during* the drag | Free move until Alt is released. Alt at press still duplicates, as before |
| Resize | Shift | Aspect-ratio lock; smart snap off so no guide claims an alignment the lock moves away from |
| Resize | Alt | Symmetric resize from the centre; smart snap off |
| Resize / draw | Ctrl/Cmd | Free resize/draw (no smart snap) |
| Draw shape | Alt | Free draw (no smart snap) |

Rotated selections do not smart-snap on resize (their handles are not world-axis aligned).

## Turning it off

- Keyboard: **Alt+Shift+N** toggles smart snapping and shows the result in the status line
  ("Smart snap on/off"). The same toggle is `Command::ToggleSmartSnap` for menus and the
  command palette, and it is also available in **Settings → Drawing & input → Smart snap**.
- The choice persists in `settings.json` as `"smart_snap": false`. A settings file written
  before this key existed defaults to on. In snapshot/headless runs the toggle changes only
  that window.

## What is never a snap target

Locked elements, hidden elements, pin markers, and frame/lane containers are excluded.
A container is excluded because its edges and especially its centre cut across the whole
board; shapes inside it remain targets. A scene is a target only while the Scenes layer is
shown, matching picking. Snapping never rescues a claimed or locked element into a drag:
the existing claim guard and locked-element picking rules run first.

## Performance

Candidates are indexed once when a drag begins, from the spatial cache over a padded
visible rect (the same query move drags already used), and sorted per axis. Each frame is
a binary search per axis plus, for equal spacing, one pass over those nearby candidate
boxes. No frame scans the drawing, and a rigid move keeps its live-only rendering: spacing
segments ride a live shape instead of forcing view rebuilds.

## Limitations

- Equal spacing needs an overlapping neighbour on both sides of the moving box on that
  axis; it does not distribute three or more selected elements (that is Distribute).
- Resize/shape snapping aligns the dragged point only; a snap within the minimum-size
  clamp can be overridden by that clamp.
- Connector endpoint drags, rotation, pen strokes and scene marking keep their existing
  snapping (binding/marks, Shift steps, 16:10) and are unaffected. Pausing at the end of a
  pen stroke only turns the stroke into a recognised shape when **Hold to shape** is opted
  in under Settings → Drawing & input or the Pen brush flyout (off by default; the choice
  persists as `"hold_to_shape"`, toggled by **Alt+Shift+G**). Hold **Shift** at release to
  snap a recognised line, rectangle, triangle, circle, oval or diamond — or gently tidy an unrecognised freeform shape — immediately without waiting, or hold **Alt**
  at release to keep a held stroke freehand when the setting is on; conversion then returns
  to the Pen tool.
- There is no script or MCP surface for this: it is editor pointer behaviour only. Headless
  programmatic edits (`canvas.shapes`, `canvas.revise` moves, `canvas.tidy`) are unchanged.

Implementation: `src/app/snapping.rs` (candidates, reach, point snap, spacing, toggle),
with hooks in `src/app/gesture.rs`, live guides in `src/camera.rs` / `src/view/canvas.rs`,
and the persisted setting in `src/ai.rs` (`Settings.smart_snap`).
