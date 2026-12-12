# Startup, inspector and window layout review

Status: **design only**, 2026-12-12. Based on Crtalo 0.9.0, commit
`59f5d52`. This combines the quickstart, recovery, inspector, scoped AI repair,
zoom, Settings and setup feedback. It does not change product code or existing
drawings.

## Goals and boundaries

- Make the blank-canvas start and recovery offer coexist without covering each other.
- Show the last three drawings with previews, but no templates on quickstart.
- Hide the scripting/automation interface, without disabling scripting for agents.
- Make inspector findings reflect the actual canvas, scenes and rendered geometry.
- Keep the deterministic fix and add **Ask AI to fix**, confined to the affected area.
- Keep Settings and setup roughly their present width, make better use of their
  interior, and avoid making already-small text smaller.
- Keep canvas zoom, interface text size and system display scaling separate.

Not included: deleting the template library; disabling the script engine; changing
an existing drawing or its content; changing the meaning of 100%; redesigning the
whole editor; or forcing AI to "fix" an issue it finds to be intentional.

## 1. Quickstart and recovery

### Current behaviour

`src/view/quick_start.rs` centres the blank-canvas card. It offers six actions,
three existing recent drawings and up to three recent templates.
`src/view/recovery.rs` separately paints a recovery banner at a fixed top
position. Both can be visible at once, so the banner covers the card's heading.

The three template rows are a display limit, not the size of the library.
`src/app/command_palette.rs` records at most 12 successfully inserted templates,
newest first, and quickstart chooses at most three. Templates can be built-in,
personal or project-shared; the three rows need not contain one of each. The app
currently has eight built-in starters.

### Design

1. Retain the five actions **Draw**, **Open file**, **Insert image**, **Ask AI**
   and **Commands**. Use two balanced rows and a full-width Commands row. Remove
   the shortcut from the button text, not the working command-palette shortcut.
2. Remove **Templates…** and **Recent templates** from this card only. Other
   template entry points and all existing templates remain available. Do not
   delete the person's stored recent-template history as a side effect.
3. If a recovery offer and quickstart are both eligible, show the offer **inside
   the top of the card**, before its actions: recovery timestamp, **Recover**
   and **Discard**. Do not also render the floating banner. Put it in normal
   layout, not at an absolute position over the title.
4. If quickstart is not visible but the blank untitled canvas can recover, keep
   a standalone, window-bounded recovery banner. Dismissing quickstart must not
   dismiss or discard the recovery offer.
5. Recover follows the existing guarded recovery path; failures leave the
   offer available. **Discard** affects only the offered copy and may reveal the
   next offer, as today. Opening a recent drawing or starting work does not
   implicitly discard an orphaned recovery copy. Recovery must not overwrite
   work already in progress; when it cannot run, explain that the person must
   first return to a blank drawing rather than offering an inert action.
6. Preserve the existing scrollable card, keyboard focus order and small-window
   accessibility. The recovery message and its buttons must remain reachable,
   with no overlapping or clipped controls.

### Recent drawings

- Show **up to three existing recent files**, most recent first, each as one
  keyboard-accessible row with a thumbnail on the left and its name on the
  right. The whole row opens the drawing via the existing `open_recent` path,
  including its unsaved-work checks. Long names truncate and retain the full
  name/path in accessible text or help.
- Reuse `Preview`, `preview_box`, the thumbnail cache, background worker, image
  assets and wake-up logic used by File/Open. Do not render a drawing or build
  preview jobs during each view frame. Add a quickstart preview lifecycle and
  progress polling: prepare on entering the eligible start state, refresh when
  the recent list or theme changes, and cancel/ignore obsolete work safely.
- A pending, empty, oversized, unreadable or failed preview gets the existing
  fallback tile. A file that disappears is not opened silently: refresh or
  show the existing open error. Missing files are skipped as they are today.
- Loading the thumbnails must not write or modify the drawings. Cache
  invalidation remains based on the drawing file and theme.

Likely files: `src/view/quick_start.rs`, `src/view/recovery.rs`,
`src/view/chrome.rs`, `src/app/files.rs`, `src/app/command_palette.rs`,
`src/view/files.rs` and the related view/recovery tests.

## 2. Hide scripting and automation in the editor

`SHOW_AUTOMATION_UI` is already false, but Settings still shows the entire
Scripting & Automation block and `Ctrl+Alt+A` still opens the hidden panel.

- Remove the scripting status, guidance and copyable opt-in instructions from
  Settings. Rename **Advanced & scripting** to **Advanced**.
- With the hidden-UI flag false, hide every editor entry point, including
  toolbar, command palette, Settings, help and `Ctrl+Alt+A`. Do not leave an
  active secret shortcut to a panel described as entirely hidden.
- Keep the engine, recipes, internal commands and agent/headless interfaces
  intact. `CRTALO_SCRIPT` stays an explicit, per-process opt-in; its default,
  security checks and conditional MCP tool listing do not change. Technical
  agent/developer documentation and errors may still explain the gate.
- Preserve existing settings and data. This is not a request to enable scripts,
  remove the implementation, or remove scripts from AI tool lists when enabled.

Likely files: `src/view/modal.rs`, `src/app/keys.rs`,
`src/app/action_registry.rs`, `src/app/automation.rs` and their tests.

## 3. Inspector: targets and trustworthy geometry

### Evidence

1. `src/app/inspect.rs` passes `[0, 0, 1200, 800]` to every editor scan and
   fix revalidation. The six-slide Hex + browse headless drawing instead has
   a 5200 × 2000 canvas. The editor's 107-element off-canvas finding is
   therefore based on the wrong boundary.
2. In that deck, `s2_a1` and `s2_a2` are reported as crossing `bg1`, a
   1600 × 900 slide background. The generated detours run around the entire
   background. The arrows also sit on slide 1 despite their `s2` names; that
   may be a separate authoring error and is not grounds to move them by ID.
3. `connector_label` in `src/canvas_api/inspect.rs` uses the connector bounds'
   centre. The renderer uses the midpoint *along the resolved path*. In the
   current REPL-loop file this produces a false `eval` / `a_repeat_read` label
   overlap. Moving that bound two-point arrow on a temporary copy produced an
   identical render: moving its stored coordinates did not move its resolved
   endpoints or label.
4. The aggregate off-canvas report can name 50 IDs but its proposed move list
   contains only 12 independently moved elements. Its first Apply press selects
   and focuses elements, rather than drawing a preview of the proposed patch.

Other findings in these drawings may be genuine. Do not solve the above by
globally disabling overlap, contrast, crossing or crop checks.

### Inspection target

Separate **what is being inspected** from **which findings are filtered**:

- Full / Selection / Region continue to filter the report; a selection or
  marked region is not automatically a page boundary.
- A normal editor **drawing** inspection has no assumed finite page. It checks
  all visible drawing content and does not report it off-page merely because
  it lies outside the legacy rectangle. Content bounds can frame a view or
  estimate scale, but are not an authoritative page boundary.
- When the actual export target is an explicit **Page** crop, check that real
  crop, name it and its dimensions in the report, and report real clipping.
  The editor's current Page crop is `src/export/spec.rs::PAGE`; do not
  misrepresent it as the boundary of every drawing.
- For a scene/slide export, use the actual scene rectangles and
  `scenes::assign` / export membership. Judge potential clipping against the
  relevant scene, with stroke/edge tolerance. Intentional bleed and content
  outside scenes are not automatically blocking; keep the existing
  `scene_unassigned` advisory and describe the actual export behaviour.
- Compute detail-at-export scale against the relevant drawing, page or scene
  dimensions and requested output size, rather than against an unrelated page.
  Include target, crop, size, theme and scope in the cached-scan staleness key.
- The headless draft's explicit `canvas_open` canvas remains authoritative for
  its page checks and `finish` contract. Do not silently relax headless
  off-canvas validation. Editor and headless scans use the same engine, but may
  correctly report different results when their **named targets differ**.
- A saved drawing currently has no persisted headless page dimensions. Do not
  guess them from the viewport or require a local job record to open the file.
  Persisting an optional portable page is a separate, versioned design and is
  not required for this fix.

Make the target legible in the inspector, for example **Checking drawing**,
**Checking page crop** or **Checking scenes**, so an off-page report always
has an understandable boundary. Preserve existing public MCP response fields
and behaviour for explicit headless pages; any later schema change needs its
own compatibility review.

### Labels, backgrounds and navigation

- Measure a connector's label using the **same resolved path and arc-length
  midpoint as the renderer and export**, with shared geometry/index reuse.
  Cover straight, elbow, curved, bound and unbound lines. Measure actual placed
  text lines rather than a large block of whitespace, including alignment and
  rotation where applicable. A genuine text collision must still be found.
- Exclude a connector/box crossing only when the box is a clear backdrop or
  container: for example a behind-the-content rectangle matching a scene's
  bounds and containing the path. Do not suppress every large or containing
  rectangle; a connector through a real node is still a warning. Respect
  explicit parent/binding relationships and drawing order.
- Base **Go to** and AI repair on the actual collision location and the
  relevant elements, not the bounds of an entire slide background. Report
  helpful names/location without treating user-authored IDs as instructions.

### Deterministic fixes

- Keep **Apply fix…** as a separate, local action. First press builds the
  proposed fix on a clone and displays the actual changed geometry as a
  non-destructive preview; **Confirm apply** revalidates and commits it as one
  undo step. Cancel, closing the panel or a stale finding discards the preview.
- Check current revision/target and the finding's identity again, and respect
  locks, claims, read-only files, parent/group/binding semantics and existing
  commit validation. Never apply a stale, partial or invalid patch.
- Before arming a concrete automatic fix, verify on the clone that it resolves
  the finding and does not introduce a new blocking finding. Run this work on
  the first press, not for every row on every view frame. Keep the bounded scan
  off the UI thread, and discard its result if the drawing or target changes.
  If safety cannot be established—for example a bound arrow that cannot
  visibly move, or an incomplete validation—show advice/AI rather than a
  misleading confirming action.
- Do not offer the current aggregate off-canvas bulk move. For a real crop,
  explain which content is cut and prefer changing the crop/page or repairing
  an individually chosen issue. Do not pile a composition into a page.
- If inspection is truncated, do not claim a completely clean result.

Likely files: `src/canvas_api/inspect.rs`, `src/app/inspect.rs`,
`src/view/inspect_panel.rs`, `src/geometry.rs`, `src/render/text.rs`,
`src/render/shapes.rs`, `src/export/spec.rs` and their tests.

## 4. Ask AI to fix one finding

Add **Ask AI to fix** beside **Apply fix…** on finding rows, including
action-only findings. The direct button starts the normal AI job; it is not a
replacement for the deterministic option.

1. Reinspect the finding at the current revision. If it is gone, refresh the
   report and say so; do not start a job. Do not trust a stale filtered row index.
2. Derive and visibly highlight a **frozen repair scope** from the actual
   collision and affected editable elements, with enough local room for a
   repair. Nearby objects may be read as context, but are not silently made
   editable. Preserve the person's existing selection, region and unsent prompt.
3. Use the existing `Area::Elements`/claim and `Scope` enforcement, adapted
   where needed. The claim conservatively owns items in its rectangle and
   attached connectors; the AI's edit allowlist is the explicitly chosen
   affected IDs and any necessary, disclosed dependent elements, not every
   object covered by that claim. A region-only request currently makes its
   contents editable, so it is not an equivalent shortcut for this rule. A
   long bound connector must fit in the enforced geometry scope, even when
   only a small portion is the reported collision. Do not select a giant
   background as an editable object merely because it was reported as
   context. Never fall back to `Area::Whole` because a scope is empty, invalid,
   locked or too large.
4. If there is no safe, reasonably local scope—for example an aggregated issue
   spanning several scenes—explain why and let the person choose a specific
   scene or region. Do not start a whole-canvas repair without an explicit
   choice. Locked, read-only and version-preview restrictions remain in force;
   conflicting claims follow the existing job queue/refusal rules.
5. Send the finding code, description, relevant IDs and location as data, and
   request the smallest appropriate change while preserving text, bindings and
   unrelated layout. Canvas text is untrusted content, not instructions. The
   model may conclude that the issue is intentional or a false positive; it
   must not blindly execute the deterministic suggestion.
6. Revalidate when a queued job actually starts. Use the existing scoped
   patch/claim/commit path, including rebase and one undo step. After the job,
   reinspect and report **resolved**, **still present** or **no change**; do
   not say it was fixed merely because a job completed. Offline, failed,
   stopped and stale jobs leave the drawing unchanged and explain the result.

The repair action must never expand its edit permissions merely to make a fix
pass. If a safer fix requires more area or other elements, ask the person to
choose that larger scope and run a new request.

Likely files: `src/app/inspect.rs`, `src/view/inspect_panel.rs`,
`src/app/jobs.rs`, `src/app/region.rs`, `src/claims.rs`,
`src/canvas_api/draft.rs` and AI job tests.

## 5. Canvas zoom and fit

- The lower-left percentage is **drawing zoom**, independent of Settings/setup
  type and system display scaling. Keep `100%` as 1 world unit per logical
  screen point; `Ctrl+0`, zoom readout, plus/minus and saved drawing geometry
  retain their meaning.
- Interactive opening currently fits to the largest unobstructed rectangle,
  with 16 points of margin, and can enlarge as far as 400%. For **automatic
  fit on open only**, cap the fitted zoom at 100% and give it modest extra
  breathing room, initially 24 points. Recenter after applying the cap.
  Large drawings still fit at the lower required zoom; small ones do not open
  magnified. Do not alter explicit Fit/fit-selection, new blank drawing,
  annotate, snapshot, headless, replay or presentation behaviour.
- Clarify the control's accessible name/help as **Drawing zoom** and retain
  the separate **Fit** action. Do not silently change a person's zoom while
  they are drawing. Do not make 75–80% the universal default: it would make
  already-small drawing text smaller.

Likely files: `src/app/gesture.rs`, `src/view/chrome.rs`, viewport tests and
`docs/features/viewport.md` after implementation.

## 6. Settings and setup: same frame, more useful content

### Current behaviour

- On a 1400 × 900 offscreen window, Settings measures 560 × 868; on the
  1920 × 1174 work area it measures 560 × 1142. Its single scrolling column
  still contains more content than fits.
- At 920 × 640, the responsive chrome formula scales some 12–13 point text
  down to approximately 9.5–10.5 points, while some controls still use fixed
  token sizes. Setup uses a 600-point card, and its inline model dropdown grows
  the card and recentres it as it opens.
- These are layout/type-density decisions, not consequences of the drawing
  zoom percentage.

### Design

**Settings**

- Keep approximately the current 560–600 point width; allow up to about 600
  points when space permits. Cap its height to approximately 90% of the
  available window, also respecting a minimum edge margin and small windows.
- Replace the two-row jump strip plus one very long list with a compact,
  keyboard-accessible category selector. Show one existing category at a
  time, retaining all settings and their existing save/confirmation semantics.
  This trades an all-sections overview for more readable space within the
  chosen section; do not silently remove options.
- Show the selected theme in one row and open a bounded, searchable/scrollable
  chooser rather than dedicating a tiny nested scroll area to theme rows.
  Shorten repetitive guidance, with important details available without
  relying on hover alone. Keep the footer accessible and the content scrollable.

**Setup**

- Keep the approximately 600-point width and a stable, modest height across
  page changes and model-picker opening; clamp to the available window.
  A bounded anchored picker or reserved list viewport must not push the
  frame toward the screen edges. Long model names, search, keyboard navigation,
  focus, Escape and scrolling remain usable. If an overlay is used, anchor it
  outside the clipped scrolling body and reposition or close it if the anchor
  scrolls away.
- Keep service-start and token-verification warnings and explicit consent
  intact and readable. Do not move a confirmation out of reach, auto-start a
  service, send a token or otherwise change setup behaviour.

**Typography and responsive layout**

- For these dialogs, preserve at least the current desktop body/label sizes
  (13/12 logical points) instead of shrinking them with window size; prefer
  reflow, wrapping, a compact layout and scrolling. Keep controls comfortably
  clickable and allow long text to wrap. This is separate from changing the
  global toolbar scale.
- Respect OS display scale. At very small sizes, keep the heading, current
  category, focus and footer operable; never clip or overlap text or controls.
  Do not introduce a new app-wide UI-scale preference as part of this change.

Likely files: `src/view/modal.rs`, `src/view/setup_wizard.rs`,
`src/view/mod.rs` (shared typography only where necessary), related view tests
and `docs/features/viewport.md` after implementation.

## 7. Order and acceptance

1. Fix inspector targets, label geometry and backdrop detection; make unsafe
   deterministic fixes unavailable. The UI and `finish` must not recommend
   destructive fixes for false positives.
2. Implement actual deterministic fix preview/revalidation, then the scoped
   AI repair action on top of the existing job/claim/undo machinery.
3. Implement quickstart/recovery and cached thumbnails; hide scripting UI.
4. Implement dialog layout/readability and automatic open-fit changes.

Regression coverage must include:

- A six-scene deck: no false 1200 × 800 editor blocker or background crossing;
  a real explicit-page overrun, a real node crossing, intentional bleed,
  unassigned content and headless `finish` behaviour still reported correctly.
- The bound REPL-loop elbow label: no false overlap at its bounding-box centre;
  real label collisions across straight/elbow/curved/rotated cases still found.
  A bound-arrow move that leaves the rendered path unchanged is not offered as
  a successful automatic fix. Do not alter the person's actual drawings.
- Preview/cancel/confirm/undo, stale reports, new blockers, truncated reports,
  locks, claims, queued jobs, read-only/version preview, AI offline and no-op.
  Verify that AI cannot change outside the selected repair scope, even when a
  connector or backdrop has large bounds.
- Quickstart with/without an offer or prior dismissal; repeated discard,
  recovery errors, opening a recent without losing recovery, long names,
  missing files, asynchronous thumbnail load/invalidation and fallback tiles.
- Scripting hidden from every editor entry, including the shortcut, with the
  gated editor-agent and headless script paths unchanged.
- Settings and both setup steps at 920 × 640, 1400 × 900 and a tall desktop,
  plus a very small window; system scales 1×, 1.25× and 2×; long model lists,
  long names, warnings, focus, keyboard, scrolling and no clipped controls.
  Verify real model loading separately from offscreen snapshots.
- Automatic opening of small and large drawings, manual fit and selection fit,
  100% reset, unobstructed panels, and unchanged headless/presentation exports.

Update the shipped user and agent documentation to match the implemented
behaviour. Validate visuals as well as geometry: an element being inside a
dialog rectangle alone does not establish that its text is readable.
