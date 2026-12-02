# OpenDraw

OpenDraw is a proposed native, local-first canvas for diagrams and UI wireframes. Draw with the mouse or keyboard. Ask AI to generate a diagram or clean up a sketch, then keep editing the result as ordinary shapes.

**Project status:** design. The editor, document persistence, and live AI integration are specified below and in [DESIGN.md](DESIGN.md).

## What it looks like

![OpenDraw design prototype showing a cleaned-up checkout diagram](demo/checkout.png)

[Watch the Rune headless prototype (MP4)](demo/opendraw-design-preview.mp4). It shows a cursor-anchored insert, the cleanup prompt, the spinner, a fixture-driven cleanup, and a single undo. The production editor and live AI canvas integration are still design work.

```text
+-------------------------------------------------------------------------------+
| OpenDraw / Checkout flow    [Select Box Oval Arrow Pen Text UI]   [AI] [Gear]  |
| Saved locally                V      R   O    A     D   T    U                  |
|                                                                               |
|    .   .   .   .   .   .   .   .   .   .   .   .   .   .   .   .   .   .      |
|                                                                               |
|       +-----------+        +----------------+        +-----------+            |
|       |  Browser  |------->|  Checkout API  |------->| Payments  |            |
|       +-----------+        +----------------+        +-----------+            |
|                                                                               |
|                  +-------------------------------------------+                |
|                  | Correct and beautify                      |                |
|                  | Scope: 2 selected objects                 |                |
|                  | Align boxes to a clean grid...            |                |
|                  | Additional details: _                     |                |
|                  | [Esc Cancel]                   [Enter Run] |                |
|                  +-------------------------------------------+                |
|                                                                               |
| [-] 100% [+] [Fit]   [Undo] [Redo]                (o) Working... [Cancel] [?]  |
+-------------------------------------------------------------------------------+
```

The prompt palette closes on submit. The diagram stays visible with a spinner and Cancel; there is no chat panel.

## First release

- A pan-and-zoom canvas, a floating toolbar, and a compact inspector that appears when objects are selected. Excalidraw-inspired paper and soft shape colors; optional crisp or sketched strokes, light and dark.
- Cursor-anchored shapes and inline text, freehand pen, bound arrows, multi-select, movement, resize, deletion, and undo/redo.
- Editable button, input, card, navbar, and modal primitives for wireframes.
- **Ctrl/Cmd+K** to generate; **Ctrl/Cmd+Enter** or **Shift+C** to beautify the selection or whole canvas.
- A configurable AI model and server. Defaults to **OpenCode Go · DeepSeek V4.1 Flash** (`opencode-go/deepseek-v4.1-flash`) on the existing local OpenCode server.
- One fresh OpenCode session and one undoable canvas change per AI prompt. Sessions are archived automatically.
- Human-readable `*.rune-canvas.json` documents, atomic autosave, external-edit reload, and PNG export.
- Headless Rune PNGs, element trees, and a scripted demo recording. A separate native smoke pass checks keyboard and pointer delivery on Linux.

See [DESIGN.md](DESIGN.md) for the architecture, API contracts, and acceptance tests.
