# Building from source

[Back to README](../README.md)

This page is for a development build from a checkout. For an everyday install, use the install script or a release asset instead; [Installing Crtalo](install.md) covers those paths.

## Prerequisites

You need Rust (through rustup), git and a C compiler on every system. Rust is pinned to one version by the repository's `rust-toolchain.toml` (1.99.1), and rustup downloads that version by itself the first time you build. You do not choose the version. The first build needs several gigabytes of free disk space; about 5 GB is a safe amount. Later builds are much faster.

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
- A **Vulkan driver** is recommended for GPU acceleration. Rune can fall back to CPU rendering.
- The app runs on **X11 or Wayland**. Both are supported. Tablets work best through XWayland (see [Current limitations](limitations.md)).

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

## Get the code

Clone the repository and go into the folder:

```bash
git clone https://github.com/Kristijan-K/crtalo.git
cd crtalo
```

If git asks you to sign in, use `gh auth login` from the GitHub CLI ([cli.github.com](https://cli.github.com)), or another credential helper that can sign in to GitHub. "Repository not found" usually means your account has not been given access yet; ask the owner to add you.

## Install a development build

### Linux and macOS

```bash
bin/install
```

### Windows

```powershell
powershell -ExecutionPolicy Bypass -File bin\install.ps1
```

Both build a release version of Crtalo and hand it to `crtalo install`, which copies the program to a fixed place, so the launcher keeps working after you update or delete the checkout. The install itself needs no administrator rights. When it finishes, the installer prints what it did.

`bin/install --skip-integration` installs the program alone. Other flags go to `crtalo install`; [Command line](cli.md) lists them.

Both also build the browser viewer fresh (`scripts/web-build.sh` into `target/web`) before the native build, and `crtalo install` copies it beside the installed program (`~/.local/share/crtalo/web` on Linux by default, `Contents/Resources/web` inside the app bundle on macOS, beside `crtalo.exe` on Windows), where the background service serves it with nothing more to set up. The first viewer build also installs what it needs: the `wasm32-unknown-unknown` Rust target (through rustup) and `wasm-bindgen-cli` at the version in `Cargo.lock` (a one-off of a few minutes; set `CRTALO_WEB_BUILD_NO_SETUP=1` to have the script refuse and print the commands instead). To skip the viewer rebuild, set `CRTALO_SKIP_WEB_VIEWER=1`: a viewer already in `target/web` is then installed only if it is still fresh, otherwise the install warns and leaves any installed viewer in place.

## Development loop

Build and run a debug build:

```bash
cargo build --locked
./target/debug/crtalo
# or open an existing drawing:
./target/debug/crtalo --file /absolute/path/to/drawing.rune-canvas.json
```

`cargo run` works too. Without a file argument, Crtalo opens a blank, unsaved drawing. AI is optional; it needs the OpenCode V2 CLI and a running, signed-in OpenCode service (see [AI and agents](agents.md)). Local drawing, saving and export work without it. Open and Save dialogs use the XDG desktop portal on Linux and the native dialogs elsewhere.

The headless render flags let you draw pictures and export a document without a display; [Command line](cli.md#pictures-and-exports-no-window) lists them:

```bash
./target/debug/crtalo --headless-document drawing.rune-canvas.json \
  --snap out.png --theme light --size 1440x900 --scale 1 --frames 1
```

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

The pictures in the README were rendered headless at 1440×900, and the tour at 1280×800, with the flags described above. The tour was rendered from a Rune script.

## Cross-platform builds

The repository does not cross-compile between operating systems. Each platform is built on its own runner with its own toolchain, and the release workflow in `.github/workflows/release.yml` does the same on every `v*` tag:

- **Linux:** `ubuntu-22.04`, native x86_64. The tarball is `crtalo-<version>-linux-x86_64.tar.gz`, and it needs glibc 2.35 or newer.
- **macOS:** a `macos-15-intel` runner builds both `aarch64-apple-darwin` and `x86_64-apple-darwin`, and packages each as a DMG. The app bundle is ad-hoc signed (`codesign --sign -`), not notarised.
- **Windows:** `windows-latest`, native x86_64. Inno Setup builds the per-user `Crtalo-Setup-<version>-x86_64.exe`; the workflow also makes a portable `crtalo-<version>-windows-x86_64.zip`.

Every job also builds the browser viewer fresh from the tag (`scripts/web-build.sh`) and packs it with the program: `web/` beside `crtalo` in the Linux tarball, `Contents/Resources/web` in each macOS app bundle, and `web/` in both the Windows portable zip and the Setup install, so a release never ships without it and nothing is downloaded when it is installed or updated. `release/validate-assets.py` checks that each archive carries it.

There is no test CI. The test suite runs on Linux before every merge, and the release workflow only builds. Nobody runs macOS or Windows locally before a release, so window, GPU, file dialog and service behaviour there is unconfirmed. See [Current limitations](limitations.md).

## Release build

```bash
cargo build --locked --release
```

The release profile strips symbols (`strip = true` in `Cargo.toml`). `bin/install` runs this build and then hands over to `crtalo install`; for the maintainer's release steps, see [Releasing](releasing.md).

## Troubleshooting

**A build error that mentions the linker or `cc` on Linux.** The C compiler is missing. Install `build-essential` (Debian and Ubuntu), `gcc` (Fedora) or `base-devel` (Arch).

**A build error that mentions `pkg-config` or `fontconfig`.** Install `pkg-config` and the fontconfig development files (`libfontconfig1-dev`, `fontconfig-devel` or `fontconfig` on Arch). The same applies to the Wayland development files listed above.

**Rust is not found after installing rustup.** Open a new terminal, or run `source ~/.cargo/env` on Linux and macOS. On Windows, open a new terminal window.

**The install is slow or runs out of disk space.** The first build needs several gigabytes free. Free some space and run `bin/install` again.

**"Repository not found" or "Authentication failed" when cloning.** GitHub does not accept your account password for git. Run `gh auth login` again, and choose HTTPS when it asks. "Repository not found" usually means you have not been added as a collaborator yet. Ask the owner to add you.
