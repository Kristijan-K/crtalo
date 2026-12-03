# OpenDraw

OpenDraw is a local-first, GPU-rendered diagram and wireframe editor built with [Rune](https://github.com/anomalyco/rune). Draw on the canvas or ask the existing OpenCode service to generate or beautify a drawing. AI results remain editable shapes, not a flattened image.

**Status:** early Linux development build. See [Current limitations](#current-limitations) before using it for important work.

![OpenDraw running with an AI-generated checkout diagram](demo/live-app.png)

[Watch live generation and editing (80s)](demo/opendraw-live.mp4) · [Watch live AI cleanup (85s)](demo/opendraw-editing-live.mp4) · [Original design](DESIGN.md) · [Earlier fixture prototype](demo/opendraw-design-preview.mp4)

The two live recordings were captured from the actual development application on an isolated X11 desktop. Cua Driver sent real input; the diagrams and cleanup came from OpenCode Go / DeepSeek, not prerecorded fixtures. The first shows the safety-updated build, with an idle interval trimmed; the cleanup recording was made before those fixes. The original fixture prototype is separate and explicitly labelled.

## Build and run

Requires Linux, Rust 1.98.1 or later, a Vulkan- or OpenGL-capable graphics stack, and a working X11 or Wayland desktop. Open/Save dialogs use the XDG desktop portal. AI also needs the OpenCode V2 CLI and a running, authenticated OpenCode service.

```bash
cargo build --locked
./target/debug/opendraw
# Or open an existing document:
./target/debug/opendraw --file /absolute/path/to/drawing.rune-canvas.json
```

Without a file argument, OpenDraw starts with a blank, unsaved drawing. **Save** (Ctrl+S) creates an editable document in your Pictures/OpenDraw folder, named with the local date and an index, such as `2026-12-03-1.rune-canvas.json`. Once saved, changes autosave to that file. **Save as** chooses a name and location; **New** starts another blank drawing; **Open** loads an existing one; **PNG** separately exports the current 1200×800 canvas view. New and Open ask what to do with an unsaved drawing. To avoid silently replacing unrelated files, Save As and PNG export require a new path. Autosave uses a debounced atomic replacement and pauses if it detects an external conflict. When a saved drawing's close-time save fails, OpenDraw attempts to write a separate recovery copy in `~/.local/share/opendraw/recovery/`.

An untitled drawing is never written to disk automatically. **Save it before closing**: the current Rune close hook cannot prompt or prevent the window from closing, so an unsaved drawing is lost on close. Older recovery documents are not deleted or opened automatically; use Open to access one if needed.

## Draw

| Shortcut | Action |
|---|---|
| `R` | Insert a rectangle at the pointer; use the viewport center if the pointer has not entered. |
| `O` / `C` | Insert an ellipse. |
| `D` / `P` | Freehand pen; drag on the canvas. |
| `A` | Drag an arrow; endpoints near shapes bind to them. |
| `T` | Add text. Double-click an element to edit its label. |
| `U`, then `B` / `I` / `K` / `N` | Insert a button, input, card, or navbar. |
| `V` / `Esc` | Select; Escape clears selection or closes the active modal. |
| Shift + click | Add/remove a shape from the selection. |
| `Delete` | Delete the selection; bound arrows detach at their last visible positions. |
| Ctrl/Cmd+`Z` / Ctrl/Cmd+Shift+`Z` | Undo / redo. One AI patch is one undo step. |
| Ctrl/Cmd+`N` / Ctrl/Cmd+`O` | New / Open. |
| Ctrl/Cmd+`S` / Ctrl/Cmd+Shift+`S` | Save / Save as. |
| Ctrl/Cmd+`K` | Generate from a prompt near the pointer. |
| Ctrl/Cmd+Enter / Shift+`C` | Beautify the selected elements, or the whole canvas when nothing is selected. |
| `?` | Show shortcuts. |

Drag a selection to move it; drag its bottom-right handle to resize. Scroll to pan; Ctrl+scroll zooms at the pointer. The canvas follows the system light/dark appearance.

### Drawing tablets on Linux

Rune's native Wayland backend does not yet receive tablet-pen events. If a drawing tablet is connected at launch and XWayland is available, OpenDraw automatically uses XWayland so the stylus can select tools and draw. Connect the tablet before starting OpenDraw, or restart the app after plugging it in. If the tablet is not detected, start with `OPENDRAW_BACKEND=x11 ./target/debug/opendraw` to request the same compatibility mode. Set `OPENDRAW_BACKEND=wayland` to keep native Wayland, or `OPENDRAW_BACKEND=auto` for the default. If XWayland is unavailable, OpenDraw continues in native Wayland and the stylus may not work.

This mode treats the stylus as a pointer: pressure, tilt, and eraser support are not yet available. Fractional scaling and other XWayland behavior may differ from native Wayland.

## AI and privacy

OpenDraw uses the already-running OpenCode V2 service and defaults to **OpenCode Go / DeepSeek V4.1 Flash** (`opencode-go/deepseek-v4.1-flash`). Use the gear button to configure another model or server; leave the server blank for the existing local service. A model must support tools and image input. Port `7331` is used for the local MCP server; change `mcp_port` in `~/.config/opendraw/settings.json` and restart the app if it is occupied.

A prompt creates a fresh root OpenCode session with only the three OpenDraw canvas tools allowed. The app renders a real Rune canvas PNG, supplies it and the scene to the model, shows a spinner rather than a chat, and commits one validated patch when the session succeeds. It archives the session after submission and again at completion. Archiving hides it from active session lists but retains it in OpenCode. Your prompt and relevant canvas content are sent to the configured model provider when AI is used; local drawing and saving work without AI.

OpenDraw invokes the OpenCode CLI with the prompt in a command-line argument, which other local users may be able to inspect on a shared machine. Starting a canvas gesture cancels an active AI request to keep that gesture and the AI patch from colliding.

## Tests and headless rendering

```bash
cargo test --locked
./target/debug/opendraw --smoke-ai   # opt-in: calls the real configured model
./target/debug/opendraw --headless-document /absolute/path/to/drawing.rune-canvas.json \
  --snap /tmp/opendraw.png --theme light --size 1200x800 --scale 1 --frames 1
```

The test suite covers the scene patch boundary, one-step undo, connector detachment, persistence conflicts and recovery, and Rune input routing. The live smoke test creates and archives a disposable synthetic session and may incur model-provider usage.

## Current limitations

- This is an early development build, not a packaged desktop release. Linux is the tested platform.
- UI primitives are editable labelled shapes rather than a full component library. Sketch roughness is saved in the format but is not yet rendered; there is no Excalidraw import.
- PNG export captures the current viewport at a fixed size, rather than automatically fitting the drawing.
- The headless PNG and AI-preview renderer currently use Rune's default appearance, which may differ from the window's current light/dark theme.
- Arrow creation currently uses a drag; a click-click connector workflow and space-drag panning remain future work.
- External-change detection is best effort rather than multi-writer synchronization. Autosave replaces a symlink rather than following it; open the real file directly. If both saving and close-time recovery fail, the current Rune close hook cannot keep the window open; the failure is written to standard error.
- Local editing, autosave, native pointer interaction, and a live AI generation flow have been exercised; the complete planned acceptance matrix in [DESIGN.md](DESIGN.md) is not yet finished.
