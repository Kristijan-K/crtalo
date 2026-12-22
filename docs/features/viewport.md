# Viewport fit and Settings

## Unobstructed canvas rect

Every programmatic viewport move fits into the largest rectangular part of the
window not covered by an open editor panel, instead of the whole window:

- **Fit all** (navigation **Fit** button, Shift+1) and **fit selection**
  (Shift+2) fit their content inside that rect with a 16 px margin, as large as
  fits (up to 400%).
- **Opening a drawing** fits automatically (apply_pending_fit on first layout)
  with a 24 px margin, but the fitted zoom is capped at **100%** (1 world unit
  per logical point) and the view recentres after the cap: a small drawing opens
  at its natural size instead of magnified, a large one still fits below 100%.
  This cap applies to automatic fit-on-open only — explicit Fit, fit-selection,
  zoom-to-value, a new blank drawing, annotate, snapshots, headless renders and
  replay/presentation keep their existing behaviour, and nothing silently
  re-zooms while the person is drawing. The lower-left readout is the **drawing
  zoom** (its accessible name says so; click, Ctrl+0 or Shift+0 resets to 100%), separate
  from the Fit action beside it and from interface type / OS display scaling.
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

Settings (gear button or Ctrl+,) is organised into 7 categories, in order:
**Appearance**, **Drawing & input**, **AI & models**, **Agent connections**,
**Files & recovery**, **Updates**, **Advanced**. The card keeps its familiar
width (up to about 600pt when space permits) and is capped at about 90% of the
window height, always leaving an edge margin. The title and a compact,
keyboard-accessible **Section:** selector stay fixed above the fields; pressing
a chip (`settings-jump-*`, wrapping rather than shrinking so every name stays
whole) shows that category (`settings-section-*`) alone — every existing
setting is retained in its category, with the same save-on-press behaviour.
The fields scroll inside the card; Cancel, Save settings and the guided-tour
button stay in the footer, reachable at any window size. Settings text does
not shrink with the window: at small sizes the layout reflows and scrolls
instead of scaling the 13/12pt body and label type down, and OS display
scaling is respected (there is no separate UI-scale preference).

- **Appearance** — the selected theme on one row (with the resolved theme named
  beside it), opening a bounded, searchable, scrollable chooser
  (`settings-theme-picker`, `settings-theme-search`, `theme-list`: Auto, System,
  then the named themes, with swatches). The chosen theme carries a visible
  Current marker. Choosing a theme saves at once, as before.
- **Drawing & input** — **Smart snap** (`settings-smart-snap`: the same
  persisted setting `Alt+Shift+N` toggles, saving at once; the guidance under it
  names the per-drag bypasses — Alt during a move for a free move, Ctrl/Cmd
  during a move for grid snap instead, Shift/Alt/Ctrl/Cmd off for a resize or
  shape draw; see [docs/features/snap.md](snap.md)), **Hold to shape**,
  **Pen pressure**, **Stroke smoothing**, **Animate connector flow**, and
  **Icon look** (default `Picture` or `Ink` look for icon-pack inserts), plus
  whether a calibrated handwriting profile is loaded, the starting
  width/opacity/stroke colour for new strokes, shapes and connectors (brush,
  colour, fill and hand themselves remain in the style panel/toolbar), and the
  Handwriting calibration flow (`settings-calibrate`).
- **AI & models** — the configured agent, model and server, read-only, with
  AI & chat setup... (`settings-setup`) opening the guided setup, as before,
  plus **Narration voice** (the engine used for narrated videos:
  `settings-voice-engine-none`, `settings-voice-engine-command`,
  `settings-voice-engine-http`), presets whose programs are found
  (`settings-voice-preset-*`), program and one-argument-per-line arguments
  (`settings-voice-program`, `settings-voice-args`), speech server URL, model
  and key environment variable (`settings-voice-base-url`,
  `settings-voice-model`, `settings-voice-key-env`), machine-level default voice
  id (`default_voice`), **Test** (`settings-voice-test`, speaks "Crtalo voice
  test" and reports seconds or the error in `settings-voice-test-status`), and
  for a non-loopback server an explicit **Allow sending narration text to
  &lt;host&gt;** checkbox (`settings-voice-allow-host`). A host change clears the
  allowance, and no test, voice-list request or preview reaches a non-loopback
  host until it is allowed.
- **Agent connections** — the agent-chats-may-draw-here switch (live-switch)
  and a Connect button per agent found on PATH (connect-claude, connect-codex,
  connect-agy, connect-gemini).
- **Files & recovery** — the current drawing's file (or Untitled), the recent
  drawings count, the saved-versions count when known, Version history...
  (`settings-history`, opens History), project discovery controls (**Scan for
  projects in the background**, **Scan roots**, **Scan now**, and **Open
  projects…** which opens the Open dialog's Projects view), and — only when one
  is waiting — a recovery-copy offer with Recover drawing
  (`settings-recover-offer`) and Discard copy (`settings-discard-offer`); where
  recovery cannot run without overwriting work in progress, it explains that
  the person must first return to a blank drawing instead of offering an inert
  Recover. Recovery copies of an untitled drawing are otherwise kept
  automatically while editing.
- **Updates** — Check for updates (settings-check-updates), the
  check-on-launch switch with its last-checked line (settings-auto-update),
  and a note when a version has been skipped.
- **Advanced** — the running build and the local agent port (settings-build);
  Keyboard shortcuts... (settings-shortcuts, opens the Help reference with the
  tutorial library), and Fit to visible area (settings-fit-view, closes
  Settings and fits the drawing clear of every open panel using the
  unobstructed rect above — the Automation panel is measured like the AI
  panel). While `SHOW_AUTOMATION_UI` is false (see
  docs/features/automation.md) Settings shows no scripting status, guidance or
  copyable instructions and no Automation entry point exists anywhere
  in the editor; the engine, recipes, internal commands and the gated
  agent/headless script paths are unchanged, and existing settings and data
  are preserved.

Saving works as before: theme, live-agent, update-check and smart-snap choices
already take effect (and save) when pressed; Save settings persists the
agent/model/server selection held by the setup flow and the Narration voice
draft.

## Setup

The setup guide (AI & chat setup) keeps its roughly 600pt width and a stable,
modest height across both pages and across the model picker opening, clamped
to the window with the page scrolling inside — opening the bounded model
picker (searchable, long names truncated, keyboard-operable; Escape collapses
the picker before closing the guide) never grows or recentres the frame
toward the screen edges. The service-start and token-verification warnings
and their explicit confirmations stay intact and readable, and setup text
keeps its desktop sizes at small windows (reflow and scroll instead of
shrinking). Starting the service and sending the token behave exactly as
before: nothing starts or is sent without the on-page confirmation.
