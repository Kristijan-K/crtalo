# Installing OpenDraw

OpenDraw is built from source. You clone the repository, and one command builds the program and installs it for your user account. The install itself needs no administrator rights, and it does not install anything system-wide.

This guide assumes you have never built a Rust program before. Each step says what it does. If something fails, look at [Troubleshooting](#troubleshooting) at the end.

**Platform status:** Linux is tested. macOS and Windows are checked by the compiler and by CI, but they have not yet been run on real machines, so expect rough edges and please report them.

## 1. Install the tools

You need three things on every system: Rust (through rustup), git, and a C compiler. Rust is pinned to one version by the repository's `rust-toolchain.toml`, and rustup downloads that version by itself the first time you build. You do not choose the version.

Optional extras:

- **ffmpeg** (with libx264), for MP4 and GIF replays and exports.
- **OpenCode**, if you want the AI panel and OpenCode chats to draw. Drawing, saving and export work without it.

### Linux

Install the build tools and the development libraries. Pick the line for your distribution:

```bash
# Debian and Ubuntu
sudo apt install build-essential pkg-config git libfontconfig1-dev libwayland-dev libxkbcommon-dev libvulkan1 mesa-vulkan-drivers
sudo apt install ffmpeg            # optional, for MP4 and GIF

# Fedora
sudo dnf install gcc pkgconf-pkg-config git fontconfig-devel wayland-devel vulkan-loader mesa-vulkan-drivers
sudo dnf install ffmpeg            # optional; may need RPM Fusion

# Arch Linux
sudo pacman -S base-devel pkgconf git fontconfig wayland vulkan-icd-loader mesa
sudo pacman -S ffmpeg              # optional
```

What these are for:

- The C compiler and `pkg-config` let Rust's build scripts find the system libraries.
- The fontconfig and Wayland development files are needed to build. Most other graphics and desktop libraries are loaded when the program runs, so they need no development package.
- A **Vulkan or OpenGL driver** (Mesa, or your GPU vendor's driver) is needed to run the app. Without one, the window will not open.
- The app runs on **X11 or Wayland**. Both are supported. Tablets work best through XWayland (see the README).

### macOS

1. Install the Xcode Command Line Tools (this includes the C compiler and git):

   ```bash
   xcode-select --install
   ```

   A window asks you to confirm. This takes a few minutes.

2. Install Rust with rustup from [rustup.rs](https://rustup.rs). Open a new terminal afterwards so that `cargo` is on your PATH.

3. Optional, for MP4 and GIF:

   ```bash
   brew install ffmpeg
   ```

### Windows

1. Install **Visual Studio Build Tools** from [visualstudio.microsoft.com](https://visualstudio.microsoft.com/visual-cpp-build-tools/). In the installer, tick the **Desktop development with C++** workload and install it.

2. Install Rust with rustup from [rustup.rs](https://rustup.rs). Accept the default option, which uses the **MSVC** toolchain. Open a new terminal afterwards.

3. Install **Git for Windows** from [git-scm.com](https://git-scm.com/download/win), or with `winget install Git.Git`.

4. Optional, for MP4 and GIF:

   ```powershell
   winget install ffmpeg
   ```

## 2. Get the code

The repository is private for now. Ask the owner to add your GitHub account as a collaborator, and wait until you have accepted the invitation.

Then sign in to GitHub from a terminal. This lets git clone a private repository over HTTPS:

```bash
gh auth login
```

(Install the GitHub CLI from [cli.github.com](https://cli.github.com) first, if `gh` is not found. You can also use any other git credential helper that can sign in to GitHub.)

Then clone and go into the folder:

```bash
git clone https://github.com/Kristijan-K/opendraw.git
cd opendraw
```

## 3. Install OpenDraw

### Linux and macOS

```bash
bin/install
```

### Windows

```powershell
powershell -ExecutionPolicy Bypass -File bin\install.ps1
```

The install builds a release version of OpenDraw. The first build takes a long time and needs several gigabytes of free disk space (about 5 GB is a safe amount). Later builds are much faster.

When it finishes, the installer prints what it did. It copies the program to a fixed place, so the launcher keeps working after you update or delete the checkout.

### Where things go

| | Linux | macOS | Windows |
|---|---|---|---|
| The program (`opendraw`) | `~/.local/bin/opendraw` | `~/Applications/OpenDraw.app`, with a link at `~/.local/bin/opendraw` | `%LOCALAPPDATA%\Programs\OpenDraw\opendraw.exe` |
| Start OpenDraw from | Your app launcher (the OpenDraw entry) | `~/Applications` (or Launchpad) | The Start menu (the OpenDraw shortcut) |
| Settings and token | `~/.config/opendraw` | `~/Library/Application Support/OpenDraw/config` | `%APPDATA%\OpenDraw\config` |
| Stamps, recent files, recovery copies, service jobs | `~/.local/share/opendraw` | `~/Library/Application Support/OpenDraw/data` | `%LOCALAPPDATA%\OpenDraw\data` |
| Default drawings folder | `~/Pictures/OpenDraw` | `~/Pictures/OpenDraw` | `Pictures\OpenDraw` |

Your drawings are not kept in these folders. They stay where you save them, and the default place for new ones is the drawings folder above.

### Starting OpenDraw

- **Linux:** open your app launcher and search for OpenDraw, or run `opendraw` in a terminal.
- **macOS:** open OpenDraw from `~/Applications`. A program you built on your own Mac is not quarantined, so macOS does not ask you to approve it.
- **Windows:** open OpenDraw from the Start menu.

### Running `opendraw` in a terminal on Windows

The installer does not change your PATH. To type `opendraw` in any terminal:

1. Open **Settings**, then **System**, then **About**, then **Advanced system settings**, then **Environment Variables**.
2. Under **User variables**, select **Path**, then **Edit**, then **New**.
3. Add `%LOCALAPPDATA%\Programs\OpenDraw`, then OK on each window.
4. Open a new terminal. `opendraw --version` should now print the version.

The installer prints the exact folder when it is not on your PATH yet.

## 4. Optional: the background service for OpenCode chats

OpenCode chats can draw through a small local service that runs in the background. You do not need it to use OpenDraw itself. Skip this section if you only draw in the app.

On Windows, do this after you have added the install folder to your PATH (see [Running `opendraw` in a terminal on Windows](#running-opendraw-in-a-terminal-on-windows)). Otherwise use the full path to `opendraw.com`, which is in `%LOCALAPPDATA%\Programs\OpenDraw`.

1. Install the service. This also creates the token file that only your user can read:

   ```bash
   opendraw service install --create-token
   ```

   On Linux this writes a systemd user unit. On macOS it writes a LaunchAgent. On Windows it creates a logon task, so the service starts when you sign in. Nothing starts at login until you run this command.

2. Open OpenDraw, go to **Settings > OpenCode connection**, and copy the MCP entry shown there. It contains the address (`http://127.0.0.1:7332/mcp`) and the path to your token file. Paste it into OpenCode's configuration, under the `mcp` section. OpenDraw never edits your OpenCode configuration for you.

3. In OpenCode, run `/reload`, then check the connection with `opencode mcp list`.

Other service commands:

```bash
opendraw service status
opendraw service restart
opendraw service stop
opendraw service uninstall
```

The address, the port and the token path never change between updates, so the entry you pasted keeps working.

## 5. Updating

Check for a new version:

```bash
opendraw update --check
```

Install it:

```bash
opendraw update
```

You can also choose **Help > Check for updates** in the app. It only checks when you ask. It never installs anything by itself.

What an update does:

1. Downloads the newest release tag from the repository and checks its signature. Only code that the owner has signed is built.
2. Builds the new version in its own folder. OpenDraw keeps a separate copy of the source for this, so your own checkout is never touched. The first build takes a while and needs about 5 GB free.
3. Puts the new version in place. The version you had before is kept, so you can roll back.
4. Updates your settings if the new version needs a change. Before it changes anything, it saves a copy of your settings in `backups` in the data folder.
5. Restarts the background service, if you installed it.
6. Tells you what is left to do. Open OpenDraw windows keep running the old version until you restart them, and OpenCode chats need `/reload` if the tool list changed.

### What is kept

Updates only replace the program and the files that OpenDraw creates for you. Everything you set up is kept:

- **Settings:** the OpenCode server, the model, the MCP port and the theme.
- **Your calibrated hand** (from Settings > My hand).
- **Onboarding progress.**
- **The service token.** It is never touched.
- **Stamps and recent files.**
- **Recovery copies** of unsaved drawings.
- **Your drawings**, their `.assets` and `.history` folders, wherever you saved them. The updater never opens or changes them.
- **Your OpenCode configuration** (`opencode.json`). OpenDraw never edits it, so the MCP entry you pasted keeps working.

What OpenDraw does replace: the program itself, the OpenCode skill folder, the launcher entry and icon, and the service definition. If you edited the service definition or the launcher entry yourself, OpenDraw leaves that file alone and tells you.

## 6. Going back

If an update causes a problem, go back to the version you had before:

```bash
opendraw rollback
```

This puts the previous version back and restores your settings from before the update, if the update changed them. Your drawings are not changed, because an update never rewrites them. Restart OpenDraw afterwards.

## 7. Checking the installation

```bash
opendraw doctor
```

It checks the paths, the installed version, the settings format, the background service, the OpenCode skill and the MCP entry, and it tells you what to do about anything that does not match.

## 8. Removing OpenDraw

```bash
opendraw uninstall
```

This removes the program, the launcher entry, the icon, the skill and the service. It keeps your settings, stamps and recovery copies, and it never deletes your drawings. To remove your settings and data too, run:

```bash
opendraw uninstall --remove-data
```

Drawings are never kept in those folders, so this command does not delete them either. Delete them yourself if you want them gone.

## Troubleshooting

**"Repository not found" or "Authentication failed" when cloning.** GitHub does not accept your account password for git. Run `gh auth login` again, and choose HTTPS when it asks. "Repository not found" usually means you have not been added as a collaborator yet. Ask the owner to add you.

**A build error that mentions the linker or `cc` on Linux.** The C compiler is missing. Install `build-essential` (Debian and Ubuntu), `gcc` (Fedora) or `base-devel` (Arch).

**A build error that mentions `pkg-config` or `fontconfig`.** Install `pkg-config` and the fontconfig development files (`libfontconfig1-dev`, `fontconfig-devel` or `fontconfig` on Arch). The same applies to the Wayland development files listed in step 1.

**The window does not open, or it fails when it starts with a graphics error.** Install a Vulkan or OpenGL driver for your graphics card (see step 1). On a virtual machine, GPU acceleration is often missing. The app needs a real graphics driver.

**Rust is not found after installing rustup.** Open a new terminal, or run `source ~/.cargo/env` on Linux and macOS. On Windows, open a new terminal window.

**The install is slow or runs out of disk space.** The first build needs several gigabytes free. Free some space and run `bin/install` again.

**Windows: antivirus locks `opendraw.exe` during an update.** Windows cannot replace a program that is running, so the updater renames the old file and puts the new one in its place. If your antivirus holds the file for a moment, the updater retries for a few seconds. If it still fails, close OpenDraw and run `opendraw update` again.

**Windows: `opendraw` is not recognised in a terminal.** Add the install folder to your user PATH, as described in step 3, and open a new terminal.

**macOS: refuses to open OpenDraw, or shows a security warning.** A program you built on your own Mac is not quarantined, so there is nothing to approve. If you copied the app from somewhere else, such as a download, open **System Settings > Privacy & Security** and choose **Open Anyway**, or rebuild it with `bin/install`.

**The update stops with a signature error.** The updater builds only release tags that are signed by a key listed in `release/allowed_signers`, which is in the repository. Run `git pull` in your checkout to get the latest key list, then try again. If it still fails, tell the owner. Do not skip the check.

**An OpenCode chat does not see new OpenDraw tools.** Run `/reload` in the chat. Chats that were already open keep their old tool list until then.

**A drawing opens read-only with "Made with a newer OpenDraw".** The drawing uses a feature that your version does not know. Update OpenDraw, or open the drawing in a newer build. You can still view and export it.
