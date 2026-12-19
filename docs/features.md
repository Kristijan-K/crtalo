# Feature tour

[Back to README](../README.md)

The latest published release is 0.16.2; [CHANGELOG.md](../CHANGELOG.md) lists what is in each release and what is still Unreleased.

## Drawing and ink

![The fox drawing in the dark theme](../demo/fox-dark.png)

Pick a tool with a single key (full list in [Keyboard shortcuts](keyboard-shortcuts.md)). The pen draws with three brushes (pencil, ink and marker) and four hands: clean, careful, sketch and loose. Each new pen stroke records its points and timing. A verified tablet pen's pressure varies the width of pen and highlighter strokes, both while the stroke is drawn and after it is committed. A firmer press makes a Pencil stroke darker, in the canvas, in exports and in replays, and tilt widens a Pencil stroke. The **Pen pressure** switch in Settings → Drawing & input turns that off, so strokes keep the tool's uniform width. Crtalo does not invent pressure when the device does not give it.

**Stroke smoothing** decides whether a freehand pen stroke is path-smoothed. Its switch in Settings → Drawing & input, and in the Pen brush flyout, sets the default for new strokes. The style panel's SMOOTHING row changes the selected freehand strokes in one undo step; off keeps the recorded points and sharp corners.

**Hold to shape** is off by default. Turn it on with `Alt+Shift+G`, the Command Palette's "Toggle hold to shape", or the Pen brush flyout. After a pen stroke has been held still for about 420 ms, a dimmed ghost of the line, rectangle or ellipse it would become appears before release. Holding **Shift** at release converts it at once, even when the setting is off; holding **Alt** at release keeps the stroke freehand.

The **style panel** sets stroke, fill, width, opacity, dash and fill style for new and selected elements. It has palettes, a recent-colours row and a hex field. A **My hand** calibration (Settings) measures your own handwriting from six strokes. Choose the **Mine** hand to draw with it.

## Shapes and diagrams

Rectangles, ellipses, diamonds, lines, arrows, text, sticky notes, frames and UI pieces (button, input, card, navbar) are all editable. Creating a frame around existing shapes adopts them; moving, aligning, distributing or rotating a frame carries its contents, and dragging shapes into or out of a frame updates membership. Arrows bind to shapes at their ends and follow them when they move. Draw an arrow or line by dragging, or click its start and then click its end; the shapes it will bind to are outlined before the second click, and Esc cancels. A vector **shape** element draws a stencil from path parts in a unit box (outline, stroke, ink and fill paints, with optional inside, below, above or right labels) and is laid out like any other shape. Elements can carry named **ports**: arrows bound to a port keep their anchor as a fraction of the box, so the connection follows resizes. While you drag a connector end, port dots appear on elements under or near the pointer and the end snaps to a port within 12 screen pixels; hold **Alt** to skip port snapping and bind to the shape edge as before. Hold Space and drag to pan with any tool. Selection has handles for resizing and rotation. Snapping, alignment, distribution and grouping help with layout. Layers lists everything in order, and you can reorder frames there.

Bundled **shape packs** — Flowchart, BPMN 2.0, C4 model, Network, Cloud (generic), Kubernetes, AWS, Azure, GCP and UML — ship compiled into Crtalo: standard flowchart symbols, BPMN events with their markers, tasks, gateways and data, UML use case, structure, state and activity shapes with default relationship presets, C4 people, systems, containers, components and boundaries with colour tokens, line-icon network shapes, vendor-neutral cloud services and original Kubernetes, AWS, Azure and GCP pictograms. Every stencil is a unit-box vector drawing in the current hand, with keywords, categories, default size, label placement, ports and style; a placed shape saves its own outline and ports in the drawing. Validate, install, remove, list and build local packs from SVG folders with `crtalo pack …`; see [Shape packs](features/shape-packs.md). Icon packs place either in a faithful **Picture** look or a hand-drawn **Ink** look with a translucent marker wash, and **Change look** swaps a placed icon in place while keeping its label, ports and connections. Scripts search packs with `canvas.stencils`, place stencils or raw `parts` as `shape` items (with `look: 'picture' | 'ink'` for icons), bind arrows to named `port`s, set ports with `canvas.revise` `ports` and swap a shape in place with `canvas.revise` `stencil`; `crtalo.packs()` lists the installed packs. See [Shape packs](features/shape-packs.md).

The **Insert ▾** menu at the end of the toolbar (`/` to open) offers horizontal and vertical swimlanes, a database cylinder, ERD and ordinary tables, a timeline, a chart, Markdown, code, a UML class (under UML ▸ Class), UI components and images. Each row shows its direct keyboard shortcut at the right, or you can press `/` followed by a single letter while the menu is open. These actions live in Insert only, so the toolbar and its More menu never repeat them. For structured inserts choose the starting number of parts: swimlanes default to 3; ERDs to 2 fields; tables to 4 rows (including the header) and 3 columns; and timelines to 3 lanes and 2 tracks. Use the −/+ buttons or type a whole number, then choose Insert. You can edit the result afterwards too.

Each swimlane is a separate editable element: double-click a name, resize with handles, or duplicate a lane to add one. Dragging a lane moves it freely, so it can overlap the others. To reorder, select a lane and right-click it: **Move lane up or left** and **Move lane down or right** swap it with its neighbour in the stack, and **Insert lane above or left** and **Insert lane below or right** add an empty lane beside it. Dropping a shape in a lane makes it a member; moving the lane moves its members, and rotating it turns its unlocked members about its centre. Drag a member out to detach it or into another lane to move it. Cross-lane arrows stay bound to the shapes rather than either lane.

**Layers** is an object list, not a set of shared Photoshop-style layers: every shape, stroke and image has its own row so it can be selected, renamed, hidden, locked or reordered independently. The top rows are generally in front. Colour washes (fill areas, highlighter and hatch) are painted behind normal objects, but a frame stacks like any other object, so bringing it to front lifts it over a picture. Double-click a row to rename it. Select several objects and group them with Ctrl+G (Ctrl+Shift+G ungroups): they then select together, though their individual rows remain in the list. Scenes have a separate show/hide control and appear in their own section.

Double-click a newly inserted ERD table to edit it, or select it and choose **Edit text** in the style panel (Ctrl+E). The first line is its title (a multiline title appears as a JSON-quoted string). Existing fields appear as `#1 name | type | PK/FK`; keep each `#number` with its field when renaming or moving it. Add a field on a new line as `+ name | type | PK/FK`. The numbers are edit-session markers, regenerated when the editor opens; they identify the original rows rather than their position after a reorder. Ctrl+Enter saves; Esc cancels. Drag an arrow to a table row to bind it. Deleting a referenced field is refused until its relationship is detached or deleted; a `+` replacement is a new field, never an implicit rename. Existing imported tables remain unchanged and use the same renderer.

Select a connector and open **More** in the style panel to set each end to **0..1** (circle and bar), **1** (two bars), **0..*** (circle and crow's foot) or **1..*** (bar and crow's foot). The older **one** and **many** styles retain their previous appearance. Mermaid ER import and export preserve the four optionalities. The same **RELATIONSHIP** section presets the ten UML relationships (association, directed, generalization, realization, dependency, aggregation, composition, include, extend, transition): choosing one writes its dash and heads — including hollow paper-filled generalization/realization triangles and aggregation diamonds — and keeps the relationship meaning when the line style is changed by hand; **None** clears the meaning. **Start text** and **End text** place multiplicity or role text beside the ends; click an end label to select the connector and double-click it to edit it. `canvas.shapes` and `canvas.revise` accept `relation`, `start_label`, `end_label` and the `triangle_open` and `diamond_open` heads.

A **UML class** is a structured box you can insert from the Insert menu's **UML ▸ Class** submenu (`/`, then `Y`, then `C`). It saves a name, kind (class, abstract, interface, enum or record), stereotypes shown as `«...»`, attributes, operations and enum literals. Select it for a small bar that adds **+ Attribute** or **+ Operation** and picks the kind; the box height follows its content and long member lines are clipped with an ellipsis (the inspector reports `label_clipped`). An abstract class's name and abstract members are set in italic in the class's regular font (and abstract members are also marked `{abstract}` in the text editor); static members are underlined. Double-click a member row to edit just that row inline, or double-click the header/box (or press Ctrl+E) to edit the whole class as text, with one `--` separator between attributes and operations (and an optional third for enum literals):

```text
«entity» Order
kind abstract
--
#1 - id: OrderId
#2 - lines: List<Line> {static}
+ total: Money
--
#3 + place(): void {abstract}
```

Keep each `#number` to preserve a member's stable id while renaming or reordering; new lines without a marker become new members, and `{static}`/`{abstract}` mark those flags. Every member id is a mark an arrow or pin can bind to at the row's left or right edge; deleting a member that is still bound is refused with the arrow or pin id. In `canvas.shapes`, an arrow end of the form `{id: class_id, field: "place"}` resolves the member by name to its mark. The inspector also flags generalization cycles (`uml_inheritance_cycle`), a part composed by two wholes (`uml_composition_two_owners`), unnamed classes (`uml_unnamed_class`) and a relationship whose heads no longer match its preset (`uml_relation_heads_mismatch`).

A **Timeline** is a life or project story on a time axis. Its lanes are columns such as Home, School and Work. Its tracks are people or systems, drawn as coloured lines that can move between lanes, split, merge or end, and its events are labelled dots. The source is plain text (`timeline`, then `lane` and `track` lines, then lines such as `2008 move ana work First job`), so you can double-click to edit it, select it and choose **Edit text** (Ctrl+E), paste it, or send it with `canvas.place`. A source error is shown in the box with its line number. Select a timeline and use **Edit timeline** in its bar to add, rename or remove lanes, tracks and events, or **Edit source** for the whole text; every change keeps the timeline's place and its milestone arrows. `canvas.timeline_edit` makes the same change in place. See `skills/crtalo/timeline.md` for the full format.

A **Diagram block** keeps Mermaid or D2 source text and draws it as ordinary shapes, labels and arrows. Insert one from the Insert menu (`/` then `G`), or paste supported Mermaid or D2 text: the paste defaults to one block and offers **Shapes** beside it in the chooser. Double-click the block or select it and press **Ctrl+E** to edit its source in place; a live preview re-lays it out after a short pause when the text parses, otherwise the last good drawing stays and the error line shows in the editor. The diagram bar shows the language (`Mermaid` or `D2`), sets the layout direction, **Re-layout** (clears dragged node positions), **Fit box** (resizes to the diagram's natural size), **Convert to D2** / **Convert to Mermaid** (rewrites the block's source in the other language with one undo step, keeping dragged node positions; charts and invalid sources are refused), **Copy source**, warnings, and **Convert to shapes** (replaces the block with the loose shapes and arrows a paste would make, as one undo step). With a block selected, click a node inside it to select it (a dashed highlight) and drag it into place, nudge it with the arrow keys, or press Esc to return to the block; dragged node positions survive source edits. External arrows can bind to a node inside a block with `{id: block, mark: node id}`. D2 support covers the documented subset (nodes, quoted labels and block strings, arrows and chains, containers, direction, shapes, `sql_table` ERD tables, class and sequence diagrams, styles and classes); unsupported constructs are reported as warnings. Double-click still opens the source editor; `canvas.diagram` edits fields and lanes, and `canvas.place` can add a `mermaid` import when loose shapes are wanted.

### Diagram blocks from a program

Keep a diagram as a block when its text owns it — for example a flowchart mirrored in a README or a diagram edited as text over time; use loose shapes when the layout is heavily art-directed or mixes other elements. `canvas.place({diagram: {lang: 'mermaid' or 'd2', text}, at, box})` places a block (or `{mermaid: text, keep: true}` as the shorthand; without `keep`, `mermaid` still imports loose shapes). `canvas.diagram_edit` changes its `text`, `lang` (converting between Mermaid and D2 keeps node positions), `direction` (`down`, `right`, `up`, `left` or `auto`), `relayout` (clears dragged positions) or `place` (`{node id: [x, y]}` fractions of the box), or `convert: 'shapes'` replaces it with the loose import in one step and one undo; a parse error names its line, and removing a node an arrow or pin is bound to is refused with that arrow or pin id. `canvas.diagram_source` prints a block or loose selection as Mermaid or D2, and `get_state`/`query` full report the block's `diagram` with `lang`, node and edge counts and warnings. The skill's `diagrams.md` has the full D2 subset table. Supported Mermaid sources are flowchart, sequence, state, class, ER, pie and xychart; D2 supports nodes, quoted labels and block strings, arrows and chains, containers, direction, shapes, `sql_table` ERD tables, class and sequence diagrams, styles and classes, with unsupported constructs reported as warnings (layers, scenarios and steps are ignored with a warning to use scenes). `canvas.diagram` edits ERD fields and lanes, not diagram blocks.

## Animated flow

Connectors can carry an **animated flow**: moving dots, dashes, comets or pulses along a line or arrow to show which way requests, data or money move and in what order. Flow is a style property of the connector, so copying a style carries it and each change is one undo step. Select a line or arrow, open **More** in the style panel and use the **FLOW** row to choose **Off**, **Dots**, **Dashes**, **Comet** or **Pulse**. With flow on, the same group shows **Direction** (→ forward, ← reverse, ↔ both), **Speed** chips **Slow 40**, **Normal 90** and **Fast 200** plus a slider from 5 to 1000 world units per second, and **Colour** swatches (`auto` uses the connector's stroke colour). With a connector creation tool active, changes to a selected connector also set the defaults for new connectors. **Add flow to selected connectors** in the command palette gives every selected connector without flow the default dots flow as one undo step. Flow is offered on lines and arrows only.

Particles ride along the visible shaft and stop at the arrowhead, fading in and out near both ends. **Dots** are filled circles (the default); **Dashes** are short moving segments; **Comet** is a head dot with four fading trailing dots; **Pulse** sends one dot along the connector, pauses 0.4 s at the end and repeats. Set every setting from code with `flow` on arrows in `canvas.shapes`, or in `canvas.revise` `style`: `true` uses the defaults, `false` removes flow, and an object sets any of `look`, `speed` (5 to 1000, default 90), `spacing` (8 to 2000, default 36; `pulse` ignores it), `direction` (`forward` by default, `reverse` or `both`), `color` (`#rrggbb` or a `$token`; default the connector's stroke), `size` (1 to 6, a multiple of the stroke width, default 2.2), `scenes` (up to 64 scene ids) and `delay` (0 to 60 seconds, default 0). `canvas.query` filters connectors by `has_flow`, and `canvas.get_state` reports a connector's `flow`.

Flow moves in the editor, presentations, replays and MP4 and GIF videos; still exports never draw particles. In the editor every flowing connector animates from the window's clock and ignores `scenes` and `delay`, so you can see it working. The particles are drawn in an overlay above the static connector, never re-rasterizing its tile: the overlay is hidden during drags, pans and zooms, the animation pauses after 60 seconds without input, and the next input starts it again. A connector being dragged draws its own particles on the moving shape so they follow the drag. **Settings → Drawing & input → Animate connector flow** (on by default, also **Toggle connector flow animation** in the command palette) turns animation off in the editor and in live presentations, leaving the particles drawn but frozen; replays and MP4/GIF videos keep animating. At most 300 flowing connectors animate in one frame; above that the status line says "Too many animated connectors; showing 300".

In a presentation or a scene replay or video, a flow with `scenes` runs only while one of those scenes is the current slide (or on screen), starting `delay` seconds after that slide begins. A flow without `scenes` runs for the whole show or video after its delay. In a document replay, a connector's flow starts once its own pen reveal has finished, plus its `delay`; finished-document holds and the closing overview keep animating until the video ends. Select a scene in the Scenes panel and choose **Flows in this scene…** to tick which flowing connectors run on that slide: unticking a flow that ran in every scene writes the remaining scene ids to its `flow.scenes` list, and a flow always runs in at least one scene (turn its flow off in the style panel to stop it entirely). Deleting a scene drops its id from the flows that named it, and an unknown scene id is removed with a warning when the drawing is saved.

PNG, SVG, PDF, Copy as PNG and `canvas.look` never draw flow particles: the connector looks exactly as it does without flow. MP4 and GIF videos animate flowing connectors by default; `crtalo.export` takes `flow: false` for those formats to turn them off (the command line renderer takes `--replay-flow off`), and still formats refuse `flow` with "flow only moves in videos". There is no animated SVG.

## Paste anything

Paste at the pointer with Ctrl+V. Crtalo reads what you pasted, places its best guess and shows a small chooser (for example **Shapes**, **Code**, **Picture** or **Text**) so you can switch the reading. It understands:

- Mermaid diagrams such as flowcharts, sequence, state, class and ER diagrams (and pie or xychart) and D2 sources, as an editable **Diagram block** that keeps its source; the chooser's **Shapes** row beside it lays the same source out as loose shapes with bound arrows
- SQL DDL, docker-compose and OpenAPI, as editable diagrams with bound arrows
- Crtalo and Excalidraw JSON
- SVG (including XML prologs, `data:image/svg+xml` URIs, and offered SVG MIME types), PNG, JPEG, WebP, single `data:image/...` HTML pictures, and image files
- Chart DSL (`chart ...`) as native charts
- CSV, Markdown, HTML and JSON tables (arrays of objects or `{columns, rows}`), as editable tables
- Markdown text, as a Markdown note: headings, lists, code, tables and links rendered as formatted text
- Code, as a code card with syntax colours and line numbers
- URLs and plain text, as cards or text

Pasted diagrams, tables, charts and imported documents adapt their fills, strokes and text colours to your active theme with WCAG contrast protection.

Files work the same way. A `.md` or `.markdown` file becomes a Markdown note, a `.txt`, `.log` or `.text` file becomes a note that shows its text exactly as written, and a `.csv` or `.tsv` file becomes an editable table.

![A Mermaid ER diagram pasted into Crtalo, drawn as editable tables and relationships](../demo/paste-er-diagram.png)

Files dragged in from a file manager do not reach native Wayland windows yet (see [Current limitations](limitations.md)).

## Smart Import

**File → Import document…**, the Command Palette, or pasting/dropping a single `.pptx`, `.pdf` or `.xlsx` file opens the Smart Import window (pasted document extensions such as `.drawio`, `.docx`, `.odp`, `.ods`, `.vsdx`, `.ipynb` and `.excalidraw` open it too). Choose slides, pages or worksheets (with range and hidden-unit opt-in), convert and review the converted result, then import once as one undoable edit. The review shows an **Original** pane beside the **Converted preview**, at one shared zoom and stacked in a narrow window: a real source render appears only when the backend can render that unit safely (PDF pages with the local renderer), and otherwise the Original pane says why it was not rendered instead of substituting the converted result. PowerPoint slides and PDF pages become explicit scenes with editable text, shapes, tables, charts and embedded images; workbooks become named sections with editable tables and charts. Secondary readers add draw.io, Visio, Word, OpenDocument, Excalidraw, HTML, JSON, notebook and Marp Markdown files through the shared backend and MCP document functions. AI redraw of individual units is optional and needs a configured agent, with the automatic result always kept as fallback. Paste as… offers only the clipboard readings actually present. Limits: 64 MiB per file; encrypted, legacy and macro files are refused; optional local `pdftoppm` improves preserved PDF regions; no Office runtime or network is used. MCP agents can call `crtalo.documents.inspect/status/prepare/discard` and `canvas.documents` to import a prepared plan when the service runs with `--import-root` (that folder is also the only place `crtalo.import_copy` and path-based merges may read from). See [Smart Import](features/smart-import.md).

## Images and annotation

Press **I** (or choose **Image** in the Insert menu) to pick a picture file with the desktop's file chooser; PNG, JPEG, WebP and SVG are offered, and the picture is placed centred on the pointer. The same checks as paste and drop apply: it must be a regular file of at most 32 MB whose contents decode as a picture, and it is embedded in the drawing file.

Select a picture to show the image toolbar:

- **Crop**: drag a rectangle, then Enter applies it or Escape cancels.
- **Redact**: each drag adds a solid black block. Export destroys the pixels under it.
- **Blur** and **Pixelate**: each drag adds a blurred or mosaicked region; exports redraw it that way. Pick **Light**, **Medium** or **Strong** beside the tools. Blur and Pixelate hide things from a casual look only and can sometimes be reversed: they are not redactions. Use **Redact** for secrets.
- **Spotlight**: dims everything outside a rectangle you drag, to 35% black.
- In Redact, Blur or Pixelate mode, **Alt+click** inside an existing region of that kind removes the topmost one.
- **Reset** appears once the picture has a crop, a redaction, a blurred or pixelated region, or a spotlight, and removes them.
- **Colours** (SVG pictures only, in the inspector): each colour the file uses is a swatch showing the colour it is drawn in. Press one, then pick from the palette or type a hex value; the picture is drawn in that colour on the canvas and in every export. A colour the file draws with transparency (such as `#ff000080` or `rgba(…)`) is listed by its hue, and a swap keeps that transparency. The file itself is not changed, and **Reset colours** brings back its own colours. **Convert to shapes** replaces the picture with its shapes, scaled into the same box, grouped and in the colours it is drawn in; one Undo puts the picture back. An SVG picture is drawn again at the zoom you view it at, so it stays sharp when you zoom in.

Pins, callouts, drawing over a picture and locking use the normal tools: the Pin tool (**N**), the Callout tool (**K**), the Pen, and the right-click menu's **Lock**. A picture traced by `canvas.picture` shows **Stop tracing** in its right-click menu, which restores its opacity and lock.

`canvas.picture` applies the same crop, redaction, blur, pixelation, spotlight, trace and reset to one picture in draw mode. A redaction or obscured region is a property of the picture, not a separate box: SVG, PDF, PNG and MP4 exports draw a redaction's area black, and blur or pixelate the region's own pixels the same way in every output. `blur` and `pixelate` take an optional `strength` of `light`, `medium`, `strong` or 0.006–0.08. Blur and pixelate hide things from a casual look only; they are not a redaction. The source image file is not changed, and Reset brings the area back, so redaction protects an export rather than securely deleting the original. To destroy the original pixels, edit the source picture outside Crtalo before placing it.

Marks drawn over a picture belong to it. They move, scale and delete with it. Ctrl+Shift+C copies the selection, or the whole drawing, as a PNG.

Pins are numbered markers on anything: a picture, code card, table, shape, lane or the blank canvas. Press **N** (the Pin tool) and click. Pins on a picture count on their own, 1, 2, 3 for that picture. All other pins, on the canvas, a box, a code card or any other element, count 1, 2, 3 across the drawing, so a walkthrough reads in one sequence. A pin belongs to what it is on and moves and deletes with it. Escape returns to the pointer. **Renumber pins** in the right-click menu puts a series back in order: the series of the selected pins or picture. It is offered when a pin, or a picture with pins, is selected. A pin placed with `canvas.pins` can carry a note.

The Callout tool (**K**) works on anything too: drag from a spot on a picture, a code line, a table row, a shape or the canvas to a note, which opens for typing, or release on another element such as a screenshot to point at it.

To mark up a screenshot straight from the command line, use `crtalo annotate`. On Omarchy you can bind a region capture to it:

```bash
grim -g "$(slurp)" - | crtalo annotate -
```

`crtalo annotate FILE.png` opens a new untitled drawing with the picture at 100% (fitted if larger than the window). `crtalo annotate -` reads a PNG, JPEG or WebP from standard input, up to 32 MB.

![A screenshot from a grim capture, annotated with steps, a redaction and a callout](../demo/annotated-screenshot.png)

## Code and tables

Code cards show syntax-coloured code with line numbers and highlighted lines. Arrows can bind to a single line of a code card. Tables are editable grids. Both render and export like other elements. In a replay their text appears with the finished card; the replay does not type the code in.

## Markdown notes

A Markdown note renders its source as formatted text: headings, emphasis, inline code, code blocks, lists, quotes, tables and links (shown as their text, since a note cannot be clicked on the canvas). Insert one from the Insert menu, or paste or drop Markdown. Double-click a note to edit its source, or select it and choose **Edit text** in the style panel (Ctrl+E); Ctrl+Enter saves and Escape cancels.

A note whose text is taller than it is scrolls with the mouse wheel in the window. Scrolling is not saved, not undoable and not part of the drawing: exports (PNG, SVG and PDF), Copy as PNG, replay, presentation and the version preview always show the top of the note. Ctrl+wheel still zooms.

## Slides and presentation

F5 or File > Present shows the drawing as a sequence of fitted views, with the editor controls hidden. **Scenes** take precedence, in their numbered order; if there are no scenes, frame objects supply the views in document order; if there are neither, the whole drawing is one view. Arrow keys, Space or a click go to the next slide; Left, Up, Backspace or PageUp go back. R replays the current slide. Dragging draws a laser trail, and a click goes to the next slide. Esc leaves, and the drawing's own view is unchanged.

**Auto-advance** moves the show on by itself. Turn it on in **File > Presentation settings…** (or **Scenes panel > Settings**), and it is saved with the drawing. Each slide stays on screen for its slide time (`show_for`: the scene's own time, else the drawing's default of 5 seconds). The clock starts when the move to a slide lands. The presenter bar's play/pause button and P pause the clock and keep the time left, so resuming carries on from it. The bar's time is the current slide's; a slide with its own time shows "· slide". − and + change that time, in half-second steps below 2 seconds and whole seconds above: the slide's own time when it has one, else the drawing's default. Loop starts the show again after the last slide with a cut. Without Loop the show stops on the last slide and the bar stays up with "End · Esc to exit" until you move on or leave. Moving to another slide by hand restarts the clock there. R holds the clock while the replay is open, and the laser holds it until 2 seconds after the last point. Space still means next, so the timer never moves on by a key you did not press.

The presenter bar has three modes: Full, Pages (only the slide navigation and the counter) and Hidden (no bar at all, though a click still advances, and a short hint says H brings the bar back). H, or the bar's ▾ button, cycles them for this presentation only; nothing is saved. The drawing saves which mode a presentation starts with, set in **Presentation settings** or with `canvas.scenes`' `slides.controls`.

**Presentation settings** (**File > Presentation settings…** or **Scenes panel > Settings**) brings all presentation controls into one panel with real slide miniatures, an inline motion preview, per-slide **speaker notes** (private to the presenter, never painted or exported; toggle on screen during presentation with **N** or `slides.show_notes`), and slide-intro preferences: **Slide intro** (off by default for existing drawings), **Intro length** (1.5, 3 or 6 seconds), **Intro speed** (0.5×, 1× or 2×), and **Intro pencil** (visible/hidden). Effective intro time is the base duration divided by speed and clamped to 0.35–12 seconds. The equivalent `canvas.scenes` fields are `set[].notes` and `slides` (`intro`, `intro_duration`, `intro_speed`, `intro_pencil`, `show_notes`). Only the slide’s assigned elements are animated; the regular slide hold begins after the intro completes. Manual R replay also uses the saved intro speed and pencil visibility. Empty slides skip the intro. Non-default intro controls and speaker notes are feature-tagged so older versions refuse editing rather than discard them. These settings are saved with the drawing; the presentation bar remains discoverable with H, cycling Full → Pages → Hidden.

A **frame** is a visible box for laying out and labelling a section; without scenes, its bounds also define a slide. A **scene** is an invisible-in-export camera area, useful when you want presentation and replay views without drawing a box. Choose the Scene tool in the toolbar (or More), then drag an area; hold Shift for a free aspect ratio. Layers > Scenes shows the outlines and the scene list, where you can rename, reorder, delete, set replay holds/transitions, or use Suggest scenes and Apply. These are camera views of the same canvas, not separate pages or clipping masks, so nearby content can still appear around a view.

File > Replay drawing follows scenes (or frames) in order; the scrubber has numbered scene marks, and `[` / `]` or 1–9 jump between them. Panning or zooming stops following; **Follow** resumes it. For MP4 or GIF, Export offers a fixed or scene-following camera and optional scene captions. Scene hold and transition settings apply to the replay camera; presentation advances when you press a key, or by itself when auto-advance is on. Each scene can set how long it stays on screen (`show_for`, 5 seconds by default), and the drawing can set a default in `meta.slides`; `canvas.scenes` sets both. In the editor, the Scenes panel has a **Show for** on each scene and a **Slide time** for the drawing, and **Auto** gives back the default.

The replay bar has a **Draw / Slides** chip for a replay that follows scenes. Slides shows the finished drawing and waits on each scene for its slide time, so it hides the speed presets and the Hold stepper becomes **Slide time**. The chip's choice lasts for the session only.

![The showcase drawing with its elements on one canvas, in the light theme](../demo/showcase-light.png)

## Open images

**File > New**, **File > Open…** and recent drawings all keep your other drawings open in the same window. Use **+** beside the drawing pills to open another file, or **Ctrl+N** to start a blank drawing. To put a picture *inside* the current drawing, use **Insert > Image** (**I**) instead. See [Images and annotation](#images-and-annotation).

Click a pill to switch drawings. The active pill is filled, the drawing title or filename appears below the strip, and a dot marks unsaved changes. Only as many pills as fit are shown. Toggle **Open images** next to the **File** dropdown to see every open drawing in the sidebar, then click a row to switch.

- **Ctrl+Tab** cycles forward and **Ctrl+Shift+Tab** cycles backward. **Ctrl+1** through **Ctrl+9** select the first nine drawings in order.
- **Ctrl+W** closes the active drawing. If it has unsaved changes, choose **Save** to keep them, **Discard** to close without saving them, or **Cancel** to keep editing.

Each drawing keeps its own pan, zoom and undo history while open. Crtalo renders only the active canvas and uses cached previews for the sidebar. Finish or stop an active AI job or leave a Live Share session before switching. If you allow chats to draw in a window, switching drawings turns that permission off so a chat cannot edit the wrong drawing.

## Open and Save As

Ctrl+O (File > Open…) and Ctrl+Shift+S (File > Save as…) open Crtalo's own file dialog. On the left are your recent folders (up to 8) and the usual places: the Crtalo folder, Home, Desktop, Documents, Downloads and Pictures. **Other folder…** opens the desktop's folder chooser for anything else. The right side lists the current folder's subfolders and drawings, with each drawing's date and size (its images included). Hidden files and `name.assets` folders are left out.

- **Open** shows the selected folder's drawings as preview cards above up to 8 recent drawings. Type to filter both. Double-click a drawing, or select it and press Enter. A recent drawing that was moved or deleted is greyed out with a **Remove** button.
- **Save As** starts in the current drawing's folder, else the newest recent folder, and suggests a name that is free there. A drawing saved in a general folder goes into a **Drawings** folder inside it, made on the first save; the footer shows the full path. A folder that is already called Drawings, or Crtalo's own folder, is used as it is. Drawings already in the folder are dimmed. A taken name is flagged as you type, and saving under it is refused. You can make a **New folder**. Every drawing is one file with its images inside, so Save As has no Single file option.
- **Keys.** ↑/↓ move through the list, Enter opens or saves, Alt+↑ goes up a folder, Alt+← goes back, Backspace in an empty Open filter goes up, Ctrl+L types a path (`~` works), and Esc closes the dialog.

The File menu also lists the 5 most recent drawings, each with a small preview, the drawing's title (its file name when it has none) and how long ago it was opened. Recents are kept in `~/.local/share/crtalo/recent.json`, with each drawing's title, and are written only by the editor window. Snapshot, video and headless runs never read or change them; `CRTALO_RECENT_FILE` points a run at another list. A preview is drawn once in the background at 300×188 and kept in `~/.local/share/crtalo/thumbnails/` (about 10–30 KB each). A preview is drawn again when the drawing or the theme changes, and previews older than 30 days are deleted. Drawings over 4 MB get no preview.

## History and recovery

Ctrl+Alt+S saves a named version of a saved drawing next to it, in `<name>.history/`. File > History lists the versions, newest first. You can preview one read-only, restore it (the current content is first saved as a "Before restore" version) or rename it. The list is paged, so every version is reachable. Versions are not pruned automatically, so the history folder grows until you delete old versions yourself.

Autosave writes saved drawings to disk with an atomic replace, and it pauses if it detects an external change. An untitled drawing is never written as a document. While it has changes, Crtalo keeps a recovery copy every 30 seconds and on close. Saves and copies are synced to disk before and after the atomic rename. If the recovery folder cannot take the close-time copy, it goes to `$XDG_RUNTIME_DIR/crtalo-recovery/` or a private folder in the system temp directory. If nothing can be kept, the window stays open and says why; closing it again closes it anyway. The next start offers to recover the newest copy left by a window that is no longer running, from any of these folders.

**Single-file drawings.** Every drawing is one `.rune-canvas.json` file that carries its images inside the JSON, so the file alone is the whole drawing. Every save, named version and recovery copy embeds the images it uses. Each image is encoded once and its text is reused by later saves, up to 512 MB of text. On open, each embedded image is checked against its SHA-256 name (mismatches are skipped) and kept in `~/.local/share/crtalo/embedded-assets/`. An image may be at most 32 MB and a drawing's images 256 MB in total. Drawings are written as document version 3, which older Crtalo builds refuse to open, so open them with this build or later. Drawings from before (version 2, with a `name.assets/` folder) still open with their images; the next save writes them as a single file and leaves the old folder untouched, so you can delete it after checking. See [Files and folders](files.md).

## Replay

File > Replay drawing plays the whole drawing back as a pen writes it, with a replay bar. The replay is reconstructed from the document: Crtalo redraws the strokes and does not record the screen, the pointer or the keyboard. A timeline replays as a clock: a now line sweeps up the time axis and every track grows at the same moment. In `style threads` each track is a glowing thread that rises and scrolls, with its name on its head. You can pause, seek, pick the speed (up to 10×), independently show or hide the moving pencil, and export it as MP4 or GIF. Hiding the pencil does not stop or change the stroke animation; it applies while scrubbing and while changing replay options. Bar-initiated exports inherit the pencil visibility choice. Space toggles play; Esc closes the bar. Freehand strokes replay in the order they were drawn. Shapes reveal as outlines and then as their final, editable form. Plain labels (text, sticky notes, shape labels and pins) are written a character at a time; code, Markdown and table card text appears with the finished card.

A slideshow video (MP4 or GIF with scenes) skips the pen: the finished drawing stays on screen while the camera glides to each scene and waits there for its slide time. The headless MCP takes `style: "slides"` with `scene_hold` as the seconds on screen, and the command line takes `--replay-style slides`. The editor's Export dialog offers the same under **Style: Draw / Slides** (MP4 or GIF with scenes): in Slides, **Own times** or **Length** sets the length and **Slide time** overrides every scene, and the preview shows the slides' length.

## Stamps

Select elements and press Ctrl+Alt+K to save them as a named stamp. Stamps are reusable pieces you can place again from the stamps panel. They are stored in your data folder (see [Files and folders](files.md)). A stamp records what it is: one image, one shape (with its label) or a drawing of anything else, shown under its name in the stamps panel with the colours it uses as small swatches. The name dialog shows that kind and palette before you save. Agents can save part of a drawing with `crtalo.stamp_add`, which is the same save. A placed stamp is an independent snapshot: it keeps the saved look, group and connections between its own elements, but no link to a component master or named style — even when the stamp was saved from a component instance. Later edits to the original never change a placed stamp. A stamp also keeps its colours as named palette entries ("Colour 1", or names you give them), including the colours of SVG pictures as they are drawn. Select a placed copy and the inspector's Stamp colours section recolours its entries in that copy only, and Reset to stamp defaults restores them. Edit in the stamps panel renames a stamp's colours and changes their defaults for new copies; placed copies keep their own colours.

## Styles

A style is a short written guide to how a drawing should look (line, colour, light, words and composition). The AI reads it before it draws. Crtalo ships one, **Default**, and you can make your own from a style board: a drawing with examples, numbered pin notes and sticky notes that **Save & compile** turns into the guide. Save & compile always runs the rules pass, then sends the board to the AI agent for an AI pass by default; **Rules only** on the style board bar compiles locally and sends nothing. Pick a style in the Ask AI panel's **Style** picker, or from **Styles** mode in the command palette (Ctrl+Shift+P, then **Shift+Tab** once — twice reaches Templates — or click the Styles tab). Styles are guidance only: the request wins where it differs, and nothing is stored on the drawing. See [Styles](features/styles.md).

## Templates

The palette's **Templates** mode (Ctrl+Shift+P, then Shift+Tab twice from Commands, or click the Templates tab) lists your global template boards in `<data dir>/templates/<slug>/`. Choose **New template…** to create a clean template board tab, edit it like any drawing, and save with **Save template** (or Ctrl+S) — no compile step. In Templates mode, **Click** or **Enter** (or **Alt+I**) pastes fresh copies into the current drawing at the pointer, **Ctrl+click** or **Ctrl+Enter** starts a fresh untitled drawing from the template, **Edit** (**Alt+E**) opens the template board to edit, **Alt+D** duplicates it, and **Delete** twice (**Alt+Delete** twice) deletes it. See [Templates](features/templates.md).

## Reusable components

A **component** is the linked version of reuse. Select parts, press Ctrl+Alt+Shift+M (or use **Components**, Ctrl+Alt+Shift+L), and they become a master stored in the drawing with a linked instance in their place. Insert more instances from the panel; each instance has its own parameter values (such as its label) and its own overrides for the parts you deliberately changed, while everything else follows the master. Editing an instance changes only that instance — its manual edits become overrides on the next update — and only **Update master from instance** (adopt) writes an instance back into the master so every instance follows. **Update component from master** (Ctrl+Alt+Shift+U) refreshes the selected instances, **Update all components** (Ctrl+Alt+Shift+A) refreshes the whole drawing, and **Detach** (Ctrl+Alt+Shift+D) unlinks an instance while keeping its shapes. Masters also carry named connection points, and the same panel manages design tokens and named styles that instances reference with `$token` colours.

Masters live in one drawing. To reuse them elsewhere, export a library file and import it there — a manual snapshot (pictures travel in the sibling `.assets` folder), not an automatic sync; the two drawings then evolve independently. If an imported master has the same name but a different id as one already here, Replace refuses it: choose Keep both or Keep existing instead. See [Components](features/components.md) and the [panel contract](features/project.md).

## Export

File > Export opens one dialog for PNG, SVG, PDF, MP4 and GIF. For a PDF of a drawing with scenes, **Pages** chooses one page for the drawing or one page per scene, each drawn as presentation shows it, with its scene's label as the bookmark. **Content** chooses everything, only the elements the scenes hold (what a presentation shows), one numbered scene, or only the elements outside every scene; **Crop** then frames it to the drawing, the page or the selection. Choose light or dark; use the drawing's own proportions or an exact landscape/portrait size; set a replay length (2–300 seconds) and show the pen; and, for PNG, MP4 and GIF, render the app window around the drawing. Exports of a saved drawing start in an **Exports** folder beside its Drawings folder. The replay bar's **Export…** button opens the same dialog for the replay. `--export` (see [Command line](cli.md)) writes PNG, SVG and PDF, and the headless service writes all five formats. These formats are available:

- **PNG**: the chosen crop, in the chosen theme and without the dot grid. The output can be the drawing's own proportions or an exact size up to 4,096 pixels per side; the headless service defaults to 1,600 pixels on the longer side, while the command line keeps its 8,000-pixel limit. An empty drawing cannot be exported from the command line.
- **SVG**: vector paths with pictures embedded. A picture with a crop, redaction, blurred or pixelated region is embedded as pixels with them applied, never as its original file. An SVG picture with colour changes is embedded with them applied. The drawing keeps the untouched source image inside its file, so a redacted export is not proof that the original is gone.
- **PDF**: the same drawing as the SVG. SVG pictures are drawn as pixels at their size on the page. With pages per scene (`pages: "scenes"`, or **Per scene** in the dialog), a PDF has one page per scene, as a slide deck: each page is the scene's rectangle, with the presentation margin, and each scene's label is a bookmark.
- **MP4**: the reconstructed replay, from the replay bar or the service.
- **GIF**: the reconstructed replay, from the replay bar or the service.

The **App window** option renders a 1280×800 window with the drawing and the app's toolbar and panels around it. It is a drawn frame around the reconstructed replay, not a screen recording, and it does not record pointer or keyboard activity; the headless service can additionally play a checked `ui_script`.

Excalidraw drawings can still be pasted in; Crtalo no longer writes them.

Save As and every export need a new path, so they never replace an unrelated file. Rendering goes to a hidden file beside the destination and then links it into place, so a file created after the dialog closed is never overwritten. Drawings saved in a general folder go into its `Drawings` folder, and exports of a saved drawing go into the `Exports` folder beside it.

## Live Share

**File → Share live…** (or the **Share** button, or "Share drawing live" in the Command Palette) asks how people should join. **Quick link** shares an open drawing from this window, directly between computers: copy the `crtalo://join/…` link to a guest; they join from **Open → External** and see your edits, their cursors and selections as they happen. **Persistent link…** makes a link for a saved drawing that the Crtalo service keeps working even with no window open (manage them in **File → Live connections…**). The drawing stays on your disk, and you choose **Can edit** or **View only** for the room. See [Live Share](features/live-share.md).

### Merge drawings

**File → Merge drawing…** brings another drawing into the one you have open. A blank canvas, unrelated drawing or conflict-free merge applies at once as one undo step; when something needs a choice, a non-blocking review opens with a **Choosing** panel (**Manual merge**, on-demand **AI merge**, **Place side-by-side**) and then marks on the canvas: added, changed and deleted outlines, numbered conflict boxes with **Ours**, **Theirs**, **Both**, **AI merge**, **Edit** and **Compare**, and the Merge panel with **All / Conflicts / Theirs / Ours** filters and Ours/Theirs pictures. Several drawings can be queued with **Add to merge**. Apply is one undo step, Cancel leaves the drawing as it was, and in a Live Share room the review holds its area for everyone. **File → Compare with…** shows the same review read-only. See [Merge drawings](features/merge.md).

## AI in the app

Press Ctrl+K near the pointer, the **AI** button, or **Ask AI** on the region or selection bar to open the AI panel. There is one prompt and one agent: it has every editing tool of the headless MCP service, reached through one `script` tool, and the Crtalo skill, and it picks the workflow itself (a hand drawing, a diagram, marks over a picture, or a clean-up). Where it works is the only limit: with nothing selected it may change anything and add anywhere on the canvas; with a selection it may change the selected elements and add new ones inside their bounds plus a margin; with a marked region it works inside that region. Each running job shows a dashed frame in its own colour around its area, and jobs whose areas do not overlap run at the same time. While runs are working the AI button counts them (`AI · 2`) and lights up. For components the same scope decides what is shared: a scoped run may change component instances inside its selection or region, but creating or adopting a master, changing a token or named style, or updating every instance needs the whole canvas — the run stops instead of silently widening a selection or region.

Tidy without AI (snap, level, space, straighten) is the **Tidy** button on the region bar, and on the bar that appears when two or more elements are selected. It needs no model and gives the same result every time.

The model draws as it works. You see live strokes, and you can pause, take the pen yourself, stop, or send a follow-up. Each AI run is one undo step. Starting a gesture on the canvas cancels an AI run that is still going, so the two cannot collide.

Settings holds the chosen agent (OpenCode, Claude Code, Codex, Antigravity or Gemini CLI) and its model under **AI & models**; **AI & chat setup** is where you choose them. For OpenCode the model must support tools. See [Privacy and security](privacy.md) for what leaves your machine. Setup is in [AI and agents](agents.md#in-app-ai-panel).

## Regions: Tidy or ask AI about only part of the drawing

![A region marked around the top cluster, with the Tidy and Ask AI bar under it](../demo/region/02-region-marked.png)

Press `Z` (or pick **Region** in the toolbar, the last tool) and drag a rectangle over part of the canvas. Everything outside it is dimmed, and what is mostly inside it (at least half of each element) is selected. A bar under the region offers:

- **Tidy**: snaps sizes and corners to the grid, levels boxes that are nearly in a row or column, gives rows and columns of three or more equal gaps, aligns contained text and inner items inside their enclosing box, and straightens loose lines and arrows. It needs no model and is deterministic: the same elements always produce the same result. It changes nothing outside the region, skips locked and rotated elements, never moves a lane on its own, treats large enclosing shapes and unparented frames with sub-diagrams as containers, keeps lane/frame parents and bound connectors, and is one undo step. Chat agents get this same engine as `canvas.tidy`, scoped to exact `ids` or a `region`; an empty region there changes nothing and never falls back to the whole canvas.
- **Ask AI**: opens the AI panel scoped to the region ("Region · 5 objects · AI stays inside it"). This is the AI Tidy: unlike the deterministic Tidy it can replace a sketch with clean shapes, change colours and wording, and ask a model to decide, so it costs a run and can do more than grid, alignment and spacing. The run is shown the marked part and may only add or change things that stay inside it; an edit that reaches outside is refused, and so is deleting anything that was not in the region.
- **×** clears the region. So do `Esc` and a click on empty canvas with the Region tool. A region is never saved.

Selecting a few elements works the same way: Tidy and the AI panel act on the selection when there is no region. The tests cover the scope rules (`canvas_api::draft`), the shared deterministic engine (`canvas_api::tidy`), the toolbar flow (`view::panel_tests`) and parity between the toolbar and MCP (`canvas_api::tidy`). [A 24-second scripted video](../demo/region/region-scope.mp4) shows the whole flow rendered in the real window: it types a request but does not run the AI. It is played from a script, not captured from a screen.

**A real AI run.** In [demo/region/real-ai](../demo/region/real-ai) the real window (not an offscreen render) is driven by [window.script.json](../demo/region/real-ai/window.script.json) with Rune's `--window-script`: two pen strokes (a fish and a house), the Region tool around the fish, Ask AI in Draw mode, and the prompt "Color this fish and make it look nicer…". The model (`openai/gpt-6-luna#max`) took about 4½ minutes and replaced the fish stroke with 57 elements (outline, fins, orange and teal colour, scales, an eye, shading). The saved drawing shows all 57 inside the region and the house untouched. This run calls a real model and costs credits, so it is a manual check and not part of `cargo test`: `crtalo --file X.rune-canvas.json --window-script SCRIPT.json` on a scratch copy.

## Boolean operations, smart snapping and auto-layout

- **Boolean shape operations** combine two or more selected closed shapes with **Union** (`Alt+Shift+U`), **Intersect** (`Alt+Shift+I`), **Subtract** (`Alt+Shift+S`), or **XOR** (`Alt+Shift+O`). Results keep the subject's style, rebind connectors and children to the matching piece, respect the 64-ring fill budget, and commit as a single undo step. See [boolean operations](features/boolean.md).
- **Smart snapping** shows live alignment and equal-spacing guides while moving, resizing or drawing shapes. Toggle it with `Alt+Shift+N` or in **Settings > Drawing & input > Smart snap**. See [smart snapping](features/snap.md).
- **Auto-layout** provides deterministic layout engines (`auto`, `flow`, `graph`, `tree`, `mindmap`, `radial`, `swimlane`, `erd`, `sequence`, `grid`, `masonry`) with preview/apply and obstacle-routed connectors through `canvas.auto_layout` and the editor's context-aware auto-layout panel (Alt+Shift+L). Shapes with contained text, icons, pins or lines move as compound units, while large enclosing shapes and unparented frames with sub-diagrams act as structural containers (preserving top header text). The panel gates engines to what applies in the scope, adapts direction and spacing controls to the resolved engine, highlights the active root or centre on the canvas with a friendly name badge (using contained text labels when present), and lets you click any shape or its inner text on the canvas to set the enclosing box as root. See [auto-layout](features/layout.md) and [auto-layout panel](features/layoutui.md).
- **Unobstructed viewport fit** (`Shift+1`, `Shift+2`, initial open) fits content into the visible canvas rectangle clear of open toolbars and panels.

## Themes

The window has a colour theme. Choose it in Settings (Ctrl+, or the gear beside **AI**), under **Appearance**. The
list scrolls, and each row shows the theme's name with a few of its colours. Picking a row applies it
at once, and the choice is saved with your other settings.

- **Auto** (the default) follows Omarchy. If Omarchy is installed and has a current theme, the window
  uses it, and changes within about a second when you switch Omarchy's theme, with no restart. The row
  names the Omarchy theme it follows, for example "Auto (Omarchy: Nord)". Without Omarchy it uses
  Crtalo Light or Dark, by your system's light or dark setting.
- **System light/dark** uses Crtalo Light or Dark by the system setting, and ignores Omarchy.
- **Any named theme** is one of Crtalo Light, Crtalo Dark, the Omarchy themes bundled with
  Crtalo (see `assets/themes/omarchy/README.md`), or an Omarchy theme installed on this machine.
  Installed themes are read from `/usr/share/omarchy/themes` and `~/.config/omarchy/themes/<name>/colors.toml`.
  An installed theme with the same name replaces the bundled copy, and a new one appears when you open Settings.

Only the window follows the theme. Drawings, exports, `--snap` pictures and MCP renders keep their
explicit light or dark setting, so they look the same on every machine. A document that sets its own
paper colour keeps it. The export dialog's default light or dark follows the window's theme.

Derived text colours are adjusted until they meet the contrast the window needs, so no theme gets
unreadable labels.

## Replay videos and the window frame

**These are replays, not screen recordings.** A replay redraws the drawing from its elements and its recorded strokes. Crtalo does not capture the display, the window, the pointer, the keyboard or the desktop, and it keeps no recording in the background. The app window is a *drawn* frame around that replay, off by default:

- **Live app:** File > Replay drawing, then **Export…** on the replay bar. Choose MP4 or GIF; **App window** renders the drawing inside the whole window instead of the canvas alone. It is a drawn window frame, not a recording of UI activity; only the drawing is replayed.
- **Headless service (MCP and HTTP):** `crtalo.export` takes `chrome: true` for `png`, `mp4` and `gif`, and `crtalo.create_drawing`'s `video` takes `chrome: true`. This draws the same window frame. `crtalo.export` also takes `ui_script`: a list of synthetic clicks, drags and key presses replayed on a copy of the app, with a ripple where the pointer presses and keycaps for keys, so a video shows how an option is chosen. This is scripted playback for a demo, not a recording of a person, and it cannot reach files, dialogs, the clipboard or the network. Events can name drawing elements by id, so no pixel coordinates are needed. See `skills/crtalo/export-and-replay.md`.
- **From a script:** `bin/record-demo DOCUMENT SCRIPT.json OUT.mp4` renders any Rune input script on a copy of the document, without a display, a model or your settings. It is an offscreen render of a script, not screen capture. `demo/region/region-tidy.script.json` is the script of the region demo.

A real screen or workflow recording needs an external capture tool and the person's consent; Crtalo does not provide one.

- [Region demo (MP4, 24 s)](../demo/region/region-scope.mp4), rendered with `bin/record-demo`, and its stills in [demo/region](../demo/region): the Region tool, the marked region, Tidy inside it only, one undo, a second region, and the AI panel scoped to it.
- [The same through the headless MCP (MP4, 10 s)](../demo/region/headless-ui-demo.mp4), from `crtalo.export` with `chrome` and the `ui_script` in [headless-ui-script.json](../demo/region/headless-ui-script.json).

- [Tour (MP4, 53 s)](../demo/crtalo-tour.mp4): draws, colour changes, a pasted Mermaid chart, a pasted screenshot with a callout and a redaction, the AI panel with a typed (not run) request, the fox drawing's replay, and one presented slide.
- Earlier external captures on an isolated X11 desktop: [live generation and editing (80 s)](../demo/crtalo-live.mp4) and [live AI cleanup (85 s)](../demo/crtalo-editing-live.mp4). The diagrams there came from OpenCode Go / DeepSeek. The first shows the safety-updated build with an idle interval trimmed; the cleanup recording was made before those fixes. The [fixture prototype](../demo/crtalo-design-preview.mp4) is separate and is labelled as such.
