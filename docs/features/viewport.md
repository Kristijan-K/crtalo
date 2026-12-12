# Viewport fit and Settings

## Unobstructed canvas rect

Every programmatic viewport move fits into the largest rectangular part of the
window not covered by an open editor panel, instead of the whole window:

- **Fit all** (navigation **Fit** button, Shift+1) and **fit selection**
  (Shift+2) fit their content inside that rect with a 16 px margin.
- **Opening a drawing** fits it the same way (apply_pending_fit on first layout).
- **Zoom to a value** (zoom_to, + / -, Ctrl+= / Ctrl+-, the zoom readout)
  zooms around the rect's centre, so the visible centre does not drift under a panel.
- **Centring** (center_on_world, used by minimap clicks/drags and scene jumps)
  lands the world point at the rect's centre.
- **Focus/navigate for later features** (search results, the inspector):
  - AppState::unobstructed_canvas_rect() -> [f32; 4] — window points
    [left, top, right, bottom], the shared target.
  - AppState::focus_world([x, y]) — centres on a world point only when it is
    currently outside the rect; a visible point leaves the view untouched.
  - AppState::focus_world_rect([x0, y0, x1, y1]) — fits a world rect into the
    rect, as large as fits.
  Both are no-ops during a gesture or while a modal dialog is open, and ignore
  non-finite input.

Panels measured each frame (view CHROME_KEYS): the floating toolbar,
navigation, brand and settings pills, the AI and Automation panels, the layers panel with its
scenes section, the history panel, the minimap, the style inspector, the
region/selection bars, the chart/table/timeline/image context bars, status,
error, recovery and lease banners, update pills, the context menu, the replay
bar, the tour card, the paste chooser, and the file/diagram/more-tools/brush/
palette/stamps popovers. Full-window shades are deliberately not measured.

Reproduction fixed: at 920x640 with the AI panel open, Fit used to centre on
the whole window and hide the rightmost box under the panel; it now fits clear
of the panel.

Limitations:

- Panel rects come from the last committed view, so a panel opened in the same
  instant as a fit is accounted for from the next fit on (one frame later).
- The rect is the largest-area empty rectangle; for an extremely wide subject a
  shorter-but-wider empty strip can occasionally fit it larger.
- If panels cover the whole window, the full window is used as a fallback.
- Fit and focus still do nothing while a modal dialog or a gesture is active;
  presentation mode keeps its own full-window camera.

Scripted check (offscreen snapshot):

    target/debug/crtalo --file demo/region/checkout-messy.rune-canvas.json --snap out.png --size 920x640 --script fit.json

where fit.json taps open-ai then fit; Payments stays left of the AI panel.

## Settings

Settings (gear button or Ctrl+,) is organised into sections, in order:
**Appearance**, **Drawing & input**, **AI & models**, **Agent connections**,
**Files & recovery**, **Updates**, **Advanced & scripting**. The title and a
compact **Jump to:** row (one chip per section, `settings-jump-*`, wrapping rather
than shrinking so every name stays whole) stay fixed above the fields; pressing a
chip scrolls that section (`settings-section-*`) to the top of the scroll viewport.
The fields scroll inside the card; Cancel, Save settings and the guided-tour button
stay in the footer, reachable at any window size. On a short window the card
padding and the theme list shrink.

- **Appearance** — the theme list (Auto, System, named themes) with swatches.
  The chosen theme carries a visible Current marker, and a line above the
  list names the resolved theme and whether it is dark or light. Choosing a
  theme saves at once, as before.
- **Drawing & input** — the Smart snap switch (settings-smart-snap: the same
  persisted setting Alt+Shift+N toggles, saving at once; the guidance under it
  names the per-drag bypasses — Alt during a move for a free move, Ctrl/Cmd
  during a move for grid snap instead, Shift/Alt/Ctrl/Cmd off for a resize or
  shape draw; see docs/features/snap.md), whether a calibrated handwriting
  profile is loaded, the starting width/opacity/stroke colour for new strokes,
  shapes and connectors (brush, colour, fill and hand themselves remain in the
  style panel/toolbar), and the Handwriting calibration flow
  (settings-calibrate).
- **AI & models** — the configured agent, model and server, read-only, with
  AI & chat setup... (settings-setup) opening the guided setup, as before.
- **Agent connections** — the agent-chats-may-draw-here switch (live-switch)
  and a Connect button per agent found on PATH (connect-claude, connect-codex,
  connect-agy, connect-gemini).
- **Files & recovery** — the current drawing's file (or Untitled), the recent
  drawings count, the saved-versions count when known, Version history...
  (settings-history, opens History), and — only when one is waiting — a
  recovery-copy offer with Recover drawing (settings-recover-offer) and
  Discard copy (settings-discard-offer). Recovery copies of an untitled
  drawing are otherwise kept automatically while editing.
- **Updates** — Check for updates (settings-check-updates), the
  check-on-launch switch with its last-checked line (settings-auto-update),
  and a note when a version has been skipped.
- **Advanced & scripting** — the running build and the local agent port
  (settings-build); the scripting status, read-only
  (settings-scripting-status: whether CRTALO_SCRIPT is on in this editor
  process and its CRTALO_SCRIPT_ENGINE setting), condensed guidance
  (settings-scripting-guidance) for the in-editor Automation panel
  (Ctrl+Alt+A; see docs/features/automation.md): free scripts there need
  CRTALO_SCRIPT=1 for the editor process and run against a scoped canvas
  preview (Apply once as one undo step, Discard, stale guard), while
  built-in and saved recipes run by Preview with no headless service;
  TypeScript by default (Bun 1.4+/Node 24+ or CRTALO_SCRIPT_RUNTIME) with a
  Rust fallback, not a sandbox. Platform opt-in instructions for both the
  editor and the service (settings-scripting-instructions; the Linux form
  leaves an existing systemd drop-in alone instead of overwriting it, the
  macOS form reloads the plist with launchctl bootout/bootstrap), copied by
  Copy opt-in instructions (settings-copy-scripting-instructions — copying
  enables nothing), and Open Automation panel… (settings-open-automation,
  closes Settings and opens the panel); Keyboard shortcuts...
  (settings-shortcuts, opens the Help reference with the tutorial library,
  including Ctrl+Alt+A), and Fit to visible area (settings-fit-view, closes
  Settings and fits the drawing clear of every open panel using the
  unobstructed rect above — the Automation panel is measured like the AI
  panel).

Saving works as before: theme, live-agent, update-check and smart-snap choices
already take effect (and save) when pressed; Save settings persists the
agent/model/server selection held by the setup flow. The scripting status is
never a switch: opting in relaunches the editor (or the headless service)
with CRTALO_SCRIPT=1 in its own environment, with a service restart and a
tool-list reload in the chat app for the service side.
