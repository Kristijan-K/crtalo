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
- Shapes, swimlanes, database cylinders, ERD and ordinary tables, timelines and charts. Arrows bind to shapes at their ends and follow them when they move.
- Paste Mermaid diagrams, SQL DDL, docker-compose, OpenAPI, CSV or Markdown tables, Markdown, code, SVG and images; annotate pictures with crop, redaction, spotlight, pins and callouts; replay a drawing as MP4 or GIF, present it with scenes, and export PNG, SVG or PDF.
- **Smart Import:** import PowerPoint `.pptx`, PDF `.pdf` and Excel `.xlsx` files as editable scenes, sections, tables and charts, through **File → Import document…** or by pasting or dropping a document file. Review the result before one undoable import, optionally redraw selected units with a configured AI agent, and inspect/prepare/import through the MCP document functions. No Office install is needed. See [Smart Import](docs/features/smart-import.md).
- Optional AI: an in-app panel draws into the open window, and OpenCode chats draw through a local MCP service.
- Styles: a short written guide the AI reads before it draws, so drawings share one look. Crtalo ships the **Default** style; make your own from a style board in the command palette. See [Styles](docs/features/styles.md).
- Templates: reusable full-canvas drawing boards in your global templates folder. Start a new drawing from a template or paste one into an active drawing, in the command palette or over MCP. See [Templates](docs/features/templates.md).
- Live Share: host an open drawing and let others join it from their own Crtalo window, peer to peer, with a link and no setup; the drawing stays on your disk. See [Live Share](docs/features/live-share.md).

A drawing stays editable after it is saved: a pasted Mermaid diagram becomes real shapes and bound arrows, a table becomes a grid you can edit, and a picture stays a separate picture that crop, redaction and spotlight change for the export without touching the source file.

## Requirements

Crtalo needs a Vulkan- or OpenGL-capable graphics driver and, on Linux, an X11 or Wayland desktop. fontconfig and xkbcommon are normally present on a desktop install. ffmpeg is optional, for MP4 and GIF. [docs/install.md](docs/install.md#runtime-requirements) has the full list.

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

On a new installation, a one-time welcome introduces the canvas and offers a short hands-on tour. The tour ends with optional AI and chat setup, and you can skip either part and draw locally without an account or a model. Reopen the tour or setup later from Settings or Help; opening a drawing or responding to a recovery offer takes precedence over the welcome.

The in-app tutorial library (F1) has searchable cards with shortcuts and step-by-step instructions, and it works offline. Help (**?**) opens shortcuts and **What's new**, which shows the installed version and date, highlights, previous releases, unreleased notes and the full bundled changelog offline, with tutorial navigation. The same topics are indexed in [docs/tutorials.md](docs/tutorials.md). [docs/getting-started.md](docs/getting-started.md) covers the tour and first-run setup in full.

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
- [Feature tour](docs/features.md): drawing, diagrams, paste, images, slides, replay, themes, Live Share.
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
- **License:** Crtalo is released under the [MIT license](LICENSE).
- **Changes:** every release, with upgrade notes, is in [CHANGELOG.md](CHANGELOG.md).
