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

Without a file argument, OpenDraw starts with a blank, unsaved drawing. **Save** (Ctrl+S) creates an editable document in your Pictures/OpenDraw folder, named with the local date and an index, such as `2026-12-03-1.rune-canvas.json`. Once saved, changes autosave to that file. **Save as** chooses a name and location; **New** starts another blank drawing; **Open** loads an existing one. **PNG** exports the visible content bounds with padding at 2×, in the window's current light or dark theme, without the dot grid. Large exports are reduced to a maximum of 8,000 pixels per side; an empty drawing cannot be exported. New and Open ask what to do with an unsaved drawing. To avoid silently replacing unrelated files, Save As and PNG export require a new path. Autosave uses a debounced atomic replacement and pauses if it detects an external conflict. When a saved drawing's close-time save fails, OpenDraw attempts to write a separate recovery copy in `~/.local/share/opendraw/recovery/`.

Images belong in a folder beside the drawing: `name.rune-canvas.json` uses `name.assets/`, with files named by their SHA-256 content hash. Move or copy the folder with the JSON file. Untitled drawings keep images in a private session folder; first Save and Save As copy the required images before writing the document. Saving pauses if a referenced image is missing, including for recovery copies. Missing or broken images appear as placeholders in the canvas. The storage accepts PNG, JPEG, WebP and SVG with size and pixel limits.

Version 1 drawings still open; they upgrade to version 2 on the first edit. Explicit colours are preserved in both themes, while `auto` ink follows the paper. New pen strokes record their points and elapsed milliseconds; pressure is not invented when the input device does not supply it.

An untitled drawing is never written to disk as a document. While it has changes, OpenDraw copies it to a private recovery folder, `~/.local/share/opendraw/recovery/`, every 30 seconds and on close. On the next start with no file, a banner offers to recover the newest copy left by a window that is no longer running (the check uses `/proc`, so it works on Linux). **Recover** loads it as an untitled drawing; **Discard** moves it to `recovery/trash/`, which is deleted after seven days. Saving the drawing removes its copy. Older `recovered-*` copies from failed close-time saves are not opened automatically; use Open to access one if needed.

**Named versions.** Ctrl+Alt+S saves a named version of a saved drawing, "Version 3, 10:42" by default, into `<name>.history/` beside it. File > History lists the versions, newest first. **Preview** shows one read-only until you close it; **Restore** makes its content the drawing in one undo step, after first saving the current content as an automatic "Before restore" version (file names end in `-auto`). Rename changes a version's name. At most 200 versions are kept; the oldest automatic ones go first.

**Presenting.** F5 or File > Present shows each frame as a slide, in drawing order (reorder frames in the Layers panel), fitted to the window. Arrow keys, space or a click go to the next slide, Left or Backspace to the previous; R replays the current slide; Q still gives the laser pointer; Esc leaves and the drawing's own view is unchanged. A drawing without frames presents as one slide.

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
| Shift+`1` / Shift+`2` | Fit all content / fit the selection. |
| Ctrl/Cmd+`0` | Zoom to 100%, keeping the viewport centre fixed. |
| Ctrl/Cmd+`K` | Generate from a prompt near the pointer. |
| Ctrl/Cmd+Enter / Shift+`C` | Beautify the selected elements, or the whole canvas when nothing is selected. |
| `?` | Show shortcuts. |

Drag a selection to move it; drag its bottom-right handle to resize. Scroll to pan; Ctrl+scroll zooms at the pointer, while the zoom buttons use the viewport centre. Paper follows the system light/dark appearance unless the document specifies a paper colour. The document renderer also supports wrapped and aligned text, dashed and rotated shapes, connector routes and heads, sticky notes, frames, tables, syntax-coloured code cards and cropped images; not all of these have editor insertion controls yet.

### Drawing tablets on Linux

Rune's native Wayland backend does not yet receive tablet-pen events. If a drawing tablet is connected at launch and XWayland is available, OpenDraw automatically uses XWayland so the stylus can select tools and draw. Connect the tablet before starting OpenDraw, or restart the app after plugging it in. If the tablet is not detected, start with `OPENDRAW_BACKEND=x11 ./target/debug/opendraw` to request the same compatibility mode. Set `OPENDRAW_BACKEND=wayland` to keep native Wayland, or `OPENDRAW_BACKEND=auto` for the default. If XWayland is unavailable, OpenDraw continues in native Wayland and the stylus may not work.

This mode treats the stylus as a pointer: pressure, tilt, and eraser support are not yet available. Fractional scaling and other XWayland behavior may differ from native Wayland.

## Mark up a screenshot

`opendraw annotate FILE.png` opens a new untitled drawing with the picture at 100% (fitted when it is larger than the window), selected, with the image toolbar above it. `opendraw annotate -` reads the PNG (or JPEG or WebP) from stdin, up to 32 MB.

With the picture selected, the toolbar offers: **Crop** (drag a rectangle, then Enter applies it, Escape cancels), **Redact** (each drag adds a solid block that export destroys), **Trace** (35% opacity and locked, so you can draw over it; again restores it), **Steps** (click to drop numbered markers that continue from the highest existing number), **Callout** (drag from the point to where the note goes; the note is typed into a box), **Spotlight** (dims everything outside a dragged rectangle), **Lock**, **Reset** (removes the crop, redactions and spotlight) and **Renumber** (numbers the steps 1, 2, 3... in drawing order). Marks drawn over a picture belong to it: they move, scale and delete with it.

**Ctrl+Shift+C** copies the selection (or the whole drawing when nothing is selected) to the clipboard as a PNG.

On Omarchy, bind a screenshot region straight into the editor:

```bash
grim -g "$(slurp)" - | opendraw annotate -
```

## AI and privacy

OpenDraw connects to the existing shared OpenCode V2 service through the `opencode` CLI; it does not start a dedicated OpenCode daemon or need model-provider credentials. Leave the server blank for the local service. The gear button discovers enabled tool-capable chat models; choose **Default** to use the server default, select a discovered model, or enter `provider/model#variant`. Existing explicit model settings are preserved. Use Refresh after changing the server. OpenDraw does not substitute a different model: if the server default lacks tools, select a tool-capable model in Settings. Text-only tool models are supported; vision models additionally receive the frozen canvas PNG. A configured server must be able to reach the private per-window MCP listener and the preview file on the same host. Port `7331` is used by that listener; change `mcp_port` in `~/.config/opendraw/settings.json` and restart the app if occupied.

Each prompt creates a fresh root OpenCode session with only the three OpenDraw canvas tools allowed. The app supplies the frozen scene, shows a provisional patch and commits it as one undoable change only when the session succeeds and its revision is still current. The app archives the session **after prompt admission** (which can unarchive a session), and again on success, failure, or cancellation. Archiving hides it from active session lists but retains it in OpenCode. App-owned pending IDs are kept for crash recovery. OpenDraw polls short authenticated OpenCode CLI requests for progress, supports cancel, and interrupts after 15 minutes instead of relying on a single long CLI wait. The prompt and relevant canvas content are sent to the configured model provider when AI is used; local drawing and saving work without AI.

OpenDraw invokes the OpenCode CLI with request data in command-line arguments, which other local users may be able to inspect on a shared machine. Starting a canvas gesture cancels an active AI request to keep that gesture and the AI patch from colliding.

## Headless service and MCP

A separate local service handles independent drawings while the editor is closed or open. It never mutates the editor's live document. Its MCP tool accepts a structured plan **from the current chat's model** and makes no additional model call. HTTP also accepts a prompt-only job, which uses the OpenDraw OpenCode settings, isolated session and archive lifecycle described above. A tool-capable configured model is required for prompt jobs. OpenDraw never archives the user's ordinary chat session.

The service needs a Rune-compatible headless GPU/graphics stack. MP4 additionally needs `ffmpeg` with `libx264` on PATH. It binds **only** `127.0.0.1`; every route requires a bearer token. Create a long random token readable only by the user, and keep it outside version control:

```bash
mkdir -p "$HOME/.config/opendraw"
(umask 077; set -C; openssl rand -hex 32 > "$HOME/.config/opendraw/service-token")
./target/debug/opendraw --serve --port 7332 \
  --token-file "$HOME/.config/opendraw/service-token"
```

This runs in the foreground; manage it with your preferred user service manager. `--port` defaults to `7332`; `--data-dir` overrides the default `$XDG_DATA_HOME/opendraw/jobs` (or `~/.local/share/opendraw/jobs`). Files and job directories are private to the user. Run only one service per port and data directory. Jobs persist until manually removed; this service does not delete them. On restart, jobs whose original service process is no longer running are marked interrupted. The service accepts at most four concurrent jobs. Do not expose it through a network proxy or share the token. It rejects browser Origin requests.

To connect the service to OpenCode, merge this fragment into the desired OpenCode V2 configuration (replace `/home/YOU` with the actual absolute home path):

```jsonc
{
  "$schema": "https://opencode.ai/config.json",
  "mcp": { "servers": { "opendraw-headless": {
    "type": "remote",
    "url": "http://127.0.0.1:7332/mcp",
    "oauth": false,
    "codemode": false,
    "protocol": "legacy",
    "headers": { "Authorization": "Bearer {file:/home/YOU/.config/opendraw/service-token}" }
  } } }
}
```

Then check `opencode mcp list`. An example chat request: “Use OpenDraw to create an editable three-box checkout diagram, and make a short drawing replay video. Return the document and preview.” The current model calls `opendraw-headless_create_drawing` with a structured plan, then `opendraw-headless_get_drawing` until it completes. `include_preview: true` returns a PNG image in the MCP result when it is at most 2 MB. The result also contains authenticated relative artifact URLs and absolute local paths. The returned document can be opened in OpenDraw.

### HTTP job example

```bash
TOKEN="$(cat "$HOME/.config/opendraw/service-token")"
curl -sS -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
  http://127.0.0.1:7332/v1/jobs -d '{
    "plan": {"title":"Checkout", "elements":[
      {"id":"browser","kind":"rect","x":100,"y":160,"w":220,"h":90,"label":"Browser"},
      {"id":"stroke","kind":"freehand","x":360,"y":205,"w":200,"h":30,
       "points":[[0,0],[70,8],[140,4],[200,30]],
       "style":{"stroke":"#5541bf","fill":"transparent","stroke_width":3}}
    ]},
    "video":{"duration_seconds":8,"show_tip":true}
  }'
# Read the returned id, then:
curl -sS -H "Authorization: Bearer $TOKEN" http://127.0.0.1:7332/v1/jobs/JOB_ID
# Use the returned document, png, or mp4 URL with the same Authorization header.
```

Alternatively send `{"prompt":"Draw a checkout flow"}` in place of `plan`; this makes a separate OpenCode request and can incur model usage. Send exactly one of `plan` or `prompt`. The MCP interface intentionally accepts plans only. A plan uses a 1200×800 canvas and an ordered array of editable elements. Each element needs `id`, `kind`, `x`, `y`, `w`, `h`; paths (`freehand`, `line`, `arrow`) need at least two `points` relative to `x,y`. Optional `label`, `style` and connector `bindings` use the same fields as the saved document. Coordinates outside the viewport are not automatically fitted. The MCP tool's schema includes the complete allowed kinds and fields.

`POST /v1/jobs` returns HTTP 202 and an ID. `GET /v1/jobs/{id}` reports `queued`, `running`, `succeeded` or `failed`, stage, error, and any ready artifact paths. `GET /v1/jobs/{id}/files/{name}` serves only the listed document, PNG and optional MP4. Rendering is asynchronous; an MP4 may take much longer than the initial preview. Freehand paths replay in input order with length-based changing speed, pauses and pen lifts; the optional tip moves between paths. Clean shapes reveal as outlines then their final filled/labelled editable shapes. The final frame is the same scene as the PNG, not a reconstruction from a flattened image.

## Tests and headless rendering

```bash
cargo test --locked
cargo build --locked && python3 tests/headless_service.py  # opt-in: GPU and ffmpeg
./target/debug/opendraw --smoke-ai   # opt-in: calls the real configured model
./target/debug/opendraw --headless-document /absolute/path/to/drawing.rune-canvas.json \
  --snap /tmp/opendraw.png --theme light --size 1200x800 --scale 1 --frames 1
```

For canvas-only headless renders, add `--canvas-only` and optionally:

| Flag | Effect |
|---|---|
| `--view X,Y,W,H` | Fit the given world-coordinate rectangle into `--size`. |
| `--fit [PADDING]` | Fit visible content, optionally adding padding in world units. |
| `--paper '#rrggbb'` / `--paper none` | Override the paper colour / render a transparent background. |
| `--plain` | Omit the dot grid. |
| `--grid-overlay` | Draw a labelled world-coordinate grid over the content. |
| `--only ID,ID` | Draw only the named elements; `--fit` fits those elements. |
| `--replay` | Render the existing progressive replay; `--replay-duration` and `--replay-tip` configure it. |

Pass `--theme light` or `--theme dark` explicitly for predictable results. Without the new framing flags, rendering retains the document viewport. `--until` is reserved for the upcoming replay work and is not implemented here.

The test suite covers rendering and shared geometry, assets and save ordering, headless flags, editor zoom and pen recording, the scene patch boundary, one-step undo, persistence conflicts and recovery, and Rune input routing. The live smoke test creates and archives a disposable synthetic session and may incur model-provider usage.

## Current limitations

- This is an early development build, not a packaged desktop release. Linux is the tested platform.
- UI primitives are editable labelled shapes rather than a full component library. Sketch roughness is saved in the format but is not yet rendered; there is no Excalidraw import.
- AI previews still use a fixed 1200×800 view and Rune's default appearance, which may differ from the window. Replay uses simple geometric outlines and is not handwriting synthesis.
- Arrow creation currently uses a drag; a click-click connector workflow and space-drag panning remain future work.
- External-change detection is best effort rather than multi-writer synchronization. Autosave replaces a symlink rather than following it; open the real file directly. If both saving and close-time recovery fail, the current Rune close hook cannot keep the window open; the failure is written to standard error.
- Local editing, autosave, native pointer interaction, and a live AI generation flow have been exercised; the complete planned acceptance matrix in [DESIGN.md](DESIGN.md) is not yet finished.
