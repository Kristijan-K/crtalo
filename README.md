# Crtalo

Crtalo is a local-first desktop drawing app for Linux, macOS and Windows, with a hand-drawn ink style, editable diagrams and charts, image annotation, replay videos and an optional AI panel. It is built with [Rune](https://github.com/anomalyco/rune).

![Six-scene Crtalo feature tour: hand-drawn ink, swimlanes, database ERD, code callouts, timelines and replay](demo/tour-collage.png)

[Watch the 53-second tour (MP4)](demo/crtalo-tour.mp4)

## Feature tour

| 1 · Hand-Drawn Ink & Fill | 2 · Swimlanes & Architecture | 3 · Database & ERD |
|---|---|---|
| ![Hand-drawn ink landscape with marker washes and hatch shading](demo/tour-1-hand-drawn-ink-fill.png) | ![Swimlane architecture diagram: Web App, API Gateway, Auth Check, Worker and Postgres DB](demo/tour-2-swimlanes-architecture.png) | ![Database ERD: Users, Drawings and Scenes tables with relationships](demo/tour-3-database-erd.png) |
| 4 · Code, Markdown & Callouts | 5 · Timelines & Data | 6 · Replay & Presentation Mode |
| ![Code card with callouts, pins and replay settings](demo/tour-4-code-markdown-callouts.png) | ![Tour timeline beside the replay speed and hold presets table](demo/tour-5-timelines-data.png) | ![Replay controls: custom speed, scene hold timing and full-screen present](demo/tour-6-replay-presentation.png) |

## Several drawings in one window

Keep a reference sketch open while you try a new layout. Click **+** or press **Ctrl+O** to open another drawing. Use **Ctrl+N** for a blank one. Switch with **Ctrl+Tab** and return to the same zoom, position and undo history. The [Open images sidebar](docs/features.md#open-images) lists every open drawing.

![Crtalo with several drawings open, the active drawing highlighted and previews in the Open images sidebar](docs/images/open-images.png)

## What it is

- A drawing and diagram canvas that works offline. Every stroke, shape, image and label is a real element you can select, edit and reorder.
- Hand ink with pencil, ink and marker brushes and four hands: clean, careful, sketch and loose. A **Mine** hand can be calibrated from six strokes of your own handwriting.
- Shapes, swimlanes, database cylinders, ERD and ordinary tables, timelines and charts — plus **60 curated shapes in 4 bundled packs** (Tech & Cloud, Process, UML and Flowchart) and **native UML** (structured class boxes and Mermaid sequence diagram blocks; use-case, state and activity notation via the UML pack). Arrows bind to shapes at their ends and follow them when they move.
- **Smart grid:** select an elbow connector and turn on Smart grid to route around boxes and separate neighboring lines. Adjust the corner radius, pin a segment, or use a bridge or gap to distinguish crossing lines. [Scripting examples](skills/crtalo/diagrams.md).
- Paste Mermaid and D2 sources, SQL DDL, docker-compose, OpenAPI, CSV or Markdown tables, Markdown, code, SVG and images. Mermaid/D2 paste defaults to **one editable source/text block** (with **Shapes** beside it when you explicitly want loose shapes, and a native **UML classes** reading for class diagrams); annotate pictures with crop, redaction, blur/pixelate (obscure, not secure), spotlight, pins and callouts; replay a drawing as MP4 or GIF — with connector flow and optional scene narration (a narrated MP4 carries spoken audio plus burned, track and `.srt`/`.vtt` captions, while a GIF is silent and shows burned captions only) — present it with scenes, and export PNG, SVG or PDF (still exports never draw flow particles).
- **Smart Import:** import 13 document formats — PowerPoint `.pptx`, PDF `.pdf` (in **Editable** or **Page images** mode for complex layouts), and Excel `.xlsx` directly via **File → Import document…** or drag/drop, plus `.drawio`, `.vsdx`, `.docx`, `.odp`, `.ods`, `.excalidraw`, `.html`/`.htm`, `.json`, `.ipynb` and Marp `.md` via paste/shared backend and MCP (`crtalo.documents.*` and `canvas.documents` with `--import-root`). Review the converted preview — with an **Original** pane beside it when the source can be rendered safely (PDF pages), and an honest note when it cannot — before one undoable import, or optionally redraw selected units with a configured AI agent. No Office install is needed. See [Smart Import](docs/features/smart-import.md).
- Optional AI: an in-app panel draws into the open window, and OpenCode chats draw through a local MCP service.
- Styles: a short written guide the AI reads before it draws, so drawings share one look. Crtalo ships the **Default** style; make your own from a style board in the command palette with **Save & compile** (rules pass, then an AI pass by default) or **Rules only** (local, sends nothing). See [Styles](docs/features/styles.md).
- Templates: reusable full-canvas drawing boards in your global templates folder. Start a new drawing from a template or paste one into an active drawing, in the command palette or over MCP. See [Templates](docs/features/templates.md).
- Live Share: share an open drawing with a **Quick link** from your window, or make a **Persistent link** the Crtalo service keeps working for a saved drawing even with no window open; guests join from their own Crtalo window and the drawing stays on your disk. A persistent link's owner can also enable a separate **browser (web) link** in the persistent-share UI: the viewer is bundled with a standard install, browser guests are always view-only (including hidden layers), and the link stays on this computer's loopback listener until the owner explicitly chooses **Publish**, which sends it through OpenTunnel — available by default with nothing to set up, and off entirely with `CRTALO_WEB_PROVIDER=off`. A headless AI chat can do the same on request with `crtalo.share.create({id})` in a service-level script (by drawing id, view-only by default; `web: true` alone stays local, and only `web: true` with `tunnel: true` publishes). See [Live Share](docs/features/live-share.md).
- Projects: folders holding `.crtalo/drawings` are indexed automatically and listed in the unified Open/Save dialog's **Projects** view (and badged in Ctrl+O), so agents' project drawings are easy to reopen; Save As defaults to the project's drawings folder inside a project. See [Files and folders](docs/files.md).
- Merge drawings: bring another drawing or a copy back into the open one. Clean, blank-canvas and unrelated merges apply at once; conflicts open a non-blocking review with Ours/Theirs/Both, AI merge, Edit, Compare, filters and a queue for several drawings. See [Merge drawings](docs/features/merge.md).

A drawing stays editable after it is saved: a pasted Mermaid/D2 diagram stays one editable source block by default (choose **Shapes** for loose shapes and bound arrows), a table becomes a grid you can edit, and a picture stays a separate picture that crop, redaction, blur/pixelate and spotlight change for the export without touching the source file.

## Requirements

On Linux, Crtalo needs an X11 or Wayland desktop. Rune uses Vulkan when available and can fall back to CPU rendering. fontconfig and xkbcommon are normally present on a desktop install. ffmpeg is optional, for MP4 and GIF. [docs/install.md](docs/install.md#runtime-requirements) has the full list.

Building from source also needs Rust 1.99.1, git and a C compiler; [docs/building.md](docs/building.md) lists the packages for each system.

## Install

Linux and macOS:

```bash
curl -fsSL https://crtalo.app/install.sh | sh
```

The installer puts the program, the launcher entry and the Crtalo skill in place for your user. The skill is linked into the skills folder of every coding agent it finds on the machine. Flags go through `sh`, for example `... | sh -s -- --version 0.2.1`. [docs/install.md](docs/install.md) covers paths, updates and removal.

Windows (PowerShell):

```powershell
irm https://crtalo.app/install.ps1 | iex
```

Or give the one-sentence prompt `Install Crtalo via https://crtalo.app/skill.md and draw me a sleeping fox` to a coding agent, and it installs Crtalo and connects itself. See [docs/agents.md](docs/agents.md#let-your-agent-install-it).

Or download a release asset by hand from [releases/latest](https://github.com/Kristijan-K/crtalo/releases/latest):

| Platform | Asset |
|---|---|
| Linux x86_64 | `crtalo-<version>-linux-x86_64.tar.gz` |
| macOS arm64 | `Crtalo-<version>-macos-arm64.dmg` |
| macOS x86_64 | `Crtalo-<version>-macos-x86_64.dmg` |
| Windows x86_64 | `Crtalo-Setup-<version>-x86_64.exe`, or the portable `crtalo-<version>-windows-x86_64.zip` |

- The Linux tarball contains `install.sh`, which runs the same managed install as the one-liner.
- The macOS DMG holds the app bundle; drag it to Applications.
- The Windows setup installs per user, without an administrator prompt. The portable zip runs from the folder you extract it to.

A managed install puts the program in `~/.local/bin/crtalo` on Linux, `~/Applications/Crtalo.app` on macOS and `%LOCALAPPDATA%\Programs\Crtalo` on Windows. Settings, data and the install record live in the folders listed in [docs/install.md](docs/install.md#where-things-go).

The Linux build needs glibc 2.35 or newer; [docs/install.md](docs/install.md#linux-distributions) lists the distributions that work. There are no distribution packages, so installs and updates come from the release archives.

## First run

On a new installation, a one-time welcome offers a six-step guided start: **Draw**, **Shapes**, **Select & style**, **Import**, **Save & export** and **Explore**. The last step points to optional **Set up AI…** and the **Tutorial library**; you can skip either and draw locally without an account or a model. AI & chat setup is always optional and can also be opened from Settings (Ctrl+,) or Help (?) at any time. Opening a drawing or answering a recovery offer takes precedence over the welcome.

The **?** Help window has **Shortcuts** and **What's new** tabs. **What's new** reads the changelog bundled inside the app, offline: the installed release's highlights, previous releases, the full changelog, and — clearly marked as not yet released — the Unreleased changes in a development build. The tutorial library (also F1) has searchable cards with shortcuts and step-by-step instructions, and it works offline; cards with a live walkthrough offer **Guide me**. The same topics are indexed in [docs/tutorials.md](docs/tutorials.md). [docs/getting-started.md](docs/getting-started.md) covers the tour and first-run setup in full.

## Set up AI for agents

Two separate connections, both optional. [docs/agents.md](docs/agents.md) has the full setup.

**In-app AI panel.** Settings (Ctrl+,) shows the agent the panel runs and its model under **AI & models**; **AI & chat setup** is where you choose them. The agent can be OpenCode (the default), Claude Code, Codex, Antigravity or Gemini CLI, and each runs under its own sign-in. For OpenCode the model must support tools, and OpenCode handles provider sign-in, so Crtalo never asks for provider credentials. Claude Code, Codex and Antigravity are checked end to end; Gemini CLI is not yet verified against its real program. See [AI and agents](docs/agents.md). Press Ctrl+K or the **AI** button to open the panel.

**Crtalo skill and MCP.** The skill is installed once with Crtalo and linked into the skills folder of each coding agent on this machine (OpenCode, Claude Code, Codex, Antigravity and Gemini CLI). [docs/agents.md](docs/agents.md) lists the folders. To let OpenCode chats draw through the local service:

```bash
crtalo service install --create-token
```

Then open **Settings > Agent connections**, copy the MCP entry and merge it into `opencode.json` under `mcp`. Other agents (Claude Code, Codex, Antigravity, Gemini CLI) connect with `crtalo connect`; see [AI and agents](docs/agents.md#connect-any-agent). It points at `http://127.0.0.1:7332/mcp` and your token file. Run `/reload` in OpenCode, then check it with `opencode mcp list`. Chats that were already open keep their old tool list until you reload.

The `script` tool, the only tool the service lists, runs drawing programs with persistent helpers and recovery between calls; it is on by default. See [scripting](docs/agents.md#scripting). When asking an agent to draw, you can request minimal, standard or polished effort; **standard** is the guide's default, not a server-enforced setting.

## Build from source

You need Rust 1.99.1 (rustup reads `rust-toolchain.toml`), git, a C compiler and about 5 GB free for the first build. Run `bin/install` on Linux or macOS, or `powershell -ExecutionPolicy Bypass -File bin\install.ps1` on Windows. [docs/building.md](docs/building.md) has the prerequisites, the development loop, tests and cross-platform notes.

## Documentation

[docs/README.md](docs/README.md) indexes every page. The main ones:

- [Installing](docs/install.md): install paths, Linux distributions, updates, rollback, uninstall.
- [Getting started](docs/getting-started.md): the welcome tour, tutorial library and first-run setup.
- [Feature tour](docs/features.md): drawing, diagrams, paste, images, slides, replay, themes, Live Share, merge drawings.
- [Merge drawings](docs/features/merge.md): three-way copies, auto-apply, the conflict review and merging in Live Share.
- [Keyboard shortcuts](docs/keyboard-shortcuts.md): every tool, editing, view, file, AI and presentation key.
- [Command line](docs/cli.md): flags, service commands, headless renders and exports.
- [AI and agents](docs/agents.md): AI panel, OpenCode skill, MCP service and HTTP API.
- [Files and folders](docs/files.md): drawing files, images, history, recovery and settings paths.
- [Privacy and security](docs/privacy.md): what leaves your machine and what the service protects.
- [Current limitations](docs/limitations.md): what is not implemented or not yet confirmed.
- [Tutorial catalog](docs/tutorials.md) and [tutorial authoring](docs/tutorial-authoring.md).
- [Building from source](docs/building.md) and [Releasing](docs/releasing.md).
- [Design record](DESIGN.md) and the [design notes](docs/next/design.md).

## Status and license

- **Status:** an early development build. Linux is tested. macOS and Windows are built by CI and lightly tested, so expect rough edges; read [Current limitations](docs/limitations.md) before you use it for work that matters.
- **Released vs unreleased:** the latest published release is **0.16.2** (18 December 2026). This documentation also covers the development build after 0.16.2, whose features are **unreleased** until the next tag: shape packs (60 curated shapes in 4 packs), the Elements drawer with armed click-to-place, default anchor points, direct line bending, interior rect containment and saved arrow defaults, native UML classes and Mermaid/D2 editable source blocks (including unified sequence diagrams), smart grid routing and animated connector flow (with particle size and custom hex colour), Slide/Fade presentation transitions (with direction and speed), narrated MP4/GIF with captions, picture blur/pixelate, Crtalo projects in the unified Open/Save **Projects** view, and the view-only browser viewer for persistent links. They are listed under Unreleased in [CHANGELOG.md](CHANGELOG.md).
- **License:** Crtalo is released under the [MIT license](LICENSE).
- **Changes:** every release, with upgrade notes, is in [CHANGELOG.md](CHANGELOG.md); in the app, Help (?) → **What's new** reads the same changelog offline.
