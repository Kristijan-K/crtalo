# Crtalo

Crtalo is a desktop drawing app for Linux, macOS and Windows. It draws in a hand-drawn ink style or as clean diagrams, pastes almost anything into a drawing (a Mermaid chart, a screenshot, a table, code) and lets you annotate pictures. Drawings stay editable: every shape, stroke and label is a real element. An AI panel can draw into the open window, and OpenCode chats can draw stroke by stroke through a local service. Crtalo is built with [Rune](https://github.com/anomalyco/rune).

**Status:** early development build, built from source. Linux is tested. macOS and Windows code type-checks on Linux, but has not yet been built or run on a real Mac or Windows machine. Read [Current limitations](#current-limitations) before you use it for work that matters.

![A sleeping fox drawn in Crtalo, in the light theme](demo/fox-light.png)

[Watch the 53-second tour (MP4)](demo/crtalo-tour.mp4)

## Build and run

To install Crtalo for everyday use (the launcher, updates and the background service), follow [INSTALL.md](INSTALL.md). It covers the tools for each system and the one-command install.

The commands below run a development build from a checkout. You need Rust 1.98.1 (rustup installs it from `rust-toolchain.toml`), a Vulkan- or OpenGL-capable graphics stack and, on Linux, an X11 or Wayland desktop. Open and Save dialogs use the XDG desktop portal on Linux and the native dialogs elsewhere.

```bash
cargo build --locked
./target/debug/crtalo
# or open an existing drawing:
./target/debug/crtalo --file /absolute/path/to/drawing.rune-canvas.json
```

Without a file argument, Crtalo opens a blank, unsaved drawing. AI is optional. It needs the OpenCode V2 CLI and a running, signed-in OpenCode service (see [AI in the app](#ai-in-the-app)). Local drawing, saving and export work without it.

Run the tests with `cargo test --locked`. The GPU render tests and the headless service test are opt-in; see [Tests and headless rendering](#tests-and-headless-rendering).

## Getting started and tutorials

On a new installation, a one-time welcome introduces the canvas and offers a short hands-on tour. The tour finishes with optional AI and chat setup, and you can skip either part and draw locally without an account or a model. Reopen the tour or setup later from Settings or Help; opening a drawing or responding to a recovery offer takes precedence over the first-run welcome.

The guided tour highlights the real controls in the editor. Its prompts are not drawing elements and do not appear in exports. If you choose to try a tool, the marks you make are ordinary editable, undoable drawing content.

The in-app tutorial library has searchable visual cards with shortcuts and step-by-step instructions. It works offline. The same topics are indexed in [Tutorials](docs/tutorials.md); existing [replay demos](#replay-videos-and-the-window-frame) supplement the cards. For maintainers, [Tutorial authoring](docs/tutorial-authoring.md) explains how to keep the catalog and documentation in sync.

AI setup uses an existing OpenCode service and shows enabled models that support tools. OpenCode handles provider sign-in; Crtalo does not ask for provider credentials. Connecting a chat to the separate local MCP service is optional, as is allowing a chat to draw into a particular open window. Review the instructions and permissions before making either connection.

Setup never rewrites your OpenCode configuration: it prepares a fragment to merge by hand, so comments and unrelated settings stay as they are. Checking the connection without approval sends no token; a separate, clearly labelled action can send the token to the local listener after you approve the exposure. Creating a token or starting the local service happens only after its own confirmation, never at startup or login.

## Feature tour

### Drawing and ink

![The fox drawing in the dark theme](demo/fox-dark.png)

Pick a tool with a single key (full list in [Keyboard shortcuts](#keyboard-shortcuts)). The pen draws with three brushes (pencil, ink and marker) and four hands: clean, careful, sketch and loose. Each new pen stroke records its points and timing. Crtalo does not invent pressure when the device does not give it.

The **style panel** sets stroke, fill, width, opacity, dash and fill style for new and selected elements. It has palettes, a recent-colours row and a hex field. A **My hand** calibration (Settings) measures your own handwriting from six strokes. Choose the **Mine** hand to draw with it.

### Shapes and diagrams

Rectangles, ellipses, diamonds, lines, arrows, text, sticky notes, frames and UI pieces (button, input, card, navbar) are all editable. Arrows bind to shapes at their ends and follow them when they move. Draw an arrow or line by dragging, or click its start and then click its end; the shapes it will bind to are outlined before the second click, and Esc cancels. Hold Space and drag to pan with any tool. Selection has handles for resizing and rotation. Snapping, alignment, distribution and grouping help with layout. Layers lists everything in order, and you can reorder frames there.

The **Insert ▾** menu at the end of the toolbar (`/` to open) offers horizontal and vertical swimlanes, a database cylinder, ERD and ordinary tables, a timeline, a chart, Markdown, code, UI components and images. Each row shows its direct keyboard shortcut at the right, or you can press `/` followed by a single letter while the menu is open. These actions live in Insert only, so the toolbar and its More menu never repeat them. For structured inserts choose the starting number of parts: swimlanes default to 3; ERDs to 2 fields; tables to 4 rows (including the header) and 3 columns; and timelines to 3 lanes and 2 tracks. Use the −/+ buttons or type a whole number, then choose Insert. You can edit the result afterwards too.

Each swimlane is a separate editable element: double-click a name, resize with handles, or duplicate a lane to add one. Dragging a lane moves it freely, so it can overlap the others. To reorder, select a lane and right-click it: **Move lane up or left** and **Move lane down or right** swap it with its neighbour in the stack, and **Insert lane above or left** and **Insert lane below or right** add an empty lane beside it. Dropping a shape in a lane makes it a member; moving the lane moves its members, and rotating it turns its unlocked members about its centre. Drag a member out to detach it or into another lane to move it. Cross-lane arrows stay bound to the shapes rather than either lane.

**Layers** is an object list, not a set of shared Photoshop-style layers: every shape, stroke and image has its own row so it can be selected, renamed, hidden, locked or reordered independently. The top rows are generally in front; frames and marker washes are painted behind normal objects. Double-click a row to rename it. Select several objects and group them with Ctrl+G (Ctrl+Shift+G ungroups): they then select together, though their individual rows remain in the list. Scenes have a separate show/hide control and appear in their own section.

Double-click a newly inserted ERD table to edit it, or select it and choose **Edit text** in the style panel (Ctrl+E). The first line is its title (a multiline title appears as a JSON-quoted string). Existing fields appear as `#1 name | type | PK/FK`; keep each `#number` with its field when renaming or moving it. Add a field on a new line as `+ name | type | PK/FK`. The numbers are edit-session markers, regenerated when the editor opens; they identify the original rows rather than their position after a reorder. Ctrl+Enter saves; Esc cancels. Drag an arrow to a table row to bind it. Deleting a referenced field is refused until its relationship is detached or deleted; a `+` replacement is a new field, never an implicit rename. Existing imported tables remain unchanged and use the same renderer.

Select a connector and open **More** in the style panel to set each end to **0..1** (circle and bar), **1** (two bars), **0..*** (circle and crow's foot) or **1..*** (bar and crow's foot). The older **one** and **many** styles retain their previous appearance. Mermaid ER import and export preserve the four optionalities.

A **Timeline** is a life or project story on a time axis. Its lanes are columns such as Home, School and Work. Its tracks are people or systems, drawn as coloured lines that can move between lanes, split, merge or end, and its events are labelled dots. The source is plain text (`timeline`, then `lane` and `track` lines, then lines such as `2008 move ana work First job`), so you can double-click to edit it, select it and choose **Edit text** (Ctrl+E), paste it, or send it with the `place` tool. A source error is shown in the box with its line number. Select a timeline and use **Edit timeline** in its bar to add, rename or remove lanes, tracks and events, or **Edit source** for the whole text; every change keeps the timeline's place and its milestone arrows. The MCP `timeline_edit` tool makes the same change in place. See `skills/crtalo/timeline.md` for the full format.

### Paste anything

Paste at the pointer with Ctrl+V. Crtalo reads what you pasted, places its best guess and shows a small chooser (for example **Shapes**, **Code**, **Picture** or **Text**) so you can switch the reading. It understands:

- Mermaid diagrams such as flowcharts and ER diagrams, SQL DDL, docker-compose and OpenAPI, as editable diagrams with bound arrows
- Crtalo and Excalidraw JSON
- SVG, PNG, JPEG and WebP images, and image files
- CSV and Markdown tables, as tables
- Markdown text, as a Markdown note: headings, lists, code, tables and links rendered as formatted text
- Code, as a code card with syntax colours and line numbers
- URLs and plain text, as cards or text

Files work the same way. A `.md` or `.markdown` file becomes a Markdown note, a `.txt`, `.log` or `.text` file becomes a note that shows its text exactly as written, and a `.csv` or `.tsv` file becomes an editable table.

![A Mermaid ER diagram pasted into Crtalo, drawn as editable tables and relationships](demo/paste-er-diagram.png)

Files dragged in from a file manager do not reach native Wayland windows yet (see [Current limitations](#current-limitations)).

### Images and annotation

Press **I** (or choose **Image** in the Insert menu) to pick a picture file with the desktop's file chooser; PNG, JPEG, WebP and SVG are offered, and the picture is placed centred on the pointer. The same checks as paste and drop apply: it must be a regular file of at most 32 MB whose contents decode as a picture, and it is copied into the drawing's assets.

Select a picture to show the image toolbar:

- **Crop**: drag a rectangle, then Enter applies it or Escape cancels.
- **Redact**: each drag adds a solid block. Export destroys the pixels under it.
- **Spotlight**: dims everything outside a rectangle you drag, to 35% black.
- **Reset** appears once the picture has a crop, a redaction or a spotlight, and removes them.

Pins, callouts, drawing over a picture and locking use the normal tools: the Pin tool (**N**), the Callout tool (**K**), the Pen, and the right-click menu's **Lock**. A picture traced by the MCP `picture` tool shows **Stop tracing** in its right-click menu, which restores its opacity and lock.

The MCP `picture` tool applies the same crop, redaction, spotlight, trace and reset to one picture in draw mode. A redaction is a property of the picture, not a separate box: SVG, PDF, PNG and MP4 exports draw its area black. The source image file is not changed, and Reset brings the area back, so redaction protects an export rather than securely deleting the original. To destroy the original pixels, edit the source picture outside Crtalo before placing it.

Marks drawn over a picture belong to it. They move, scale and delete with it. Ctrl+Shift+C copies the selection, or the whole drawing, as a PNG.

Pins are numbered markers on anything: a picture, code card, table, shape, lane or the blank canvas. Press **N** (the Pin tool) and click. Pins on a picture count on their own, 1, 2, 3 for that picture. All other pins, on the canvas, a box, a code card or any other element, count 1, 2, 3 across the drawing, so a walkthrough reads in one sequence. A pin belongs to what it is on and moves and deletes with it. Escape returns to the pointer. **Renumber pins** in the right-click menu puts a series back in order: the series of the selected pins or picture. It is offered when a pin, or a picture with pins, is selected. A pin placed with the MCP `pins` tool can carry a note.

The Callout tool (**K**) works on anything too: drag from a spot on a picture, a code line, a table row, a shape or the canvas to a note, which opens for typing, or release on another element such as a screenshot to point at it.

To mark up a screenshot straight from the command line, use `crtalo annotate`. On Omarchy you can bind a region capture to it:

```bash
grim -g "$(slurp)" - | crtalo annotate -
```

`crtalo annotate FILE.png` opens a new untitled drawing with the picture at 100% (fitted if larger than the window). `crtalo annotate -` reads a PNG, JPEG or WebP from standard input, up to 32 MB.

![A screenshot from a grim capture, annotated with steps, a redaction and a callout](demo/annotated-screenshot.png)

### Code and tables

Code cards show syntax-coloured code with line numbers and highlighted lines. Arrows can bind to a single line of a code card. Tables are editable grids. Both render and export like other elements. In a replay their text appears with the finished card; the replay does not type the code in.

### Markdown notes

A Markdown note renders its source as formatted text: headings, emphasis, inline code, code blocks, lists, quotes, tables and links (shown as their text, since a note cannot be clicked on the canvas). Insert one from the Insert menu, or paste or drop Markdown. Double-click a note to edit its source, or select it and choose **Edit text** in the style panel (Ctrl+E); Ctrl+Enter saves and Escape cancels.

A note whose text is taller than it is scrolls with the mouse wheel in the window. Scrolling is not saved, not undoable and not part of the drawing: exports (PNG, SVG and PDF), Copy as PNG, replay, presentation and the version preview always show the top of the note. Ctrl+wheel still zooms.

### Slides and presentation

F5 or File > Present shows the drawing as a sequence of fitted views, with the editor controls hidden. **Scenes** take precedence, in their numbered order; if there are no scenes, frame objects supply the views in document order; if there are neither, the whole drawing is one view. Arrow keys, Space or a click go to the next slide; Left, Up, Backspace or PageUp go back. R replays the current slide. Dragging draws a laser trail, and a click goes to the next slide. Esc leaves, and the drawing's own view is unchanged.

**Auto-advance** moves the show on by itself. File > Present > Auto-advance turns it on for the drawing, and it is saved with the drawing. Each slide stays on screen for its slide time (`show_for`: the scene's own time, else the drawing's default of 5 seconds). The clock starts when the move to a slide lands. The presenter bar's play/pause button and P pause the clock and keep the time left, so resuming carries on from it. The bar's time is the current slide's; a slide with its own time shows "· slide". − and + change that time, in half-second steps below 2 seconds and whole seconds above: the slide's own time when it has one, else the drawing's default. Loop starts the show again after the last slide with a cut. Without Loop the show stops on the last slide and the bar stays up with "End · Esc to exit" until you move on or leave. Moving to another slide by hand restarts the clock there. R holds the clock while the replay is open, and the laser holds it until 2 seconds after the last point. Space still means next, so the timer never moves on by a key you did not press.

The drawing also saves which presenter bar a presentation starts with: Full, Pages (only the slide navigation) or Hidden (no bar). Set it from File > Presenter bar, which cycles the three, or with the MCP `scenes` tool's `slides.controls`.

A **frame** is a visible box for laying out and labelling a section; without scenes, its bounds also define a slide. A **scene** is an invisible-in-export camera area, useful when you want presentation and replay views without drawing a box. Choose the Scene tool in the toolbar (or More), then drag an area; hold Shift for a free aspect ratio. Layers > Scenes shows the outlines and the scene list, where you can rename, reorder, delete, set replay holds/transitions, or use Suggest scenes and Apply. These are camera views of the same canvas, not separate pages or clipping masks, so nearby content can still appear around a view.

File > Replay drawing follows scenes (or frames) in order; the scrubber has numbered scene marks, and `[` / `]` or 1–9 jump between them. Panning or zooming stops following; **Follow** resumes it. For MP4 or GIF, Export offers a fixed or scene-following camera and optional scene captions. Scene hold and transition settings apply to the replay camera; presentation advances when you press a key, or by itself when auto-advance is on. Each scene can set how long it stays on screen (`show_for`, 5 seconds by default), and the drawing can set a default in `meta.slides`; the MCP `scenes` tool sets both. In the editor, the Scenes panel has a **Show for** on each scene and a **Slide time** for the drawing, and **Auto** gives back the default.

The replay bar has a **Draw / Slides** chip for a replay that follows scenes. Slides shows the finished drawing and waits on each scene for its slide time, so it hides the speed presets and the Hold stepper becomes **Slide time**. The chip's choice lasts for the session only.

![The showcase drawing with its elements on one canvas, in the light theme](demo/showcase-light.png)

### Open and Save As

Ctrl+O (File > Open…) and Ctrl+Shift+S (File > Save as…) open Crtalo's own file dialog. On the left are your recent folders (up to 8) and the usual places: the Crtalo folder, Home, Desktop, Documents, Downloads and Pictures. **Other folder…** opens the desktop's folder chooser for anything else. The right side lists the current folder's subfolders and drawings, with each drawing's date and size (its images included). Hidden files and `name.assets` folders are left out.

- **Open** shows the selected folder's drawings as preview cards above up to 8 recent drawings. Type to filter both. Double-click a drawing, or select it and press Enter. A recent drawing that was moved or deleted is greyed out with a **Remove** button.
- **Save As** starts in the current drawing's folder, else the newest recent folder, and suggests a name that is free there. A drawing saved in a general folder goes into a **Drawings** folder inside it, made on the first save; the footer shows the full path. A folder that is already called Drawings, or Crtalo's own folder, is used as it is. Drawings already in the folder are dimmed. A taken name is flagged as you type, and saving under it is refused. You can make a **New folder**. **Single file** puts the images inside the file, and the dialog estimates the size the drawing will take. File > *Save as single file…* opens the same dialog with Single file ticked.
- **Keys.** ↑/↓ move through the list, Enter opens or saves, Alt+↑ goes up a folder, Alt+← goes back, Backspace in an empty Open filter goes up, Ctrl+L types a path (`~` works), and Esc closes the dialog.

The File menu also lists the 5 most recent drawings, each with a small preview, the drawing's title (its file name when it has none) and how long ago it was opened. Recents are kept in `~/.local/share/crtalo/recent.json`, with each drawing's title, and are written only by the editor window. Snapshot, video and headless runs never read or change them; `CRTALO_RECENT_FILE` points a run at another list. A preview is drawn once in the background at 300×188 and kept in `~/.local/share/crtalo/thumbnails/` (about 10–30 KB each). A preview is drawn again when the drawing or the theme changes, and previews older than 30 days are deleted. Drawings over 4 MB get no preview.

### History and recovery

Ctrl+Alt+S saves a named version of a saved drawing next to it, in `<name>.history/`. File > History lists the versions, newest first. You can preview one read-only, restore it (the current content is first saved as a "Before restore" version) or rename it. The list is paged, so every version is reachable. Versions are not pruned automatically, so the history folder grows until you delete old versions yourself.

Autosave writes saved drawings to disk with an atomic replace, and it pauses if it detects an external change. An untitled drawing is never written as a document. While it has changes, Crtalo keeps a recovery copy every 30 seconds and on close. Saves and copies are synced to disk before and after the atomic rename. If the recovery folder cannot take the close-time copy, it goes to `$XDG_RUNTIME_DIR/crtalo-recovery/` or a private folder in the system temp directory. If nothing can be kept, the window stays open and says why; closing it again closes it anyway. The next start offers to recover the newest copy left by a window that is no longer running, from any of these folders.

**Single-file drawings.** File > *Save as single file…* (or **Single file** in Save As) writes a drawing that carries its images inside the JSON, so the file alone is the whole drawing. *Embed images in file* in the same menu turns this on or off for the open drawing; while it is on, every save, version and recovery copy embeds the images it uses. Each image is encoded once and its text is reused by later saves, up to 512 MB of text. On open, each embedded image is checked against its SHA-256 name (mismatches are skipped) and kept in `~/.local/share/crtalo/embedded-assets/`. An image may be at most 32 MB and a drawing's images 256 MB in total. An embedded drawing is written as document version 3, which older Crtalo builds refuse to open, so open single-file drawings with this build or later. See [Files and folders](#files-and-folders).

### Replay

File > Replay drawing plays the whole drawing back as a pen writes it, with a replay bar. The replay is reconstructed from the document: Crtalo redraws the strokes and does not record the screen, the pointer or the keyboard. A timeline replays as a clock: a now line sweeps up the time axis and every track grows at the same moment. In `style threads` each track is a glowing thread that rises and scrolls, with its name on its head. You can pause, seek, pick the speed and export it as MP4 or GIF. Space toggles play; Esc closes the bar. Freehand strokes replay in the order they were drawn. Shapes reveal as outlines and then as their final, editable form. Plain labels (text, sticky notes, shape labels and pins) are written a character at a time; code, Markdown and table card text appears with the finished card.

A slideshow video (MP4 or GIF with scenes) skips the pen: the finished drawing stays on screen while the camera glides to each scene and waits there for its slide time. The headless MCP takes `style: "slides"` with `scene_hold` as the seconds on screen, and the command line takes `--replay-style slides`. The editor's Export dialog offers the same under **Style: Draw / Slides** (MP4 or GIF with scenes): in Slides, **Own times** or **Length** sets the length and **Slide time** overrides every scene, and the preview shows the slides' length.

### Stamps

Select elements and press Ctrl+Alt+K to save them as a named stamp. Stamps are reusable pieces you can place again from the stamps panel. They are stored in your data folder (see [Files and folders](#files-and-folders)).

### Export

File > Export opens one dialog for PNG, SVG, PDF, MP4 and GIF. For a PDF of a drawing with scenes, **Pages** chooses one page for the drawing or one page per scene, each drawn as presentation shows it, with its scene's label as the bookmark. **Content** chooses everything, only the elements the scenes hold (what a presentation shows), one numbered scene, or only the elements outside every scene; **Crop** then frames it to the drawing, the page or the selection. Choose light or dark; use the drawing's own proportions or an exact landscape/portrait size; set a replay length (2–300 seconds) and show the pen; and, for PNG, MP4 and GIF, render the app window around the drawing. Exports of a saved drawing start in an **Exports** folder beside its Drawings folder. The replay bar's **Export…** button opens the same dialog for the replay. `--export` (see [Command line](#command-line)) writes PNG, SVG and PDF, and the headless service writes all five formats. These formats are available:

- **PNG**: the chosen crop, in the chosen theme and without the dot grid. The output can be the drawing's own proportions or an exact size up to 4,096 pixels per side; the headless service defaults to 1,600 pixels on the longer side, while the command line keeps its 8,000-pixel limit. An empty drawing cannot be exported from the command line.
- **SVG**: vector paths with pictures embedded. A picture with a crop or redaction is embedded as pixels with them applied, never as its original file. The drawing keeps the untouched source image in its assets folder, so a redacted export is not proof that the original is gone.
- **PDF**: the same drawing as the SVG. SVG pictures are drawn as pixels at their size on the page. With pages per scene (`pages: "scenes"`, or **Per scene** in the dialog), a PDF has one page per scene, as a slide deck: each page is the scene's rectangle, with the presentation margin, and each scene's label is a bookmark.
- **MP4**: the reconstructed replay, from the replay bar or the service.
- **GIF**: the reconstructed replay, from the replay bar or the service.

The **App window** option renders a 1280×800 window with the drawing and the app's toolbar and panels around it. It is a drawn frame around the reconstructed replay, not a screen recording, and it does not record pointer or keyboard activity; the headless service can additionally play a checked `ui_script`.

Excalidraw drawings can still be pasted in; Crtalo no longer writes them.

Save As and every export need a new path, so they never replace an unrelated file. Rendering goes to a hidden file beside the destination and then links it into place, so a file created after the dialog closed is never overwritten. Drawings saved in a general folder go into its `Drawings` folder, and exports of a saved drawing go into the `Exports` folder beside it.

### AI in the app

Press Ctrl+K near the pointer, or the **AI** button, to open Ask AI. There is one entry and one agent. The agent has every editing tool the headless MCP has, plus the crtalo skill, so it works like a chat beside your drawing: it picks the workflow itself (draw something new in the sketch hand, make a clean editable diagram, mark up a picture, or tidy shapes). You do not pick a mode. While runs are working the AI button counts them (`AI · 2`) and lights up.

Scope is the only limit on where it works:

- **Nothing selected**: the whole canvas. It may edit and add.
- **A selection**: the selection's bounds plus a margin. It may change only the selected elements, and add new things inside that room.
- **A marked region**: that region (see [Regions](#regions-tidy-or-ask-ai-about-only-part-of-the-drawing)).

The **Tidy** button on the region bar, and on the bar for a selection (**Tidy · Ask AI**), is the deterministic clean-up. It uses no model. Ctrl+Enter and Shift+C no longer open an AI cleanup.

The model draws as it works. You see live strokes, and you can pause, take the pen yourself, stop, or send a follow-up. Each AI run is one undo step. Starting a gesture on the canvas cancels an AI run that is still going, so the two cannot collide.

Settings holds the OpenCode server and the model. The gear button lists tool-capable models. See [Privacy and security](#privacy-and-security) for what leaves your machine.

### Regions: Tidy or ask AI about only part of the drawing

![A region marked around the top cluster, with the Tidy and Ask AI bar under it](demo/region/02-region-marked.png)

Press `Z` (or pick **Region** in the toolbar, the last tool) and drag a rectangle over part of the canvas. Everything outside it is dimmed, and what is mostly inside it (at least half of each element) is selected. A bar under the region offers:

- **Tidy**: snaps sizes and corners to the grid, levels boxes that are nearly in a row or column, gives rows and columns of three or more equal gaps, and straightens loose lines and arrows. It needs no model and is deterministic: the same elements always produce the same result. It changes nothing outside the region, skips locked and rotated elements, never moves a lane on its own, keeps lane parents and bound connectors, and is one undo step. Chat agents get this same engine as the MCP `tidy` tool, scoped to exact `ids` or a `region`; an empty region there changes nothing and never falls back to the whole canvas.
- **Ask AI**: opens the AI panel scoped to the region ("Region · 5 objects · AI stays inside it"). Unlike the deterministic Tidy it can replace a sketch with clean shapes, change colours and wording, and ask a model to decide, so it costs a run and can do more than grid, alignment and spacing. The run is shown the marked part and may only add or change things that stay inside it; an edit that reaches outside is refused, and so is deleting anything that was not in the region.
- **×** clears the region. So do `Esc` and a click on empty canvas with the Region tool. A region is never saved.

Selecting a few elements shows the same bar, **Tidy · Ask AI**: Tidy and Ask AI act on the selection when there is no region. The tests cover the scope rules (`canvas_api::draft`), the shared deterministic engine (`canvas_api::tidy`), the toolbar flow (`view::panel_tests`) and parity between the toolbar and MCP (`canvas_api::tidy`). [A 24-second scripted video](demo/region/region-scope.mp4) shows the whole flow rendered in the real window: it types a request but does not run the AI. It is played from a script, not captured from a screen.

**A real AI run.** In [demo/region/real-ai](demo/region/real-ai) the real window (not an offscreen render) is driven by [window.script.json](demo/region/real-ai/window.script.json) with Rune's `--window-script`: two pen strokes (a fish and a house), the Region tool around the fish, Ask AI in Draw mode, and the prompt "Color this fish and make it look nicer…". The model (`openai/gpt-6-luna#max`) took about 4½ minutes and replaced the fish stroke with 57 elements (outline, fins, orange and teal colour, scales, an eye, shading). The saved drawing shows all 57 inside the region and the house untouched. This run calls a real model and costs credits, so it is a manual check and not part of `cargo test`: `crtalo --file X.rune-canvas.json --window-script SCRIPT.json` on a scratch copy.

### AI from OpenCode chats (MCP and HTTP)

Crtalo also runs a separate local service. It draws independent drawings while the editor is open or closed, and it never changes the open window's document. Its MCP tool takes a structured plan written by the chat's own model, so it makes no extra model call. The HTTP API also accepts a prompt, which uses the Crtalo OpenCode settings.

**Connect OpenCode.** Create a token that only you can read, then start the service in the foreground (manage it with your own service manager if you want it always on):

```bash
mkdir -p "$HOME/.config/crtalo"
(umask 077; set -C; openssl rand -hex 32 > "$HOME/.config/crtalo/service-token")
./target/debug/crtalo --serve --port 7332 \
  --token-file "$HOME/.config/crtalo/service-token"
```

The service binds **only** `127.0.0.1` and needs a bearer token on every route. `--import-root DIR` is optional and off by default: it lets the `import_copy` tool make a new drawing from a COPY of a `.rune-canvas.json` file in that one folder. The original is only read, never written or moved; links, `..` parts, special files, files over 64 MiB and images that do not match their hashes are refused. Merge this fragment into the OpenCode V2 configuration, replacing `/home/YOU` with your absolute home path:

```jsonc
{
  "$schema": "https://opencode.ai/config.json",
  "mcp": { "servers": { "crtalo-headless": {
    "type": "remote",
    "url": "http://127.0.0.1:7332/mcp",
    "oauth": false,
    "codemode": false,
    "protocol": "legacy",
    "headers": { "Authorization": "Bearer {file:/home/YOU/.config/crtalo/service-token}" }
  } } }
}
```

**Install the skill.** `bin/install` copies `skills/crtalo` to `~/.config/opencode/skills/crtalo/` and replaces only that folder. OpenCode offers the skill when someone asks for a drawing, a sketch, a flowchart or sequence diagram, an architecture or ERD (swimlanes, databases, cardinalities), a wireframe, an annotated screenshot, or a replay video. `SKILL.md` gives the workflow and says which reference to read: `hand-drawing.md`, `diagrams.md`, `architecture.md`, `timeline.md`, `charts.md`, `annotate.md`, `export-and-replay.md` and `tools.md` (every tool and argument, errors and warnings). `examples/` holds complete call sequences for eleven pictures. The same files are MCP resources at `crtalo://skill/<file>` (start with `crtalo://skill/SKILL.md`), and the server instructions tell a client to load the skill when it has one. `cargo test` checks every example against the tool schema and runs its drawing calls, so the examples cannot drift from the server.

Then check `opencode mcp list`. An example chat request: "Use Crtalo to create an editable three-box checkout diagram, and make a short drawing replay video. Return the document and preview." For a diagram the model calls `crtalo-headless_create_drawing` with a plan, then `crtalo-headless_get_drawing` until the job completes. For a hand drawing the model should use `canvas_open` and the staged tools (`draw`, `fill`, `look`, `finish`, `export`), which draw stroke by stroke: pencil construction, ink, marker colour, shading. A `create_drawing` plan with no arrows, frames, sticky notes, UI kinds, bound lines or labelled shapes is also drawn as a hand drawing: smoothed ink, thin light-grey strokes as pencil construction without fill, and fills as marker colouring after their outlines. Elements without `style.fill` get no fill. After installing a new build, restart the service and reconnect OpenCode to it; chats that were already open keep their old tool list. `include_preview: true` returns a PNG in the result when it is at most 2 MB. The result has authenticated artifact URLs and absolute local paths. The returned document opens in Crtalo.

For architecture, use `canvas_open` in `diagram` mode, then `shapes` with `lane`, `database` and `erd_table` kinds. `place` also imports Mermaid (flowchart, sequence, state, class and ER), SQL `CREATE TABLE`, SVG and CSV or Markdown tables as editable elements, with `at` as the top-left corner and `box` as the size, and `stamps` lists the saved stamps. ERD fields take `{id,name,type,key}`; arrow ends can use `{id,field}`. Use `diagram` to change lane membership or edit/reorder fields without losing relationships; `revise` to move lanes with their contents, duplicate, group, flip, lock, hide or match the size of objects; `get_state` with full detail to inspect field IDs; `layout_align` to snap, align or distribute elements; `tidy` for the app's deterministic region tidy over exact ids or a region; and `timeline_edit` to change a timeline's lanes, tracks and events in place without losing milestone arrows. Each headless edit requires the latest `revision`; the same shapes and diagram tools are available to the in-editor Diagram and Tidy agents. The complete workflow, with worked examples, is the Crtalo skill (`crtalo://skill/SKILL.md`); `crtalo://guide/drawing` is the short version.

Headless drawings and editor windows are not automatically synchronized. If an editor saves the editable file, headless detects the mismatch and refuses to overwrite either version. Preserve the file with `open_in_editor` and Save As, along with `drawing.assets`, `canvas.json` and any `baseline-<revision>-<digest>.rune-canvas.json` files. After the owner explicitly chooses the file, `canvas_open` with `id`, `accept_external: true`, the recorded `revision` and the exact `external_digest` from the conflict error validates and adopts it, backs up the old record and a reopenable copy with images embedded, and returns a new revision. The digest binds the approval to those exact bytes: if the file changes between review and approval, the call is refused and reports the new digest, so ask the owner again. This is not a merge. Each recorded version also keeps a self-contained baseline in the job folder with its images embedded, so the previous version can be preserved after an editor prunes its shared image cache. Interrupted saves can leave an exact `drawing-before-save-<id>.rune-canvas.json` backup; for a non-embedded file, copy `drawing.assets` to `drawing-before-save-<id>.assets` before opening that backup. Cooperating Crtalo processes serialize saves with a persistent hidden lock file; other programs must not remove that lock file or write concurrently. Use one service process per data folder. Before upgrading, stop or quiesce any older Crtalo service or editor build that does not take that lock: a non-cooperating writer can still change a file after a check, and the service can report that only as a later conflict, never as a merge.



**Over HTTP.** `POST /v1/jobs` returns HTTP 202 and a job ID. Send exactly one of `plan` or `prompt`:

```bash
TOKEN="$(cat "$HOME/.config/crtalo/service-token")"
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

`video` takes `chrome: true` (off by default) to draw a window frame around the replay, with its toolbar and panels, instead of the canvas alone. The frame is a drawn picture, not a screen recording.

A plan uses a 1200×800 canvas and an ordered list of editable elements. Each element needs `id`, `kind`, `x`, `y`, `w` and `h`. Paths (`freehand`, `line`, `arrow`) need at least two `points` relative to `x,y`. Coordinates outside the canvas are not fitted automatically. The MCP tool's schema lists every allowed kind and field.

A `prompt` job makes a separate OpenCode request and can use model credits. It needs a tool-capable configured model. The MCP interface accepts plans only.

Jobs run asynchronously. `GET /v1/jobs/{id}` reports `queued`, `running`, `succeeded` or `failed`, with the stage, any error and the ready artifacts. `GET /v1/jobs/{id}/files/{name}` serves the document, the PNG, the optional MP4 and GIF, and the files of exports (`export-<label>-<nnn>.<png|svg|pdf|mp4|gif>`), which the export reports by name. The MP4 can take much longer than the preview. The final frame is the same scene as the PNG.

## Themes

The window has a colour theme. Choose it in Settings (the gear beside **AI**), under **Theme**. The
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

## Keyboard shortcuts

On Linux, `Ctrl` is the command key. On macOS, use `Cmd`. Single-letter tool keys only work when no text field has focus.

| Keys | Action |
|---|---|
| **Tools & brushes** | |
| `V` | Select |
| `H` | Hand (pan) |
| `D` or `P` | Pen (ink) |
| `1` / `2` / `3` | Switch brush: Pencil / Ink / Marker |
| `[` / `]` | Decrease / increase stroke width |
| `M` | Highlighter |
| `E` | Eraser |
| `R` | Rectangle at the pointer |
| `O` or `C` | Ellipse at the pointer |
| `G` | Diamond at the pointer |
| `L` | Line |
| `A` | Arrow (drag, or click the start and click the end; ends bind to shapes) |
| `T` | Text (opens a text box; double-click an element to edit its label) |
| `S` | Sticky note at the pointer |
| `F` | Frame at the pointer |
| `N` | Pin (numbered marker): click to drop one on the element under the pointer, or on the canvas |
| `K` | Callout (arrow to a note) |
| `B` | Open Stamps popover |
| `Y` | Eyedropper |
| `Q` | Laser pointer |
| `Z` | Region: drag to mark part of the canvas, then Tidy it or Ask AI |
| `X` | Scene: mark an area for the replay camera (also turns on Show scenes) |
| `Esc` | Close an open menu, clear the tool and selection, or close the open panel/dialog |
| `?` | Show all shortcuts |
| `F1` | Open the tutorial library |
| **Insert** | |
| `/` | Open the Insert menu (then press `H`, `V`, `D`, `E`, `T`, `L`, `C`, `M`, `` ` ``, `U`, or `I`) |
| Alt+H / Alt+V | Horizontal / vertical swimlanes |
| Shift+D | Database cylinder |
| Shift+E | ERD table |
| Shift+T | Table |
| Alt+T | Timeline |
| Alt+C | Chart |
| Shift+M | Markdown note |
| ```` | Code card at the pointer (the backtick key) |
| `I` | Image from a file: choose a PNG, JPEG, WebP or SVG and it lands centred on the pointer |
| `U`, then `B` / `I` / `K` / `N` / `M` | UI button, input, card, navbar or modal |
| **Selection and editing** | |
| Shift+click | Add or remove an element from the selection |
| `Tab` / `Shift+Tab` | Select the next or previous element |
| Ctrl+A | Select all |
| Ctrl+Z / Ctrl+Shift+Z | Undo / redo |
| Ctrl+C / Ctrl+X / Ctrl+V | Copy / cut / paste |
| Ctrl+Shift+V | Paste in place |
| Ctrl+Alt+C / Ctrl+Alt+V | Copy style / paste style |
| Ctrl+Shift+C | Copy the selection (or the whole drawing) as PNG |
| Ctrl+D | Duplicate |
| Ctrl+E | Edit the selected ERD table's fields, timeline source or Markdown source (same as double-click) |
| Delete or Backspace | Delete the selection |
| Ctrl+G / Ctrl+Shift+G | Group / ungroup |
| Ctrl+Shift+L | Lock / unlock selection |
| Ctrl+Shift+H | Hide / show selection |
| Shift+H / Shift+V | Flip horizontally / vertically |
| Ctrl+] / Ctrl+[ | Bring forward / send backward |
| Ctrl+Shift+] / Ctrl+Shift+[ | Bring to front / send to back |
| Alt+Arrows | Align left / right / top / bottom (or move a single selected swimlane earlier / later) |
| Alt+Shift+H / Alt+Shift+V | Align centre (H) / middle (V) |
| Alt+Shift+X / Alt+Shift+Y | Distribute horizontally / vertically |
| Ctrl+Alt+W / Ctrl+Alt+H / Ctrl+Alt+M | Match width / height / size |
| Alt+Enter / Alt+Shift+Enter | Insert swimlane after / before the selected lane |
| Alt+Shift+C | Chart the selected table |
| Alt+N | Renumber pins |
| Alt+X | Stop tracing the selected picture |
| Arrow keys | Nudge the selection by 1 unit |
| Shift+Arrow keys | Nudge the selection by 10 units |
| Enter | Apply crop (while cropping), edit selected pin note, or edit source; save label while typing (`Shift+Enter` for a new line, `Esc` cancels) |
| Ctrl+Alt+K | Save the selection as a stamp |
| **View & panels** | |
| Shift+1 | Fit all content |
| Shift+2 | Fit the selection |
| Ctrl+= (or `=` / `+`) / Ctrl+- (or `-`) | Zoom in / zoom out |
| Ctrl+0 | Zoom to 100%, keeping the view centre |
| Shift+L | Toggle Layers panel |
| Shift+S | Toggle Show scenes layer |
| Ctrl+, | Open Settings |
| **Files** | |
| Alt+F | Open the File menu |
| Ctrl+N / Ctrl+O | New / open |
| Ctrl+S / Ctrl+Shift+S | Save / save as |
| Ctrl+Alt+Shift+S | Save as single file |
| Ctrl+Alt+S | Save a named version |
| Ctrl+Shift+I | Toggle Embed images in file |
| Ctrl+R | Replay drawing |
| Ctrl+H | Open History |
| Ctrl+Shift+E | Export drawing |
| **AI** | |
| Ctrl+K | Open Ask AI near the pointer |
| Alt+D | Toggle AI changes overlay (when changes exist) |
| Esc | Close the AI panel |
| Shift+Esc | Stop the newest AI job |
| **Presenting (F5)** | |
| Right, Down, Space, click, PageDown | Next slide |
| Left, Up, Backspace, PageUp | Previous slide |
| R | Replay the current slide |
| Drag | Laser pointer |
| P | Pause or resume auto-advance (turns it on when it is off) |
| Esc | Leave presentation |
| **Replay bar** | |
| Space | Play or pause |
| Esc | Close the replay |

Mouse and trackpad: scroll pans; Ctrl+scroll zooms at the pointer; the zoom buttons zoom around the view centre. Right-click opens a context menu.

## Command line

### Starting

| Command | Effect |
|---|---|
| `crtalo` | Start with a blank, unsaved drawing |
| `crtalo --version` (or `-V`) | Print the version, commit and platform, then exit. No window opens |
| `crtalo --file PATH` | Open a drawing |
| `crtalo annotate FILE` | Open a picture as a new untitled drawing. `-` reads the picture from standard input |
| `crtalo --serve --token-file PATH [--port N] [--data-dir DIR] [--import-root DIR]` | Run the headless service. Default port 7332; default data folder `$XDG_DATA_HOME/crtalo/jobs`. `--import-root` allows `import_copy` to read from that one folder; without it importing is off |
| `crtalo --smoke-ai` | Check the configured model. Calls the real model and can use credits |

Environment variables:

| Variable | Effect |
|---|---|
| `CRTALO_BACKEND=auto` (default) | Use XWayland when a tablet is connected at launch and XWayland is available; otherwise native Wayland |
| `CRTALO_BACKEND=x11` | Force XWayland (or X11) |
| `CRTALO_BACKEND=wayland` | Keep native Wayland |
| `CRTALO_PRESSURE=1` | Read stylus pressure, tilt and the eraser end from XInput2. Needs XWayland (or X11) and a tablet. Off by default |

### Installing, updating and services

These run without a window and without a display. See [INSTALL.md](INSTALL.md) for the step-by-step guide.

| Command | Effect |
|---|---|
| `crtalo install [--from-checkout DIR] [--channel stable\|edge\|checkout] [--skip-integration]` | Install a managed copy of the program, the launcher entry, icon and OpenCode skill, and record what was installed. `bin/install` and `bin\install.ps1` build first and then run this |
| `crtalo update [--check] [--channel stable\|edge] [--to vX.Y.Z] [--yes] [--json]` | Check for a newer signed release, or build and install it. Your settings and drawings are kept. Nothing is installed without your go-ahead |
| `crtalo rollback [--yes] [--json]` | Go back to the build before the last update, and restore the settings saved before its migrations |
| `crtalo uninstall [--remove-data] [--yes]` | Remove the program and its launcher, icon, skill and service. Keeps your settings and data unless `--remove-data` is given. Drawings are not in those folders and are never removed |
| `crtalo doctor [--json]` | Check the paths, installed and data versions, the service, the skill and the OpenCode entry, and say what to fix |
| `crtalo service install [--port N] [--create-token]`, `uninstall`, `start`, `stop`, `restart`, `status` | Manage the background service for OpenCode chats: a systemd user unit on Linux, a LaunchAgent on macOS, a logon task on Windows. The service always runs the installed launcher |
| `crtalo migrate [--status] [--dry-run] [--json]` | Show or apply upgrades of the settings files. This normally happens by itself at start; the snapshot is kept under `backups/` |

### Pictures and exports (no window)

These run without a window. They use a GPU and do not need a display.

```bash
./target/debug/crtalo --headless-document drawing.rune-canvas.json \
  --snap out.png --theme light --size 1440x900 --scale 1 --frames 1
```

| Flag | Effect |
|---|---|
| `--headless-document FILE` | The drawing to render or export. `--file` also works |
| `--export OUT` | Write `.png`, `.svg` or `.pdf` and exit. PNG uses the same renderer as `--snap` |
| `--export-scale 1\|2\|3` | Pixels per drawing unit for PNG export |
| `--assets DIR` | The image folder, when it is not beside the drawing |
| `--snap OUT.png` | Render a picture with the full window UI |
| `--frames N` | Number of frames to render (use 1 for a still) |
| `--size WxH` | Picture size in pixels, 1 to 8192 per side. Default 1200x800 |
| `--scale N` | Device scale for the picture |
| `--theme light\|dark` | Theme. Pass it explicitly for repeatable results |
| `--canvas-only` | Draw only the canvas, without window UI |
| `--view X,Y,W,H` | Fit a world rectangle into the picture |
| `--fit [PADDING]` | Fit the visible content, with optional padding in world units |
| `--only ID,ID` | Draw only these elements. With `--fit`, fit to them |
| `--paper '#rrggbb'\|none` | Paper colour, or a transparent background |
| `--plain` | No dot grid |
| `--grid-overlay` | Draw a labelled world-coordinate grid (for checking positions) |
| `--hand-json JSON` | Use this hand profile for `Mine` strokes instead of the saved one |
| `--replay` | Render the replay instead of the live drawing. `--replay-duration S`, `--replay-tip` tune it |
| `--until S` | With `--replay`: one still of the replay at S seconds |
| `--video OUT.mp4 --fps 30 --frames N` | Render a video with `ffmpeg` and `libx264` on PATH |
| `--video-jobs N` | With `--video`: draw the video in up to 2N segments, N processes at a time, then join them with `ffmpeg` without re-encoding. The frames match one run's. A document with a picture or a semi-transparent element is drawn in one run, as before. The service and the replay export pass N = a quarter of the cores (1 to 4) |
| `--replay-from S` | With `--replay`: draw nothing before S seconds. `--video-jobs` sets it for each segment |
| `--script FILE.json` | Drive the window with scripted input (clicks, keys, paste, drags). Used for tests and demos |
| `--keys`, `--pointer`, `--duration S` | With `--script` and `--video`: show key presses, show the pointer, set the length |

The `--video`, `--script`, `--keys`, `--pointer` and `--duration` flags come from Rune. The others are Crtalo's.

## Privacy and security

- **What goes to a model.** Only when you use AI. The prompt, the frozen canvas as structured data, and for vision models the frozen canvas as a PNG go to the OpenCode service you configure. That service sends them to its model provider. Local drawing, saving and export never call a model.
- **OpenCode CLI arguments.** Crtalo passes request data to the OpenCode CLI as command-line arguments. On a shared machine, other local users may be able to read them.
- **Chats are not archived.** Each AI prompt runs in a fresh OpenCode session with only the three Crtalo canvas tools allowed. Crtalo archives that session after the prompt. It never archives your ordinary chat sessions.
- **The service.** `--serve` listens on `127.0.0.1` only. Every route needs the bearer token. It rejects requests that carry a browser `Origin`. Keep the token in a file only you can read, outside version control. Do not put the service behind a network proxy or share the token. It accepts at most four jobs at once. Jobs stay on disk until you remove them; the service does not delete them. On restart, jobs whose process is gone are marked interrupted.
- **Live drawing from chats.** OpenCode chats draw in an open window only when **Let OpenCode chats draw in this window** (Settings > OpenCode connection) is on. It is **off** by default, and you can turn it off at any time. The AI panel only runs when you send a prompt.
- **Updates.** `crtalo update --check` and Help > Check for updates contact the git remote of your installation (by default the repository's `origin`) to list release tags, and `update` downloads the source from there to build it. They run only when you ask. Nothing else goes online for updates: there are no automatic checks, no installs without your go-ahead, and no telemetry.
- **Images.** Images are stored beside the drawing, named by their SHA-256 hash, and are checked before they are stored. PNG, JPEG, WebP and SVG are accepted. Files up to 32 MB (SVG up to 4 MB), up to 8,192 pixels per side and 48 million pixels in total. Saving pauses if a referenced image is missing.

## Files and folders

The paths below are for Linux. On macOS and Windows the same folders are under `~/Library/Application Support/Crtalo` and `%APPDATA%\Crtalo` / `%LOCALAPPDATA%\Crtalo`, as [INSTALL.md](INSTALL.md) lists. Setting `CRTALO_HOME` moves all of them under one folder, which is how the tests and scratch installs run.

| Path | What it is |
|---|---|
| `name.rune-canvas.json` | A saved drawing (format version 2). Version 1 drawings open and upgrade on the first edit |
| `name.assets/` | Images for that drawing, named by SHA-256. Move or copy it with the JSON file, or save a single-file drawing instead |
| `name.history/` | Named versions of that drawing. Automatic "Before restore" versions end in `-auto` |
| `~/Pictures/Crtalo/` | Default folder for Save, and the Crtalo place in Open and Save As. Files are named with the date and an index, such as `2026-12-03-1.rune-canvas.json` |
| `Drawings/` | Made inside a general folder when a drawing is saved there in Save As, so drawings do not mix with other files |
| `Exports/` | Where an export of a saved drawing starts, beside its `Drawings` folder |
| `~/.local/share/crtalo/recovery/` | Recovery copies of unsaved drawings. `trash/` holds discarded copies and is emptied after seven days |
| `~/.local/share/crtalo/embedded-assets/` | Images read from single-file drawings, named by SHA-256. A drawing that uses one marks it as used; at start, one unused for 30 days is deleted and restored from its drawing the next time that opens |
| `~/.local/share/crtalo/recent.json` | Recent drawings and folders for Open, Save As and the File menu |
| `~/.local/share/crtalo/thumbnails/` | Preview pictures of recent drawings. Safe to delete; they are drawn again |
| `~/.local/share/crtalo/stamps/` | Saved stamps |
| `~/.local/share/crtalo/jobs/` | Service jobs (default; set with `--data-dir`) |
| `~/.config/crtalo/settings.json` | Settings: the OpenCode server, the model, and `mcp_port` (default 7331) |
| `~/.config/crtalo/hand.json` | Your calibrated hand, from Settings > My hand |
| `~/.config/crtalo/service-token` | The service's bearer token (you create it; keep it private) |
| `~/.config/crtalo/schema.json` | The data version the settings files were written for. Written by the app; a missing file means the oldest layout |
| `~/.local/share/crtalo/install.json` | The install record: installed version and commit, channel, the source remote and the previous builds. Written by `crtalo install` and `update` |
| `~/.local/share/crtalo/versions/` | Previous builds kept for rollback. The newest two are kept |
| `~/.local/share/crtalo/backups/` | Copies of your settings, `recent.json`, stamps and recovery copies, taken before a settings upgrade. The newest three are kept |
| `~/.local/share/crtalo/source/` | A clean clone of the repository that `crtalo update` builds from. Your own checkout is never touched |
| `~/.local/state/crtalo/service.json` | How the background service was installed and last started |
| `~/.local/state/crtalo/update.log` | A log of updates and rollbacks |
| `~/.cache/crtalo/target/` | Build output of `crtalo update`. Safe to delete; the next update rebuilds it |

Environment variables `XDG_CONFIG_HOME`, `XDG_DATA_HOME`, `XDG_STATE_HOME` and `XDG_CACHE_HOME` change these locations as usual, and `HOME` sets where they start. `CRTALO_HOME` puts every folder under one directory instead.

Settings files with a newer data version than this build knows are read where possible but not written. The app then says that they were upgraded by a newer Crtalo, and that you can update or run `crtalo rollback`.

Autosave replaces the file with a new one, so it does not follow a symlink. Open the real file directly.

**Drawings from newer builds.** A drawing that uses a feature this build does not know opens read-only, with a note that says which version to update to. You can still view and export it. Autosave is off, and OpenCode chats cannot edit it, until you update.

## Current limitations

- **Screen and workflow recording.** Not implemented. Replay MP4/GIF files are reconstructed from the drawing, and `chrome` or `ui_script` videos are drawn or scripted on a copy of the app. Recording a real workflow would need an external capture tool and explicit consent; Crtalo does not read the screen or input devices for this.
- **Platforms.** Linux is the only platform tested by hand. There is no CI: the test suite runs on Linux before every merge. macOS and Windows code type-checks on Linux, but neither has been built or run on a real machine yet, so window, GPU, file dialog and service behaviour are unconfirmed there. This is not a packaged desktop release: there are no signed installers, and macOS and Windows install from source with `bin/install` or `bin\install.ps1`.
- **Tablets.** Rune's native Wayland backend does not receive tablet pen events yet. With a tablet connected at launch, Crtalo uses XWayland so the stylus works as a pointer. Connect the tablet before you start the app, or restart it after you plug the tablet in. Pressure, tilt and the eraser end need XWayland (or X11) and `CRTALO_PRESSURE=1`. None of them has been tested on hardware. Tilt widens pencil strokes as the pen leans. The eraser end is found by its device name containing "eraser" (the Wacom tool-type property is not read); while it is down it erases, whatever tool is selected.
- **Drag and drop.** Rune is pinned to `d248a58a`, which includes native Wayland file drops (anomalyco/rune #1808, #1866, #1872). Native delivery has not been verified on a real Wayland compositor yet. Files land where they are dropped; a drop over a panel lands at the nearest free canvas point. Paste always works. Rune's `tooling` feature is on so release builds accept the headless render flags (without it, Rune #1775 makes the headless service need a display). Rune is not moved past `d248a58a`, because revisions from #2943 on paint marker colour outside its region.
- **Fonts and scaling.** Fractional scaling and other XWayland behaviour may differ from native Wayland.
- **AI previews** use a fixed 1200×800 view and Rune's default appearance, which can differ from the window.
- **Replay** draws each stroke progressively with the pencil nib on the stroke head. `create_drawing` text in a hand drawing is written as hand lettering; clean text, sticky notes, shape labels and pins are written a character at a time, including turned labels. Code, Markdown and table cards replay as a plain outline and then their finished card, rather than typing their text. Solid fills are revealed under their marker passes, with no jump at the end. Replays are reconstructed, not screen recordings; `chrome` draws a window frame and `ui_script` replays synthetic events. Old documents lose the old plan default lavender fill (#eeebff on elements with no author and no editor id) when they load.
- **Marker colour** is clipped to its region. Regions too complex for the clipping budget are painted as one solid wash, and the result carries a `marker_clip_budget` warning. Shade is lighter than the prototype because Rune layers have no multiply blend. SVG/PDF export marker colour as a wash with clipped marks, not per-pass layers.
- **Exports.** SVG and PDF draw soft card shadows, exact rounded corners and clipped hatch lines. PDF text outside WinAnsi (Latin Extended-A such as č ć š ž đ, Greek, Cyrillic) uses an embedded subset of the bundled Inter (`assets/fonts/`, SIL OFL); other scripts and emoji still become `?`, and such text is upright even when italic.
- **Architecture.** Lanes are resized and reordered by hand, and an AI run does not do it for you; rotating a lane turns its members but does not reassign them. ERD fields use a pipe-delimited editor; write a literal `|` as `\|` and a backslash as `\\`. SQL and Mermaid ER imports get stable ERD field IDs; CSV and Markdown tables, and tables in older drawings, do not. Older Crtalo builds cannot read the new lane and database kinds or the four new endpoint values.
- **Held keys and drags.** On a native window, Rune ends a drag when a held key auto-repeats. Space panning works around it and keeps panning while Space and the button stay down; other drags (moving, drawing, the Hand tool) still end if you hold a non-modifier key during them.
- **External changes** are detected on a best-effort basis. This is not multi-writer synchronisation.
- **Single-file drawings** rewrite every image's text on a save that changes the drawing, so very large embedded drawings take longer to write; the text of each image is cached, not re-encoded. Older builds refuse these files. The embedded-image folder is shared: an image unused for 30 days is deleted at start, and the drawing that uses it restores it.
- **Acceptance.** Local editing, autosave, pointer interaction and a live AI generation flow have been exercised. Golden pictures cover every brush, hand and theme (`cargo test --locked --test golden_render -- --ignored`; `CRTALO_UPDATE_GOLDEN=1` regenerates them). They were made on one GPU and driver, so another machine may need its own. The fixed prompt set on three models is not done.

## Tests and headless rendering

```bash
cargo test --locked
cargo build --locked && python3 tests/headless_service.py  # opt-in: needs a GPU and ffmpeg
cargo build --locked && python3 tests/import_copy_service.py  # opt-in: copy import over the MCP endpoint, no GPU
cargo test --locked --test golden_render -- --ignored   # opt-in: golden pictures, needs a GPU
python3 tests/replay_frames.py   # opt-in: replay frames, incl. a redacted picture; needs a GPU and ffmpeg
./target/debug/crtalo --smoke-ai   # opt-in: calls the real configured model
```

The test suite covers rendering and shared geometry, assets and save ordering, headless flags, editor zoom and pen recording, the scene patch boundary, one-step undo, persistence conflicts and recovery, and Rune input routing.

The pictures in this README were rendered headless at 1440×900, and the tour at 1280×800, with the flags described above. The tour was rendered from a Rune script.

## Replay videos and the window frame

**These are replays, not screen recordings.** A replay redraws the drawing from its elements and its recorded strokes. Crtalo does not capture the display, the window, the pointer, the keyboard or the desktop, and it keeps no recording in the background. The app window is a *drawn* frame around that replay, off by default:

- **Live app:** File > Replay drawing, then **Export…** on the replay bar. Choose MP4 or GIF; **App window** renders the drawing inside the whole window instead of the canvas alone. It is a drawn window frame, not a recording of UI activity; only the drawing is replayed.
- **Headless service (MCP and HTTP):** `export` takes `chrome: true` for `png`, `mp4` and `gif`, and `create_drawing`'s `video` takes `chrome: true`. This draws the same window frame. `export` also takes `ui_script`: a list of synthetic clicks, drags and key presses replayed on a copy of the app, with a ripple where the pointer presses and keycaps for keys, so a video shows how an option is chosen. This is scripted playback for a demo, not a recording of a person, and it cannot reach files, dialogs, the clipboard or the network. Events can name drawing elements by id, so no pixel coordinates are needed. See `skills/crtalo/export-and-replay.md`.
- **From a script:** `bin/record-demo DOCUMENT SCRIPT.json OUT.mp4` renders any Rune input script on a copy of the document, without a display, a model or your settings. It is an offscreen render of a script, not screen capture. `demo/region/region-tidy.script.json` is the script of the region demo.

A real screen or workflow recording needs an external capture tool and the person's consent; Crtalo does not provide one.

- [Region demo (MP4, 24 s)](demo/region/region-scope.mp4), rendered with `bin/record-demo`, and its stills in [demo/region](demo/region): the Region tool, the marked region, Tidy inside it only, one undo, a second region, and the AI panel scoped to it.
- [The same through the headless MCP (MP4, 10 s)](demo/region/headless-ui-demo.mp4), from `export` with `chrome` and the `ui_script` in [headless-ui-script.json](demo/region/headless-ui-script.json).

- [Tour (MP4, 53 s)](demo/crtalo-tour.mp4): draws, colour changes, a pasted Mermaid chart, a pasted screenshot with a callout and a redaction, the AI panel with a typed (not run) request, the fox drawing's replay, and one presented slide.
- Earlier external captures on an isolated X11 desktop: [live generation and editing (80 s)](demo/crtalo-live.mp4) and [live AI cleanup (85 s)](demo/crtalo-editing-live.mp4). The diagrams there came from OpenCode Go / DeepSeek. The first shows the safety-updated build with an idle interval trimmed; the cleanup recording was made before those fixes. The [fixture prototype](demo/crtalo-design-preview.mp4) is separate and is labelled as such.

## More

- [DESIGN.md](DESIGN.md): the design record, with a status section at the top.
- [docs/next/design.md](docs/next/design.md) and [docs/next/contract.md](docs/next/contract.md): the planning notes for the ink engine, paste, AI protocol and document format 2.
- The OpenCode tool guide is in `src/canvas_api/guide.md`; the OpenCode skill that goes with it is in `skills/crtalo/`.
