# OpenDraw tutorial catalog

This is the human-readable index of the tutorial cards. The machine-readable source is
[`src/tutorials.rs`](../src/tutorials.rs); both are grouped by the same categories, in the same
order, with the same ids.

Each card has a stable id for lookup, a one-sentence summary, an exact shortcut (or an em dash when
there is none), a visual icon key, three to six precise steps, searchable keywords, and an optional
verified demo. The card browser can search titles, summaries, shortcuts, keywords and categories with
`tutorials::search(query)`, or look up a topic with `tutorials::find(id)`.

## First-run path

Read these in order for a quick start:

1. [Your first five minutes](#your-first-five-minutes)
2. [Open, save, and start fresh](#open-save-and-start-fresh)
3. [Draw with pen, brushes, and four hands](#draw-with-pen-brushes-and-four-hands)
4. [Export PNG, SVG, or PDF](#export-png-svg-or-pdf)

## Categories

| Category | Cards |
|---|---:|
| First steps | 3 |
| Drawing & ink | 6 |
| Shapes & connectors | 5 |
| Select & arrange | 4 |
| Insert & structure | 7 |
| Paste & import | 4 |
| Images & annotation | 7 |
| AI & regions | 6 |
| Replay & presentation | 3 |
| Export | 3 |
| Files & recovery | 4 |
| Chats & service | 6 |
| Stamps & reuse | 1 |

## First steps

### Your first five minutes

**ID** `first-five-minutes` · **Shortcut** `?` · **Icon** `hand`

Start a blank drawing, make a mark, move around it, undo, and find every shortcut.

1. Launch `opendraw` for a blank unsaved drawing, or `opendraw --file PATH` to open one.
2. Press D or P for the Pen, then drag on the canvas to draw ink; pick a brush and hand in the style panel.
3. Hold Space and drag to pan with any tool; scroll to pan and Ctrl+scroll to zoom at the pointer.
4. Press Ctrl+Z to undo; every edit, including an AI run, is one undo step.
5. Press ? to see all shortcuts, and Ctrl+S to save; use Ctrl+O to reopen a drawing.
6. Press F5 to present the drawing, or choose File > Replay drawing to watch it being drawn.

**Keywords:** start, new, first run, onboarding, tour, shortcuts, help, undo, pan, zoom

**Demo:** [demo/opendraw-tour.mp4](../demo/opendraw-tour.mp4)

### Open, save, and start fresh

**ID** `open-save-start` · **Shortcut** `Ctrl+O / Ctrl+S` · **Icon** `save`

Use OpenDraw's file dialog to open recent drawings, save, and keep images with the drawing.

1. Press Ctrl+N for a new drawing, Ctrl+O for Open…, Ctrl+S to save, or Ctrl+Shift+S for Save as….
2. In Open, recent drawings appear as preview cards above the folder list; type to filter, then double-click a drawing or press Enter.
3. Move through folders with ↑/↓, Enter, Alt+↑ and Alt+←, and press Ctrl+L to type a path.
4. In Save As, choose a folder, type a free name, or make a New folder; a taken name is refused.
5. Tick Single file to embed images in the drawing, or use File > Save as single file….
6. Save As and every export need a new path, so they never replace an unrelated file.

**Keywords:** file, open, save, save as, recent, new, dialog, folder, Ctrl+S

### Follow Omarchy or choose a theme

**ID** `themes` · **Shortcut** — · **Icon** `theme`

Switch the window theme without changing how drawings and exports look.

1. Open Settings with the gear beside AI.
2. Under Theme, choose Auto to follow Omarchy when it is installed, otherwise the system light or dark setting.
3. Choose System light/dark to ignore Omarchy, or pick any named OpenDraw or installed Omarchy theme.
4. Picking a row applies it at once and saves the choice; a new installed theme appears when Settings is reopened.
5. Only the window follows the theme: drawings, exports and headless renders keep their explicit light or dark setting.

**Keywords:** theme, dark, light, omarchy, system, appearance, colours, settings

## Drawing & ink

### Draw with pen, brushes, and four hands

**ID** `pen-brushes-hands` · **Shortcut** `D / P` · **Icon** `pen`

Use the pen with pencil, ink, brush or marker and a clean, careful, sketch or loose hand.

1. Press D or P to select the Pen; M selects the Highlighter.
2. In the style panel, choose a BRUSH: Pencil, Ink, Brush or Marker.
3. Choose a HAND: Clean, Careful, Sketch or Loose. Mine draws with your own calibrated hand.
4. Drag to draw; each pen stroke records its points and timing, and replay redraws them in order.
5. Set WIDTH and OPACITY for new and selected strokes; OpenDraw does not invent pressure when the device gives none.

**Keywords:** pen, ink, brush, pencil, marker, hand, clean, careful, sketch, loose, draw, stroke

### Highlight over a drawing

**ID** `highlighter` · **Shortcut** `M` · **Icon** `highlighter`

Lay a translucent highlighter band over existing content without covering it permanently.

1. Press M, or choose the Highlighter in the toolbar.
2. Drag across the content you want to mark; the band uses the current stroke colour and width.
3. Adjust WIDTH and OPACITY in the style panel before drawing, or with the stroke selected afterwards.
4. Use the Eraser (E) to remove a highlighter stroke, or press Ctrl+Z right away.

**Keywords:** highlighter, highlight, marker, yellow, band, translucent

### Erase ink and pick a colour

**ID** `eraser-eyedropper` · **Shortcut** `E / Y` · **Icon** `eraser`

Remove strokes with the eraser and sample an existing colour with the eyedropper.

1. Press E for the Eraser and drag over pen strokes to remove them.
2. To remove whole elements instead, select them and press Delete or Backspace.
3. Press Y for the Eyedropper, then click an element to take its stroke colour.
4. The sampled colour becomes the current stroke; the recent colours row keeps it for reuse.
5. With a tablet, the pen's eraser end erases while it is down, even when another tool is selected.

**Keywords:** eraser, erase, delete, eyedropper, pick, sample, colour, color

### Set stroke, fill, width, and opacity

**ID** `style-panel` · **Shortcut** — · **Icon** `style`

Control the look of new and selected elements from the style panel, including palettes and a hex field.

1. Select nothing to change the defaults for new elements, or select elements to restyle them.
2. Use STROKE and FILL swatches, the palette, the recent row, or type a hex value.
3. Set WIDTH and OPACITY; for shapes choose a FILL STYLE: None, Solid, Hatch or Marker.
4. Open More for DASH, ROUTE, arrow ends, corner radius, text colour and paper colour.
5. Use Ctrl+Alt+C to copy a style and Ctrl+Alt+V to paste it onto other elements.

**Keywords:** style, stroke, fill, width, opacity, dash, palette, hex, colour, color, recent

### Calibrate your own handwriting

**ID** `hand-calibration` · **Shortcut** — · **Icon** `hand-mine`

Measure your natural hand from six strokes, then draw with the Mine hand.

1. Open Settings with the gear beside AI.
2. Choose Teach OpenDraw your hand….
3. Draw the six sample strokes the calibration asks for.
4. Save the profile; OpenDraw stores it in `~/.config/opendraw/hand.json`.
5. In the style panel's HAND row, choose Mine to draw new strokes with your measured hand.

**Keywords:** hand, mine, calibrate, calibration, handwriting, settings, six strokes

### Use a stylus, pressure, and tilt

**ID** `stylus-pressure` · **Shortcut** — · **Icon** `stylus`

Connect a tablet before launch and opt in to XInput2 pressure, tilt, and the eraser end.

1. Connect the tablet before starting OpenDraw; when a tablet is present and XWayland is available, it uses XWayland so the stylus works as a pointer.
2. Start with `OPENDRAW_PRESSURE=1` to read pressure, tilt and the eraser end from XInput2.
3. Pressure changes stroke width, and tilt widens Pencil and Brush strokes as the pen leans.
4. The eraser end is recognised by its device name containing "eraser" and erases while it is down.
5. These tablet paths need XWayland or X11 and have not been tested on hardware, so check them on your device.

**Keywords:** tablet, stylus, pen, pressure, tilt, eraser, xwayland, xinput, OPENDRAW_PRESSURE

## Shapes & connectors

### Add shapes, text, notes, and frames

**ID** `insert-shapes` · **Shortcut** `R / O or C / G / T / S / F` · **Icon** `rect`

Place the common drawing elements at the pointer or drag their size with single-key tools.

1. Press R for a rectangle, O or C for an ellipse, G for a diamond, T for text, S for a sticky note, or F for a frame.
2. A single key places the element at the pointer; with a shape or frame tool you can also drag to set its size.
3. Double-click an element to edit its label, or press Ctrl+E for a source-backed element.
4. Change the current style before inserting, or restyle the selection afterwards.
5. Hold Space and drag to pan without changing tools, and press Esc to return to Select.

**Keywords:** shape, rectangle, ellipse, diamond, text, sticky, note, frame, insert, tool

### Draw lines and arrows that bind

**ID** `connectors-bind` · **Shortcut** `A / L` · **Icon** `arrow`

Draw a connector that stays attached to the shapes or table row it points at.

1. Press A for the Arrow or L for the Line.
2. Drag from the start to the end, or click the start and then click the end.
3. Before the second click, the shapes the end can bind to are outlined; Esc cancels the connector.
4. A bound end follows its shape when the shape moves, and an arrow can bind to one row of a table or ERD table.
5. Select the connector and open More in the style panel for ROUTE and arrow-end shapes.

**Keywords:** arrow, line, connector, bind, binding, route, elbow, start, end, attach

### Set connector ends and cardinalities

**ID** `connector-ends` · **Shortcut** — · **Icon** `connector`

Give each connector end a plain arrow, no end, or one of four ERD cardinality marks.

1. Select a line or arrow and open More in the style panel.
2. Set ARROW START and ARROW END to None or an arrowhead as needed.
3. For ERD relationships, choose 0..1 (circle and bar), 1 (two bars), 0..* (circle and crow's foot) or 1..* (bar and crow's foot).
4. The older one and many styles keep their previous appearance.
5. Drag an arrow end onto an ERD table row to bind it; deleting a referenced field is refused until the relationship is detached.

**Keywords:** cardinality, arrowhead, one, many, 0..1, 1..*, ERD, relationship, connector, end

### Insert UI wireframe pieces

**ID** `ui-components` · **Shortcut** `U` · **Icon** `ui`

Place editable buttons, inputs, cards, navbars, and modals for a quick interface sketch.

1. Press U, then B for a button, I for an input, K for a card, or N for a navigation bar.
2. The picker also offers a Modal; choose it from the list when you need one.
3. The component lands at the pointer; drag it or use its handles to size and place it.
4. Style it with the normal stroke, fill, radius, and text controls, and duplicate it with Ctrl+D.

**Keywords:** UI, wireframe, button, input, card, navbar, modal, component, mockup

### Align, distribute, and snap elements

**ID** `align-distribute` · **Shortcut** — · **Icon** `align`

Line up several elements, even their spacing, match sizes, and let dragging snap to guides.

1. Select two or more elements; Shift+click adds or removes one.
2. Right-click and choose Align left, centre, right, top, middle or bottom.
3. Choose Distribute horizontally or vertically to even the gaps between three or more elements.
4. Match width, height or size makes the selected elements match the reference element.
5. While dragging, elements snap to nearby edges and centres; hold Space to pan instead of selecting.

**Keywords:** align, distribute, space, snap, guide, match size, layout, left, centre, center, right

## Select & arrange

### Select, nudge, resize, and rotate

**ID** `select-nudge` · **Shortcut** `V` · **Icon** `select`

Select one or many elements and make precise position and size changes.

1. Press V for Select, click an element, and Shift+click to add or remove others.
2. Press Tab or Shift+Tab to move through elements in order, or Ctrl+A to select all.
3. Nudge with the arrow keys by 1 unit, or Shift+arrow by 10 units.
4. Drag a selection handle to resize, and use the rotation handle to turn it.
5. Press Esc to clear the selection before changing tools.

**Keywords:** select, selection, nudge, move, resize, rotate, handles, tab, ctrl+a

### Group, lock, hide, and reorder with Layers

**ID** `groups-layers` · **Shortcut** `Ctrl+G / Ctrl+Shift+G` · **Icon** `layers`

Use Layers as an object list where every element can be selected, renamed, hidden, locked, or reordered.

1. Select several elements and press Ctrl+G to group them; Ctrl+Shift+G ungroups.
2. Open Layers to see every element's own row, with scenes in a separate section.
3. Double-click a row to rename it, and use its controls to hide or lock the element.
4. Use a row's up and down buttons to bring it forward or send it backward, or use Ctrl+] and Ctrl+[ for the selection.
5. Frames and marker washes are painted behind normal objects even when their rows sit near the top.

**Keywords:** group, ungroup, layers, lock, hide, show, rename, order, front, back, frame

### Copy, paste, duplicate, and copy as PNG

**ID** `copy-paste-style` · **Shortcut** `Ctrl+C / Ctrl+V` · **Icon** `clipboard`

Move elements within the drawing, reuse a style, or put the result on the clipboard as a picture.

1. Ctrl+C copies, Ctrl+X cuts, Ctrl+V pastes at the pointer, and Ctrl+Shift+V pastes in place.
2. Ctrl+D duplicates the selection; the copy keeps its group and bindings.
3. Ctrl+Alt+C copies the selection's style and Ctrl+Alt+V applies it to another selection.
4. Ctrl+Shift+C copies the selection, or the whole drawing when nothing is selected, as a PNG.
5. The PNG is placed on the system clipboard, not written to a file.

**Keywords:** copy, cut, paste, duplicate, paste in place, style, png, clipboard, ctrl+c, ctrl+v, ctrl+d

### Pan, zoom, and fit the view

**ID** `view-pan-zoom` · **Shortcut** `H` · **Icon** `hand`

Move around a large drawing without changing the document or the selected tool.

1. Hold Space and drag with any tool to pan; the document is unchanged.
2. Press H for the Hand tool when you want to pan with a normal drag.
3. Scroll to pan and Ctrl+scroll to zoom at the pointer; the zoom buttons zoom around the view centre.
4. Press Ctrl+0 for 100%, Shift+1 to fit all content, or Shift+2 to fit the selection.
5. On a native window, a held non-modifier key can end some drags; Space panning stays down while held.

**Keywords:** pan, zoom, fit, hand, view, space, scroll, shift+1, shift+2, ctrl+0

## Insert & structure

### Lay out a swimlane diagram

**ID** `swimlanes` · **Shortcut** — · **Icon** `swimlane`

Insert editable swimlanes, drop shapes into them, and reorder lanes without breaking their members.

1. Open Insert ▾ and choose Horizontal swimlanes… or Vertical swimlanes….
2. Set the starting number of lanes (default 3) with −/+ or by typing, then choose Insert.
3. Each lane is a separate element: double-click a name to rename it and drag its handles to resize it.
4. Drag a shape into a lane to make it a member; moving the lane moves its members, and dragging a member out detaches it.
5. Right-click a lane to Move lane up or left, Move lane down or right, Insert lane above or left, or Insert lane below or right.
6. Cross-lane arrows stay bound to their shapes rather than to either lane.

**Keywords:** swimlane, lane, process, horizontal, vertical, member, reorder, insert lane, duplicate lane

### Build an ERD table and bind relationships

**ID** `erd-tables` · **Shortcut** `Ctrl+E` · **Icon** `erd`

Edit entity fields in place and connect tables with rows that keep their field identities.

1. Open Insert ▾ > ERD table…, choose the starting number of fields (default 2), and place it.
2. Double-click the table or press Ctrl+E; the first line is the title.
3. Keep each existing row's `#number` when renaming or moving it, for example `#1 id | uuid | PK`.
4. Add a field on a new line as `+ name | type | PK/FK`; prefix a literal pipe with a backslash and write a literal backslash as two backslashes.
5. Press Ctrl+Enter to save or Esc to cancel; drag an arrow end onto a row to bind it.
6. Deleting a referenced field is refused until its relationship is detached or deleted.

**Keywords:** ERD, entity, relationship, field, primary key, foreign key, PK, FK, database, table, edit text

### Insert and edit a table

**ID** `tables` · **Shortcut** — · **Icon** `table`

Make an editable grid with a header row and use it as data for a linked chart.

1. Open Insert ▾ > Table… and choose rows including the header (default 4) and columns (default 3).
2. Place the table at the pointer; the first row is its header.
3. Double-click the table or press Ctrl+E to edit its pipe-delimited source, one row per line.
4. Keep the `---` line under the header, and make each row have as many cells as there are columns; Ctrl+Enter saves.
5. Select one unlocked ordinary table and choose Chart this to make a linked chart beside it.

**Keywords:** table, grid, header, row, column, CSV, cells, chart this

### Tell a story on a timeline

**ID** `timeline` · **Shortcut** — · **Icon** `timeline`

Insert a timeline of lanes, tracks, and events, then edit it in place or as plain source.

1. Open Insert ▾ > Timeline…; choose the starting lanes (default 3) and tracks (default 2), then place it.
2. A timeline's lanes are columns, its tracks are coloured lines, and its events are labelled dots.
3. Select the timeline and use Edit timeline to add, rename or remove lanes, tracks and events, or Edit source for the whole text.
4. Double-click or press Ctrl+E to edit the source: `timeline`, then `lane`, `track`, and lines such as `2008 move ana work First job`.
5. Add milestones with `<time> milestone <track> [@id] [label]`, or `milestone *` for a line across the whole timeline.
6. Ctrl+Enter saves; a source error shows its line in the editor and keeps the old timeline unchanged.

**Keywords:** timeline, lane, track, event, milestone, history, story, source, clock

### Add a chart or chart a table

**ID** `charts` · **Shortcut** — · **Icon** `chart`

Insert a bar, line, area, pie, donut, scatter, or plot chart and edit its data and options.

1. Open Insert ▾ > Chart, or select one unlocked ordinary table and choose Chart this to link a chart to its rows.
2. Choose the chart type and edit categories and series in the Data panel, or use Source for the plain-text form.
3. Set titles, labels, legend, colours, fills, dash, stacking, and a second axis per series.
4. A linked chart reads the table's rows first; edit the table to change its data, and fix a broken link from Source.
5. Select the chart to edit its title or axis titles directly, and double-click a legend entry to open that series in the Series panel.

**Keywords:** chart, bar, line, area, pie, donut, scatter, plot, data, series, chart this, table

### Insert a syntax-coloured code card

**ID** `code-cards` · **Shortcut** the backtick key · **Icon** `code`

Place code as a real element with syntax colours, line numbers, and bindable lines.

1. Press the backtick key (`) to place a code card at the pointer.
2. Double-click the card or press Ctrl+E to edit its source; Ctrl+Enter saves and Esc cancels.
3. The card renders syntax colours and line numbers, and exports like other elements.
4. An arrow can bind to one line of a code card; drag its end to that line.
5. In a replay the finished card appears with its text rather than typing the code in.

**Keywords:** code, code card, syntax, line numbers, backtick, highlight, bind line

### Add a Markdown note

**ID** `markdown-notes` · **Shortcut** — · **Icon** `markdown`

Write a note whose headings, lists, code, tables, and links render as formatted text.

1. Open Insert ▾ > Markdown note, or paste or drop Markdown.
2. Double-click the note or press Ctrl+E to edit its source; Ctrl+Enter saves and Esc cancels.
3. Headings, emphasis, inline code, code blocks, lists, quotes, tables and links render as formatted text.
4. A note taller than its box scrolls with the mouse wheel; Ctrl+wheel still zooms the canvas.
5. Scrolling is not saved or exported: exports, copy as PNG, replay, presentation, and version previews show the top.

**Keywords:** markdown, note, headings, lists, code, table, links, scroll, md

## Paste & import

### Paste almost anything

**ID** `paste-anything` · **Shortcut** `Ctrl+V` · **Icon** `paste`

Paste at the pointer and let OpenDraw choose an editable reading for the content.

1. Copy content from another app and press Ctrl+V; OpenDraw places it at the pointer.
2. A small chooser appears with its best guess, such as Shapes, Code, Picture, Text, Table, Chart or Timeline.
3. Pick another reading to change how the same content is placed.
4. Use Ctrl+Shift+V to paste in place instead of at the pointer.
5. Pasted diagrams become editable elements with bound arrows, not a flat picture.

**Keywords:** paste, clipboard, shapes, code, picture, text, table, chart, timeline, chooser

### Paste Mermaid, SQL, Compose, or OpenAPI as diagrams

**ID** `paste-diagrams` · **Shortcut** `Ctrl+V` · **Icon** `mermaid`

Turn common text diagram formats into editable shapes, tables, and bound connectors.

1. Copy a Mermaid diagram, SQL CREATE TABLE statements, docker-compose, or OpenAPI text.
2. Press Ctrl+V and choose Shapes if the best guess is not already Shapes.
3. Flowcharts, sequence, state, class and ER diagrams become editable shapes with bound arrows; SQL and ER become ERD tables.
4. Edit the result with the normal shape, table, and connector controls.

**Keywords:** mermaid, flowchart, sequence, state, class, ER, SQL, DDL, docker-compose, OpenAPI, diagram, paste

### Open Markdown, text, and CSV files

**ID** `file-content` · **Shortcut** — · **Icon** `file-text`

Place a file's contents as a rendered note, an exact-text note, or an editable table.

1. Paste or drop a `.md` or `.markdown` file to get a Markdown note.
2. A `.txt`, `.log` or `.text` file becomes a note that shows its text exactly as written.
3. A `.csv` or `.tsv` file becomes an editable table.
4. Paste always works; drag and drop from a file manager is not yet verified on native Wayland.

**Keywords:** file, markdown, md, txt, log, text, CSV, TSV, drop, drag, open

### Place a picture from a file

**ID** `import-images` · **Shortcut** `I` · **Icon** `image`

Choose a PNG, JPEG, WebP, or SVG and place it centred on the pointer as an asset.

1. Press I, or choose Image… in the toolbar's More menu.
2. Pick a PNG, JPEG, WebP or SVG with the desktop file chooser.
3. The picture lands centred on the pointer and is copied into the drawing's assets.
4. Limits: at most 32 MB (SVG 4 MB), 8,192 pixels per side, and 48 million pixels in total.
5. Move or copy the `name.assets` folder with the JSON file, or save a single-file drawing.

**Keywords:** image, picture, photo, PNG, JPEG, WebP, SVG, import, asset, file

## Images & annotation

### Crop or spotlight a picture

**ID** `image-crop-spotlight` · **Shortcut** — · **Icon** `crop`

Trim a picture or dim everything outside one rectangle without changing the source file.

1. Select a picture to show its image toolbar.
2. Choose Crop, drag a rectangle, then press Enter to apply it or Esc to cancel.
3. Choose Spotlight and drag a rectangle to dim everything outside it.
4. Choose Reset to remove the crop, redactions, and spotlight and bring back the whole picture.

**Keywords:** crop, spotlight, picture, image, trim, dim, rectangle, reset

### Redact a picture for export

**ID** `image-redact` · **Shortcut** — · **Icon** `redact`

Draw solid blocks that exports paint black, while the source image stays untouched.

1. Select the picture and choose Redact.
2. Each drag adds a solid block over the area to hide.
3. SVG, PDF, PNG and MP4 exports paint the redacted area black.
4. The source image file is not changed, and Reset brings the area back, so this protects an export rather than securely deleting the original.
5. To destroy the original pixels, edit the source picture outside OpenDraw before placing it.

**Keywords:** redact, redaction, privacy, black, hide, export, secure, source, reset

### Trace over a picture

**ID** `image-trace` · **Shortcut** — · **Icon** `trace`

Dim and lock a picture so you can draw a clean copy over it.

1. Select the picture and choose Trace.
2. Trace dims the picture to 35% and locks it so clicks do not move it.
3. Draw over it with the Pen or shape tools; the marks are ordinary elements.
4. Choose Trace again to restore the picture, or Reset to clear its crop, redactions, and spotlight.

**Keywords:** trace, tracing, dim, lock, draw over, picture, image, copy

### Mark steps with numbered pins

**ID** `pins` · **Shortcut** `N` · **Icon** `pin`

Drop numbered pins on a picture, a card, a shape, or the canvas and renumber them in order.

1. Press N for the Pin tool and click the element under the pointer, or the blank canvas.
2. Pins on a picture count on their own, 1, 2, 3 for that picture; all other pins count across the drawing.
3. A pin belongs to what it is on and moves and deletes with it; press V to return to Select.
4. Right-click and choose Renumber pins to put the selected series, or every series, back in order.
5. Right-click and choose Edit pin note to type a note beside the selected pin.
6. Pins placed with the MCP pins tool can also carry a note, and an arrow can point at a chart data point or timeline milestone.

**Keywords:** pin, pins, number, steps, marker, walkthrough, renumber, note, annotation

### Point at anything with a callout

**ID** `callouts` · **Shortcut** `K` · **Icon** `callout`

Drag from a spot on a picture, code line, table row, shape, or canvas to a typed note.

1. Press K for the Callout tool.
2. Drag from the spot to mark to where the note should go.
3. Type the note; it opens for typing when you release.
4. Release on another element, such as a screenshot, to point at it instead of creating a note.
5. A callout that starts on an element stays bound to it and moves with it.

**Keywords:** callout, note, arrow, point, annotate, picture, code line, table row, screenshot

### Annotate a screenshot from the terminal

**ID** `annotate-cli` · **Shortcut** — · **Icon** `terminal`

Open a picture as a new drawing from a file or standard input, ready for steps, callouts, and redaction.

1. Run `opendraw annotate FILE.png` to open a new untitled drawing with the picture at 100%, fitted if larger than the window.
2. Run `opendraw annotate -` to read a PNG, JPEG or WebP from standard input, up to 32 MB.
3. On Omarchy, bind a region capture with `grim -g "$(slurp)" - | opendraw annotate -`.
4. Add pins, callouts, redaction or a spotlight with the image toolbar, then save or export.

**Keywords:** annotate, screenshot, CLI, command line, grim, slurp, stdin, picture

### Copy the drawing or selection as a PNG

**ID** `copy-png` · **Shortcut** `Ctrl+Shift+C` · **Icon** `png`

Put the current result on the system clipboard as a picture for a chat or document.

1. Select the elements to copy, or select nothing to copy the whole drawing.
2. Press Ctrl+Shift+C.
3. Paste the PNG into another app; no file is written.
4. For a file, use File > Export and choose PNG instead.

**Keywords:** copy, png, clipboard, picture, selection, screenshot, export

## AI & regions

### Draw with AI in four modes

**ID** `ai-panel` · **Shortcut** `Ctrl+K` · **Icon** `ai`

Describe a drawing and watch the model work live in Draw, Annotate, Diagram, or Tidy mode.

1. Press Ctrl+K near the pointer, or press the AI button.
2. Choose Draw for sketch strokes, Annotate for marks over a picture, Diagram for clean editable diagrams, or Tidy to clean up.
3. Type a prompt and press Run ↵; the model draws live strokes as it works.
4. Use Pause, Take the pen, Stop, or a follow-up message while it runs.
5. Each AI run is one undo step, and starting a canvas gesture cancels a run that is still going.

**Keywords:** AI, draw, annotate, diagram, tidy, prompt, OpenCode, model, generate, Ctrl+K

### Connect OpenCode for AI

**ID** `ai-setup` · **Shortcut** — · **Icon** `settings`

Point OpenDraw at a running, signed-in OpenCode V2 service and a tool-capable model.

1. AI is optional: local drawing, saving, and export work without it.
2. Install the OpenCode V2 CLI and start a running, signed-in OpenCode service.
3. Open Settings with the gear beside AI and set the OpenCode Server URL, or leave it blank to use the existing service.
4. Set Model to a tool-capable model as `provider/model#variant`, or leave it blank for the server default.
5. Open the AI panel and run a small prompt; `opendraw --smoke-ai` checks the configured model but calls the real model and can use credits.

**Keywords:** AI, setup, OpenCode, model, server, settings, tool-capable, smoke test, connection

### Know what AI sends and where it goes

**ID** `ai-privacy` · **Shortcut** — · **Icon** `privacy`

Only an AI run sends data, and it goes to the OpenCode service and model provider you configured.

1. Local drawing, saving, export, and replay never call a model.
2. An AI run sends the prompt and the frozen canvas as structured data; a vision model also receives a PNG of the canvas.
3. That data goes to your configured OpenCode service, which sends it to its model provider.
4. OpenDraw passes request data to the OpenCode CLI as command-line arguments, which other local users may read on a shared machine.
5. Each prompt runs in a fresh session with only OpenDraw's canvas tools allowed; OpenDraw archives that session and never archives your ordinary chats.

**Keywords:** AI, privacy, security, data, prompt, canvas, PNG, vision, OpenCode, session

### Tidy only part of the drawing

**ID** `region-tidy` · **Shortcut** `Z` · **Icon** `region`

Mark a region and run the deterministic tidy that snaps, aligns, spaces, and straightens without a model.

1. Press Z for the Region tool and drag a rectangle over part of the canvas.
2. What is mostly inside the region, at least half of each element, is selected and everything outside is dimmed.
3. Choose Tidy in the bar under the region; no model is called.
4. Tidy snaps sizes and corners to the grid, levels nearly aligned boxes, evens rows and columns of three or more, and straightens loose lines.
5. It changes nothing outside the region, skips locked and rotated elements, keeps lanes and bound connectors, and is one undo step.
6. Press Esc, click ×, or click empty canvas with the Region tool to clear the region; a region is never saved.

**Keywords:** region, tidy, deterministic, snap, align, space, straighten, undo, locked

**Demo:** [demo/region/region-scope.mp4](../demo/region/region-scope.mp4)

### Ask AI about only one region

**ID** `region-ai` · **Shortcut** `Z` · **Icon** `region`

Scope an AI run to a marked part of the canvas and refuse any edit that reaches outside it.

1. Press Z and drag a rectangle around the part to change.
2. Choose Ask AI in the region bar; the panel opens scoped to the region and says how many objects it holds.
3. Describe the change and run it; the model sees the marked part and may add or change only things inside it.
4. An edit that reaches outside the region is refused, as is deleting anything that was not in the region.
5. This is AI Tidy, not the deterministic Tidy: it can replace a sketch with clean shapes, change colours and wording, and costs a run.
6. Clear the region with Esc, ×, or a click on empty canvas; it is never saved.

**Keywords:** region, AI, ask AI, scope, selection, tidy, outside, refuse, prompt

**Demo:** [demo/region/real-ai/fish-replay.mp4](../demo/region/real-ai/fish-replay.mp4)

### Beautify with AI Tidy

**ID** `ai-tidy` · **Shortcut** `Ctrl+Enter / Shift+C` · **Icon** `ai`

Send the selection, or the whole canvas, to the AI Tidy mode for a model-driven clean-up.

1. Select the elements to clean up, or select nothing to act on the whole canvas.
2. Press Ctrl+Enter or Shift+C to open the AI panel with Tidy selected and a clean-up prompt.
3. Edit the prompt if needed and run it; the model can change shapes, colours, and wording.
4. The run is one undo step; use Ctrl+Z if the result is not what you wanted.

**Keywords:** AI, tidy, beautify, clean up, selection, whole canvas, Ctrl+Enter, Shift+C

## Replay & presentation

### Replay how the drawing was made

**ID** `replay-drawing` · **Shortcut** — · **Icon** `replay`

Watch OpenDraw redraw the document stroke by stroke, with a seekable replay bar.

1. Choose File > Replay drawing.
2. OpenDraw reconstructs the drawing from its elements and recorded strokes; it does not record the screen, pointer, or keyboard.
3. Press Space to play or pause, and use the scrubber or speed control to seek.
4. Scenes or frames become numbered marks; use [ and ] or 1–9 to jump between them.
5. Panning or zooming stops following the scenes; press Follow to resume.
6. Press Esc or Close to leave the replay.

**Keywords:** replay, drawing, animation, play, pause, scene, speed, scrub, video

### Present the drawing full screen

**ID** `present` · **Shortcut** `F5` · **Icon** `present`

Show fitted views of scenes, frames, or the whole drawing with the editor controls hidden.

1. Press F5 or choose File > Present.
2. Scenes supply the views in numbered order; without scenes, frame objects supply them in document order; otherwise the whole drawing is one view.
3. Press Right, Down, Space, click or PageDown for the next slide; Left, Up, Backspace or PageUp goes back.
4. Press R to replay the current slide and Q for a laser pointer.
5. Press Esc to leave; the drawing's own view is unchanged.

**Keywords:** present, presentation, slides, full screen, F5, laser, slide, scene, frame

### Frame sections and make scenes

**ID** `frames-scenes` · **Shortcut** `F` · **Icon** `scene`

Use a visible frame for layout or an invisible scene as a camera view for replay and presentation.

1. Press F to place a frame, or drag with the Frame tool to size it; a frame is a visible box for a section.
2. Choose the Scene tool in the toolbar or More and drag an area; hold Shift for a free aspect ratio.
3. Open Layers > Scenes to rename, reorder, or delete scenes and set replay holds and transitions.
4. Use Suggest scenes to group the content, then Apply or Discard; nothing changes until Apply.
5. Scenes are invisible in export and are camera views of the same canvas, not separate pages or clipping masks.

**Keywords:** frame, scene, camera, slide, presentation, replay, suggest scenes, layers, shift

## Export

### Export PNG, SVG, or PDF

**ID** `export-drawing` · **Shortcut** — · **Icon** `export`

Choose the crop, theme, size, and destination for a still export of the drawing.

1. Choose File > Export….
2. Pick PNG, SVG, or PDF.
3. Choose the crop: Drawing crops to the ink with a little air, Page keeps the whole page, and Selection exports only selected elements.
4. Choose the theme and, for PNG, Auto, Landscape, or Portrait size up to 4,096 pixels per side.
5. Choose a destination; the export goes to a hidden file beside it and is linked into place, so it never overwrites a file created after the dialog closed.
6. SVG and PDF use vector paths for shapes and embed pictures; a cropped or redacted picture is embedded with those edits applied.

**Keywords:** export, PNG, SVG, PDF, crop, page, selection, theme, size, dark, light

### Export an MP4 or GIF replay

**ID** `export-replay` · **Shortcut** — · **Icon** `video`

Render the reconstructed drawing animation with a fixed or scene-following camera and an optional drawn app window.

1. Open File > Export… and choose MP4 or GIF, or choose Export… on the replay bar.
2. Set the replay length from 2 to 60 seconds, or up to 180 seconds for a scene-following replay.
3. Turn on Pen tip to keep the moving pen and its travel in the crop.
4. Choose Camera Fixed or Scenes; Scenes glides from scene to scene and can add scene captions.
5. Turn on App window to draw the toolbar and panels around the animation; it is a drawn frame, not a screen recording.
6. Choose a destination; OpenDraw renders the replay from the document, so pointer and keyboard activity are not recorded.

**Keywords:** export, MP4, GIF, video, replay, camera, scenes, captions, app window, pen tip

**Demo:** [demo/region/real-ai/fish-replay-via-mcp-chrome.mp4](../demo/region/real-ai/fish-replay-via-mcp-chrome.mp4)

### Render from the command line

**ID** `headless-export` · **Shortcut** — · **Icon** `cli`

Produce PNG, SVG, PDF, or video exports without opening a window or calling a model.

1. Run `opendraw --headless-document drawing.rune-canvas.json --export out.png` for PNG, SVG, or PDF; the extension chooses the format.
2. Use `--snap out.png` for a picture with the full window UI, or add `--canvas-only` for the canvas alone.
3. Set `--theme light` or `--theme dark`, `--size WxH`, and `--fit` or `--view` for repeatable framing.
4. Use `--replay` for a replay frame, `--until S` for one still at S seconds, or `--video out.mp4 --fps 30 --frames N` for a video; video needs ffmpeg with libx264 on PATH.
5. These runs use a GPU but no display and no model; they never read or change your recent files.

**Keywords:** headless, command line, CLI, export, snap, video, ffmpeg, --export, --snap

## Files & recovery

### Open and save with the file dialog

**ID** `file-dialog` · **Shortcut** `Ctrl+O / Ctrl+Shift+S` · **Icon** `file`

Find drawings by preview, filter the list, make folders, and save with a free name.

1. Press Ctrl+O for Open… or Ctrl+Shift+S for Save as….
2. Recent drawings appear as preview cards above the folder list; type to filter both.
3. Double-click a drawing, or select it and press Enter; Alt+↑ goes up a folder and Alt+← goes back.
4. Ctrl+L types a path (a leading ~ works), and Backspace in an empty Open filter goes up.
5. In Save As, drawings already in the folder are dimmed and a taken name is refused; New folder creates one.
6. Tick Single file to carry the images inside the drawing; the dialog estimates the resulting size.

**Keywords:** file, open, save as, dialog, recent, folder, preview, filter, new folder, path

### Save a whole drawing as one file

**ID** `single-file` · **Shortcut** — · **Icon** `single-file`

Embed images in the JSON so the single file is the complete drawing.

1. Choose File > Save as single file…, or tick Single file in Save As.
2. While it is on, every save, named version, and recovery copy embeds the images the drawing uses.
3. On open, each embedded image is checked against its SHA-256 name and kept in `~/.local/share/opendraw/embedded-assets/`.
4. Limits: an image may be 32 MB and all images in a drawing 256 MB.
5. A single-file drawing is document version 3, which older OpenDraw builds refuse to open.

**Keywords:** single file, embed, images, assets, save, portable, version 3

### Save and restore named versions

**ID** `history-versions` · **Shortcut** `Ctrl+Alt+S` · **Icon** `history`

Keep named snapshots beside a saved drawing and preview or restore them later.

1. Save the drawing first; versions live next to it in `<name>.history/`.
2. Press Ctrl+Alt+S, name the version, and save it.
3. Choose File > History… to list versions newest first.
4. Preview a version read-only, restore it, or rename it.
5. Restoring first saves the current content as a Before restore version.
6. Versions are not pruned automatically, so delete old ones yourself when the history grows.

**Keywords:** history, version, versions, named, restore, preview, rename, snapshot, before restore

### Recover unsaved work

**ID** `autosave-recovery` · **Shortcut** — · **Icon** `recovery`

Autosave saved drawings and keep recovery copies for unsaved changes, then recover after a crash.

1. A saved drawing is autosaved with an atomic replace, and autosave pauses if it detects an external change.
2. An untitled drawing is never written as a document, but while it has changes OpenDraw keeps a recovery copy every 30 seconds and on close.
3. Recovery copies live in `~/.local/share/opendraw/recovery/`; if that folder cannot take the close-time copy, OpenDraw uses `$XDG_RUNTIME_DIR/opendraw-recovery/` or a private temp folder, and if nothing can be kept the window stays open and says why.
4. The next start offers the newest copy left by a window that is no longer running.
5. Discarded copies go to `recovery/trash/` and are emptied after seven days.

**Keywords:** recovery, autosave, crash, unsaved, restore, 30 seconds, recovery folder, trash

## Chats & service

### Connect OpenCode chats to OpenDraw

**ID** `chat-mcp` · **Shortcut** — · **Icon** `mcp`

Run the local MCP service with a bearer token and let chats create drawings through it.

1. Create a token that only you can read: `mkdir -p "$HOME/.config/opendraw"` then `(umask 077; set -C; openssl rand -hex 32 > "$HOME/.config/opendraw/service-token")`.
2. Install the app and skill with `bin/install`: it rebuilds a release OpenDraw, installs `~/.local/bin/opendraw`, and replaces `~/.config/opencode/skills/opendraw/`, so back up a customized skill first.
3. Start the installed service: `opendraw --serve --port 7332 --token-file "$HOME/.config/opendraw/service-token"`.
4. Merge the `opendraw-headless` MCP server into the OpenCode V2 configuration with the bearer token file, `oauth: false`, `codemode: false`, and `protocol: legacy`.
5. Check `opencode mcp list`, restart the service after a new build, and reconnect an open chat to refresh its tool list.
6. The service binds only 127.0.0.1 and needs the bearer token on every route; keep the token private and never put it in version control.

**Keywords:** MCP, OpenCode, chat, service, token, server, connect, skill, 127.0.0.1, 7332

### Let chats draw in the open window

**ID** `live-window` · **Shortcut** — · **Icon** `live`

Turn on live drawing so a chat can stage a run in this window, then turn it off again.

1. Open Settings with the gear beside AI.
2. Under OpenCode connection, switch Let OpenCode chats draw in this window from Off to On.
3. A chat's drawing is staged in the open window and committed as one undo step when it finishes.
4. Switch it off at any time; chats then cannot draw in this window.
5. This is off by default and separate from the AI panel, which runs only when you send a prompt.

**Keywords:** live, chat, OpenCode, window, settings, toggle, off, permission, draw

### Run a headless job over HTTP

**ID** `http-jobs` · **Shortcut** — · **Icon** `http`

Submit a plan or prompt to the local service, poll the job, and read its artifacts.

1. Send `POST /v1/jobs` with the bearer token and exactly one of `plan` or `prompt`; a plan makes no model call.
2. The service returns HTTP 202 and a job ID.
3. Read `GET /v1/jobs/{id}` for queued, running, succeeded, or failed, with the stage and any error.
4. Fetch the document, PNG, optional MP4 or GIF, and export files from `GET /v1/jobs/{id}/files/{name}`, with the same Authorization header.
5. A prompt job makes a separate OpenCode request and can use model credits; the MCP interface accepts plans only.

**Keywords:** HTTP, API, job, jobs, POST, plan, prompt, poll, artifact, curl, 202

### Use OpenDraw's drawing tools from a chat

**ID** `mcp-tools` · **Shortcut** — · **Icon** `tools`

Give a chat structured tools for hand drawing, diagrams, layout, edits, and export.

1. For a hand drawing, call canvas_open, then draw in stages, fill, look, revise, and finish.
2. For a diagram, use canvas_open in diagram mode and shapes with lane, database, and erd_table kinds.
3. Use revise to move, duplicate, group, flip, lock, hide, or match elements, and layout_align to snap or distribute.
4. Use tidy for the deterministic region tidy, diagram to change lanes or fields, timeline_edit for timelines, and chart_edit for charts.
5. Read get_state before an edit and pass the latest revision with every change; the same tools back the in-editor Diagram and Tidy agents.
6. Call export for PNG, SVG, PDF, MP4, or GIF; headless drawings are separate and do not change the open window's document.

**Keywords:** MCP, tools, canvas_open, draw, fill, look, shapes, diagram, revise, tidy, export, skill

**Demo:** [demo/region/headless-ui-demo.mp4](../demo/region/headless-ui-demo.mp4)

### Resolve a headless and editor conflict

**ID** `headless-conflict` · **Shortcut** — · **Icon** `conflict`

OpenDraw refuses to merge two versions; preserve both, then adopt the chosen file with its exact digest.

1. Headless drawings and editor windows are not automatically synchronized.
2. If an editor saves the editable file, headless detects the mismatch and refuses to overwrite either version.
3. Preserve the file with `open_in_editor` and Save As, along with `drawing.assets`, `canvas.json`, and any `baseline-<revision>-<digest>.rune-canvas.json` files.
4. After the owner chooses the file, call `canvas_open` with `id`, `accept_external: true`, the recorded `revision`, and the exact `external_digest` from the conflict error.
5. The digest binds the approval to those exact bytes; if the file changes, the call is refused and reports the new digest.
6. This adopts a version and backs up the old record; it is not a merge.

**Keywords:** conflict, headless, editor, accept_external, digest, revision, merge, backup, baseline

### Import a drawing copy into headless

**ID** `import-copy` · **Shortcut** — · **Icon** `import`

Allow the service to read one folder and make a new drawing from a copy of a JSON file.

1. Start the service with `--import-root DIR`; importing is off without it.
2. The import_copy tool makes a new drawing from a copy of a `.rune-canvas.json` file in that one folder.
3. The original is only read, never written or moved.
4. Links, `..` parts, special files, files over 64 MiB, and images that do not match their hashes are refused.

**Keywords:** import, import_copy, import-root, copy, headless, folder, read-only, 64 MiB

## Stamps & reuse

### Save and place a stamp

**ID** `stamps` · **Shortcut** `Ctrl+Alt+K` · **Icon** `stamps`

Turn a selection into a reusable named piece and place it again from the stamps panel.

1. Select the elements to reuse.
2. Press Ctrl+Alt+K, type a name, and save the stamp.
3. Open Stamps from the toolbar to list saved stamps.
4. Click a stamp to place it where the pointer was.
5. Rename or delete a stamp from the same panel; stamps are stored in `~/.local/share/opendraw/stamps/`.

**Keywords:** stamp, stamps, reuse, library, save selection, place, named, Ctrl+Alt+K
