# Changelog

All notable changes to Crtalo are recorded here.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project uses [Semantic Versioning](https://semver.org/). Each release has its own section, newest first, with these headings where they apply: **Added**, **Changed**, **Deprecated**, **Removed**, **Fixed** and **Security**.

Every release section ends with **Upgrade notes**. Read them before you update. They list what the update changes outside the program itself: settings that are migrated, drawings that need this version, and anything you must do once, such as running `/reload` in OpenCode chats. A section with nothing to do says so.

Releases are annotated, signed git tags (`vX.Y.Z`) on `main`. The version in `Cargo.toml` matches the tag.

## [0.7.0] - 2026-12-11

### Added

- Experimental `script` tool, behind `CRTALO_SCRIPT=1` (psychoscript, a confined JavaScript interpreter). One call runs a program against a drawing: `canvas.<tool>(args)` calls drawing tools, `layout.row`, `column`, `grid` and `center` return slots, and `canvas.state`, `element` and `ids` read the drawing. Edits are saved together; an uncaught program error keeps a consistent checkpoint by default or rolls back when requested. The agent guide is `scripting.md`.
- The scripting guide defines minimal, standard and polished effort presets with stop rules and script/look budgets; standard is the default. These are guidance, not server parameters.
- The in-app AI panel can run Claude Code, Codex, Antigravity (`agy`) or Gemini CLI as well as OpenCode. Choose the agent with the **Agent** button in **AI & chat setup**; the agents found on your PATH are marked. The panel still runs one agent with no switching per prompt.
- The model field works for every agent: for OpenCode it is `provider/model`, for the others it is that agent's own model name, and an empty field uses the agent's default. Claude Code offers `sonnet`, `opus` and `haiku`.
- Each agent's run reaches Crtalo's canvas tools through its own endpoint, `/mcp/run/<id>` on the local service, with the same bearer token.
- `crtalo mcp` is a stdio bridge to the background service, so agents that start a command rather than read a URL can draw too: Claude Code, Codex, Antigravity and Gemini CLI. It reads the token file itself, so no token goes into an agent's configuration or command line.
- `crtalo connect --agent <slug>|all [--dry-run]` registers the bridge with each agent by running that agent's own add command. `--dry-run` only prints the commands.
- Settings > Agent connections lists the agents on this computer, each with its command and a **Connect** button. Pressing it runs that command.
- `crtalo doctor` reports, for each agent on this computer, whether the Crtalo MCP server is registered.

### Changed

- `shapes` takes `align` (`left`, `center`, `right`) per shape. A `text` box grows downwards to fit its label, so a label taller than its box no longer vanishes, and a label that still does not fit warns `text_clipped` with the height it needs. A frame made by `shapes` has no "Frame" tag unless it is given a `label`.
- `canvas_open` with `id` and `size` resizes the page of an existing drawing (from its top left; nothing moves and the revision stays) and answers `resized: true`. It used to ignore the size.
- Still pictures (`look`, PNG and PDF export) keep a target up to 8:1 instead of padding it to 3:1, and a PNG of a wide drawing without a size gets up to 4096 pixels so its short side is about 540. A row of slides is no longer a thin strip in mostly empty paper.
- The `scenes` schema says `order` starts at 1.
- `revise` move, scale and rotate carry the colour areas (`fill`) of the outlines they change, and `replace` reshapes a colour area that filled exactly the replaced closed outline; one filled from several strokes gets a `stale_fill` warning. Colour used to stay behind.
- A change that would make several names both an element id and a group name names them all in one refusal.
- `export` accepts `scope: "scenes"` with `pages: "scenes"` (the slide deck), and the refusal for other scopes says what to send.
- `script` keeps what ran before an uncaught error by default (drawing, memory and the session's declarations) and says where it stopped, so an agent fixes that line and runs the rest; `on_error: "rollback"` keeps the old all-or-nothing behaviour. `canvas.erase({ids})` or `canvas.erase({in: [x, y, w, h]})` deletes by id, group or rectangle. The guide now asks agents to build large chunks, look, and correct with small edits.
- `script` runs on a TypeScript engine (psychoscript for JavaScript, a child process run by Bun 1.4+ or Node 24+), with one session per drawing: top-level declarations persist from one `script` call to the next, and the session is saved with the drawing. `reset: true` starts a fresh one. A rolled-back run leaves the session as it was. Without a JavaScript runtime, or with `CRTALO_SCRIPT_ENGINE=rust`, the Rust engine runs as before. The answer says which `engine` ran.
- `script` takes `library`: helper code kept with the drawing and run when a session is built (each time on Rust), and programs get `memory` (get, set, delete, all), JSON kept with the drawing. Both are saved on success or a kept checkpoint.
- Script saves recover interrupted sidecar writes by drawing revision; engine failures without a complete checkpoint roll back, blocked pipe writes are watched, and switching to the Rust engine invalidates a stale TypeScript session.
- `text_clipped` is not reported for arrow and line labels, which have no box to size.
- `fill` with `fills` takes `color`, `style`, `angle`, `size`, `opacity` and `hand` beside the list as every item's default.
- A `draw`, `fill` or `shapes` answer past 60 new elements lists the rest in `more_ids`.
- `wait` shows the exported PNG once there is one, instead of the last look.
- `finish` takes `accept`, warning codes kept on purpose (such as `off_canvas` for a background that bleeds off the page), so a drawing can finish with them.
- `export` with only `width` or only `height` works out the other side from the target's shape.
- `look` answers `scale_reduced` when the picture cannot reach the scale asked for.
- `canvas_open` with `id` and `paper` changes the paper of an existing drawing.
- `script`: every `canvas.<tool>` answer has a `warnings` list, empty when there are none, so `r.warnings.map` never throws.
- `script`: results carry up to six pictures, repeated warnings collapse to the latest with `repeated`, a no-look warning answered by a later look is dropped, and an id deleted earlier in a program is free again.
- Settings show **Agent: <name> · <model or default>**. The OpenCode server line appears only when OpenCode is the agent.
- The Crtalo skill is written once, to the data folder, and linked into the skills folder of every coding agent on the machine that is set up: OpenCode, Claude Code, Codex, Antigravity and Gemini CLI. Windows copies it instead of linking. An update changes every agent at once.
- A `crtalo` folder or link that is yours, in an agent's skills folder, is left alone and reported as shadowed. Uninstall removes only the links to Crtalo's copy and Crtalo's own copies.
- `crtalo doctor` checks the skill once per agent it finds: linked to this build, stale, missing, or shadowed by your own folder.
- A chat that draws in a window is labelled by the agent that sent it, such as "Claude Code chat", instead of always "OpenCode chat". A client Crtalo does not recognise is "Agent chat".
- Settings > OpenCode connection is now Settings > Agent connections, and its switch reads "Let agent chats draw in this window". It is still off by default.
- `fill` stacks colour areas by size: a larger area lies under a smaller one, so a window filled inside a building lies on top of it, and a background filled last goes behind the colour it contains instead of covering it. A colour area never covers a pen stroke drawn before it, and a solid colour that hides colour areas or pen strokes gets a `covers_ink` warning. Ink lines still show over all colour.

### Upgrade notes

- Nothing to do. The `script` tool stays off until the headless service runs with `CRTALO_SCRIPT=1`.
- Existing settings have no agent set, so the AI panel keeps running OpenCode with the same server and model.
- Claude Code, Codex and Antigravity were checked end to end with `crtalo --smoke-ai`. Gemini CLI is not verified against its program in this release.
- The OpenCode skill moves to one shared copy, which is linked into each agent's skills folder. The older copy in `~/.config/opencode/skills/crtalo` is replaced by a link on the next install or update.
- Run `/reload` in OpenCode chats, or restart agent chats, so they pick up the updated Crtalo skill.
- OpenCode keeps its current entry. Other agents connect when you choose: from Settings > Agent connections, or with `crtalo connect`.

## [0.6.0] - 2026-12-11

### Added

- The in-app AI panel can run Claude Code, Codex, Antigravity (`agy`) or Gemini CLI as well as OpenCode. Choose the agent with the **Agent** button in **AI & chat setup**; the agents found on your PATH are marked. The panel still runs one agent with no switching per prompt.
- The model field works for every agent: for OpenCode it is `provider/model`, for the others it is that agent's own model name, and an empty field uses the agent's default. Claude Code offers `sonnet`, `opus` and `haiku`.
- Each agent's run reaches Crtalo's canvas tools through its own endpoint, `/mcp/run/<id>` on the local service, with the same bearer token.
- `crtalo mcp` is a stdio bridge to the background service, so agents that start a command rather than read a URL can draw too: Claude Code, Codex, Antigravity and Gemini CLI. It reads the token file itself, so no token goes into an agent's configuration or command line.
- `crtalo connect --agent <slug>|all [--dry-run]` registers the bridge with each agent by running that agent's own add command. `--dry-run` only prints the commands.
- Settings > Agent connections lists the agents on this computer, each with its command and a **Connect** button. Pressing it runs that command.
- `crtalo doctor` reports, for each agent on this computer, whether the Crtalo MCP server is registered.
- `release/skill.md` ships with every release as `skill.md`, with the version filled in. Give a coding agent the line `Install Crtalo via https://crtalo.app/skill.md and draw me a sleeping fox`: it installs Crtalo, starts the drawing service, connects itself and checks that drawing works.
- `https://crtalo.app/install.sh` and `https://crtalo.app/install.ps1` are short URLs for the installers. They redirect to the release's installer.
- `CRTALO_VERSION` names the version to install: `CRTALO_VERSION=0.6.0 sh` for `install.sh`, or `$env:CRTALO_VERSION` for `install.ps1`. `--version` and `-Version` still win. When the GitHub API is unavailable, the installers find the latest release from its redirect.
- `crtalo selftest [--json] [--port N]` draws a small diagram through the running service and prints the PNG path and the time. Exit code 0 means the service works. A failure names the one step to take next, and the token is never printed.

### Changed

- Settings show **Agent: <name> · <model or default>**. The OpenCode server line appears only when OpenCode is the agent.
- The Crtalo skill is written once, to the data folder, and linked into the skills folder of every coding agent on the machine that is set up: OpenCode, Claude Code, Codex, Antigravity and Gemini CLI. Windows copies it instead of linking. An update changes every agent at once.
- A `crtalo` folder or link that is yours, in an agent's skills folder, is left alone and reported as shadowed. Uninstall removes only the links to Crtalo's copy and Crtalo's own copies.
- `crtalo doctor` checks the skill once per agent it finds: linked to this build, stale, missing, or shadowed by your own folder.
- A chat that draws in a window is labelled by the agent that sent it, such as "Claude Code chat", instead of always "OpenCode chat". A client Crtalo does not recognise is "Agent chat".
- Settings > OpenCode connection is now Settings > Agent connections, and its switch reads "Let agent chats draw in this window". It is still off by default.

### Upgrade notes

- Existing settings have no agent set, so the AI panel keeps running OpenCode with the same server and model.
- Claude Code, Codex and Antigravity were checked end to end with `crtalo --smoke-ai`. Gemini CLI is not verified against its program in this release.
- The OpenCode skill moves to one shared copy, which is linked into each agent's skills folder. The older copy in `~/.config/opencode/skills/crtalo` is replaced by a link on the next install or update.
- Run `/reload` in OpenCode chats, or restart agent chats, so they pick up the updated Crtalo skill.
- OpenCode keeps its current entry. Other agents connect when you choose: from Settings > Agent connections, or with `crtalo connect`.

## [0.5.1] - 2026-12-10

### Fixed

- Crtalo checks for updates when it first opens after an install, update or rollback, even if an older build checked earlier that day. A check that fails no longer waits a day to try again.
- A stable install no longer offers a new version before its release is published with a package for your system. It used to fall back to the release tag and offer to build it from source.

### Upgrade notes

- Nothing to do.

## [0.5.0] - 2026-12-10

### Changed

- Every drawing is a single file. Images are always embedded (base64) in the `.rune-canvas.json`, which is written as document version 3. No `name.assets/` folder is made for drawings any more.
- Drawings made through MCP (`canvas_open`, `create_drawing`) are single files too, so copying just the `.rune-canvas.json`, for example into a project folder, keeps its images. Existing MCP jobs become single files on their next edit.
- Older drawings with a `name.assets/` folder (version 2) still open with their images. The next save writes them as a self-contained single file and leaves the old folder untouched.

### Removed

- **File > Single file**, the **Single file** box in Save As and the per-drawing setting behind them. Every drawing now works as a single file.
- The "Single-file drawings" tutorial.

### Upgrade notes

- Older Crtalo builds refuse version 3 files, so update every machine that opens these drawings before you share them.
- An old `name.assets/` folder is not deleted or moved. Once you have checked the saved single file, you can delete the folder yourself.
- Run `/reload` in OpenCode chats so they pick up the updated Crtalo skill.

## [0.4.0] - 2026-12-10

### Added

- Project folders for MCP drawings. `canvas_open` (a new drawing) and `create_drawing` take `folder`, the chat's working directory. The drawing is saved in `<folder>/.crtalo/drawings/`, its images in `<name>.assets/`, and every export in `.crtalo/drawings/export/`. The service's own records (revisions, baselines, previews) stay in its private job folder.
- `canvas_open` takes `file` with `folder` to open a drawing already in a project's `.crtalo/drawings`, for example after cloning a repository.
- `list` takes `folder` to list that project's drawings, including files that no one has opened yet.

### Changed

- **File > Embed images in file** is now **File > Single file**, the same name as the box in Save As. Both set one per-drawing setting: while it is on (✓), every save, version and recovery copy keeps the images inside the drawing file. Resting the pointer on it explains what it does and that older builds can't open these files. Turning it on or off is still one undo step.
- A drawing made through MCP without `folder` stays in Crtalo's private job folder, and the answer warns that the agent should pass `folder`.
- Exports of a project drawing are named `<name>-<label>-<nnn>.<ext>` in the project's export folder, and their answers give `relative_path`.
- `place` may read images from the drawing's own `.crtalo/drawings` folder, so an export can be placed and annotated.
- The **More tools** (…) and brush menus look like the Insert menu: body-size names, icons in a fixed column, shortcuts as keycaps, and a wider More tools menu.

### Removed

- **File > Save as single file…** and its shortcut Ctrl+Alt+Shift+S. Tick **Single file** in Save As (Ctrl+Shift+S) instead; the box starts as the drawing's own setting. Ctrl+Alt+Shift+S now does nothing, and Ctrl+Alt+S still saves a named version.
- The Ctrl+Shift+I shortcut for embedding images. **File > Single file** has no shortcut.

### Upgrade notes

- Run `/reload` in OpenCode chats so they see the new `folder` and `file` arguments.
- Existing MCP drawings stay in the job folder; nothing is moved. Drawings keep their Single file setting; only the menu item's name and two shortcuts changed.

## [0.3.0] - 2026-12-10

### Added

- One-line installers: `install.sh` for Linux x86_64 and macOS arm64/x86_64, and `install.ps1` for Windows x64. Each downloads the GitHub Release asset, verifies it against `SHA256SUMS.txt`, and installs it for the current user. Both scripts are attached to every release, so `releases/latest/download/install.sh` and `.../install.ps1` always resolve.
- The drawing saves which presenter bar a presentation starts with (Full, Pages or Hidden), set from **File > Presenter bar** and the MCP `scenes` tool's `slides.controls`.
- While presenting, **H** (or the bar's ▾ button) cycles the presenter bar through three modes: Full, Pages (only the slide navigation) and Hidden (no bar, with a hint that H shows it). The change is for that presentation only: nothing is saved and there is no undo step.
- Crtalo checks for a newer release once a day when it opens. When one exists, the Updates dialog opens with its release notes, **Install** and **Cancel**, and **Skip this version**. If you are busy (another dialog open, or presenting), a small **Update X available** pill waits in the top bar instead. Turn the check off with **Settings > Check for updates when Crtalo opens**.
- After an update installs, the dialog shows **What's new** with the release notes, then **Restart now** or **Later**.

### Changed

- **Settings > Check for updates** checks at once and shows the result in one dialog: Checking, Up to date, the new version with its release notes, then one progress bar while it installs. Help no longer has its own **Check for updates…** button, and the dialog's separate **Check now** step is gone.
- AI has one entry: Ctrl+K, the **AI** button, or **Ask AI** on the region or selection bar. One agent with every headless MCP editing tool and the crtalo skill picks draw, diagram, annotate or tidy itself. Scope limits it: nothing selected is the whole canvas, a selection is its bounds plus a margin, and a marked region is that region. The **Beautify** button, its Ctrl+Enter and Shift+C shortcuts, the Draw/Annotate/Diagram/Tidy tabs and the canned clean-up prompt are removed. Deterministic **Tidy** (no AI) stays as a button on the region bar, which now also appears for a selection as **Tidy · Ask AI**. The guided tour and tutorials describe the new entry.
- README is now a short landing page: what Crtalo is, install, AI and agent setup, and links. The reference material moved to `docs/`, indexed by `docs/README.md`, with new guides for installing, AI and agents, and building from source.
- While presenting (F5), the laser pointer is always on: dragging draws a laser trail and a click goes to the next slide. Q no longer toggles a laser, and the presenter bar's Laser button is gone. A presentation never changes the editor's tool, so the tool you had selected before F5 is still selected after Esc. Outside presentation, Q and the toolbar's Laser tool work as before.

### Fixed

- Release notes in the update dialog were only GitHub's "Full Changelog" link. Releases now publish this version's CHANGELOG.md section, and the updater reads CHANGELOG.md when a release's notes are empty or generated, listing every version you skip over.

### Upgrade notes

- Nothing to do outside the app. Crtalo now reads the GitHub release list once a day when it opens (it never installs without you); turn that off in Settings if you prefer manual checks.
- Run `/reload` in open OpenCode chats after updating, so they see the `scenes` tool's new `slides.controls` option.

## [0.2.1] - 2026-12-09

### Added

- `generate_image` AI tool and removed the 15-minute cap on AI runs.
- Prebuilt GitHub Release updates in **Check for updates…** and `crtalo update`: `stable` installs (including Windows setup wizard, macOS `.dmg`, and Linux tarball installs without a source checkout) now download and SHA-256 verify published release archives directly instead of requiring a local Rust build.
- MIT `LICENSE` and `.github/CODEOWNERS`.

### Changed

- Scaled UI elements for smaller screens, prevented panel overlaps, and auto-closed the AI panel on submit.
- Added in-place table cell editing, file previews in the Open dialog, and selection cleanup.

### Upgrade notes

- Nothing to do outside the app. Use **Help → Check for updates…** (or `crtalo update`) to upgrade.

## [0.2.0] - 2026-12-09

### Added

- PDF with one page per scene. `export` takes `pages: "scenes"` for a PDF (`--pdf-pages scenes` on the command line), and the Export dialog offers **Pages: One page / Per scene** for a PDF of a drawing with scenes. Each page is what presentation mode shows for its scene: the scene's rectangle with the same margin, everything inside it drawn, and the page keeps the scene's proportions. Pages follow scene order, each is bookmarked by its scene's label (or "Scene n"), and the fonts are shared across pages. The export says how many elements no page draws. Up to 30 scenes; PDF only, for the whole drawing, not with the app window.
- Install, update, rollback, doctor and uninstall commands. `crtalo install` puts a managed copy of the program in a fixed place and keeps the previous build for rollback. `crtalo update` builds and installs a signed release tag, `crtalo rollback` goes back to the previous build, `crtalo doctor` checks the installation, and `crtalo uninstall` removes the program and integration files and keeps your data unless you ask otherwise.
- `bin/install` for Linux and macOS, and `bin\install.ps1` for Windows. Both build a release version and hand over to `crtalo install`.
- `crtalo service install`, `uninstall`, `start`, `stop`, `restart` and `status`, for a background service that starts at login: a systemd user unit on Linux, a LaunchAgent on macOS and a logon task on Windows.
- `crtalo migrate`, with `--status`, `--dry-run` and `--json`. Settings files carry a data version, and an upgrade takes a snapshot of your settings and recovery copies before it changes anything. Older builds do not write a file that a newer build has upgraded.
- `crtalo --version` (and `-V`), which prints the version, the commit and the platform.
- macOS and Windows support in the code. It type-checks on Linux; building and running it on real machines is still to be confirmed.
- Feature tags on drawings. A drawing that uses a feature an older build does not know opens read-only in that build, with a note that says what to update. Viewing and export still work, and autosave is off.
- A Crtalo app icon: SVG and PNG for Linux, with an `.icns` for the macOS app bundle and an `.ico` for the Windows program.
- The Help menu's **Check for updates** entry. It checks only when you ask.
- Slideshow video: `export` with `style: "slides"` (MP4 or GIF with scenes) shows the finished drawing and glides between scenes, each on screen for its slide time, with nothing drawn. `scene_hold` is then the seconds on screen (0.5 to 120), and `seconds` sets the total by scaling every slide. The command line takes `--replay-style slides`.
- Slides in the editor. The replay bar has a **Draw / Slides** chip (shown for a replay that follows scenes): Slides hides the speed presets, the Hold stepper becomes **Slide time**, and switching keeps the scene you are in. The Export dialog has **Style: Draw / Slides** under Camera for MP4 and GIF. In Slides, **Own times** (each scene's own slide time) or **Length** sets the length, a **Slide time** field overrides every scene, and the duration preview is the slides' length. Pen tip is not offered, since nothing is drawn. The Scenes panel has **Show for** on each scene and **Slide time** for the drawing (`meta.slides.show_for`); **Auto** gives back the default, five seconds.
- Scene slide times: a scene can set `show_for` (seconds on screen as a slide, 0.5 to 120, default 5 through the drawing's `meta.slides.show_for`). The `scenes` tool sets it per scene, and `slides: {show_for, auto_advance, loop}` sets the drawing's slide settings, which are saved with the drawing.
- Presentation auto-advance. File > Present > Auto-advance (saved with the drawing, one undo step) moves the show on after each slide's time. The presenter bar has a play/pause button, a slide-time stepper, a Loop toggle and a thin progress line, and P pauses or resumes the clock. The clock holds during a replay (R) and for 2 seconds after the last laser point. Without Loop the show stops on the last slide with "End · Esc to exit".

### Changed

- Shapes are drawn exactly by default: a new rectangle, ellipse or diamond starts in the Clean hand, and the MCP `shapes` tool gives its boxes and arrows Clean outlines in every mode. The pen still writes in the Sketch hand; the HAND row still offers Clean, Careful, Sketch, Loose and Mine, a hand picked for shapes is remembered for the next one, and a `hand` argument on `shapes` still makes a hand-drawn diagram.
- The data, config, state and cache folders are unified in one module, `src/paths.rs`, which every part of the app uses. On Windows and macOS they follow the usual system folders. On Linux the paths do not change, so an existing installation keeps its files where they are.
- The install script is now a thin wrapper: the install logic lives in the program, so Linux, macOS and Windows share one implementation and its tests.
- The launcher entry, the icon and the OpenCode skill are written from the installed program, not from the checkout, so they stay valid after the checkout moves or is cleaned.
- The Insert menu shows the keyboard key beside every action that has one (Backtick, U, I). Image, Code card and UI components are no longer repeated in the toolbar's More menu, so each action has one home.
- The **AI** button has moved out of the top-right corner and joined **Beautify** in one AI cluster in the bottom-right corner, beside **?**. The top-right pill is now Settings (⚙) alone, so AI and app preferences are no longer side by side. The button still counts the working jobs (`AI · 2`) and now lights up while they run. Ctrl+K and Ctrl+Enter are unchanged.
- The File menu's recent drawings are named by their titles, not their file names, so drawings saved as `drawing.rune-canvas.json` no longer all read "drawing". Each row also shows a small preview and how long ago it was opened, and the menu is wider. The Open dialog's preview cards use the same names.
- Keyboard shortcuts for every remaining Insert item (both direct shortcuts and `/` quick-insert chords), toolbar tools (`B` Stamps, `X` Scene, `1`/`2`/`3` brushes, `[`/`]` stroke width), File menu (`Alt+F` and per-row shortcuts), canvas arrangement (Flip, Lock, Hide, Align, Distribute, Match size, Zoom), and app panels (`Ctrl+,` Settings, `Shift+L` Layers, `Ctrl+Shift+E` Export, `Ctrl+R` Replay, `Ctrl+H` History, `F1` Tutorials).
- `canvas_open` with an `id` and a `mode` switches the saved drawing to that mode and reports it as `mode`. The mode is saved with the drawing, and the revision does not change. Without `mode` the saved mode stands, as before.
- An element id and a group name cannot be the same word. A change that would make one (a group named after an element, or an element named after a group, in either order) is refused with a message that says so. A clash a drawing already has is left alone.
- A paced MP4 or GIF (a length worked out from `speed`, or a slideshow's slides) that runs past 60 seconds says so in the export answer's `notes`, and that `seconds` gives a fixed length.
- Export file names come from one rule for every format, with the crop and the scope (`export-drawing-scenes-001.mp4`). A test pins it for video as well as stills.
- A PDF with one page per scene is much smaller. A picture that several pages draw is stored once instead of once per page, and each page leaves out what does not reach it, so no page carries the whole drawing in its content. A three-scene drawing with one photo went from 4.6 MB to 1.5 MB, and the pages look the same. Single-page PDFs are byte-for-byte unchanged, except one that draws the same picture twice, which now stores it once.

### Fixed

- The Laser pointer's drag panned the canvas, as if the hand tool were held: the drawing slid under the pointer instead of a trail being left. A laser drag now records only its fading trail, and the trail redraws with the pointer and fades away by itself instead of freezing until the next event. The viewport, the document and undo are untouched.
- Scene crops: `look` with a scene id, and `export` with a scene crop or scope, framed the wrong place for any scene that is not at the top-left corner of the drawing. Each now frames exactly its scene, `[x, y, w, h]`.
- `place` with `chart` as a JSON object sent as a string (the form some MCP clients use) is read as that object, not as source text. `chart_edit` takes the same object as its whole `source`.
- The replay bar runs past the window below about 1100 px. Below 1240 px, where the one-row bar no longer fits beside the bottom-left view controls, it takes the window's width (up to 900 px), sits above the view controls and the status, and sets its controls in two rows over the track. Wide windows keep the one-row layout.
- The Scenes panel's stepper rows were out of line where a row had an extra **Auto** button. Every row's − / value / + now sits in the same columns, with Auto in a fixed slot on the right.
- The presenter HUD spilled Loop, Replay, Laser and Exit out of its panel when a scene had a long label. The HUD is now at most 720 px and fits a window down to 800 px; the counter takes the room the controls leave and truncates, and below 680 px it shows only "n / m".
- Renderers and other child processes start after Crtalo is updated while it is running. On Linux they run `/proc/self/exe`, which is the build that is running, instead of a path that reads `(deleted)` once the file is replaced.
- `place` with one number as `box` makes a code card and a chart that wide. Before, both came out square. Code keeps its natural height and a chart its default shape.
- A scene caption no longer repeats the number when the label already starts with it: `1. Hand-drawn` under scene 1 is shown alone.
- Auto-made ids no longer take a name that a group already holds. After `callouts` on a chart, a `pins` call on the same chart was refused with "would be both an element id and a group name"; the callout's group now keeps its name and the pins get their own ids. Generated `grp_` group names skip element ids the same way.
- Scene slide settings no longer make the next MCP call report a drawing conflict. Setting a scene's `show_for` or the slides settings made every later call on that drawing fail with "the document and revision record disagree", and recovery could not repair it. The revision record now carries the same feature tags as the file. Drawings already in that state load again.
- The replay bar overlapped the view controls at the bottom left, and with the Draw and Slides chip its last buttons ran past its edge. It is wider for a replay that follows scenes and starts clear of the view controls.
- Changing dash, font, text alignment, text colour, opacity, fill angle, roughness, or markdown card contents now invalidates cached render tiles immediately instead of showing stale styling, and changing a text element's font, font size, or label expands its box so large text no longer disappears.

### Upgrade notes

- A drawing that already uses one word for an element and a group still opens and can be edited. Only a change that makes a new clash is refused.
- Drawings without slide settings are saved byte-for-byte as before. A drawing that sets `show_for` or `meta.slides` is marked with the `scene-slides` feature tag, so an older build opens it read-only rather than dropping those fields.
- Run `bin/install` once from your checkout to move to the managed install. After that, use `crtalo update` (or Help > Check for updates in the app).
- If you already run the headless service from a hand-written systemd unit, `crtalo service install` adopts it: it writes the managed unit in its place and keeps the same port and token file. A unit you have customised is left alone, and the command tells you so.
- The folder `~/.local/share/crtalo/previous` (written by the older install script, about 340 MB) is no longer used. It can be deleted. Crtalo never deletes it for you.
- OpenCode chats: run `/reload` after the update, so chats see the current tool list. Chats that were already open keep their old tools until you do.
- The recent list (`recent.json`) keeps each drawing's title. Lists from before this change still load; their titles are filled in the first time the File menu or the Open dialog opens. Nothing to do.
- Restart any open Crtalo windows, and restart the service with `crtalo service restart`, to run the new version.
