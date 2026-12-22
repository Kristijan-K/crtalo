---
name: crtalo-setup
description: Install Crtalo (a local drawing app with an MCP drawing service), connect it to this coding agent, and prove it works by rendering a drawing. Linux x86_64, macOS arm64/x86_64, Windows x86_64.
---

# Crtalo setup (v{{VERSION}})

Crtalo is a local drawing app. A small background service on this computer lets coding agents draw diagrams, sketches, charts and timelines. These steps install Crtalo, connect this agent to it and check that drawing works.

Go through the steps in order. Tell the person what each step does. Stop and ask only where a step says so.

## 1. Install

On Linux or macOS, run:

```bash
curl -fsSL https://crtalo.app/install.sh | sh
```

On Windows, run this in PowerShell:

```powershell
irm https://crtalo.app/install.ps1 | iex
```

The installer:

- downloads the release for this computer from GitHub,
- checks it against the release's SHA256SUMS.txt, and stops if the SHA-256 does not match,
- installs for the current user only. No admin rights are needed,
- puts the program at ~/.local/bin/crtalo on Linux, ~/Applications/Crtalo.app on macOS and %LOCALAPPDATA%\Programs\Crtalo\crtalo.exe on Windows,
- links the crtalo drawing skill into each coding agent it finds.

To pin a version, set CRTALO_VERSION before the installer runs:

```bash
curl -fsSL https://crtalo.app/install.sh | CRTALO_VERSION={{VERSION}} sh
```

```powershell
$env:CRTALO_VERSION = '{{VERSION}}'; irm https://crtalo.app/install.ps1 | iex
```

Linux needs glibc 2.35 or newer. There is no Linux arm64 build yet, and Alpine or other musl systems are not supported.

Check the install:

```bash
crtalo --version
```

If crtalo is not on PATH, use the full launcher path that the installer printed.

## 2. Start the drawing service

```bash
crtalo service install --create-token
```

This sets up the background service: a systemd user unit on Linux, a LaunchAgent on macOS, or a logon task on Windows. It listens on 127.0.0.1:7332 only. It also creates a token file that only this user can read.

This step is part of what the person asked for. Run it without asking, and tell them it is running.

## 3. Connect this agent

Find the slug for the agent you are:

| Agent | Slug |
|---|---|
| OpenCode | `opencode` |
| Claude Code | `claude` |
| Codex | `codex` |
| Antigravity | `agy` |
| Gemini CLI | `gemini` |

Run this with your slug:

```bash
crtalo connect --agent <slug>
```

To see the command first, without running it, add --dry-run:

```bash
crtalo connect --agent <slug> --dry-run
```

For Claude Code, Codex, Antigravity and Gemini CLI, connect runs that agent's own add command. It registers the drawing service. Crtalo never edits an agent's configuration file itself, and the token never goes into any agent's configuration.

For OpenCode, connect prints a configuration fragment and changes nothing. Show the fragment to the person and ask before you merge it into their opencode.json.

## 4. Prove it works

```bash
crtalo doctor
crtalo selftest
```

crtalo selftest draws a small diagram through the running service. It prints the path to the PNG and how long the drawing took. Show the person both. Exit code 0 means drawing works. Use crtalo selftest --json if you need to read the result in a script.

If selftest fails, it prints one next step. Do that step, then run selftest again.

## 5. Draw

The Crtalo drawing tool, `script`, appears in a new chat (it is the only tool the service lists). In OpenCode, run /reload instead. Chats that were already open keep their old tool list, so tell the person this plainly.

After that, the crtalo skill loads by itself for requests to draw, sketch, make a flowchart, swimlane or architecture diagram, a shape-pack diagram, a UML class/sequence diagram, a Mermaid/D2 diagram block, an ERD, a chart, a timeline, an annotated screenshot, or a replay video (including narrated MP4/GIF). External chats draw editable art and export PNG previews; they do not generate raster images directly (`canvas.generate_image` is editor Ask AI only).

## 6. Everyday commands

```bash
crtalo                       # open the app
crtalo update                # install the newest release
crtalo rollback              # go back to the version before the last update
crtalo doctor                # check the installation
crtalo share list            # persistent Live Share links (docs/cli.md)
crtalo share create FILE --view-only  # native persistent link, view-only guests
crtalo pack list             # installed shape packs (60 curated shapes in 4 packs)
crtalo service status        # also: restart, stop
crtalo uninstall             # remove the program; keeps settings, never deletes drawings
crtalo merge <ours> <theirs>... # merge copies back into their drawing, in turn; exit 1 when conflicts are left
```

## 7. Limits

- Linux is tested. macOS and Windows are built by CI, but they have had less testing.
- No Linux arm64 build and no musl build (Alpine) yet.
- The AI panel in the app is optional. Drawing works offline, with no model.
- Sharing from a chat is `crtalo.share.create({id})` in a service-level script run (view-only by default; the UI and `crtalo share create` do the same). Browser (web) guests for a persistent link are always view-only: enable them in the persistent-share UI (**Enable browser…**) or with `web: true`, which serves the bundled viewer from the service's loopback listener (local only) until the owner explicitly publishes through OpenTunnel (**Publish**, or `web: true` with `tunnel: true`); OpenTunnel is available by default with zero setup, and `CRTALO_WEB_PROVIDER=off` turns publishing off.

## 8. Links

- Website: https://crtalo.app
- Source and releases: https://github.com/Kristijan-K/crtalo
- Install guide: https://github.com/Kristijan-K/crtalo/blob/main/docs/install.md
- Agents guide: https://github.com/Kristijan-K/crtalo/blob/main/docs/agents.md
- Checksums for this version: https://github.com/Kristijan-K/crtalo/releases/download/v{{VERSION}}/SHA256SUMS.txt
