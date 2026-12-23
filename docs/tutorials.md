# Crtalo tutorial catalog

This is the human-readable index of the tutorial cards. The machine-readable source is
[`src/tutorials.rs`](../src/tutorials.rs); both are grouped by the same categories, in the same
order, with the same ids. This file is generated from the catalog by `tutorials::render_markdown`.

Each card has a stable id for lookup, a short title, a one-sentence summary, an exact shortcut
(or an em dash when there is none), a visual icon key, three to six short steps written for
someone already in the app, searchable keywords, and an optional verified demo. The card
browser can search titles, summaries, shortcuts, keywords and categories with
`tutorials::search(query)`, or look up a topic with `tutorials::find(id)`.

## Beginner workflows

Start here for the everyday path from a first mark to sharing a result:

1. [First five minutes](#first-five-minutes)
2. [Open & save files](#open--save-files)
3. [Pen, brushes & hands](#pen-brushes--hands)
4. [Shapes, text & frames](#shapes-text--frames)
5. [Command palette](#command-palette)
6. [Templates & boards](#templates--boards)
7. [Paste anything](#paste-anything)
8. [Paste as…](#paste-as)
9. [Find & replace text](#find--replace-text)
10. [Auto-layout diagrams](#auto-layout-diagrams)
11. [Boolean shapes](#boolean-shapes)
12. [Check drawing quality](#check-drawing-quality)
13. [Merge drawings](#merge-drawings)
14. [Resolve conflicts & compare](#resolve-conflicts--compare)
15. [Export PNG, SVG, PDF](#export-png-svg-pdf)
16. [Share a drawing live](#share-a-drawing-live)
17. [Persistent share links](#persistent-share-links)
18. [Manage live connections](#manage-live-connections)

## Categories

| Category | Cards |
|---|---:|
| First steps | 3 |
| Everyday workflows | 9 |
| Drawing & ink | 6 |
| Shapes & connectors | 8 |
| Select & arrange | 4 |
| Insert & structure | 8 |
| Paste & import | 6 |
| Images & annotation | 9 |
| AI & regions | 8 |
| Replay & presentation | 4 |
| Export | 3 |
| Files & recovery | 3 |
| Share & collaborate | 4 |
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

1. Click + beside File or press Ctrl+O. Pick a recent drawing or browse for another; project folders are badged with their drawing count, and the Projects view in the Open dialog (Ctrl+O) lists every indexed project.
2. Click a numbered pill or press Ctrl+1–9. The active drawing’s name appears below.
3. Cycle with Ctrl+Tab or Ctrl+Shift+Tab. Each drawing keeps its edits, undo history and zoom.
4. Toggle Open images beside File to switch by thumbnail. A dot marks unsaved edits.
5. Ctrl+S saves the active drawing. Ctrl+Shift+S saves under a new name.
6. Close with × in the sidebar or Ctrl+W. For unsaved edits, choose Save, Discard or Cancel.

**Keywords:** file, open, save, save as, recent, new, dialog, folder, Ctrl+S, open images, multiple drawings, sidebar, pills, switch, unsaved, Ctrl+Tab, Ctrl+W

### Window themes

**ID** `themes` · **Shortcut** — · **Icon** `theme`

Switch the window theme without changing drawing exports.

1. Open Settings with the gear at the right end of the top-right bar (beside ?, or press Ctrl+,).
2. Choose Auto to follow Omarchy, or System light or dark to ignore it.
3. Pick any named Crtalo or Omarchy theme; it applies and saves at once.
4. Only the window changes; drawings and exports keep their own setting.

**Keywords:** theme, dark, light, omarchy, system, appearance, colours, settings

## Everyday workflows

### Templates & boards

**ID** `templates` · **Shortcut** `Ctrl+Shift+P` · **Icon** `template`

Reuse a saved drawing board as a template for new drawings or a paste.

1. Open the palette with Ctrl+Shift+P; Shift+Tab once shows Styles and twice shows Templates (or click the Templates tab).
2. Choose New template…, type a name up to 60 characters, and draw on the clean template board like any drawing.
3. Click Save template or press Ctrl+S; the board saves directly with no compile step.
4. In Templates mode, Click or Enter pastes fresh copies into the current drawing at the pointer as one undo step (Alt+I also pastes), and Ctrl+click or Ctrl+Enter starts a fresh untitled drawing from the template.
5. Click Edit or press Alt+E to open the board, Alt+D duplicates it, and click Delete twice or press Alt+Delete twice to delete it; there are no built-in templates.
6. Templates live in <data dir>/templates/<slug>/; a board over 16 MiB and symlinked files are refused, and agents use crtalo.templates.list/create/open/delete, crtalo.open({template}) and canvas.place({template}).

**Keywords:** templates, template, template board, board, reusable, reuse, new template, paste template, Alt+I, Alt+E, Alt+D, Ctrl+Shift+P, Shift+Tab, CRTALO_TEMPLATE_DIR, 16 MiB, 60 characters

### Merge drawings

**ID** `merge` · **Shortcut** — · **Icon** `merge`

Bring another drawing into the open one and apply the combined result as one undo.

1. Choose File → Merge drawing… (or the palette's Merge drawing, also found by compose, combine, add drawing or diff) and pick another drawing.
2. Read the summary; choose Add to merge to queue several drawings, shown in order with “2 of 3”. Blank, unrelated and conflict-free merges apply at once as one undo.
3. When conflicts or overlaps need a choice, the non-blocking panel offers Manual merge, AI merge (needs a configured agent), Place side-by-side or Cancel.
4. Review added, changed and deleted marks; resolve numbered conflicts with Ours, Theirs, Both, AI merge or Edit, then Apply merge as one undo; Cancel leaves the drawing unchanged.
5. Save as, Save local copy and crtalo.import_copy record lineage, so copies merge back three-way; File → Compare with… shows the review read-only.

**Keywords:** merge, merge drawing, combine, compose, add drawing, diff, lineage, copy, three-way, multiple, undo, review

### Resolve conflicts & compare

**ID** `conflict-compare` · **Shortcut** — · **Icon** `conflict`

Choose Ours, Theirs, Both or a hand edit for conflicts, and compare the three versions.

1. In merge review, orange numbered boxes mark conflicts where both copies changed the same thing differently.
2. On a conflict box pick Ours, Theirs, Both, AI merge (needs a configured agent), or Edit to change its elements with the normal tools.
3. Pick Compare to see base (or No shared history), ours and theirs side by side at one scale; Compare again or Esc closes it.
4. The Merge panel filters All, Conflicts, Clean and Ours; Keep ours on an applied change restores your version.
5. Unresolved boxes keep yours with Apply and keep ours for N unresolved; Apply merge is one undo step, and Cancel leaves everything as it was.
6. File → Compare with… opens the same review read-only; a window in a view-only or ended live session cannot merge.

**Keywords:** conflict, conflicts, compare, ours, theirs, both, base, merge, review, edit, AI merge, unresolved, apply merge

### Paste as…

**ID** `paste-as` · **Shortcut** — · **Icon** `clipboard`

Choose how the clipboard lands from only the readings it really offers.

1. Open Edit → Paste as… from the right-click menu or the Command Palette; there is no single shortcut.
2. Crtalo reads the clipboard once and lists Table, Picture, Text and Code; each row is enabled only when that representation is actually present.
3. An unavailable row stays listed with its reason; choose an enabled reading to paste it at the pointer as one undo step.
4. A copied Office or web table uses its HTML when present and lands as one table; a picture, code file or document is no longer replaced by this window's last copy.
5. Document files on the clipboard open Smart Import when a reader is available; ordinary Markdown, JSON and HTML pastes keep their note or code behaviour.

**Keywords:** paste as, paste as…, clipboard, table, picture, text, code, readings, right-click, palette, HTML, disabled, import document

### Command palette

**ID** `palette` · **Shortcut** `Ctrl+Shift+P` · **Icon** `palette`

Search every command, mode and action from one keyboard panel.

1. Press Ctrl+Shift+P for Commands mode (it also toggles the palette shut), or Ctrl+F for Find & replace.
2. From Commands, Shift+Tab once opens Styles and twice reaches Templates; Tab enters Find & replace, where Tab and Shift+Tab switch between the Find and Replace fields.
3. Type to search; whole words across title, category, keywords and id must all match, title matches rank above keywords, and known shortcuts show as keycaps.
4. Unavailable actions stay listed and greyed with the reason; press Enter to see the reason in the status line. Up/Down, PageUp/PageDown, Home/End, Enter and Esc move and run.
5. On a blank canvas the quick starts card offers Draw, Open file, Insert image, Ask AI, Commands, up to three recent drawings and Dismiss; run Show quick starts to bring it back, and Templates are never offered there.

**Keywords:** palette, command palette, search, commands, modes, find, templates, styles, quick starts, Ctrl+Shift+P, Ctrl+F, Shift+Tab

### Find & replace text

**ID** `find-replace` · **Shortcut** `Ctrl+F` · **Icon** `search`

Search and replace labels, notes, table cells and code across the drawing.

1. Press Ctrl+F to open Find & replace; inside Find, Tab switches between the Find and Replace fields.
2. Type a query and toggle case-sensitive or whole-word; scope cycles All drawing, Selection, Visible and the marked Region (skipped when none is marked).
3. Search covers labels, code card text and titles, table cells, Markdown notes, timeline, chart and kept source text, and picture alt text and source, in drawing order.
4. Enter or clicking a hit selects and centres its element; Enter again moves to the next hit and Shift+Enter to the previous.
5. Replace changes the current hit; Ctrl+Enter or Replace all changes every editable hit in one undo step, while locked and AI-claimed hits are listed but skipped.
6. Replace is literal text, not regular expressions; searching a chart or timeline source edits it and the editor validates it when opened, and ids, styles and the document title are not searched.

**Keywords:** find, replace, replace all, search text, labels, notes, table, markdown, code, timeline, chart, case sensitive, whole word, scope, selection, region, undo

### Check drawing quality

**ID** `quality-inspector` · **Shortcut** `Alt+I` · **Icon** `quality`

Scan for clipped text, overlaps, low contrast and broken bindings, then fix or ask AI.

1. Press Alt+I or click Inspect beside AI to open the quality panel; it scans when opened or stale, and Esc closes it first.
2. It deterministically checks clipped text, overlaps, contrast, connector crossings, spacing, off-canvas content, bindings, scenes and export detail without changing the drawing.
3. Filter by Full, Selection or Region scope, severity or category, and cycle Detail at to change the assumed export size; Alt+J and Alt+K walk findings.
4. Click a row or Go to to select and focus a finding; Apply fix previews the exact change first, and Confirm apply revalidates then commits as one undo step.
5. Ask AI to fix starts a job confined to that one finding and never widens to the whole drawing; locked, claimed or read-only drawings refuse fixes with the reason.
6. Agents call read-only canvas.inspect in scripts; canvas.finish revalidates the drawing and blocking findings stop a finish until fixed or named in accept.

**Keywords:** inspect, inspector, quality, quality inspector, Alt+I, clipped text, overlap, contrast, connector, spacing, off canvas, bindings, scenes, fix, ask AI, canvas.inspect

### Auto-layout diagrams

**ID** `auto-layout` · **Shortcut** `Alt+Shift+L` · **Icon** `layout`

Preview and apply context-aware flow, tree, mind map, radial or grid layouts in one undo.

1. Press Alt+Shift+L or click Layout on the selection or region bar; the panel previews immediately on the captured selection, region or drawing.
2. Only engines that apply to the scope stay active (unconnected shapes offer Auto, Grid, Line and Radial; arrows unlock Flow, Tree and Mind map; lanes and tables unlock Swimlane and ERD).
3. Direction, Options and Spacing (0–1000) adapt to the resolved engine: Flow offers 4-way directions, Mind map offers Balanced, Right only or Left only, Radial uses one Ring spacing control, and connector rerouting appears only when bound connectors exist.
4. For rooted layouts (Tree, Mind map, Radial, Sequence), the active root or centre is highlighted on the canvas with a badge and friendly name (using contained text labels); click any shape or its inner text on the canvas to make the enclosing box the root.
5. Apply re-plans fresh and commits as one undo step; Esc or turning Preview off discards it unchanged, and Alt+Shift+R reroutes bound connectors without moving any box.
6. The same deterministic engine is canvas.auto_layout with pure layout.graph, flow, tree and radial helpers; no model or randomness is used.

**Keywords:** auto layout, auto-layout, layout, flow, line, tree, mindmap, radial, swimlane, erd, sequence, grid, masonry, preview, apply, root, centre, connectors, reroute, Alt+Shift+L, Alt+Shift+R, canvas.auto_layout

**Demo:** [demo/auto-layout-tour.mp4](../demo/auto-layout-tour.mp4)

### Boolean shapes

**ID** `boolean` · **Shortcut** `Alt+Shift+U / Alt+Shift+S` · **Icon** `boolean`

Combine closed shapes with Union, Intersect, Subtract or XOR into editable outlines.

1. Select at least two closed shapes: rects, ellipses, diamonds or closed freehand outlines; locked, hidden and open shapes do not count.
2. Press Alt+Shift+U for Union, Alt+Shift+I for Intersect, Alt+Shift+S for Subtract or Alt+Shift+O for XOR, or use the selection bar or right-click menu.
3. The first selected shape is the subject: Subtract cuts the others from it, and the result keeps its style, label, earliest stacking place and parent.
4. The result is clean closed freehand outline geometry with holes kept as holes and disjoint pieces as separate elements; it can be combined again, and one undo restores the operands.
5. Bound connectors and pins rebind to the matching result piece and child notes follow; an empty result removes the operands and creates nothing.
6. Results over 64 rings are refused before anything changes; locked, hidden, claimed, read-only and version-preview drawings refuse atomically; scripts use canvas.revise with boolean op and ids.

**Keywords:** boolean, union, intersect, subtract, xor, shapes, outline, holes, subject, Alt+Shift+U, Alt+Shift+I, Alt+Shift+S, Alt+Shift+O, paths, canvas.revise

## Drawing & ink

### Pen, brushes & hands

**ID** `pen-brushes-hands` · **Shortcut** `D / P` · **Icon** `pen`

Draw with three brushes and four hands, including your own.

1. Press P or D for the Pen, then drag on the canvas.
2. Pick a brush in the style panel: Pencil, Ink, or Marker.
3. Pick a hand: Clean, Careful, Sketch, Loose, or your own Mine.
4. Set WIDTH and OPACITY for new strokes or the current selection.
5. Stroke smoothing, in Settings or the Pen brush flyout, sets whether new strokes are path-smoothed.
6. Hold to shape (Alt+Shift+G) previews a line, rectangle, triangle, circle, oval, or diamond after a still hold; Shift at release converts it, and Alt keeps it freehand.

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

1. Open Settings with the gear at the right end of the top-right bar (beside ?, or press Ctrl+,).
2. Choose Handwriting calibration.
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
4. Double-click to edit the label, or Ctrl+E for a source-backed item such as a diagram block or UML class.
5. For pack shapes press Shift+S (or open Insert ▾ → Browse Elements & Shapes…): 60 curated shapes in 4 packs; click arms click-to-place (Esc stops) or drag to drop (see Shape packs & stencils).

**Keywords:** shape, rectangle, ellipse, diamond, text, sticky, note, frame, insert, tool, shape packs, stencils

### Bound lines & arrows

**ID** `connectors-bind` · **Shortcut** `A / L` · **Icon** `arrow`

Draw lines and arrows that stay attached when shapes move.

1. Press A for an arrow or L for a line.
2. Drag from start to end, or click the start and then the end.
3. Shapes that can bind are outlined; Esc cancels the connector.
4. Bound ends follow their shape and can attach to default anchor snap points, one table row, or a named pack port; drag a line directly to bend it, elbow some with Smart grid, and add flow where direction matters.

**Keywords:** arrow, line, connector, bind, binding, route, elbow, start, end, attach

### Connector ends & ERD

**ID** `connector-ends` · **Shortcut** — · **Icon** `connector`

Choose plain arrowheads or ERD one-and-many ends.

1. Select a line or arrow and open More in the style panel.
2. Set ARROW START and ARROW END to None, an arrow, or a mark.
3. For ERD, choose 0..1, 1, 0..*, or 1..* ends.
4. Drop an end on an ERD field row to bind it to that field.
5. For UML, pick a relationship preset: hollow generalization/realization triangles, filled or hollow diamonds, and multiplicity text at each end.

**Keywords:** cardinality, arrowhead, one, many, 0..1, 1..*, ERD, relationship, connector, end

### Shape packs & stencils

**ID** `shape-packs` · **Shortcut** `Shift+S` · **Icon** `packs`

Place from 60 curated hand-drawn shapes in 4 packs, with ports that arrows bind to.

1. Press Shift+S, or open Insert ▾ → Browse Elements & Shapes…, or use the command palette's Shapes…: search all enabled packs live and narrow with pack chips.
2. Bundled packs are Tech & Cloud, Flowchart, Process (BPMN) and UML — 60 hand-drawn shapes between them, all supporting fill, stroke and inline text.
3. Click a tile to arm click-to-place (press Esc to stop), drag it onto the canvas to drop one, star favourites, and double-click or press Enter to edit its label.
4. Change shape… swaps the selected shape, icon, rect, ellipse or diamond in place, keeping its label, size, style and connections.
5. Arrows bind to named ports (from {id, port}); a placed shape keeps its own outline and ports even in another project.
6. From a program: search canvas.stencils({query}), place kind 'shape' with stencil 'pack/id', and list packs with crtalo.packs().

**Keywords:** shape packs, packs, stencils, stencil, flowchart, bpmn, process, uml, network, cloud, tech, ports, search

### Smart grid & connector flow

**ID** `smart-grid-flow` · **Shortcut** — · **Icon** `flow`

Route elbows around boxes on a grid, and animate direction along connectors in motion only.

1. Select an elbow connector and turn on Smart grid in the style panel; it implies elbow routing and leaves other drawings unchanged until enabled.
2. Set the grid step, line spacing, shape clearance and corner radius; neighbouring routes share lanes instead of piling up.
3. Pin a segment by dragging it (drag again to release), and choose Bridge or Gap so unavoidable crossings stay readable.
4. Add flow to a connector in the FLOW 2×5 grid (dots, dashes, comet, pulse, surge, beam, chevrons, tracer or glow; speed, direction, size 1.0×–6.0×, start/end hex colours and width pulse).
5. Flow animates in the editor, presentations, replays and MP4/GIF, with per-scene gating and delay where scenes are used.
6. PNG, SVG and PDF never draw flows or effects; in a program give arrows smart_grid/flow and export flow: false to still a video.

**Keywords:** smart grid, routing, elbow, grid, clearance, pinned segment, bridge, gap, crossing, flow, animated connector, dots, comet, pulse

### Element effects & click highlights

**ID** `effects-and-flows` · **Shortcut** `C / Shift+C` · **Icon** `flow`

Attach animated effects to non-scene elements and highlight clicked shapes live during presentations.

1. Select a connector and use the FLOW 2×5 grid (Dots, Dashes, Comet, Pulse, Surge, Beam, Chevrons, Tracer, Glow) with optional end hex colour gradient and Width pulse.
2. Select any non-scene element and open More → EFFECT to pick from the 2-row grid: overlays (Orbit, Ripple, Glow, Sheen, Vortex, Highlight) or live transforms (Trace, Boil, Breathe, Float).
3. Choose a Trigger chip: Always, Enter (when revealed or slide lands), Arrival (pulses when an incoming flowing connector arrives), or Click (during presentations).
4. Adjust Speed, Intensity, Colour, End colour, Scene gating, and Delay; scenes cannot carry an effect.
5. During a live presentation, click a content element for Click on element feedback (Pulse, Glow, Pin glow, or Off) and outgoing flowing connector pulse cascades; press C to cycle modes or Shift+C to clear pinned glows.
6. Still exports (PNG, SVG, PDF) never draw flows or effects; use MP4/GIF replay exports (CLI --replay-flow / --replay-effects) to keep them moving.

**Keywords:** effects, element effect, orbit, ripple, glow, sheen, vortex, highlight, trace, boil, breathe, float, arrival, trigger, click highlight, pin glow, flow, surge, beam, chevrons, tracer, width pulse, end color

### UI wireframe pieces

**ID** `ui-components` · **Shortcut** — · **Icon** `ui`

Edit buttons, inputs, cards, bars, and modals created by AI or script.

1. Ask AI or a script to place UI pieces via canvas.shapes (ui_button, ui_input, ui_card, ui_navbar, ui_modal).
2. Once on the canvas, drag or resize them like any other shape.
3. Double-click to edit their label, restyle with the normal controls, or Ctrl+D to duplicate.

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
5. Delete removes the selection; Shift+Delete removes only the selected container shell and keeps its contents.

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
4. Ctrl+0 or Shift+0 fits 100%, Shift+1 fits all, Shift+2 fits the selection.

**Keywords:** pan, zoom, fit, hand, view, space, scroll, shift+0, shift+1, shift+2, ctrl+0

## Insert & structure

### UML diagrams

**ID** `uml-diagrams` · **Shortcut** `Shift+U` · **Icon** `uml`

Draw native UML classes and sequences, with pack shapes for the other diagram kinds.

1. Press Shift+U to open the UML submenu: C inserts a native UML class, S inserts a Mermaid sequence diagram block, and A opens All UML shapes… in the Elements drawer.
2. A class box holds attributes, operations and enum literals: + Attribute/+ Operation on its bar, double-click a row to edit it, Ctrl+E for the whole text.
3. Pick a relationship on an arrow for hollow generalization/realization triangles, filled or hollow diamonds, and multiplicity labels at each end.
4. A sequence is Mermaid sequenceDiagram source: participants, lifelines, activations, notes and alt/opt/loop frames; + Participant and + Message are on its bar.
5. Use case, state and activity diagrams use the bundled UML shape pack (actors, use cases, states, decisions, fork/joins) and ordinary lanes.
6. Pasting Mermaid defaults to a diagram block; class pastes also offer UML classes for native elements, and Shapes offers loose shapes.

**Keywords:** uml, class diagram, sequence diagram, use case, state diagram, activity diagram, generalization, composition, aggregation, multiplicity, lifeline, actor

### Swimlane diagrams

**ID** `swimlanes` · **Shortcut** — · **Icon** `swimlane`

Add lanes, drop shapes inside, and reorder without breakage.

1. Open Insert ▾ and choose Horizontal or Vertical swimlanes.
2. Set the number of lanes, then choose Insert.
3. Double-click a lane name to rename it, and drag handles to resize.
4. Drag a shape in to join a lane; right-click a lane to reorder.

**Keywords:** swimlane, lane, process, horizontal, vertical, member, reorder, insert lane, duplicate lane

### ERD tables

**ID** `erd-tables` · **Shortcut** `Ctrl+E` · **Icon** `erd`

Edit table fields in place and bind relationships to rows.

1. Open Insert ▾ > ERD table, pick the field count, and place it.
2. Double-click the table, or press Ctrl+E, and edit the title line.
3. Keep each row's #number, and add fields as + name | type | PK.
4. Drag an arrow end onto a row to bind the relationship.

**Keywords:** ERD, entity, relationship, field, primary key, foreign key, PK, FK, database, table, edit text

### Editable tables

**ID** `tables` · **Shortcut** — · **Icon** `table`

Make an editable grid and chart its rows.

1. Open Insert ▾ > Table and choose rows and columns.
2. The first row is the header; double-click to edit the grid.
3. One row per line, with as many cells as there are columns.
4. Select a table and choose Chart this for a linked chart.

**Keywords:** table, grid, header, row, column, CSV, cells, chart this

### Timelines

**ID** `timeline` · **Shortcut** — · **Icon** `timeline`

Lay out lanes, tracks, and events, then edit them in place.

1. Open Insert ▾ > Timeline and choose lanes and tracks.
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

Turn 13 document formats (PowerPoint, PDF, Excel, draw.io, Visio, Word, OpenDocument, Excalidraw, HTML, JSON, notebooks and Marp Markdown) into editable scenes and tables.

1. Choose File → Import document…, or paste or drop a .pptx, .pdf or .xlsx file (pasted .drawio, .vsdx, .docx, .odp, .ods, .ipynb and .excalidraw files open it too; .html/.htm, .json and Marp .md work through the shared backend and MCP).
2. Pick the slides, pages or worksheets; type a range such as 2, 5-7, and tick Show hidden only if you want those units. For PDFs, choose Editable mode or Page images mode for complex layouts.
3. Convert and review the result; an Original pane appears only when an independent original rendering is available, otherwise it is labelled Converted preview.
4. Use Import to add everything in one undoable edit; images are embedded in the drawing and saving works offline.
5. AI redraw is optional per unit, needs a configured agent and keeps the automatic result as fallback; MCP agents can use crtalo.documents.* and canvas.documents with --import-root. Limits are 64 MiB a file, and legacy, encrypted or macro files are refused.

**Keywords:** smart import, import document, PowerPoint, pptx, PDF, page images, Excel, xlsx, drawio, vsdx, docx, odp, ods, excalidraw, html, json, ipynb, marp, slides, pages, sheets, scenes, tables, drop, paste, review, original, converted preview

### AI redraw an imported slide

**ID** `import-ai-redraw` · **Shortcut** — · **Icon** `ai`

Redraw one imported unit with your configured AI agent while keeping the automatic result.

1. In the Smart Import review, open the AI REDRAW section for the unit in focus; it is available only when a working agent is configured in Settings.
2. Choose Style (Original, Clean, Hand-drawn or a saved style), Content (Preserve exactly, Simplify or Rewrite), Layout (Preserve, Improve or Redesign), Images (Reuse or Redraw) and up to 8,000 characters of instructions.
3. The choices and agent are frozen when you press Run AI redraw for this unit; changing them later drops redraws shaped by them but never the automatic results.
4. Only that unit's sanitized text, object facts and approved local images are sent; speaker notes, hidden slides, other units and source files are not.
5. The answer is verified for scope, locked elements, text, numbers, assets and validity; failure, timeout, cancel or an unverified answer keeps the automatic result and reports why.
6. No AI call runs automatically; a build with no configured agent still imports automatically and shows why the redraw controls are unavailable.

**Keywords:** smart import, import, AI redraw, redraw, review, original, clean, hand-drawn, preserve, simplify, rewrite, layout, images, instructions, fallback, settings, agent

### Paste diagrams: blocks or shapes

**ID** `paste-diagrams` · **Shortcut** `Ctrl+V` · **Icon** `mermaid`

Paste Mermaid or D2 as one editable block by default, or choose loose Shapes.

1. Copy Mermaid or D2 text and press Ctrl+V; it defaults to one editable Diagram block that keeps its source. Shift+G inserts an empty Diagram block directly.
2. Choose Shapes in the chooser only when you explicitly want loose shapes with bound arrows instead of a block.
3. Double-click the block (or Ctrl+E) to edit its source with a live preview; convert it to shapes in one undo step when the layout needs hand placement.
4. Mermaid class pastes also offer native UML classes beside the block; sequence pastes use the editable Diagram block directly.
5. SQL DDL becomes ERD tables with bound arrows, and Compose or OpenAPI text becomes editable shapes and tables.

**Keywords:** mermaid, flowchart, sequence, state, class, ER, SQL, DDL, docker-compose, OpenAPI, diagram, paste, d2, diagram block, editable source, uml classes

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

1. Press I, or choose Image in the Insert menu.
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

### Blur or pixelate part of a picture

**ID** `image-blur-pixelate` · **Shortcut** — · **Icon** `redact`

Hide incidental detail in exports with a blur or mosaic instead of a black block.

1. Select a picture and choose Blur or Pixelate on its image toolbar.
2. Pick Light, Medium or Strong, then drag over each area to obscure.
3. Blur and Pixelate hide things from a casual look; use Redact for keys, passwords and secrets.
4. Alt+click a region in the same mode to remove it, or choose Reset to bring everything back.

**Keywords:** blur, pixelate, pixelated, mosaic, hide, privacy, face, obscure, picture, image, export, reset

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
5. Only Ask AI can generate a raster picture, and only when you ask for one; a headless chat draws editable art instead and exports a PNG preview.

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

1. Drawing, saving, export, replay and the script tool never call a model.
2. An AI run sends your prompt and the frozen canvas as structured data; vision models also get a PNG, while Antigravity and Gemini CLI receive text only.
3. Ask AI, image generation when requested, and Save & compile's AI pass send only to your chosen agent and its provider; the AI pass gets the style board and rules text.
4. Smart Import converts locally; AI redraw sends one unit's sanitized draft and never speaker notes, hidden slides, other slides or source files.
5. Headless MCP prompts and skill resources are local templates until your chat's model acts on them; data then goes to that agent and its provider.

**Keywords:** AI, privacy, security, data, prompt, canvas, PNG, vision, OpenCode, Claude Code, Codex, Antigravity, Gemini CLI, session, style, AI pass, Save & compile, Smart Import, AI redraw, local

### Tidy a region

**ID** `region-tidy` · **Shortcut** `Z` · **Icon** `region`

Tidy one marked region without calling a model.

1. Press Z and drag a rectangle over part of the canvas.
2. Choose Tidy in the region bar; no model is called.
3. It snaps, aligns (including contained text and items inside their box), spaces, and straightens only inside the region.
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

1. Press Ctrl+Shift+P, then Shift+Tab once for Styles (or click the Styles tab), choose New style… and type a name.
2. On the style board, replace the example sections with your own examples.
3. Pin a number on each example that needs explaining, and write its note as text in the same group.
4. Click Save & compile; the rules pass always writes style.md, and with the service and agent running the bar shows Compiled (rules) · AI pass running… then Compiled (AI) or the error; click Rules only to compile locally without sending the board to AI.
5. In Ask AI, open the Style picker and choose your style before you press Run.

**Keywords:** style, styles, look, guide, board, compile, Save & compile, default, AI, Ask AI, palette

### Choose the default style

**ID** `default-style` · **Shortcut** `Ctrl+Shift+P, Shift+Tab` · **Icon** `style`

Pick or restore the style Ask AI and agents read when no style is named.

1. Press Ctrl+Shift+P, then Shift+Tab once for Styles (or click the Styles tab); Shift+Tab twice reaches Templates.
2. Press Alt+S or run Set default style; the row shows a default badge, Ask AI's Style picker opens on it for each new ask, and agents read it with crtalo.style().
3. Alt+S on the built-in row restores the built-in Default; Default is read-only, so duplicate it with Alt+D to edit a copy.
4. Only a compiled style can be the default; an uncompiled one refuses with Save & compile its board first, which writes its style.md.
5. crtalo.styles.set_default({slug}) sets it over MCP and {slug: 'default'} restores the built-in; crtalo.styles.list names the default, kept in styles/settings.json.
6. Deleting the default style resets it to Default; a style is guidance only, the request wins where it differs, and it is never stored on the drawing.

**Keywords:** default style, default, style, styles, Alt+S, set default, built-in, duplicate, style board, Ask AI, agents, crtalo.style, set_default, settings.json, palette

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

1. Press F5 (from the start) or Shift+F5 (from the current slide), or choose File > Present.
2. Scenes, then frames, then the whole page supply the slides.
3. Right or Space goes forward; Left or Backspace goes back.
4. Press R to replay a slide; drag to point with the laser.
5. Press H to show only the slide navigation, or hide the presenter bar.
6. Pick Slide (Left/Right/Up/Down), Fade, Glide or Cut transitions with Speed; press N for speaker notes and P to toggle auto-advance.

**Keywords:** present, presentation, slides, full screen, F5, laser, slide, scene, frame

### Frames & scenes

**ID** `frames-scenes` · **Shortcut** `F` · **Icon** `scene`

Use frames for layout and scenes as camera views.

1. Press F to place a frame, or drag with the Frame tool.
2. A frame is a visible box for a section of the drawing; drawing one around shapes adopts them, transforming it carries its contents, and dragging shapes in or out updates membership.
3. Pick the Scene tool and drag a view; Shift frees the ratio.
4. Open Layers > Scenes to rename, reorder, or set replay timing.

**Keywords:** frame, scene, camera, slide, presentation, replay, suggest scenes, layers, shift

### Narrate a video

**ID** `narrated-video` · **Shortcut** — · **Icon** `voice`

Speak scene narration over an MP4, with burned, track or file captions; GIFs get burned captions only.

1. Write per-scene narration in Presentation settings — separate from speaker notes, which are never exported.
2. Configure a voice engine in Settings → AI & models (off by default; local programs speak on this computer, and a remote speech server needs your explicit allow for its host).
3. Check crtalo.voices() and crtalo.narration_plan({id}) from a chat, or Preview voice in the panel, before exporting.
4. Export MP4 or GIF with narration on and the scenes camera: speech stretches a scene's timing and is never cut to fit seconds.
5. MP4 can burn captions, carry a subtitle track, and write .srt/.vtt files; a GIF has no sound and shows burned captions only.
6. Speaker notes stay private: they never enter the video, captions or subtitle files.

**Keywords:** narration, voiceover, voice, captions, subtitles, srt, vtt, mp4, gif, speech, speaker notes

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
2. Set the length from 2 to 300 seconds in Draw; in Slides use each scene's own times or Slide time.
3. In Draw, turn on Pen tip to keep the moving pen in the crop.
4. Choose a fixed camera or scenes with optional captions, an optional drawn window, and connector flow in the video; for narrated scenes, spoken audio with burned, track or file captions on MP4 (burned only on GIF).
5. Slides shows finished scenes without the pen and needs MP4 or GIF, scenes or frames, and the scenes camera; otherwise the dialog falls back to Draw and export refuses Slides without scenes.

**Keywords:** export, MP4, GIF, video, replay, camera, scenes, captions, app window, pen tip, connector flow, narration, subtitles, voice, srt, vtt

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

### Open & save dialog

**ID** `file-dialog` · **Shortcut** `Ctrl+O / Ctrl+Shift+S` · **Icon** `file`

Browse by preview, find projects fast, and save under a free name.

1. Press Ctrl+O to open, or Ctrl+Shift+S to save as.
2. Recent drawings show as previews; type to filter the list. A folder holding .crtalo/drawings shows as a Crtalo project with its drawing count.
3. Use Open drawings or the Projects sidebar entry inside the Open/Save As dialog (Ctrl+O), or Settings → Files & recovery → Open projects…, to jump to a project's drawings as thumbnails; search, sort and star favourites there.
4. Alt+↑ goes up a folder, Alt+← goes back, Ctrl+L types a path.
5. In Save As inside a project, Project drawings is the default; This folder and the Drawings folder stay available.
6. A taken name is refused; New folder makes one.

**Keywords:** file, open, save as, dialog, recent, folder, preview, filter, new folder, path, projects, .crtalo, project drawings, badge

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

1. Click Share at the top right; the Share chooser offers Quick link for this open window or Persistent link… for a link kept by the Crtalo service.
2. Choose Quick link; the join link is copied to the clipboard as a credential.
3. Send the link only to people you want in the drawing; they paste it under Open > External and choose Connect.
4. Everyone sees each other's cursors and selections as edits happen; the host's drawing file saves the changes.
5. In the Share popover, pick Can edit or View only, or Stop sharing; a guest whose session ends becomes read-only and can save a local copy.
6. Browser guests are a separate persistent-link option: always view-only, loopback by default, published only if the owner chooses Publish (see Share in a browser).

**Keywords:** share, live share, collaborate, together, link, join, guest, host, p2p, view only, cursor, external, chooser, quick link, persistent link

### Persistent share links

**ID** `persistent-share` · **Shortcut** — · **Icon** `share`

Keep a share link alive through the Crtalo service even with no window open.

1. Save the drawing and click Share; in the chooser pick Persistent link… instead of Quick link.
2. Name it, choose Can edit or View only, pick 1, 7 or 30 days (30 by default), then click Create and copy link.
3. The link works while the Crtalo service runs; if it is not installed or stopped, the form offers Install and start the Crtalo service or Start service, and nothing is created until it runs.
4. Send the link carefully: anyone who has it can join until it expires, is paused, revoked or rotated; guests need Crtalo 0.14.0 or later. Separately, the owner can Enable browser… here for a view-only web link (see Share in a browser).
5. Three days before expiry the Share button reads Expires in N days · Renew; Renew restarts the lifetime with the same link, and there is no never option.
6. The drawing must be saved first; links are managed in File → Live connections or with crtalo share create/list/pause/resume/renew/rotate/revoke/stop-all.

**Keywords:** persistent link, persistent share, share, link, expiry, renew, rotate, revoke, service, 30 days, guest, view only, can edit, share chooser

### Share in a browser (view only)

**ID** `web-sharing` · **Shortcut** — · **Icon** `share`

Give a persistent link a separate browser address where guests can only view, with no app needed.

1. Save the drawing, share it as a Persistent link…, and in its Share popover choose Enable browser… as the owner.
2. The browser link has its own separate secret in the address fragment (#v1.<link>.<secret>) — one shared host profile serves every published drawing, but each drawing keeps its own secret; rotating or turning it off ends browser sessions without changing the native link.
3. The viewer is bundled with a standard install, and the link starts on this computer's loopback listener (127.0.0.1) only — nothing to build or configure — so guests must be on this machine or your own network path to it.
4. Choose Publish to send that loopback address through OpenTunnel — available by default with zero setup (CRTALO_WEB_PROVIDER=off turns publishing off), nothing public before Publish; the tunnel attaches to the browser listener alone, never the service port, and disconnects again when the last published link is unpublished, paused, expired or revoked.
5. Browser guests are always view-only — every submit is refused — and they see the drawing as shared, including hidden layers; there is no browser editing.
6. The computer must stay awake with the Crtalo service running; native guests keep the link's Can edit or View only choice and share the same room.

**Keywords:** browser, web, view only, loopback, opentunnel, publish, web link, credential, hidden layers

### Manage live connections

**ID** `live-connections` · **Shortcut** — · **Icon** `live`

See, pause, rotate, renew or revoke every live link from one dialog.

1. Open File → Live connections…, the palette entry Live connections, or Manage… in the Share popover.
2. The current window's quick session sits at the top with Stop sharing; each persistent link shows Active, Paused, Expired, Drawing missing or Service offline plus its access setting.
3. Expand Now to Kick a connected guest, check Join log and Last used, switch Can edit or View only, and Renew its end date; Merge a copy… opens the linked drawing and asks which copy to merge.
4. Copy link, Pause or Resume, Rotate (a new secret; the old link stops and connected guests are removed) and Revoke (press twice; it also deletes the link's join log).
5. Turning Allow persistent links off pauses every link and blocks new ones; Stop all pauses every link and disconnects every guest at once.
6. The dialog refreshes every two seconds; a guest on a paused link stays read-only and becomes editable again when the owner resumes it.

**Keywords:** live connections, links, active, paused, expired, drawing missing, service offline, kick, join log, last used, merge a copy, stop all, allow persistent links, rotate, revoke, renew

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

1. Open Settings with the gear at the right end of the top-right bar (beside ?, or press Ctrl+,).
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

1. POST /v1/jobs with the bearer token and exactly one of plan or prompt.
2. The service answers 202 with a job ID; at most four active jobs run at once.
3. GET /v1/jobs/{id} reports queued, running, succeeded or failed, with stage, any error and the ready artifacts.
4. Fetch files from /v1/jobs/{id}/files/{name} with the same token; on restart a job whose owner is gone is marked failed at stage interrupted.

**Keywords:** HTTP, API, job, jobs, POST, plan, prompt, poll, artifact, curl, 202, queued, running, succeeded, failed, interrupted

### Drawing tools for chats

**ID** `mcp-tools` · **Shortcut** — · **Icon** `tools`

Give a chat the script tool for drawing, diagrams, packs, UML, layout and export.

1. Every action is a JavaScript program in the script tool: canvas.<tool>(args) edits, and crtalo.<name>(args) opens and exports.
2. Open a drawing with crtalo.open in a service-level run, then draw in stages with canvas.draw, canvas.fill, and canvas.look.
3. For a diagram, use canvas.shapes with lane, database, erd_table, shape-pack stencils (canvas.stencils) and native uml_class shapes, a sequence separately via canvas.place({uml_sequence: text, at}), or a Mermaid/D2 block with canvas.place.
4. Arrows take smart_grid routing and flow; narrated exports take narration, subtitles and voice (crtalo.voices(), crtalo.narration_plan({id})).
5. Finish with canvas.finish in a drawing run, and export with crtalo.export in a service-level run.
6. Headless chats draw editable art and export PNG previews: canvas.generate_image is editor Ask AI only, and sharing a saved drawing is crtalo.share.create in a service-level run (view-only by default). Pass the latest revision each run; a stale one reads but changes nothing.

**Keywords:** MCP, tools, script, canvas, crtalo.open, draw, fill, look, shapes, diagram, revise, tidy, export, skill, stencils, uml, packs, voices, narration, smart_grid, flow

### Resolve a conflict

**ID** `headless-conflict` · **Shortcut** — · **Icon** `conflict`

Keep both versions and adopt the one you choose, by digest.

1. Headless drawings and editor windows do not sync automatically.
2. If the editor saved first, headless refuses to overwrite either file and returns a conflict with external_digest.
3. Preserve the chosen drawing with its recorded revision, canvas.json and baseline-<revision>-<digest>.rune-canvas.json copies; for an older version 2 backup also copy its drawing.assets folder.
4. After the owner explicitly chooses the file, call crtalo.open with id, accept_external: true, the recorded revision and the exact external_digest from the conflict error.
5. The digest binds approval to those exact bytes: if the file changes before approval the call is refused with the new digest, so ask the owner again; this is not a merge.

**Keywords:** conflict, headless, editor, accept_external, external_digest, digest, revision, merge, backup, baseline, crtalo.open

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
