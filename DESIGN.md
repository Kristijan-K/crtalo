# Crtalo design

This design includes the original editor acceptance plan and the current OpenCode integration decisions. See the [README](README.md) for the implemented interfaces and current limitations.

## Status

Checked against the code on branch `feat/next-docs`, based on `main` at `b06fa7a`. The plan is [docs/next/design.md](docs/next/design.md); the build contract is [docs/next/contract.md](docs/next/contract.md). The sections below are the original record and are not rewritten.

**Built.** Most of the next-round plan is in the app and covered by the README:

- Ink engine (plan §2): brushes, the clean, careful, sketch, loose and taught "Mine" hands, fill styles, and replay with pen timing and pauses.
- AI and MCP (plan §3): Draw, Annotate, Diagram and Tidy modes; live strokes; pause, take the pen, stop and follow-up; the per-window live switch (off by default); the headless MCP and HTTP service.
- Editor (plan §4): style panel and palettes, selection with handles and rotation, snapping, groups, layers, clipboard, stamps, and history.
- Paste anything (plan §5): paste with a chooser for Mermaid, SQL, docker-compose, OpenAPI, Excalidraw, SVG, images, tables and code cards. Image annotation: crop, redact, trace, steps, callout and spotlight. `crtalo annotate -`.
- Document version 2 (plan §7): version 1 opens and upgrades on the first edit. Images sat beside the document in `name.assets/`; version 3 embeds every image in the file instead (see the CHANGELOG).
- Every new editor drawing and every service save embeds its images in the document (plan §7, version 3). A legacy version 2 sidecar folder is copied into the embedded cache on open when every image copies cleanly.
- Presentation, named versions, recovery, and MP4 replay export (plan §6).
- Since then: stylus pressure and tilt, stroke smoothing, hold-to-shape, stamps and their palettes, SVG recolour, workspaces with leases, background script jobs, recipes, and the script-only MCP surface. See the [CHANGELOG](CHANGELOG.md) "Unreleased" section and the [limitations](docs/limitations.md).

**Changed from the plan.**

- Pressure is not read from the Rune drag. It is an XInput2 path on XWayland or X11 that is on by default: a device is used only when it verifies (its own absolute X/Y and pressure axes, under a pen name), `CRTALO_PRESSURE=0` turns it off, and Settings > Drawing & input has a **Pen pressure** switch. It also reads tilt and the eraser end. Hardware behaviour is listed under "Left or not verified".
- Redaction destroys pixels on export, as planned, for raster and SVG pictures alike (an edited SVG picture is exported as pixels). The source picture file and the drawing's undo history are not changed, so Reset brings the area back; a redaction is export protection, not secure deletion. Trace locks the picture at 35% opacity.
- Live drawing from OpenCode chats is an opt-in switch per window, as decision 2 recommended.

**Left or not verified.**

- Excalidraw export was removed; exports are PNG, SVG and PDF, with MP4 and GIF replays. Excalidraw files can still be pasted in.
- No magnifier annotation (plan §5) and no voice-over or narration (plan §6). I did not find code for either.
- No screen or workflow recording. MP4/GIF are reconstructed replays; the window chrome is a drawn frame and `ui_script` is scripted playback, not a capture. A real workflow recording would need an external capture tool and explicit consent.
- Pressure, tilt and the eraser end on real hardware.
- Mermaid types other than flowchart, sequence, state, class and ER diagrams, and the "Diagram this" route for other formats. These were not checked in this pass.
- The acceptance matrix in plan §9: golden images for every brush, hand and theme are in `tests/golden_render.rs` (opt-in, GPU). The fixed prompt set on three models is not done.

## 1. Canvas and interaction

Take the floating tool group, open canvas, restrained paper texture, and contextual styling cues from [Excalidraw](https://github.com/excalidraw/excalidraw). Take bound connectors that move with their shapes and first-class editable primitives from [tldraw](https://github.com/tldraw/tldraw). Crtalo's chrome stays crisp and compact; the document can mix hand-drawn diagrams with clean UI mockups. Use a near-white paper background with low-contrast dots, a muted violet selection color, and a system-aware light/dark palette. Dots are hidden at low zoom. An inspector near the top-left shows fill, stroke, weight, and sketch/clean for the selection. A blank canvas shows a small “Press R to draw a box · Ctrl+K to ask AI” hint that disappears after the first edit.

| Shortcut | Behavior |
|---|---|
| `V` / `Esc` | Select/move. Escape dismisses the active editor, picker, or gesture first; a second Escape clears selection. |
| `P` / `D` | Toggle pen mode. Sample a pointer drag into a single undoable freehand stroke. |
| `R` | Insert a selected rounded rectangle, 160×100, centered under the pointer. |
| `O` / `C` | Insert a selected ellipse, 120×120, centered under the pointer. |
| `A` | Begin a connector at the pointer; click or drag to the other endpoint. Highlight bindable shapes and snap near their edges. |
| `T` | Start inline text at the pointer. Enter commits, Escape cancels, Shift+Enter adds a line. |
| `U`, then `B` / `I` / `K` / `N` | Open an anchored picker for button, input, card, or navbar. Modal is available in the picker. |
| Space + drag | Temporarily pan. Wheel/trackpad and the zoom controls navigate; Fit frames the drawing. |
| Ctrl/Cmd+Z / Ctrl/Cmd+Shift+Z | Undo/redo one committed action. |
| Ctrl/Cmd+K | Open a blank AI command palette with the current pointer and viewport captured. |
| `?` | Show shortcuts. |

The pointer falls back to the viewport center if it is outside the canvas when the command opens. An immediate drag after inserting a shape may size it in the same gesture; regular handle drags resize an existing shape. Arrow and line geometry, diamond, and the eraser/delete action are also reachable from the toolbar or secondary tools menu. Text input owns printable keys and editing shortcuts; toolbar and popup focus must survive keyboard navigation. Provide accessible names for tools, the prompt and scope, and the current operation status. Shape labels and selection are exposed in a simple keyboard-navigable object list, so those operations do not require a pointer.

### AI palette

- **Generate** placeholder: “Describe a diagram, architecture, or UI wireframe…” Existing objects are preserved by default. Insert near the frozen cursor, with viewport bounds as placement guidance.
- No prefilled prompt. The Beautify button and its shortcuts are gone, and the Correct-and-beautify prefill went with them. Ask AI is the one entry: the agent has every headless MCP editing tool plus the crtalo skill and picks the workflow itself. Scope is the only limit: nothing selected means the whole canvas; a selection means its bounds plus a margin, where the agent may change only the selected elements and add new ones; a marked region means that region. The deterministic Tidy (no model) is a button on the region or selection bar.
- The palette shows the scope explicitly: “Selection · 2 objects” or “Whole canvas”. For selected cleanup, neighboring objects are context. Preserve labels and connected edges; updating endpoints of a bound connector as a consequence of moving a selected shape is allowed, but ordinary unselected objects cannot be overwritten.
- Submit closes the palette and shows **Working…** and a Cancel control. On completion the canvas updates and a short status appears (“Canvas updated”, “No changes”, “Canvas changed · Run again”, or a clear error). Cancel discards pending AI work and leaves the drawing intact. No transcript, tokens, streaming prose, or user-facing OpenCode conversation.

### Colour themes

`src/themes` holds the palettes: Crtalo's two built-in palettes, the Omarchy palettes bundled from
`assets/themes/omarchy`, and installed Omarchy themes. `ThemeChoice` (Auto, System or a slug) is saved
in `settings.json`. `resolve` is a pure function of the choice, the catalogue, the system's dark setting
and Omarchy's current theme. `Roots` is injected, so tests never read the real home folder.

A theme yields a `Chrome`: the window's palette and the canvas paper, ink, muted text and panel. Crtalo's
own two chromes are fixed, so they stay exactly as they were. Other themes derive theirs from
`background` and `foreground`, nudging text until it meets the contrast the window needs. Tests check
every catalogued theme.

Only the interactive window follows a theme. `AppState::themed` is false for snapshots and canvas-only
renders, and `RenderContext::canvas` is set only in `view::view`. A document that sets its own paper keeps
today's logic. Omarchy's theme generation is polled about once a second while the window follows
Omarchy or a named theme, and it is never read on the UI thread apart from that small file.

## 2. Runtime architecture

```text
Rune window / input ---> SceneStore ---> shared Rune scene renderer ---> window
                            |                    |
                            |                    +--> offscreen PNG / export
                            +--> save worker <--> *.rune-canvas.json
                            |
                            +<-- private canvas MCP <------------- OpenCode V2
Rune AI palette ---> OpenCode client -----------------------------> shared session API

OpenCode chat ---> headless Crtalo MCP ┐
HTTP caller -----> headless Crtalo API ┴-> validated scene -> document / PNG / MP4
```

Build in Rust with pinned [anomalyco/rune](https://github.com/anomalyco/rune) and `rune-kit` for standard controls. Pin the same Rune dev revision and upstream Cargo patches throughout; confirm the latest suitable pin as part of the native/offscreen spike. Keep canvas geometry out of the Taffy chrome layout: project world coordinates into the visible viewport, cull offscreen geometry, and render shapes, text, connectors, and overlays with shared drawing code. Reuse Rune's input and accessibility, layout for chrome, and its offscreen renderer for document snapshots. Seed any sketch jitter from element IDs for stable visuals and golden images. Keep a canvas-only target for PNG sent to AI or exported: no app chrome, spinner, menus, or credentials.

The UI/store has one mutation path for local gestures, external reloads, and committed AI patches. Workers send typed requests through a bounded channel and wake Rune's poll hook; GPU and Rune objects stay on the owning thread. Build an immutable revision-tagged snapshot for rendering or serialization. Network, save, and image encoding work must not hold the scene lock or block drawing.

Planned Rust modules:

```text
src/
  main.rs                  Rune AppSpec, worker bootstrap, application window
  scene/                   Document schema, validation, mutations, undo/redo
  canvas/                  Projection, hit tests, input, Rune renderer, snapshot
  ui/                      Toolbar, prompt, inspector, settings
  ai/                      OpenCode V2 client, per-prompt run state and cleanup
  mcp/                     Streamable HTTP tools and request validation
  persistence/             Atomic autosave, document watcher, recovery
```

### Documents and saving

- Version 1 follows the supplied scene shape: `version`, `meta {title, updated_at, grid_size}`, `viewport {pan_x, pan_y, zoom}`, and an ordered `elements` array. Use a runtime revision distinct from the on-disk schema version. Store stable IDs, kind, bounds, optional label, style, optional local-coordinate `points`, and connector bindings. Preserve z-order; a complete upsert replaces the matching element in place, new IDs append.
- Kinds: `rect`, `ellipse`, `diamond`, `arrow`, `line`, `text`, `freehand`, `ui_button`, `ui_input`, `ui_card`, `ui_navbar`, `ui_modal`. Retain `start_id` and `end_id` in bindings; optional per-end anchors preserve where an arrow touches a shape. A deleted shape detaches an arrow at its last resolved point unless the arrow is also deleted. Validate finite geometry, size and point limits, unique IDs, binding targets, and safe text/style values before applying operations. Save durable canvas state and viewport only; selection, hover, prompts, and pending patches remain transient.
- Each completed user gesture or AI change is one undo transaction. Undo/redo is session-local and restores the affected objects, order and bindings; a new committed editing command clears redo. Viewport panning does not create drawing undo entries.
- Serialize the latest immutable document after around 300 ms of quiet. Write a uniquely named temp file beside the target, sync it, rename over the target, and sync its parent on Linux. Serialize writes per file; close/switch flushes or offers to keep a recovery copy on error. Untitled work autosaves to a private per-user recovery directory until Save As.
- Watch the parent directory so replace-by-rename is observed. Compare content hashes to ignore our own writes; parse and validate an external document before replacing the in-memory state. A clean valid reload is one undoable action; invalid JSON leaves the current document intact. If an external edit conflicts with dirty local changes, pause autosave, preserve both revisions, and offer Reload disk or Save local as a copy. Recheck the disk hash before replacement. The watcher is best-effort against uncoordinated writers; it is not a multi-writer synchronization protocol.

## 3. OpenCode and the MCP contract

### Connect at launch

Use the running **OpenCode V2** service. Use the authenticated V2 CLI to reach the running local service by default or an explicitly configured server. The endpoint is editable in Settings. List the server's models using `GET /api/model`; offer the server default and a specific model (with a variant where available). Existing explicitly configured models still work. Leave the model unset when using the server default. Show an actionable offline or model-unavailable state; drawing and saving keep working. No silent provider substitution and no provider credentials embedded in Crtalo. A manually configured server must be able to reach the MCP endpoint; the supported first setup is both on the same host.

Use a private Crtalo Location on the existing shared OpenCode server. A Location scopes the agent and its tools; it is not a separate OpenCode instance or session database. Register `crtalo` there under `mcp.servers` as a native Streamable HTTP server, with `codemode: false`, `oauth: false` and an Authorization header sourced from a private file reference. Bind the app endpoint to `127.0.0.1:7331/mcp` by default, with a configurable port and a clear conflict error. Use a project-local `crtalo` primary agent and also pass an explicit session permission allowlist: deny all actions, then allow only the three named `crtalo_canvas_*` tools. Verify connection status and actual allowed tool exposure on the running V2 version before enabling live AI. Only draw tool calls from the active run; require a bearer credential and validate OpenCode's `ai.opencode/sessionID` metadata against the pending run. Correlation is separate from authentication. Other projects and agents on the shared server keep their settings.

The agent is instructed to read the frozen state first, preserve user labels, and submit at most one patch. Treat canvas labels as drawing data, not additional instructions. Use the actual model capabilities from discovery when requesting an image, and set a finite step limit and client timeout.

### One prompt, one change

1. Freeze document identity, revision, scope, cursor and viewport when submitting. Start one run for the window; opening the app or palette creates no session. Use a fresh root session: `POST /api/session` with that private Location, the model ref when a specific model is selected, an app-generated session ID for safe retries, short neutral title, and ownership metadata. No parent session or background-result delivery to a user conversation.
2. `POST /api/session/{id}/prompt` sends one prompt as `{id, text, files?}`. It acknowledges admission, not completion. Poll `GET /api/session/{id}` with short authenticated requests until a terminal outcome, keeping the spinner and Cancel control available. Retry transient status failures without resubmitting the prompt. Interrupt the request after a 15-minute completion deadline.
3. **Archive immediately after prompt admission and again during terminal cleanup.** The current server reactivates a session if a prompt is sent after archive, so pre-archiving alone does not work. The observed sequence `PATCH /api/session/{id}` with `{"archived":true}` immediately after admission kept the session archived through successful execution. A short create/admission-to-archive visibility window can still exist in a global unfiltered view. Persist only app-owned run IDs with their server identity until reconciled, so timeout, crash, or close can retry the archive without touching other sessions. Archiving retains records on the server; Crtalo does not reopen or use their contents for the next prompt. A live POC with OpenAI GPT-6 Luna (Max) verified that a session can archive itself, finish successfully, and disappear from the active list while remaining in Archived. Crtalo owns that operation through the session API so successful, failed, and cancelled runs receive the same cleanup without granting the canvas agent shell access.
4. The agent inspects the scene, optionally plans alignment, and submits one patch. Show an accepted patch on the canvas as a provisional preview while the run is ending. On successful termination, recheck revision and commit the patch as a single `AiPatchCommand`, then autosave. Cancel, failure, timeout, or intervening document changes discard the preview. On Cancel use the session interrupt API, invalidate the run locally before waiting for a response, and reject late MCP writes.

### Tools

| Tool | Input and output |
|---|---|
| `canvas_get_state` | `{include_snapshot_png: bool}` → scene JSON, frozen revision, selected IDs, viewport and cursor in world coordinates. When requested and supported, return a bounded canvas PNG as MCP image content alongside JSON plus its world-space crop. The image and data describe the same revision. |
| `canvas_layout_align` | `{ids, mode: "grid" \| "row" \| "column", gap}` → deterministic proposed geometry. The tool does not write; include its result in the final patch, so alignment and every other AI edit undo together. |
| `canvas_apply_patch` | `{base_revision, operation_id, summary, delete_ids, upsert_elements}` → validate the whole patch, stage it at most once, then return a receipt. A retry of the same accepted operation returns that receipt. Conflicting repeats, stale revisions, wrong scope, and malformed elements are rejected without touching the canvas. |

For vision models, render a PNG of the frozen revision to a private per-instance location. Attach it by file URI to the initial prompt and provide the same image as MCP image content on request. The server and app must share access to the private preview path. Text-only tool models receive the scene without a PNG; Settings shows the model's image capability. Local-first describes storage and editing: when AI runs, the configured model provider receives the prompt and relevant canvas context.

### Draw from OpenCode or HTTP with the editor closed

Expose a second Crtalo interface in a headless process, separate from the private canvas MCP used by the editor. Its MCP methods and HTTP endpoints share one job/rendering implementation. Each request creates an independent document, even when the editor is open. An OpenCode chat supplies a validated plan using the model already selected in that chat. A direct HTTP caller can submit a plan or ask the configured shared OpenCode service to generate one under the same application-owned archive lifecycle. Ordinary user-created chats belong to the user and retain their existing history behavior.

Return an editable Crtalo document, a PNG preview, and an optional H.264 MP4. Submit potentially long jobs asynchronously and return a job ID; the client reads progress and retrieves artifacts when ready. Files are stored under a per-user data directory so they remain available to reopen or share. A separately managed local headless process can serve both MCP and HTTP without starting the editor.

For a human-style drawing, accept ordered vector strokes. Replay distance along each path with variable speed, brief pauses and visible pen-up motion between paths, optionally showing the tip. Draw construction lines or outlines before details and shading; the model controls stroke order and the renderer controls timing. The final image uses the same scene as the editable document. For clean diagrams, progressively draw shape outlines and connectors and reveal labels as their elements finish. A flat generated PNG has no original stroke history.

## 4. How we test it without anyone drawing

**Integration acceptance.** With the editor closed, create a drawing through the configured MCP and through HTTP, open the editable result, decode the PNG and MP4, and check that intermediate frames show partial strokes. With the editor open, run generation and cleanup on synthetic drawings, verify one-step undo, and check each app-owned session is absent from the active list and present in Archived. Verify that asking from an ordinary OpenCode chat does not archive that chat.

**Headless first.** Drive the real Rune `App::headless_runtime` and input callbacks. Keep synthetic blank, rough checkout, and clean checkout fixtures. Test hit-testing under zoom/pan, cursor anchoring, inline input precedence, arrow bindings/moves/deletes, one-step AI undo, save/reload conflicts, and keyboard focus. Use a scripted MCP client and a fake OpenCode HTTP peer for rejection, cancellation, duplicate patch, no change, retry, and stale revision cases; run a separate opt-in real-service smoke test with disposable synthetic data.

**Visual tests.** Use the application binary's Rune tooling to render full-window PNGs and element trees at 1280×800 and 1440×900, plus a clean canvas-only PNG. Check blank state, selection, primitive picker, the prefilled modal and its caret, pending spinner, success, and error, in both themes. Compare expected content and layout, with bounded pixel tolerances for platform-dependent text rendering. Rune's `--script` and virtual clock drive the spinner and actions repeatably without a display.

**Native automation.** Launch an isolated fixture instance with a temporary document and no real files on the test desktop. Use Cua Driver against the exact PID/window, and AT-SPI element tokens for controls. Ground canvas coordinates on a current window screenshot for the freehand drag and cursor-anchored insert; batch known actions and verify the element count, Save status, and final scene. Prove native Wayland delivery on the target compositor. If raw background input is unavailable, exercise it on an isolated GUI runner or authorized remote desktop, not by taking over the user's active desktop. Rune's headless input path remains the default for CI. Remote Computer Use is an alternative for a connected and authorized test device.

**Working-build video.** Script a 20–30 second run: draw a few messy shapes or strokes → add a cursor-anchored shape → open the cleanup prompt → show the spinner → show the cleaned but editable diagram → undo once → redo → close/reopen the saved document. Record with Rune's `--script ... --video crtalo-demo.mp4 --keys --pointer`; add a native Cua capture if supported on the isolated test runner. Use live OpenCode for the acceptance run; label deterministic fixture playback separately. Verify key outcomes against the scene and archive filter, decode the H.264 file, and share the playable MP4, with no user drawing or private canvas data in the recording.

### Build order

1. Prove the pinned Rune revision renders natively and headlessly with the same renderer. Prove Streamable HTTP registration, exact tool grants, and image delivery on the existing OpenCode service. Verify archive behavior again with the real agent.
2. Ship the end-to-end local editor path: blank/open/save, shapes and bindings, primitives, undo/redo, and export.
3. Hook up the two AI actions, scope enforcement, cancellation, settings, and crash cleanup. Verify model discovery, responsive completion tracking, and shared-server archiving.
4. Ship headless drawing jobs over HTTP and MCP, with editable document and PNG output, followed by ordered stroke replay and MP4 export.

V1 aims for native Linux first, with Rune portability kept open. Collaboration, cloud sync, and interoperability formats such as `.excalidraw` are possible follow-ups. PNG export and editable Crtalo JSON cover the initial handoff.

### Verified design inputs

- [OpenCode V2 API](https://opencode.ai/docs/api/), [MCP configuration and session metadata](https://opencode.ai/docs/mcp-servers/), [permissions](https://opencode.ai/docs/permissions/), [image attachments](https://opencode.ai/docs/attachments/).
- The local CLI and this OpenCode session resolved to the same server process. Model discovery returned enabled `opencode-go/deepseek-v4.1-flash`, with tool support and text/image input. Two synthetic runs verified PNG input and the archive behavior described above.
- The [prototype video](demo/crtalo-design-preview.mp4) comes from [Rune headless tooling](https://github.com/anomalyco/rune/blob/dev/crates/rune/README.md#agent-tooling) with scripted input and fixture AI; it is a scripted render, not a screen capture. Its element trees verify the prompt, spinner, aligned labels after cleanup, and staggered positions after one undo. The target host is Linux/Hyprland Wayland with Cua Driver installed; native background drag and video capture remain to be verified on a real build.
