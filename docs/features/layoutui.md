# Auto-layout UI (layoutui wave)

Native, polished auto-layout in the editor for every engine in
[layout.md](layout.md), built on the deterministic engines in
src/canvas_api/auto_layout.rs. The panel previews the plan on the actual
drawing, applies it as one undo step, and can reroute bound connectors
without moving any box. Elements stay editable; nothing is flattened.

## Opening the panel

Any of these opens the same panel (state in src/app/layoutui.rs, view in
src/view/layoutui.rs), previewing immediately:

- **Layout** button beside Tidy on the selection bar (key selection-layout)
  and on the region bar (key region-layout).
- **Auto-layout…** at the bottom of the diagram (Insert) menu
  (key diagram-auto-layout).
- **Alt+Shift+L** — Command::ToggleAutoLayout / AppState::toggle_auto_layout.
- The command palette (later UX wave) should call
  AppState::open_auto_layout / toggle_auto_layout, or run
  Command::ToggleAutoLayout through AppState::run.

Opening closes the Ask AI, Layers and History panels so the preview stays
visible, and captures a scope: the marked region when one is marked, else
the selection, else the whole drawing. Captured ids are held until the scope
chip is pressed again, so clicking around does not retarget a preview.

## Panel controls

| Control | Keys | Meaning |
|---|---|---|
| Scope chips | layout-scope-selection / -region / -drawing | Selection, marked region, or whole drawing. Region needs a marked region (Z tool) and says so in the panel when missing. |
| Engine chips | layout-kind-auto, -flow, -graph, -tree, -mindmap, -radial, -swimlane, -erd, -sequence, -grid, -masonry | All eleven engines. Auto infers lanes, ERD tables, chains/trees/graphs, or a grid. |
| Direction chips | layout-dir-default, -tb, -lr, -rl, -bt | Kind default (graph/ERD/sequence left-to-right, the rest top-down) or an explicit rank direction. |
| Gap steppers and fields | layout-h-gap / layout-v-gap with layout-h-gap-less/-more, layout-v-gap-less/-more | Horizontal and vertical gaps, 0–1000, step 8. Typing alone never re-plans; Enter submits. |
| Columns stepper | layout-columns-less/-more, value layout-columns-value | Grid/masonry only; back to Auto at zero. Region scope also offers its width to derive columns. |
| Root picker | layout-root-prev / -next / -clear, value layout-root-value | Tree, mind map, radial, sequence (and Auto). Cycles the boxes in scope; Auto clears to inferred. |
| Reroute toggle | layout-route-toggle | Reroute bound connectors around boxes after placing (default on). |
| Preview toggle | layout-preview-toggle | Show the plan on the canvas. Off restores the drawing exactly. |
| Reroute only | layout-reroute-only | Footer button for the standalone reroute below. |
| Cancel / Close | layout-cancel, layout-close | Discard the preview and close. Esc discards a preview first, then closes. |
| Apply | layout-apply | Commit the plan as one undo step (Ctrl+Z) and close. Already-laid-out plans commit nothing. |

The Plan section shows the resolved engine and direction, moved and rerouted
counts, and the engine warnings (cycles, container overflow).

## Preview, cancel, apply, undo

- Opening (or pressing Preview on) computes a plan with
  layout_document and shows that document on the canvas in place of the
  drawing. The stored drawing, its revision and the undo stack are untouched.
- Cancel, Close, Esc, or turning Preview off drops the preview document;
  the drawing is exactly as it was and no undo step is spent.
- Apply re-plans fresh from the current document (a stale cache is never
  applied), discards the preview, and commits through AppState::commit, so
  locks, AI claims, lane/frame parents, groups, bindings, pins, scene frames
  and styles are preserved by the engine and enforced exactly as for any
  other edit. One Ctrl+Z undoes the whole layout, reroutes included.
- If a claim or a read-only refusal blocks the commit, the panel stays open
  with the plan showing again and the refusal in the error banner.

## Reroute connectors only

A standalone command that redraws bound connectors orthogonally around
boxes without moving any box, as one undo step:

- **Alt+Shift+R**, Command::RerouteConnectors, or
  AppState::reroute_connectors_only() (the palette entry should use this).
- Scope: the panel captured scope while the panel is open, else the marked
  region, else the selection, else the whole drawing.
- A connector counts when it is unlocked, unrotated, and itself in scope or
  bound to a scoped element. Locked and unbound connectors are untouched.
- Engine: crate::canvas_api::auto_layout::reroute_document(document, ids)
  returns ReroutedDocument { document, rerouted, routes, candidates,
  warnings }. It reuses the layout routing pass, so endpoints attach at the
  same side anchors and a second reroute of its own output changes nothing.
- The status line distinguishes nothing-to-reroute, already routed, and
  rerouted N connectors. Command greying uses AppState::can_reroute_connectors.

## Exact AppState surface for the next UX builder

Methods (src/app/layoutui.rs, all on AppState):

- open_auto_layout(), close_auto_layout(), toggle_auto_layout()
- set_layout_scope(LayoutScope), set_layout_kind(LayoutKind),
  set_layout_direction(Option<Direction>), toggle_layout_route()
- set_layout_preview(bool), discard_layout_preview(), layout_preview_active()
- step_layout_gap(horizontal: bool, delta: f32), submit_layout_gap(horizontal: bool)
- step_layout_columns(delta: isize), cycle_layout_root(delta: isize), clear_layout_root()
- apply_auto_layout(), reroute_connectors_only(), can_reroute_connectors()
- State: s.layoutui (LayoutUi: open, scope, scope_ids, kind, direction,
  h_gap/v_gap and their texts, columns, root, route_connectors, preview_on,
  summary). LayoutScope::{Selection, Region, Drawing}.

Commands (src/app/command.rs, through AppState::run / AppState::can):

- Command::ToggleAutoLayout — Alt+Shift+L
- Command::RerouteConnectors — Alt+Shift+R

Palette entries can call either the methods above or run those commands;
no other wiring is needed. Help (?) lists both shortcuts.

## Performance

A layout is computed only when the panel opens or an option changes (a chip
press, a stepper press, a gap submit), never during a render. The planned
document and its summary are cached in the panel state behind a key of
(store revision, captured ids, region, kind, direction, gaps, columns,
root, route flag); the view only reads them. Any commit elsewhere discards
the preview, and Apply always plans fresh. On very large boards the cost is
one layout_document call per press (its connector routing already caps its
search grid); idle frames and panning pay nothing.

## Limitations

- Scope is captured on open and on scope-chip presses; marking a new region
  or selection while the panel is open needs one scope-chip press to retarget.
- The root list is the scope boxes at capture time.
- Engine limits are layout.md limits: longest-path ranks, cycle back edges
  reported as warnings, swimlane members sequenced per lane, container
  overflow warned rather than resized when the lane/frame is out of scope.
- While a preview is showing, the selection outlines are hidden (as with an
  AI preview); Apply is the only way the plan enters the drawing.
