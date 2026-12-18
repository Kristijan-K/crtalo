# Crtalo tutorial catalog

This is the human-readable index of the tutorial cards. The machine-readable source is
[`src/tutorials.rs`](../src/tutorials.rs); both are grouped by the same categories, in the same
order, with the same ids.

Each card has a stable id for lookup, a short title, a one-sentence summary, an exact shortcut
(or an em dash when there is none), a visual icon key, three to six short steps written for
someone already in the app, searchable keywords, and an optional verified demo. The card
browser can search titles, summaries, shortcuts, keywords and categories with
`tutorials::search(query)`, or look up a topic with `tutorials::find(id)`.

## First-run path

Read these in order for a quick start:

1. [First five minutes](#first-five-minutes)
2. [Open & save files](#open--save-files)
3. [Pen, brushes & hands](#pen-brushes--hands)
4. [Export PNG, SVG, PDF](#export-png-svg-pdf)

## Categories

| Category | Cards |
|---|---:|
| First steps | 3 |
| Drawing & ink | 6 |
| Shapes & connectors | 5 |
| Select & arrange | 4 |
| Insert & structure | 7 |
| Paste & import | 5 |
| Images & annotation | 8 |
| AI & regions | 7 |
| Replay & presentation | 3 |
| Export | 3 |
| Files & recovery | 3 |
| Share & collaborate | 1 |
| Chats & service | 7 |
| Stamps & reuse | 2 |

## First steps

### First five minutes

**ID** `first-five-minutes` · **Shortcut** `?` · **Icon** `hand`

Draw a mark, move around, undo, and find every shortcut.

1. Press Ctrl+N for a blank canvas, or click + beside File to open another drawing.
2. Press P and drag to draw; Space+drag pans and Ctrl+scroll zooms.
3. Press Ctrl+Z to undo any edit, including an AI run.
4. Press ? for every shortcut, or F5 to present the drawing.

**Keywords:** start, new, first run, onboarding, tour, shortcuts, help, undo, pan, zoom

### Open & save files

**ID** `open-save-start` · **Shortcut** `Ctrl+O / Ctrl+S` · **Icon** `save`

Open recent files, save safely, and keep images with the drawing.

Choose **Guide me** to highlight the controls in the editor.

1. Click + beside File or press Ctrl+O. Pick a recent drawing or browse for another.
2. Click a numbered pill or press Ctrl+1–9. The active drawing’s name appears below.
3. Cycle with Ctrl+Tab or Ctrl+Shift+Tab. Each drawing keeps its edits, undo history and zoom.
4. Toggle Open images beside File to switch by thumbnail. A dot marks unsaved edits.
5. Ctrl+S saves the active drawing. Ctrl+Shift+S saves under a new name.
6. Close with × in the sidebar or Ctrl+W. For unsaved edits, choose Save, Discard or Cancel.

**Keywords:** file, open, save, save as, recent, new, dialog, folder, Ctrl+S, open images, multiple drawings, sidebar, pills, switch, unsaved, Ctrl+Tab, Ctrl+W

### Window themes

**ID** `themes` · **Shortcut** — · **Icon** `theme`

Switch the window theme without changing drawing exports.

1. Open Settings with the gear beside AI.
2. Choose Auto to follow Omarchy, or System light or dark to ignore it.
3. Pick any named Crtalo or Omarchy theme; it applies and saves at once.
4. Only the window changes; drawings and exports keep their own setting.

**Keywords:** theme, dark, light, omarchy, system, appearance, colours, settings

## Drawing & ink

### Pen, brushes & hands

**ID** `pen-brushes-hands` · **Shortcut** `D / P` · **Icon** `pen`

Draw with three brushes and four hands, including your own.

1. Press P or D for the Pen, then drag on the canvas.
2. Pick a brush in the style panel: Pencil, Ink, or Marker.
3. Pick a hand: Clean, Careful, Sketch, Loose, or your own Mine.
4. Set WIDTH and OPACITY for new strokes or the current selection.
5. Stroke smoothing, in Settings or the Pen brush flyout, sets whether new strokes are path-smoothed.
6. Hold to shape (Alt+Shift+G) previews a line, rectangle, or ellipse after a still hold; Shift at release converts it, and Alt keeps it freehand.

**Keywords:** pen, ink, brush, pencil, marker, hand, clean, careful, sketch, loose, draw, stroke, smoothing, hold to shape, Alt+Shift+G, shape

### Highlighter tool

**ID** `highlighter` · **Shortcut** `M` · **Icon** `highlighter`

Mark over existing content with a translucent band.

1. Press M, or pick the Highlighter in the toolbar.
2. Drag across the content you want to mark.
3. Tune WIDTH and OPACITY before drawing, or with the band selected.
4. Press E to erase a band, or Ctrl+Z to undo it.

**Keywords:** highlighter, highlight, marker, yellow, band, translucent

### Eraser & eyedropper

**ID** `eraser-eyedropper` · **Shortcut** `E / Y` · **Icon** `eraser`

Erase strokes and sample any existing colour.

1. Press E and drag over strokes to erase them.
2. Select whole elements and press Delete to remove them instead.
3. Press Y, then click an element to take its colour.
4. On a tablet, the pen's eraser end erases while it is down.

**Keywords:** eraser, erase, delete, eyedropper, pick, sample, colour, color

### Stroke, fill & opacity

**ID** `style-panel` · **Shortcut** — · **Icon** `style`

Set colour, fill, width, and opacity for new or selected items.

1. Select nothing to set defaults for new elements, or select items.
2. Pick a STROKE and FILL colour, a recent colour, or type a hex value.
3. Set WIDTH, OPACITY, and a FILL STYLE: None, Solid, Hatch, or Marker.
4. Open More for dash, arrow ends, corner radius, and text colour.

**Keywords:** style, stroke, fill, width, opacity, dash, palette, hex, colour, color, recent

### Teach your handwriting

**ID** `hand-calibration` · **Shortcut** — · **Icon** `hand-mine`

Measure your natural hand once, then draw with Mine.

1. Open Settings with the gear beside AI.
2. Choose Teach Crtalo your hand….
3. Draw the six sample strokes the calibration asks for.
4. Pick Mine in the HAND row and new strokes use your hand.

**Keywords:** hand, mine, calibrate, calibration, handwriting, settings, six strokes

### Stylus & tablet input

**ID** `stylus-pressure` · **Shortcut** — · **Icon** `stylus`

Get pressure, tilt, and the eraser end from a tablet automatically.

1. Connect the tablet before you start Crtalo.
2. The stylus backend verifies the pen automatically when present (set CRTALO_PRESSURE=0 or toggle Pen pressure under Settings → Drawing & input to turn it off) and drives strokes coherently from the XI2 stream.
3. Pressure varies stroke width (and Pencil darkness) live while drawing; tilt widens Pencil strokes, and the pen's eraser end erases while it is down.

**Keywords:** tablet, stylus, pen, pressure, tilt, eraser, CRTALO_PRESSURE

## Shapes & connectors

### Shapes, text & frames

**ID** `insert-shapes` · **Shortcut** `R / O or C / G / T / S / F` · **Icon** `rect`

Add rectangles, ellipses, text, notes, and frames fast.

1. Press R for a rectangle, O for an ellipse, or G for a diamond.
2. Press T for text, S for a sticky note, or F for a frame.
3. A key places it at the pointer; drag with the tool to size it.
4. Double-click to edit the label, or Ctrl+E for a source-backed item.

**Keywords:** shape, rectangle, ellipse, diamond, text, sticky, note, frame, insert, tool

### Bound lines & arrows

**ID** `connectors-bind` · **Shortcut** `A / L` · **Icon** `arrow`

Draw lines and arrows that stay attached when shapes move.

1. Press A for an arrow or L for a line.
2. Drag from start to end, or click the start and then the end.
3. Shapes that can bind are outlined; Esc cancels the connector.
4. Bound ends follow their shape and can attach to one table row.

**Keywords:** arrow, line, connector, bind, binding, route, elbow, start, end, attach

### Connector ends & ERD

**ID** `connector-ends` · **Shortcut** — · **Icon** `connector`

Choose plain arrowheads or ERD one-and-many ends.

1. Select a line or arrow and open More in the style panel.
2. Set ARROW START and ARROW END to None, an arrow, or a mark.
3. For ERD, choose 0..1, 1, 0..*, or 1..* ends.
4. Drop an end on an ERD field row to bind it to that field.

**Keywords:** cardinality, arrowhead, one, many, 0..1, 1..*, ERD, relationship, connector, end

### UI wireframe pieces

**ID** `ui-components` · **Shortcut** `U` · **Icon** `ui`

Place editable buttons, inputs, cards, bars, and modals.

1. Press U, then B for a button, I for an input, or K for a card.
2. Press N for a navigation bar, or pick Modal from the list.
3. The piece lands at the pointer; drag or resize it into place.
4. Restyle it with the normal controls, or Ctrl+D to duplicate.

**Keywords:** UI, wireframe, button, input, card, navbar, modal, component, mockup

### Align, distribute & snap

**ID** `align-distribute` · **Shortcut** — · **Icon** `align`

Line up, space out, match sizes, and snap while dragging.

1. Select two or more elements; Shift+click adds or removes one.
2. Right-click to Align left, centre, right, top, middle, or bottom.
3. Distribute horizontally or vertically to even the gaps.
4. Match width, height, or size to the reference element.

**Keywords:** align, distribute, space, snap, guide, match size, layout, left, centre, center, right

## Select & arrange

### Select, resize & rotate

**ID** `select-nudge` · **Shortcut** `V` · **Icon** `select`

Select one or many, then move, resize, and rotate precisely.

1. Press V, then click an element; Shift+click adds another.
2. Tab moves through elements, and Ctrl+A selects everything.
3. Arrow keys nudge by 1 unit, or Shift+arrow by 10.
4. Drag a side handle to resize, or the top handle to rotate.

**Keywords:** select, selection, nudge, move, resize, rotate, handles, tab, ctrl+a

### Group & reorder layers

**ID** `groups-layers` · **Shortcut** `Ctrl+G / Ctrl+Shift+G` · **Icon** `layers`

Group, lock, hide, rename, and reorder with Layers.

1. Select several elements and press Ctrl+G to group them.
2. Ctrl+Shift+G ungroups, and Ctrl+D copies the group as it is.
3. Open Layers to rename, hide, lock, or reorder any element.
4. Scenes sit in their own section above the element rows.

**Keywords:** group, ungroup, layers, lock, hide, show, rename, order, front, back, frame

### Copy, paste & duplicate

**ID** `copy-paste-style` · **Shortcut** `Ctrl+C / Ctrl+V` · **Icon** `clipboard`

Copy, paste, duplicate, and reuse a style in a few keys.

1. Ctrl+C copies, Ctrl+X cuts, and Ctrl+V pastes at the pointer.
2. Ctrl+Shift+V pastes in place, and Ctrl+D duplicates.
3. Ctrl+Alt+C copies a style; Ctrl+Alt+V applies it elsewhere.
4. For a picture of the result, see the Copy as PNG card.

**Keywords:** copy, cut, paste, duplicate, paste in place, style, png, clipboard, ctrl+c, ctrl+v, ctrl+d

### Pan, zoom & fit

**ID** `view-pan-zoom` · **Shortcut** `H` · **Icon** `hand`

Move around a large drawing without changing the document.

1. Hold Space and drag to pan with any tool.
2. Press H when you want to pan with a plain drag.
3. Scroll to pan, and Ctrl+scroll to zoom at the pointer.
4. Ctrl+0 fits 100%, Shift+1 fits all, Shift+2 fits the selection.

**Keywords:** pan, zoom, fit, hand, view, space, scroll, shift+1, shift+2, ctrl+0

## Insert & structure

### Swimlane diagrams

**ID** `swimlanes` · **Shortcut** — · **Icon** `swimlane`

Add lanes, drop shapes inside, and reorder without breakage.

1. Open Insert ▾ and choose Horizontal or Vertical swimlanes….
2. Set the number of lanes, then choose Insert.
3. Double-click a lane name to rename it, and drag handles to resize.
4. Drag a shape in to join a lane; right-click a lane to reorder.

**Keywords:** swimlane, lane, process, horizontal, vertical, member, reorder, insert lane, duplicate lane

### ERD tables

**ID** `erd-tables` · **Shortcut** `Ctrl+E` · **Icon** `erd`

Edit table fields in place and bind relationships to rows.

1. Open Insert ▾ > ERD table…, pick the field count, and place it.
2. Double-click the table, or press Ctrl+E, and edit the title line.
3. Keep each row's #number, and add fields as + name | type | PK.
4. Drag an arrow end onto a row to bind the relationship.

**Keywords:** ERD, entity, relationship, field, primary key, foreign key, PK, FK, database, table, edit text

### Editable tables

**ID** `tables` · **Shortcut** — · **Icon** `table`

Make an editable grid and chart its rows.

1. Open Insert ▾ > Table… and choose rows and columns.
2. The first row is the header; double-click to edit the grid.
3. One row per line, with as many cells as there are columns.
4. Select a table and choose Chart this for a linked chart.

**Keywords:** table, grid, header, row, column, CSV, cells, chart this

### Timelines

**ID** `timeline` · **Shortcut** — · **Icon** `timeline`

Lay out lanes, tracks, and events, then edit them in place.

1. Open Insert ▾ > Timeline… and choose lanes and tracks.
2. Lanes are columns, tracks are coloured lines, events are dots.
3. Select it and use Edit timeline to add or rename parts.
4. Ctrl+E edits the plain text source, and Ctrl+Enter saves.

**Keywords:** timeline, lane, track, event, milestone, history, story, source, clock

### Charts & plots

**ID** `charts` · **Shortcut** — · **Icon** `chart`

Insert a bar, line, pie, or scatter chart and edit its data.

1. Open Insert ▾ > Chart, or select a table and choose Chart this.
2. Edit categories and series in the Data panel, or in Source.
3. Set titles, labels, legend, colours, stacking, and a second axis.
4. A linked chart follows its table; fix a broken link in Source.

**Keywords:** chart, bar, line, area, pie, donut, scatter, plot, data, series, chart this, table

### Code cards

**ID** `code-cards` · **Shortcut** ``` · **Icon** `code`

Place code with syntax colours, line numbers, and bindable lines.

1. Press the backtick key to place a code card.
2. Double-click it, or press Ctrl+E, and paste in the code.
3. Ctrl+Enter saves; colours and line numbers show at once.
4. Drop an arrow end on a line to bind it to that line.

**Keywords:** code, code card, syntax, line numbers, backtick, highlight, bind line

### Markdown notes

**ID** `markdown-notes` · **Shortcut** — · **Icon** `markdown`

Write a note that renders headings, lists, code, and tables.

1. Open Insert ▾ > Markdown note, or paste Markdown text.
2. Double-click, or press Ctrl+E, and write the note.
3. Ctrl+Enter saves, and the text renders formatted.
4. A long note scrolls in its box; exports show the top.

**Keywords:** markdown, note, headings, lists, code, table, links, scroll, md

## Paste & import

### Paste anything

**ID** `paste-anything` · **Shortcut** `Ctrl+V` · **Icon** `paste`

Paste at the pointer and pick how the content lands.

1. Copy content from another app and press Ctrl+V.
2. Pick how it lands: Shapes, Code, Picture, Text, Table, or more.
3. Ctrl+Shift+V pastes in place instead of at the pointer.
4. Diagrams arrive as editable elements, not a flat picture.

**Keywords:** paste, clipboard, shapes, code, picture, text, table, chart, timeline, chooser

### Import a presentation or workbook

**ID** `smart-import` · **Shortcut** — · **Icon** `import`

Turn PowerPoint slides, PDF pages and Excel sheets into editable scenes and tables.

1. Choose File → Import document…, or paste or drop a .pptx, .pdf or .xlsx file.
2. Pick the slides, pages or worksheets; type a range such as 2, 5-7, and tick hidden units only if you want them.
3. Convert and check the Original / Result review; slides and pages become scenes, while worksheets become sections with tables and charts.
4. Use Import to add everything in one undoable edit; images are embedded in the drawing.
5. AI redraw is optional per unit and needs a configured agent; limits are 64 MiB a file, and legacy, encrypted or macro files are refused.

**Keywords:** smart import, import document, PowerPoint, pptx, PDF, Excel, xlsx, slides, pages, sheets, scenes, tables, drop, paste, review

### Paste diagrams as shapes

**ID** `paste-diagrams` · **Shortcut** `Ctrl+V` · **Icon** `mermaid`

Turn Mermaid, SQL, Compose, or OpenAPI text into shapes.

1. Copy Mermaid, SQL, Compose, or OpenAPI text.
2. Press Ctrl+V and choose Shapes if it is not already picked.
3. Flowcharts, sequences, and ER diagrams become editable shapes.
4. SQL and ER text become ERD tables with bound arrows.

**Keywords:** mermaid, flowchart, sequence, state, class, ER, SQL, DDL, docker-compose, OpenAPI, diagram, paste

### Drop in text files

**ID** `file-content` · **Shortcut** — · **Icon** `file-text`

Drop a text, Markdown, or CSV file in as a note or table.

1. Paste or drop a .md file to get a Markdown note.
2. A .txt or .log file becomes a note with its exact text.
3. A .csv or .tsv file becomes an editable table.
4. Paste always works; dropping from a file manager is untested on Wayland.

**Keywords:** file, markdown, md, txt, log, text, CSV, TSV, drop, drag, open

### Place a picture

**ID** `import-images` · **Shortcut** `I` · **Icon** `image`

Place a PNG, JPEG, WebP, or SVG as a drawing asset.

1. Press I, or choose Image… in the toolbar's More menu.
2. Pick a PNG, JPEG, WebP, or SVG file.
3. The picture lands centred on the pointer and joins the assets.
4. Limits: 32 MB, 8,192 pixels a side, 48 million pixels total.

**Keywords:** image, picture, photo, PNG, JPEG, WebP, SVG, import, asset, file

## Images & annotation

### Crop & spotlight

**ID** `image-crop-spotlight` · **Shortcut** — · **Icon** `crop`

Trim a picture or dim all but one rectangle.

1. Select a picture to show its image toolbar.
2. Choose Crop, drag a rectangle, then Enter to apply it.
3. Choose Spotlight and drag to dim everything outside it.
4. Choose Reset to bring the whole picture back.

**Keywords:** crop, spotlight, picture, image, trim, dim, rectangle, reset

### Redact a picture

**ID** `image-redact` · **Shortcut** — · **Icon** `redact`

Black out areas in exports while the source stays intact.

1. Select the picture and choose Redact.
2. Drag a block over each area to hide.
3. PNG, SVG, PDF, and MP4 exports paint those blocks black.
4. Reset restores the area, so edit the source file to delete pixels.

**Keywords:** redact, redaction, privacy, black, hide, export, secure, source, reset

### Trace over a picture

**ID** `image-trace` · **Shortcut** — · **Icon** `trace`

Dim and lock a picture so you can draw over it.

1. Select the picture and lower its opacity in the style panel.
2. Right-click it and choose Lock so it stays put while you draw.
3. Draw over it with the Pen or shapes; marks become real elements.
4. Right-click it and choose Unlock to move the picture again.

**Keywords:** trace, tracing, dim, lock, draw over, picture, image, copy

### Recolour an SVG

**ID** `svg-colours` · **Shortcut** — · **Icon** `image`

Swap the colours of an SVG picture, or turn it into shapes.

1. Select an SVG picture; its inspector has a Colours section with a swatch for each colour in the file.
2. Pick a swatch, then a palette colour or a hex value: the picture is drawn in it on the canvas and in exports.
3. Reset colours restores the file's own colours; the file itself is never changed.
4. Convert to shapes replaces the picture with its shapes in the same box, grouped, as one undo step.

**Keywords:** SVG, colour, colours, color, recolour, palette, swatch, picture, convert, shapes, reset

### Numbered pins

**ID** `pins` · **Shortcut** `N` · **Icon** `pin`

Drop numbered pins and renumber a series in order.

1. Press N and click a picture, card, shape, or empty canvas.
2. Pins on a picture count 1, 2, 3 by themselves.
3. Right-click to Renumber pins or Edit pin note.
4. A pin moves and deletes with the thing it sits on.

**Keywords:** pin, pins, number, steps, marker, walkthrough, renumber, note, annotation

### Callout notes

**ID** `callouts` · **Shortcut** `K` · **Icon** `callout`

Point from any spot to a typed note with an arrow.

1. Press K for the Callout tool.
2. Drag from the spot to mark to where the note goes.
3. Type the note when you release.
4. A callout stays bound to its element and moves with it.

**Keywords:** callout, note, arrow, point, annotate, picture, code line, table row, screenshot

### Annotate from terminal

**ID** `annotate-cli` · **Shortcut** — · **Icon** `terminal`

Open a screenshot as a drawing from a file or a pipe.

1. Run crtalo annotate FILE.png to open it ready to mark up.
2. Run crtalo annotate - to read a picture from standard input.
3. Capture a region with grim and slurp, then pipe it in.
4. Add pins, callouts, redaction, or a spotlight, then save.

**Keywords:** annotate, screenshot, CLI, command line, grim, slurp, stdin, picture

### Copy as PNG

**ID** `copy-png` · **Shortcut** `Ctrl+Shift+C` · **Icon** `png`

Put the drawing or selection on the clipboard as a picture.

1. Select the elements to copy, or nothing for the whole drawing.
2. Press Ctrl+Shift+C.
3. Paste the picture into another app; no file is written.
4. For a file, use File > Export and choose PNG.

**Keywords:** copy, png, clipboard, picture, selection, screenshot, export

## AI & regions

### Ask AI

**ID** `ai-panel` · **Shortcut** `Ctrl+K` · **Icon** `ai`

Describe a drawing and watch the model draw live.

1. Press Ctrl+K near the pointer, or click the AI button.
2. Select something or mark a region to limit where it works; nothing selected means the whole canvas.
3. Type a prompt and press Run, and the model draws live.
4. Pause, take the pen, stop, or send a follow-up while it runs.

**Keywords:** AI, draw, annotate, diagram, tidy, prompt, OpenCode, model, generate, Ctrl+K

### Connect OpenCode

**ID** `ai-setup` · **Shortcut** — · **Icon** `settings`

Point Crtalo at a signed-in OpenCode service and a model.

1. AI is optional; drawing, saving, and export work without it.
2. Start a signed-in OpenCode service, then open Settings.
3. Set the Server URL, or leave it blank for the default service.
4. Set a tool-capable Model as provider/model#variant.

**Keywords:** AI, setup, OpenCode, model, server, settings, tool-capable, smoke test, connection

### What AI sends

**ID** `ai-privacy` · **Shortcut** — · **Icon** `privacy`

Know exactly what an AI run sends and where it goes.

1. Drawing, saving, export, and replay never call a model.
2. An AI run sends your prompt and the frozen canvas.
3. A vision model also receives a PNG of the canvas.
4. Data goes to your OpenCode service and its model provider.

**Keywords:** AI, privacy, security, data, prompt, canvas, PNG, vision, OpenCode, session

### Tidy a region

**ID** `region-tidy` · **Shortcut** `Z` · **Icon** `region`

Tidy one marked region without calling a model.

1. Press Z and drag a rectangle over part of the canvas.
2. Choose Tidy in the region bar; no model is called.
3. It snaps, aligns, spaces, and straightens only inside the region.
4. Esc clears the region, and it is never saved.

**Keywords:** region, tidy, deterministic, snap, align, space, straighten, undo, locked

**Demo:** [demo/region/region-scope.mp4](../demo/region/region-scope.mp4)

### Ask AI about a region

**ID** `region-ai` · **Shortcut** `Z` · **Icon** `region`

Scope an AI run to one region and refuse outside edits.

1. Press Z and drag a rectangle around the part to change.
2. Choose Ask AI in the region bar and describe the change.
3. The model may only edit things inside the region.
4. An edit that reaches outside the region is refused.

**Keywords:** region, AI, ask AI, scope, selection, tidy, outside, refuse, prompt

### Ask AI and Tidy

**ID** `ai-tidy` · **Shortcut** `Ctrl+K` · **Icon** `ai`

Ask AI once; it draws, diagrams, annotates or tidies inside the scope you choose.

1. Press Ctrl+K, or choose Ask AI on the region or selection bar.
2. Select something or mark a region to limit where the AI works; with neither, it works on the whole canvas.
3. Describe what you want; the agent picks the drawing, diagram, annotation or tidy itself.
4. Press Tidy on the region bar to straighten things without AI. Press Ctrl+Z if you preferred the original.

**Keywords:** AI, ask AI, tidy, clean up, selection, whole canvas, region, scope, Ctrl+K

### Make your own style

**ID** `make-a-style` · **Shortcut** `Ctrl+Shift+P, Shift+Tab` · **Icon** `style`

Write a style board that tells the AI how your drawings should look.

1. Press Ctrl+Shift+P, press Shift+Tab to select Styles, then choose New style… and type a name.
2. On the style board, replace the example sections with your own examples.
3. Pin a number on each example that needs explaining, and write its note as text in the same group.
4. Click Save & compile; the bar shows Compiled (rules) while the AI pass runs, then Compiled (AI) or the error, or click Rules only to compile locally without sending the board to AI.
5. In Ask AI, open the Style picker and choose your style before you press Run.

**Keywords:** style, styles, look, guide, board, compile, Save & compile, default, AI, Ask AI, palette

## Replay & presentation

### Replay the drawing

**ID** `replay-drawing` · **Shortcut** — · **Icon** `replay`

Watch the drawing redraw itself stroke by stroke.

1. Choose File > Replay drawing.
2. Press Space to play or pause, and drag the scrubber to seek.
3. Scenes and frames become marks; [ and ] jump between them.
4. Esc leaves the replay.

**Keywords:** replay, drawing, animation, play, pause, scene, speed, scrub, video

### Present full screen

**ID** `present` · **Shortcut** `F5` · **Icon** `present`

Show full-screen slides built from scenes, frames, or the page.

1. Press F5, or choose File > Present.
2. Scenes, then frames, then the whole page supply the slides.
3. Right or Space goes forward; Left or Backspace goes back.
4. Press R to replay a slide; drag to point with the laser.
5. Press H to show only the slide navigation, or hide the presenter bar.

**Keywords:** present, presentation, slides, full screen, F5, laser, slide, scene, frame

### Frames & scenes

**ID** `frames-scenes` · **Shortcut** `F` · **Icon** `scene`

Use frames for layout and scenes as camera views.

1. Press F to place a frame, or drag with the Frame tool.
2. A frame is a visible box for a section of the drawing.
3. Pick the Scene tool and drag a view; Shift frees the ratio.
4. Open Layers > Scenes to rename, reorder, or set replay timing.

**Keywords:** frame, scene, camera, slide, presentation, replay, suggest scenes, layers, shift

## Export

### Export PNG, SVG, PDF

**ID** `export-drawing` · **Shortcut** — · **Icon** `export`

Export PNG, SVG, or PDF with the crop, theme, and size you pick.

1. Choose File > Export… and pick PNG, SVG, or PDF.
2. Choose the crop: Drawing, Page, or Selection.
3. Pick a theme and, for PNG, a size up to 4,096 pixels.
4. Pick a destination; the new file never replaces another one.

**Keywords:** export, PNG, SVG, PDF, crop, page, selection, theme, size, dark, light

### Export MP4 or GIF

**ID** `export-replay` · **Shortcut** — · **Icon** `video`

Render a replay video with an optional drawn app window.

1. Choose MP4 or GIF in File > Export…, or Export… on the replay bar.
2. Set the length from 2 to 60 seconds.
3. Turn on Pen tip to keep the moving pen in the crop.
4. Choose a fixed camera or scenes, and an optional app window.

**Keywords:** export, MP4, GIF, video, replay, camera, scenes, captions, app window, pen tip

**Demo:** [demo/region/real-ai/fish-replay-via-mcp-chrome.mp4](../demo/region/real-ai/fish-replay-via-mcp-chrome.mp4)

### Render from the CLI

**ID** `headless-export` · **Shortcut** — · **Icon** `cli`

Export stills or video from the command line, no window.

1. Run crtalo --headless-document drawing.json --export out.png.
2. Add --snap for the window UI, or --canvas-only for ink alone.
3. Set --theme, --size, and --fit or --view for repeatable framing.
4. Use --video out.mp4 for a replay; video needs ffmpeg.

**Keywords:** headless, command line, CLI, export, snap, video, ffmpeg, --export, --snap

## Files & recovery

**Try switching between drawings**

1. Open a drawing with **Ctrl+O** and zoom in on a detail.
2. Press **Ctrl+N** to start a blank drawing. Press **I** to insert a picture into it.
3. Press **Ctrl+Shift+Tab** to return to the detail at the same zoom. Press **Ctrl+Tab** to go back to the picture.
4. Toggle **Open images** beside **File**. Use the sidebar to select a drawing even when its pill doesn't fit in the strip.
5. On the new drawing, press **Ctrl+W**. Choose **Cancel** to keep editing, then **Ctrl+S** to save.

### Open & save dialog

**ID** `file-dialog` · **Shortcut** `Ctrl+O / Ctrl+Shift+S` · **Icon** `file`

Browse by preview, filter fast, and save under a free name.

1. Press Ctrl+O to open, or Ctrl+Shift+S to save as.
2. Recent drawings show as previews; type to filter the list.
3. Alt+↑ goes up a folder, Alt+← goes back, Ctrl+L types a path.
4. A taken name is refused; New folder makes one.

**Keywords:** file, open, save as, dialog, recent, folder, preview, filter, new folder, path

### Named versions

**ID** `history-versions` · **Shortcut** `Ctrl+Alt+S` · **Icon** `history`

Save named snapshots and preview or restore them later.

1. Save the drawing first; versions live in its .history folder.
2. Press Ctrl+Alt+S, name the version, and save it.
3. File > History… lists versions newest first.
4. Restoring first saves the current state as Before restore.

**Keywords:** history, version, versions, named, restore, preview, rename, snapshot, before restore

### Recover unsaved work

**ID** `autosave-recovery` · **Shortcut** — · **Icon** `recovery`

Autosave saved files and recover unsaved work after a crash.

1. Saved drawings autosave with an atomic replace.
2. Untitled drawings keep a recovery copy every 30 seconds.
3. The next start offers the newest copy from a closed window.
4. Discarded copies go to trash and are cleared after seven days.

**Keywords:** recovery, autosave, crash, unsaved, restore, 30 seconds, recovery folder, trash

## Share & collaborate

### Share a drawing live

**ID** `live-share` · **Shortcut** — · **Icon** `share`

Draw together on one drawing, straight between computers, with a link.

1. Click Share at the top right; the join link is copied.
2. Send the link only to people you want in the drawing.
3. They paste it under Open > External and choose Connect.
4. Everyone sees each other's cursors; edits save to your file.
5. In the Share popover, pick Can edit or View only, or Stop sharing.

**Keywords:** share, live share, collaborate, together, link, join, guest, host, p2p, view only, cursor, external

See [Live Share](features/live-share.md) for access, connections and privacy.

## Chats & service

### Connect chats with MCP

**ID** `chat-mcp` · **Shortcut** — · **Icon** `mcp`

Run the local service so chats can create drawings.

1. Create a token file that only you can read.
2. Run bin/install to install the app and the skill.
3. Start the service with --serve, --port, and --token-file.
4. Add the crtalo-headless server to OpenCode and restart the chat.

**Keywords:** MCP, OpenCode, chat, service, token, server, connect, skill, 127.0.0.1, 7332

### Chats draw live

**ID** `live-window` · **Shortcut** — · **Icon** `live`

Let chats draw in the open window, only when you allow it.

1. Open Settings with the gear beside AI.
2. Under Agent connections, turn live drawing On.
3. A chat's drawing is staged here as one undo step when it finishes.
4. Turn it off any time to stop chats drawing in this window.

**Keywords:** live, chat, OpenCode, window, settings, toggle, off, permission, draw

### Workspace leases

**ID** `workspace-leases` · **Shortcut** — · **Icon** `region`

See the area a chat's workspace holds, and release it when you need it.

1. A workspace a chat is building holds its area: the window frames it with the workspace's short name and the time left.
2. Your own edits inside a leased area are refused until the workspace commits, is discarded, or expires.
3. The AI panel lists each lease with a Release button.
4. Releasing frees the area; the workspace's next call and its commit are refused, but it can still be discarded.

**Keywords:** workspace, lease, claim, locked, area, release, region, commit, discard, chat

### HTTP headless jobs

**ID** `http-jobs` · **Shortcut** — · **Icon** `http`

Submit a plan or prompt, poll the job, and read results.

1. POST /v1/jobs with the bearer token and a plan or prompt.
2. The service answers 202 with a job ID.
3. GET /v1/jobs/{id} shows queued, running, or done.
4. Fetch files from /v1/jobs/{id}/files/{name} with the same token.

**Keywords:** HTTP, API, job, jobs, POST, plan, prompt, poll, artifact, curl, 202

### Drawing tools for chats

**ID** `mcp-tools` · **Shortcut** — · **Icon** `tools`

Give a chat tools for drawing, diagrams, layout, and export.

1. Every action is a JavaScript program in the script tool: canvas.<tool>(args) edits, and crtalo.<name>(args) opens and exports.
2. Open a drawing with crtalo.open in a service-level run, then draw in stages with canvas.draw, canvas.fill, and canvas.look.
3. For a diagram, use canvas.shapes with lane, database, and erd_table, then canvas.revise or canvas.layout_align.
4. Finish with canvas.finish in a drawing run, and export with crtalo.export in a service-level run.
5. Pass the latest revision in each drawing run; a stale one reads the drawing but changes nothing.

**Keywords:** MCP, tools, script, canvas, crtalo.open, draw, fill, look, shapes, diagram, revise, tidy, export, skill

### Resolve a conflict

**ID** `headless-conflict` · **Shortcut** — · **Icon** `conflict`

Keep both versions and adopt the one you choose, by digest.

1. Headless drawings and editor windows do not sync automatically.
2. If the editor saved first, headless refuses to overwrite either file.
3. Save the chosen file and its assets somewhere safe.
4. Adopt it with `crtalo.open` (`id`, `accept_external`, the revision, and the exact digest).

**Keywords:** conflict, headless, editor, accept_external, digest, revision, merge, backup, baseline

### Import a drawing copy

**ID** `import-copy` · **Shortcut** — · **Icon** `import`

Read one folder and start a drawing from a copy.

1. Start the service with --import-root DIR.
2. Without that flag, importing is off.
3. crtalo.import_copy makes a new drawing from a copy of one JSON file.
4. The original is only read, never written or moved.

**Keywords:** import, import_copy, import-root, copy, headless, folder, read-only, 64 MiB

## Stamps & reuse

### Save & place stamps

**ID** `stamps` · **Shortcut** `Ctrl+Alt+K` · **Icon** `stamps`

Save a selection as a named stamp and place it again.

1. Select the elements to reuse, press Ctrl+Alt+K, and type a name to save the stamp.
2. Open Stamps and click one to place an independent snapshot at the pointer.
3. The panel shows each stamp's kind and its colour swatches.
4. Select a placed copy and use Stamp colours in the inspector to recolour it; Reset to stamp defaults restores it.
5. Edit in the stamps panel renames a stamp's colours and changes their defaults for new copies; placed copies keep theirs.
6. Rename or delete a stamp from the same panel.

**Keywords:** stamp, stamps, reuse, library, save selection, place, named, Ctrl+Alt+K, kind, colour, colours, palette, recolour, swatch

### Reusable components

**ID** `components-reusable` · **Shortcut** `Ctrl+Alt+Shift+L` · **Icon** `stamps`

Make a linked master once and place instances that follow it.

1. Select the parts and press Ctrl+Alt+Shift+M to make a master, or open Components with Ctrl+Alt+Shift+L.
2. Insert linked instances from the panel; each instance keeps its own parameters.
3. Edit an instance for that instance only; the edit becomes an override on update.
4. Use Update master from instance, or Adopt to master in the panel, only when every instance should follow that edit.
5. Refresh instances with Update component or Update all components; stamps stay independent snapshots.

**Keywords:** component, components, master, instance, reusable, library, token, style, parameter, override, adopt, Ctrl+Alt+Shift+L, Ctrl+Alt+Shift+M
