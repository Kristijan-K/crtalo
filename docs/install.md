# Installing Crtalo

[Back to README](../README.md)

`INSTALL.md` at the repository root is kept as a pointer to this page, so older links still work.

Crtalo installs for one user. The install needs no administrator rights and does not install anything system-wide. Choose one of four paths, then read [Where things go](#where-things-go) and [Starting Crtalo](#starting-crtalo).

**Platform status:** Linux is tested. macOS and Windows are built by CI, but have not been run on real machines here, so expect rough edges and please report them.

## Install

### Let your agent install it

Paste this into a coding agent, and it does the whole setup: [docs/agents.md](agents.md#let-your-agent-install-it) has the details.

```text
Install Crtalo via https://crtalo.app/skill.md and draw me a sleeping fox
```

### Linux and macOS: the install script

```bash
curl -fsSL https://crtalo.app/install.sh | sh
```

The script downloads the release for your machine, verifies it against `SHA256SUMS.txt` and installs it for your user: the program, the launcher entry, the icon and the Crtalo skill, which is linked into the skills folder of each coding agent it finds (see [the agents guide](agents.md)). To pin a version, set `CRTALO_VERSION` for the script (the flag below wins over it):

```bash
curl -fsSL https://crtalo.app/install.sh | CRTALO_VERSION=0.6.0 sh
```

Flags go through `sh`:

```bash
curl -fsSL https://crtalo.app/install.sh | sh -s -- --version 0.2.1
```

### Windows: PowerShell

```powershell
irm https://crtalo.app/install.ps1 | iex
```

It installs the program for your user and adds the Start-menu shortcut. Run it in a normal PowerShell window; no administrator prompt is needed.

### Release assets by hand

Download from [releases/latest](https://github.com/Kristijan-K/crtalo/releases/latest):

| Platform | Asset | What to do |
|---|---|---|
| Linux x86_64 | `crtalo-<version>-linux-x86_64.tar.gz` | Extract it and run `./install.sh` inside the folder |
| macOS arm64 | `Crtalo-<version>-macos-arm64.dmg` | Open it and drag Crtalo to Applications |
| macOS x86_64 | `Crtalo-<version>-macos-x86_64.dmg` | Open it and drag Crtalo to Applications |
| Windows x86_64 | `Crtalo-Setup-<version>-x86_64.exe` | Run the setup; it installs for your user |
| Windows x86_64 | `crtalo-<version>-windows-x86_64.zip` | Extract it and run `crtalo.exe`; this is the portable build |

The script, the Linux tarball's `install.sh` and the Windows setup create a managed install, which `crtalo update`, `crtalo rollback` and the background service work with. A DMG dragged to Applications or a portable zip runs the app on its own, without those integrations. Every release asset also carries the browser viewer the background service serves (a `web/` folder beside the program, or `Contents/Resources/web` inside the macOS app): a managed install puts it beside the program as the [table below](#where-things-go) shows, and `crtalo update` installs the viewer from the archive it downloads in the same way, so no setup or download is needed for browser links. Crtalo marks the folder it installs with a `.crtalo-viewer` file and refuses to replace or remove a folder it did not install: if an install warns that the viewer folder was left alone, move that folder aside (or serve your own build with `CRTALO_WEB_DIR`) and install again.

### Build from source

Clone the repository and run `bin/install` on Linux or macOS, or `powershell -ExecutionPolicy Bypass -File bin\install.ps1` on Windows. This needs Rust and the build tools; [Building from source](building.md) has the prerequisites and the development loop.

## Linux distributions

The Linux release binary is built on Ubuntu 22.04. It targets **glibc 2.35 or newer**. See the runtime requirements below for desktop libraries.

| Distribution | Works |
|---|---|
| Ubuntu 22.04 and later | Yes |
| Linux Mint 21 and later | Yes |
| Debian 12 and later | Yes |
| Fedora 36 and later | Yes |
| Arch Linux, Manjaro | Yes |
| openSUSE Leap 16 | Yes |
| RHEL, Rocky Linux, AlmaLinux 10 | Yes |
| Ubuntu 20.04, Debian 11 | No: glibc 2.31, too old |
| RHEL, Rocky Linux, AlmaLinux 9 | No: glibc 2.34, too old |
| openSUSE Leap 15.x | No: glibc older than 2.35 |
| Alpine and other musl systems | No: the binary needs glibc |
| Any non-x86_64 Linux | No: only x86_64 is built |

There are no distribution packages, so installs and updates come from the release tarball or the install script, not from `apt`, `dnf`, `pacman` or `zypper`. On a distribution that is too old, build from source against its own glibc; see [Building from source](building.md).

## Runtime requirements

- A **Vulkan driver** (Mesa or your GPU vendor’s driver) is recommended. Rune can fall back to CPU rendering when Vulkan is unavailable.
- **X11 or Wayland.** Both are supported. Tablets work best through XWayland (see [Current limitations](limitations.md)).
- **fontconfig** and **xkbcommon** on a desktop install. They are normally present already.
- Optional: **ffmpeg** with libx264, for MP4 and GIF replays and exports.
- Optional: an AI agent CLI for the AI panel and agent chats — **OpenCode** by default, or Claude Code, Codex, Antigravity or Gemini CLI. Drawing, saving and export work without one.

## Where things go

| | Linux | macOS | Windows |
|---|---|---|---|
| The program (`crtalo`) | `~/.local/bin/crtalo` | `~/Applications/Crtalo.app`, with a link at `~/.local/bin/crtalo` | `%LOCALAPPDATA%\Programs\Crtalo\crtalo.exe` |
| Browser viewer files (served by the background service) | `~/.local/share/crtalo/web` | `~/Applications/Crtalo.app/Contents/Resources/web` | `%LOCALAPPDATA%\Programs\Crtalo\web` |
| Start Crtalo from | Your app launcher (the Crtalo entry) | `~/Applications` (or Launchpad) | The Start menu (the Crtalo shortcut) |
| Settings and token | `~/.config/crtalo` | `~/Library/Application Support/Crtalo/config` | `%APPDATA%\Crtalo\config` |
| Stamps, recent files, recovery copies, styles, templates, share links, service jobs | `~/.local/share/crtalo` | `~/Library/Application Support/Crtalo/data` | `%LOCALAPPDATA%\Crtalo\data` |
| Default drawings folder | `~/Pictures/Crtalo` | `~/Pictures/Crtalo` | `Pictures\Crtalo` |

The table describes a managed install. A DMG dragged to Applications puts the app in `/Applications`, and a portable zip runs from the folder you extracted it to. [Files and folders](files.md) lists the files inside those folders.

Your drawings are not kept in these folders. They stay where you save them, and the default place for new ones is the drawings folder above.

## Starting Crtalo

- **Linux:** open your app launcher and search for Crtalo, or run `crtalo` in a terminal.
- **macOS:** open Crtalo from `~/Applications` (or Launchpad). A downloaded copy may be quarantined; see [Troubleshooting](#troubleshooting).
- **Windows:** open Crtalo from the Start menu.

On first launch a welcome offers the six-step guided start (**Draw**, **Shapes**, **Select & style**, **Import**, **Save & export**, **Explore**); the last step, Help (?) and Settings point to optional AI & chat setup and the tutorial library. Help's **What's new** tab shows the bundled changelog offline.

### Running `crtalo` in a terminal on Windows

The setup adds `%LOCALAPPDATA%\Programs\Crtalo` to your user PATH when the **Add Crtalo to your user PATH** task is selected, which it is by default. The one-line PowerShell installer always selects it. Open a new terminal afterwards, then `crtalo --version` should print the version.

If `crtalo` is still not found, add the folder yourself:

1. Open **Settings**, then **System**, then **About**, then **Advanced system settings**, then **Environment Variables**.
2. Under **User variables**, select **Path**, then **Edit**, then **New**.
3. Add `%LOCALAPPDATA%\Programs\Crtalo`, then OK on each window.
4. Open a new terminal. `crtalo --version` should now print the version.

The installer prints the exact folder when it is not on your PATH yet.

## Optional: the background service for agent chats

Agent chats can draw through a small local service that runs in the background: OpenCode, Claude Code, Codex, Antigravity and Gemini CLI. You do not need it to use Crtalo itself. Skip this section if you only draw in the app. [AI and agents](agents.md) has the full setup, including the OpenCode configuration entry and [Connect any agent](agents.md#connect-any-agent) for the others.

On Windows, open a new terminal after the installer has updated your PATH (see [Running `crtalo` in a terminal on Windows](#running-crtalo-in-a-terminal-on-windows)). If the folder is not on PATH, use the full path to `crtalo.com`, which is in `%LOCALAPPDATA%\Programs\Crtalo`.

1. Install the service. This also creates the token file that only your user can read:

   ```bash
   crtalo service install --create-token
   ```

   On Linux this writes a systemd user unit. On macOS it writes a LaunchAgent. On Windows it creates a logon task, so the service starts when you sign in. Nothing starts at login until you run this command.

2. Connect the agents you use. For OpenCode, open Crtalo, go to **Settings > Agent connections**, and copy the MCP entry shown there. It contains the address (`http://127.0.0.1:7332/mcp`) and the path to your token file. Paste it into OpenCode's configuration, under the `mcp` section. For Claude Code, Codex, Antigravity or Gemini CLI, press **Connect** beside the agent in **Settings > Agent connections**, or run `crtalo connect --agent <slug>` (`claude`, `codex`, `agy`, `gemini`, or `all`). Crtalo never edits an agent's configuration file itself, and no token goes into any agent's configuration.

3. In OpenCode, run `/reload`, then check the connection with `opencode mcp list`. For the other agents, start a new chat.

Other service commands:

```bash
crtalo service status
crtalo service restart
crtalo service stop
crtalo service uninstall
```

The address, the port and the token path never change between updates, so the entry you pasted keeps working.

## Updating

Check for a new version:

```bash
crtalo update --check
```

Install it:

```bash
crtalo update
```

You can also choose **Settings > Check for updates** in the app. Crtalo also checks once a day when it opens, and again the first time it opens after an install or update; turn both off with **Check for updates when Crtalo opens** in Settings. An open window also checks again every six hours, quietly: a newer version that you have not skipped only shows a pill in the top bar, and the Updates dialog never opens over a drawing. It never installs anything without you.

What an update does:

1. **Finds the new version.** A **stable** install asks GitHub Releases for the newest published release (not a draft or pre-release) that ships a package for your system and `SHA256SUMS.txt`, so a version is not offered until its release assets are published. A stable update can also ask for an exact published tag with `--to vX.Y.Z`. If the release lookup fails and the install records a source remote, Crtalo falls back to that remote's git tags; a tag chosen that way must be signed by a release key compiled into your updater build (the keys in `release/allowed_signers` when Crtalo was built), and a build with no release keys accepts it only with a warning. An **edge** install (`--channel edge`) takes the tip of the remote's default branch (usually `main`); edge builds are never signature-checked and say so. A **checkout** install (installed with `bin/install` from a checkout) has no update channel: `crtalo update` stops and tells you to run `bin/install` there again, or to name `--channel stable` or `--channel edge`.
2. **Gets the new version.** A stable install downloads the prebuilt archive for your platform and verifies it against `SHA256SUMS.txt`, so updating needs no Rust and no build. Edge installs, and stable fallback updates from source tags, build in a separate build checkout: they need git and Rust (the updater installs the release's pinned Rust toolchain with rustup when rustup is available), and the first build takes a while and needs about 5 GB free.
3. **Puts the new version in place.** The builds you had before (the newest two) are kept, so you can roll back. Each kept build is in the `versions` folder under its version and commit, such as `0.12.0-e094d0c`; on Windows and macOS it is named the same way (`versions\0.12.0-e094d0c` on Windows).
4. **Updates your settings if the new version needs a change.** Before it changes anything, it saves a copy of your settings in `backups` in the data folder.
5. **Restarts the background service**, if you installed it.
6. **Tells you what is left to do.** Open Crtalo windows keep running the old version until you restart them, and OpenCode chats need `/reload` if the tool list changed. In the app, the update preview shows the release's upgrade actions under **BEFORE UPDATING**, and after installing the dialog shows **What's new in Crtalo <version>** with its **UPGRADE NOTES** and release notes, and **Restart now** or **Later**. The full bundled changelog stays available offline in Help (?) → **What's new**.

### What is kept

Updates only replace the program and the files that Crtalo creates for you. Everything you set up is kept:

- **Settings:** the chosen agent and model, the OpenCode server, the MCP port, the theme and the update switch.
- **Your calibrated hand** (from Settings → Drawing & input).
- **Onboarding progress.**
- **The service token.** It is never touched.
- **Stamps and recent files.**
- **Your styles** (`styles/`) and **templates** (`templates/`) in the data folder.
- **Recovery copies** of unsaved drawings.
- **Your drawings**, their `.history` folders and any legacy `.assets` folders, wherever you saved them. The updater never opens or changes them.
- **Your OpenCode configuration** (`opencode.json`). Crtalo never edits it, so the MCP entry you pasted keeps working.

What Crtalo does replace: the program itself, the skill (the shared copy and the links to it in each agent's folder), the launcher entry and icon, the browser viewer files beside the program (when the new build carries them; updating to an older release without them leaves the installed viewer unchanged), and the service definition. If you edited the service definition or the launcher entry yourself, Crtalo leaves that file alone and tells you.

## Going back

If an update causes a problem, go back to the version you had before:

```bash
crtalo rollback
```

This puts the previous version back and restores your settings from before the update, if the update changed them. Your drawings are not changed, because an update never rewrites them. Restart Crtalo afterwards.

## Checking the installation

```bash
crtalo doctor
```

It checks the paths, the installed version, the settings format, the background service, the skill for each agent it finds and the MCP entry, and it tells you what to do about anything that does not match.

## Removing Crtalo

```bash
crtalo uninstall
```

This removes the program, the launcher entry, the icon, the skill and the service. It keeps your settings, stamps and recovery copies, and it never deletes your drawings. To remove your settings and data too, run:

```bash
crtalo uninstall --remove-data
```

Drawings are never kept in those folders, so this command does not delete them either. Delete them yourself if you want them gone.

## Troubleshooting

**The window does not open, or it fails when it starts with a graphics error.** Check the [desktop libraries](#runtime-requirements) and install a Vulkan driver if available. If you set `WGPU_ADAPTER_NAME`, unset it to allow CPU fallback.

**The binary fails with a `GLIBC_2.35 not found` error.** Your distribution is older than the supported versions in [Linux distributions](#linux-distributions). Use a supported release, or build from source against your system's glibc.

**Windows: antivirus locks `crtalo.exe` during an update.** Windows cannot replace a program that is running, so the updater renames the old file and puts the new one in its place. If your antivirus holds the file for a moment, the updater retries for a few seconds. If it still fails, close Crtalo and run `crtalo update` again.

**Windows: `crtalo` is not recognised in a terminal.** Add the install folder to your user PATH, as described in [Running `crtalo` in a terminal on Windows](#running-crtalo-in-a-terminal-on-windows), and open a new terminal.

**macOS: refuses to open Crtalo, or shows a security warning.** A copy downloaded in a DMG is quarantined, and the app is ad-hoc signed rather than notarised. Open **System Settings > Privacy & Security** and choose **Open Anyway**. If you built the app on your own Mac, it is not quarantined, so there is nothing to approve.

**The update stops with a signature error.** This check applies when a stable release is built from a source tag (the fallback path): the tag must be signed by a release key compiled into your updater build (the keys in `release/allowed_signers` when that build was made). A prebuilt stable release is verified by its SHA-256 checksum instead, and edge builds are not signature-checked. If the source-tag check refuses a release, install a newer Crtalo build whose updater carries the current keys and try again; do not skip the check.

**An OpenCode chat does not see new Crtalo tools.** Run `/reload` in the chat. Chats that were already open keep their old tool list until then.

**A drawing opens read-only with "Made with a newer Crtalo".** The drawing uses a feature that your version does not know. Update Crtalo, or open the drawing in a newer build. You can still view and export it.

Build errors about the compiler, `pkg-config` or fontconfig, and a first build that runs out of disk space, are covered in [Building from source](building.md#troubleshooting).
