# Distribution and updates: build on Linux, macOS and Windows, ship updates, keep everyone's setup

Status: approved 2026-12-07, being built (section 16 holds the implementation contracts). Decisions: repo stays private for testing (public later); releases are tagged by hand; macOS and Windows are built together; update checks are manual only. GitHub Actions dropped on 2026-12-07: there is no CI; the local merge queue's `cargo test --locked` on Linux is the only test gate, and the CI plans below (sections 10 and 13) are not in use.

## 1. Goal

- Anyone with access can clone the repo and build Crtalo on **Linux, macOS or Windows** with one command.
- Once installed, they get updates with one command (or one click), and **nothing they set up is lost**: settings, model choice, theme, calibrated hand, stamps, recents, recovery copies, the service token, the headless service, the OpenCode MCP entry and skill, and of course their drawings.
- A bad update can be **rolled back** in one command, including any settings it migrated.
- No signed installers, app stores or notarisation in phase 1. Prebuilt downloads are an optional phase 3 that reuses the same update engine.

## 2. What exists today (and what breaks off Linux or on update)

| Area | Today | Problem |
|---|---|---|
| Install | `bin/install` (bash): `cargo build --release`, `cp -f` to `~/.local/bin/crtalo`, copies the skill, writes a `.desktop` file once | Linux only; not atomic; the `.desktop` file is never refreshed (`if [ ! -f ]`); the icon it names is never shipped; no record of what version is installed |
| Version | `Cargo.toml` is `0.1.0` forever; no tags; no `crtalo --version`; MCP `serverInfo.version` reports 0.1.0 | No way to tell an old install from a new one, or to say "update available" |
| Paths | ~13 files hand-roll XDG from `HOME` (`src/ai.rs`, `src/service.rs`, `src/app/guide.rs`, `src/stamps.rs`, `src/app/hand.rs`, `src/canvas_api/render.rs`, `src/setup_assistant.rs`, ...) | On Windows `HOME` is normally unset, so these become **relative paths in the current folder**. Must be unified before Windows works |
| Service | Started by the setup wizard as a plain child process (`setup_assistant::start_service`); your own `crtalo-headless.service` unit was written by hand | No standard autostart on any OS; an update has nothing to restart |
| Service path | The setup wizard bakes `std::env::current_exe()` into start commands | If someone runs setup from `target/release`, the service points at a build folder that `cargo clean` deletes |
| Rollback | `~/.local/share/crtalo/previous/` holds 7 old binaries (343 MB), unbounded, written by an older install script | No rollback command, no pruning, no settings snapshot |
| Settings files | `settings.json` and `hand.json` use `#[serde(default)]` (good: new fields don't reset them). `onboarding.json` already has a version and **refuses to overwrite a file from a newer build** (`src/app/guide.rs`) | Only onboarding has that protection. No migration framework |
| Drawings | `version: 3` (images embedded; 2 = legacy, with `name.assets/`); unknown element `kind` is refused (`src/scene.rs` validate) | Unknown **fields** on known kinds are silently dropped by serde. An older build (after a rollback, or a friend not yet updated) opens a newer drawing, autosaves, and loses e.g. per-scene speed or chart links |
| Platform code | Linux-only pieces are mostly gated (tablet/x11rb, backend switch); Omarchy themes fall back cleanly; `process.rs`/`assets.rs`/`persistence.rs` have Windows/macOS branches that type-check but never ran | Never built or run on macOS/Windows; no CI |

## 3. Principles

1. **Two kinds of files, two owners.**
   - *App-owned:* the binary, the OpenCode skill folder, the launcher entry (`.desktop` / `.app` / Start-menu shortcut), the service definition, bundled assets. The updater replaces these freely, every time.
   - *User-owned:* everything in the config and data folders, drawings, and the user's `opencode.json`. **The updater never edits these.** Only the app itself changes them, through versioned migrations that back up first.
2. **Never overwrite something written by a newer build.** Generalise the `onboarding.json` rule to every persistent file and to drawings.
3. **Swap, don't overwrite.** Every replacement is "write new copy, then atomic rename". A half-finished update leaves the old version working.
4. **Stable public surface.** The launcher path, the service port (7332), the token path and the MCP URL never change across updates, so the user's `opencode.json` entry stays valid forever.
5. **No surprise network or CPU use.** Consistent with the privacy section: update checks are manual by default; builds never start on their own.

## 4. One code path for install, update and rollback: inside the binary

Move the logic out of bash into Rust subcommands so it is identical on all three OSes and covered by tests. The scripts shrink to "build, then hand over":

```
bin/install        (bash, Linux/macOS)   cargo build --locked --release && target/release/crtalo install --from-checkout .
bin/install.ps1    (PowerShell, Windows) same two steps
```

| Command | What it does |
|---|---|
| `crtalo --version` | `0.4.0 (a1b2c3d, stable, linux-x86_64)`. Version from Cargo.toml, commit via a small `build.rs` |
| `crtalo install [--from-checkout DIR] [--service]` | Copies itself to the stable location, writes app-owned integration files, records the install manifest, optionally registers the service |
| `crtalo update [--check] [--channel stable\|edge] [--to vX.Y.Z]` | Fetch, build, verify, swap, migrate, restart (section 7) |
| `crtalo rollback` | Swap back to the previous build and restore the settings snapshot taken before its migrations |
| `crtalo service install\|uninstall\|restart\|status` | Per-OS autostart (section 9) |
| `crtalo doctor` | Paths, versions, data version, service, skill and MCP consistency; extends today's setup checks |
| `crtalo uninstall [--keep-data]` | Removes app-owned files; keeps user data unless told otherwise |

## 5. Where things live (per OS)

Linux paths stay **exactly** as today, so existing installs need no move.

| | Linux | macOS | Windows |
|---|---|---|---|
| Launcher (stable path) | `~/.local/bin/crtalo` | `~/Applications/Crtalo.app/Contents/MacOS/crtalo` + symlink `~/.local/bin/crtalo` | `%LOCALAPPDATA%\Programs\Crtalo\crtalo.exe` |
| Config (settings, hand, token) | `$XDG_CONFIG_HOME/crtalo` | `~/Library/Application Support/Crtalo/config` | `%APPDATA%\Crtalo\config` |
| Data (stamps, recents, recovery, jobs) | `$XDG_DATA_HOME/crtalo` | `~/Library/Application Support/Crtalo/data` | `%LOCALAPPDATA%\Crtalo\data` |
| State (AI instance markers) | `$XDG_STATE_HOME/crtalo` | `~/Library/Application Support/Crtalo/state` | `%LOCALAPPDATA%\Crtalo\state` |
| Cache (thumbnails, build target) | `$XDG_CACHE_HOME/crtalo` | `~/Library/Caches/Crtalo` | `%LOCALAPPDATA%\Crtalo\cache` |
| Old builds for rollback | data dir `/versions/<version>/` (keep 2) | same | same |
| Launcher entry | `~/.local/share/applications/crtalo.desktop` + hicolor icon | the `.app` bundle itself | Start-menu shortcut |
| Service | systemd user unit | LaunchAgent plist | logon task in Task Scheduler |
| Default drawings folder | `~/Pictures/Crtalo` | `~/Pictures/Crtalo` | `Pictures\Crtalo` |

Implementation: one new `src/paths.rs` that every module uses. Linux keeps the XDG rules; macOS/Windows use the folders above (from `HOME`/`USERPROFILE`, `APPDATA`, `LOCALAPPDATA`). XDG variables still win on macOS if set, which keeps the test suite's scratch-HOME trick working. `CRTALO_HOME` overrides all of it for tests and portable runs.

## 6. Versions, releases and channels

- **SemVer in `Cargo.toml`**, starting at `0.2.0` for the first shareable release.
- **A release = an annotated git tag `vX.Y.Z` on main**, cut deliberately. `main` moves many times a day through the merge queue; friends should not get every merge.
- **Tags are signed** (SSH signing is enough: `git config gpg.format ssh`). The updater runs `git verify-tag` against an allowed-signers file shipped in the repo, so a friend only ever builds code you released.
- **`CHANGELOG.md`**, one section per release, with a fixed "Upgrade notes" block: data migrations, "chats need /reload" (MCP tools changed), "drawings using X need this version".
- **Channels:** `stable` = newest signed tag (default for everyone else). `edge` = `origin/main` (for you). `checkout` = whatever is in a working tree, which is today's `bin/install` behaviour and records the commit plus a "dirty" flag.

## 7. The update flow

The install manifest (app-owned, in the data dir) records what is installed:

```json
{
  "manifest": 1,
  "version": "0.4.0", "commit": "a1b2c3d", "channel": "stable",
  "source": { "remote": "https://github.com/Kristijan-K/crtalo.git", "build_dir": "<data>/source" },
  "launcher": "/home/u/.local/bin/crtalo",
  "service": { "kind": "systemd", "name": "crtalo-headless.service", "port": 7332 },
  "previous": ["0.3.2"],
  "installed_at": "2026-12-07T15:00:00Z"
}
```

The updater builds in **its own clean checkout** (`<data>/source`, a clone of `source.remote`) with `CARGO_TARGET_DIR=<cache>/target`. It never touches the user's own clone, which matters for you: your dev checkout is usually dirty and has worktrees hanging off it. Later builds are incremental (your release build takes about a minute warm; a first build will take a lot longer and needs ~4 GB of disk).

`crtalo update` runs in two phases. Nothing user-visible changes until phase B, and phase B can be undone.

**Phase A: prepare (safe to cancel at any point)**
1. `git fetch --tags` in the build checkout. Pick the newest signed tag newer than the installed version (or `origin/main` on edge). Show the changelog section(s) being skipped over, including their Upgrade notes.
   Stable update notes are cumulative: the target tag's `CHANGELOG.md` is filtered by semantic version to include every published section after the installed version through the target (excluding Unreleased and prereleases). The target section must be present before notes are presented as cumulative; a partial file missing it triggers a labelled target-release fallback. If that fetch cannot provide those sections, the updater labels the target release notes as incomplete rather than implying they cover skipped releases. An unknown installed version is called out explicitly, including when a changelog is available.
   Bootstrap limitation: an older installed binary still runs its own pre-install UI and updater, so it cannot gain cumulative-note behavior before installing this release. This release's updater can show its notes only to users already running it; users arriving from older binaries get the old UI behavior for that one upgrade. Offline/fetch failures continue to fall back to target-release notes and do not block secure update verification or installation.
2. Preflight: disk space, `rustup` present (it installs the pinned 1.98.1 from `rust-toolchain.toml` by itself), platform build tools present (section 10). Fail with the exact install command if not.
3. Check out the tag, `git verify-tag`, `cargo build --locked --release`.
4. Verify the new binary without touching real data: `new --version` matches the tag; `new doctor --dry-run-migrations` runs the migrations against a temp copy of the config and data files; a headless export of a bundled demo drawing succeeds.

**Phase B: switch (under an update lock)**
5. If the service is running and has active jobs, wait for them (up to 2 minutes, then ask).
6. Copy the current binary to `versions/<old>/`; prune to the last 2.
7. Place the new binary with an atomic swap (section 8).
8. Run `new migrate`: snapshot user files, apply migrations (section 11). On failure: restore snapshot, swap the old binary back, report.
9. Replace app-owned integration files: skill folder (copy to `crtalo.new`, then rename over, never `rm -rf` first), launcher entry, icon, service definition.
10. Restart the service; poll the MCP `initialize` until `serverInfo.version` reports the new version.
11. Write the manifest. Tell the user what's left:
    - "Open Crtalo windows are still on 0.3.2. They'll show 'Restart to update'."
    - "MCP tools changed: run /reload in OpenCode chats." (Only when the new tool list differs. Compare a hash of `tools/list` from both binaries.)

**Rollback:** `crtalo rollback` swaps `versions/<previous>` back in, restores the pre-migration snapshot only if a migration ran, rewrites integration files from the old binary, and restarts the service. The drawings themselves are never migrated in bulk, so they need no restore (see 11.3 for how an older build treats a newer drawing).

**In the app:** Settings ▸ Check for updates runs `update --check` (a `git ls-remote --tags`, no build) and offers "Install". That opens a progress panel which runs the same command as a child process, so closing the window never interrupts a swap. A switch in Settings, "Check for updates when Crtalo opens" (on by default), allows a check at most once a day when the app opens. It never installs by itself.

**Running windows:** the window keeps running the old code. It compares the manifest's version with its own (cheap, on focus) and shows a "Restart to update" pill. Restarting goes through the normal save path, which already handles unsaved drawings and recovery.

## 8. Swapping a running binary safely

| OS | Method |
|---|---|
| Linux | Write `crtalo.new` beside the launcher, `fsync`, `rename` over. Running processes keep the old inode (as you already see with the service today). |
| macOS | Build the new `Crtalo.app` next to the old one, ad-hoc sign it (`codesign --force --sign -`; it is free and local), then rename. **Never write into the existing binary in place.** On Apple Silicon a rewritten signed file gets the process killed (`Killed: 9`) because of the kernel's signature cache. Locally built apps carry no quarantine flag, so Gatekeeper does not get involved. |
| Windows | A running `.exe` cannot be overwritten but can be renamed: rename `crtalo.exe` to `crtalo.old.exe`, move the new one in, and delete `*.old.exe` on the next start. If the rename fails because of antivirus, retry for a few seconds, then ask to close Crtalo. |

## 9. The headless service and OpenCode across updates

- `crtalo service install` writes the per-OS definition, always pointing at the **stable launcher path from the manifest**, never at `current_exe()`. The setup wizard switches to the same source. It stays opt-in, with the same confirmations as today.
  - Linux: `~/.config/systemd/user/crtalo-headless.service` (your current hand-written unit becomes managed). Restart with `systemctl --user restart`.
  - macOS: `~/Library/LaunchAgents/app.crtalo.headless.plist` with `KeepAlive`. Restart with `launchctl kickstart -k gui/<uid>/app.crtalo.headless`.
  - Windows: a logon task created with `schtasks /Create /SC ONLOGON` running `crtalo.exe --serve ...` with no console window. Restart = stop the PID recorded in the state dir, then `schtasks /Run`.
- **Managed files carry a marker** (`# Managed by Crtalo` / `X-Crtalo-Managed=true`). The updater regenerates them on every update, but if the user deleted the marker (they customised it), it leaves the file alone and says so.
- **Skill and binary move together.** The skill folder gets a `VERSION` file; `doctor` flags a mismatch. The service already serves the same skill as MCP resources, so it can never drift.
- **`opencode.json` is never edited**, matching today's setup rule. Since the port, token path and URL never change, the entry the user merged once stays valid. A release that needs a config change says so in Upgrade notes and in `doctor`.
- **Jobs survive:** they live in the data dir; on restart, unfinished ones are marked interrupted (existing behaviour). Step 5 waits so this rarely happens.

## 10. Building on each OS

| | Linux | macOS | Windows |
|---|---|---|---|
| Rust | rustup (the pinned toolchain installs itself) | rustup | rustup, MSVC target |
| System | C compiler, `pkg-config`, fontconfig, Wayland/X11 and Vulkan or GL dev packages (the exact per-distro list will be settled by CI on a clean Ubuntu image) | Xcode Command Line Tools | Visual Studio Build Tools (C++ workload) |
| Optional | `ffmpeg` with libx264 for MP4/GIF; OpenCode CLI for AI | `brew install ffmpeg` | `winget install ffmpeg` |
| Install | `bin/install` | `bin/install` | `bin\install.ps1` |

Code work needed before macOS/Windows actually work (on top of `src/paths.rs`):
- **Token file privacy on Windows:** the setup checks Unix `0600` modes. On Windows, rely on the per-user profile ACL and check that the file is not inside a shared folder.
- **Finding programs:** `find_program` must respect `PATHEXT` (`opencode.cmd`, `ffmpeg.exe`).
- **Hidden-folder guard for AI `place`:** add `AppData` and `~/Library` to the blocked list.
- **Shortcuts:** `Ctrl` maps to `Cmd` on macOS. Check how Rune exposes this, and fix the shortcut sheet and tutorials text.
- **Themes:** Omarchy watching is Linux-only and already falls back. "System" mode should read the OS dark/light setting on macOS/Windows.
- **Icons:** add `assets/icon/` with SVG (Linux), `.icns` (macOS bundle) and `.ico` (embedded in the `.exe` via `build.rs`).

**CI (GitHub Actions)**, dropped on 2026-12-07 and not in use, was planned to keep the three platforms honest, since you only run Linux:
- Every push: Linux `cargo test --locked` + clippy (GPU tests stay opt-in).
- Tags, weekly and manual runs: the same on `macos-latest` and `windows-latest`, plus a scratch-folder `install` → `update` from the previous tag → `rollback` run. On a private repo, macOS minutes count 10× and Windows 2× against the free 2,000 a month, so they don't run on every push.
- Release gate: a tag is only "stable" once all three pass. The updater skips tags without a passing marker (a `release-ok` tag note, or simply cut the tag after CI on main is green).

## 11. Keeping the user's setup across updates

### 11.1 What exists and how an update treats it

| Item | Location | Owner | On update |
|---|---|---|---|
| Settings (server, model, MCP port, theme) | config `settings.json` | user | Kept; migrated if the schema changes |
| Calibrated hand | config `hand.json` | user | Kept; migrated |
| Onboarding progress | config `onboarding.json` | user | Kept (already version-guarded) |
| Service token | config `service-token` | user | Never touched |
| Stamps | data `stamps/` | user | Kept; migrated |
| Recents | data `recent.json` | user | Kept |
| Recovery copies | data `recovery/` | user | Kept; included in the snapshot |
| Embedded-image cache | data `embedded-assets/` | app (rebuildable) | Kept |
| Service jobs | data `jobs/` | user | Kept; not snapshotted (large) |
| Thumbnails | cache | app | May be cleared freely |
| AI instance markers | state `instance-*` | app | Pruned (55 have piled up on your machine; check the cleanup path) |
| Drawings, legacy `.assets/`, `.history/` | anywhere | user | **Never touched by the updater** |
| `opencode.json` MCP entry | OpenCode config | user | **Never touched** |
| Skill, launcher entry, service unit, icon | see section 5 | app | Regenerated |

### 11.2 Settings and data migrations

- A `schema.json` in the config dir: `{ "data_version": 3, "written_by": "0.4.0" }`. A missing file means data version 1 (today's layout).
- `src/migrate.rs`: an ordered list of steps `(from, to, fn)`. Each step must be idempotent and covered by a test that starts from a captured fixture of the older layout.
- Migrations run in `crtalo migrate` (called by the updater) **and** at the start of any process (window or service) that finds `data_version` behind. That way someone who just does `git pull && bin/install` is covered too. A lock file in the data dir stops the window and the service from migrating at the same time.
- Before the first step: snapshot config + `recent.json` + `stamps/` + `recovery/` to `<data>/backups/<timestamp>-d<from>-to-d<to>/` (private permissions, last 3 kept). `jobs/`, thumbnails and embedded assets are not copied.
- **Forward guard everywhere:** a build that finds `data_version` newer than it knows reads what it can but writes no user file. It shows "These settings were upgraded by Crtalo 0.5. Update, or run `crtalo rollback`." This generalises the onboarding rule in `src/app/guide.rs`.
- Every settings struct keeps `#[serde(default)]`. **Renames go through a migration, never a serde `alias` alone**, so the file on disk converges.

### 11.3 Drawings across versions

Drawings move between machines (shared with friends) and between versions (rollback), so they need their own rule. The updater never bulk-migrates them. Proposed:
- Add an optional `requires: ["scenes", "chart-links", ...]` list to the document. A build writes a feature tag whenever it saves a field that an older build would silently drop.
- On open, an unknown tag puts the drawing in **read-only mode** with "Made with a newer Crtalo (needs: chart-links). Update to edit." Viewing and exporting still work; autosave is off. This closes today's silent-loss hole without bumping `version` for every feature.
- Bump `version` (refuse to open) only for changes old builds cannot even display.
- `version: 1 → 2` upgrade-on-edit stays as it is. A future bump writes a `.history/` "Before upgrade" version first, so the old file is recoverable from inside the app.
- Tests: a fixture drawing per feature tag, and a test that fails when a new `Element`/`Meta`/scene field is added without either a feature tag or an explicit "safe to drop" annotation.

## 12. Sharing with other people

- The repo is private on GitHub. Simplest: add people as read-only collaborators; they clone over HTTPS with `gh auth login`, and the updater uses the same credentials. Alternative: a public "releases" repo that only receives signed tags, if you'd rather not expose the working history.
- Their first run: `git clone ... && cd crtalo && bin/install` (or `bin\install.ps1`). After that, `crtalo update` from a terminal, or Settings ▸ Check for updates.
- A short `INSTALL.md` with the per-OS prerequisites from section 10 and a "what's kept on update / how to roll back" note.

## 13. Phase 3 (optional): prebuilt downloads

If friends don't want a Rust toolchain, the same engine can fetch a binary instead of building one:
- CI on a stable tag builds Linux x86_64 (tar.gz), macOS arm64 (zipped `.app`, ad-hoc signed) and Windows x86_64 (zip). It publishes them to a GitHub Release with `SHA256SUMS` signed by a key whose public half is compiled into the binary (minisign or an SSH signature).
- `update` gains `source: "binary"`: download, verify the signature, then the same phase B. Migrations, snapshot and rollback don't change.
- The catches: the **first** download on macOS is blocked by Gatekeeper (right-click → Open once, or `xattr -dr com.apple.quarantine`), and on Windows SmartScreen shows a warning. Updates downloaded by Crtalo itself don't get the quarantine flag. Removing those first-run warnings properly costs money (Apple developer account $99/yr for notarisation; a Windows code-signing certificate). Release assets in a private repo also need a token to download.
- `cargo-dist` could generate the CI, shell/PowerShell installers and Homebrew formula. Worth evaluating then, but the migration/rollback part stays ours either way.

## 14. Build order

| Phase | Contents | Unlocks |
|---|---|---|
| 1. Foundation (Linux) | `--version` + `build.rs`; `src/paths.rs` (Linux paths unchanged); install manifest; `crtalo install` replaces bash logic; managed launcher + icon; `service install/restart` (systemd); `schema.json` + migration framework + snapshot + forward guard; `update` (stable/edge/checkout) + `rollback`; first tag `v0.2.0` + CHANGELOG | You and Linux friends update safely |
| 2. macOS + Windows | Path backends; `.app` bundle + LaunchAgent; Windows rename-swap + logon task + Start-menu shortcut + `install.ps1`; PATHEXT, token ACL, Cmd shortcuts; CI matrix; INSTALL.md | Mac/Windows friends build and update from source |
| 2b. Drawing compatibility | `requires` feature tags + read-only mode + field-coverage test | Safe rollback and mixed-version sharing |
| 3. Optional | Prebuilt signed downloads | No-toolchain installs |

Phase 1 is testable entirely on your machine (scratch `HOME` installs, update from tag N-1 to N, forced migration failure, rollback). Phase 2 needs CI and, ideally, one real Mac and one real Windows machine for a final click-through. Window, GPU and file dialogs can't be proven by CI alone.

## 15. Decisions needed

1. **Repo access for others:** collaborators on the private repo (simplest) or a public releases mirror?
2. **Who cuts releases:** you tag by hand when happy (recommended), or a tag per merge-queue run that passes?
3. **Mac/Windows priority:** both in phase 2, or one first? Is there a real machine to test each on?
4. **Update check default:** `manual` (recommended, matches the privacy stance) or `notify` once a day?

## 16. Implementation contracts (shared by every build agent)

Agents build against these signatures. Changing one means telling the lead (it ripples into other branches).

### 16.1 `src/paths.rs` (wave 1)

```rust
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Platform { Linux, MacOs, Windows }          // Linux = every non-macOS Unix
impl Platform { pub fn current() -> Self }

/// Raw inputs. Empty values are None; relative XDG values are None (the XDG spec says ignore them).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PathEnv {
    pub crtalo_home: Option<PathBuf>,   // CRTALO_HOME (absolute only)
    pub xdg_config_home: Option<PathBuf>, pub xdg_data_home: Option<PathBuf>,
    pub xdg_state_home: Option<PathBuf>,  pub xdg_cache_home: Option<PathBuf>,
    pub xdg_runtime_dir: Option<PathBuf>,
    pub home: Option<PathBuf>,            // HOME, else USERPROFILE on Windows
    pub appdata: Option<PathBuf>,         // APPDATA (Windows)
    pub localappdata: Option<PathBuf>,    // LOCALAPPDATA (Windows)
}
impl PathEnv { pub fn current() -> Self }

#[derive(Clone, Debug, PartialEq)]
pub struct Dirs {
    pub config: PathBuf, pub data: PathBuf, pub state: PathBuf, pub cache: PathBuf,
    pub runtime: PathBuf,
    pub launcher: PathBuf,         // the stable installed binary
    pub bin_link: Option<PathBuf>, // macOS: ~/.local/bin/crtalo symlink; None elsewhere
    pub applications: PathBuf,     // .desktop dir / ~/Applications / Start-menu Programs
    pub icons: PathBuf,            // Linux hicolor root; data/icons elsewhere
    pub opencode_config: PathBuf,  // (XDG_CONFIG_HOME or HOME/.config)/opencode on every OS
    pub services: PathBuf,         // systemd user dir / ~/Library/LaunchAgents / data/service
    pub home: Option<PathBuf>,
}
pub fn resolve(env: &PathEnv, platform: Platform) -> Result<Dirs, String>; // pure, unit-tested for all 3 OSes
pub fn current() -> Dirs;   // resolve(PathEnv::current(), Platform::current()); never cached (tests change env)
// conveniences: config_dir(), data_dir(), state_dir(), cache_dir(), runtime_dir(), launcher_path(), jobs_dir()
```

Rules:
- `CRTALO_HOME=H` (absolute) puts everything under H: `H/config`, `H/data`, `H/state`, `H/cache`, launcher `H/bin/crtalo[.exe]`, and every integration folder under `H/integration/{applications,icons,opencode,services}`. A scratch install never touches the real system. Tests and CI use this.
- Absolute XDG variables win on **every** platform.
- Linux defaults are byte-identical to today. macOS/Windows defaults follow the table in section 5.
- `runtime`: `XDG_RUNTIME_DIR` if set, else `std::env::temp_dir().join("crtalo")`.
- If no home can be found, `current()` falls back to `temp_dir()/crtalo-nohome/...`. It never returns a path relative to the current folder.

### 16.2 `src/version.rs` + `build.rs` (wave 1)

```rust
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const COMMIT: &str = env!("CRTALO_GIT_COMMIT");   // short sha or "unknown"
pub const TARGET: &str = env!("CRTALO_TARGET");       // e.g. "x86_64-unknown-linux-gnu"
pub fn platform_label() -> &'static str;                // "linux-x86_64", "macos-aarch64", "windows-x86_64"
pub fn long() -> String;                                // "0.2.0 (a1b2c3d, linux-x86_64)"
```
`crtalo --version` / `-V` prints `crtalo <long()>` and exits before anything else (no window, no display). `build.rs` never fails without git.

### 16.3 `src/install/` (wave 2: install; wave 3: update/rollback/uninstall/doctor)

```rust
// manifest.rs — data_dir/install.json
pub const MANIFEST_VERSION: u32 = 1;
#[serde(rename_all = "lowercase")] pub enum Channel { Stable, Edge, Checkout }
#[serde(default)] pub struct Manifest {
    pub manifest: u32, pub version: String, pub commit: String, pub channel: Channel, pub dirty: bool,
    pub source: Option<Source>, pub launcher: PathBuf, pub previous: Vec<PreviousBuild>, pub installed_at: String,
}
pub struct Source { pub remote: String, pub checkout: Option<PathBuf>, pub build_dir: PathBuf }
pub struct PreviousBuild { pub version: String, pub commit: String, pub path: PathBuf, pub installed_at: String }
pub fn path() -> PathBuf;
pub fn load() -> Result<Option<Manifest>, String>;  // Err for a newer manifest version (left untouched)
pub fn save(m: &Manifest) -> Result<(), String>;     // atomic; refuses to overwrite a newer manifest version

// swap.rs
pub fn replace_file(new: &Path, target: &Path) -> Result<(), String>; // Linux/macOS rename; Windows rename-aside
pub fn replace_dir(new: &Path, target: &Path) -> Result<(), String>;
pub fn cleanup_stale(launcher: &Path);                 // deletes *.old.exe leftovers; called at startup

// integrate.rs
pub const MANAGED_MARKER: &str = "Managed by Crtalo";
pub struct IntegrationReport { pub written: Vec<PathBuf>, pub skipped_customised: Vec<PathBuf>, pub warnings: Vec<String> }
pub fn integrate(dirs: &Dirs) -> IntegrationReport;  // launcher entry, icon, skill
pub fn install_skill(dirs: &Dirs) -> Result<PathBuf, String>; // from canvas_api::skill::FILES + VERSION file

// versions.rs — data_dir/versions/<version>-<commit>/crtalo[.exe], keep the newest 2
pub fn keep_previous(dirs: &Dirs, binary: &Path, version: &str, commit: &str) -> Result<PreviousBuild, String>;
```

CLI (dispatched from `main.rs` through `install::run_cli(&args) -> Option<Result<(), String>>`):
- `crtalo install [--from-checkout DIR] [--channel stable|edge|checkout] [--skip-integration]`
- `crtalo update [--check] [--channel stable|edge] [--to vX.Y.Z] [--yes] [--json]` (wave 3)
- `crtalo rollback [--yes] [--json]`, `crtalo uninstall [--remove-data] [--yes]`, `crtalo doctor [--json]` (wave 3)

JSON for the app (wave 3; the UI agent relies on it exactly):
- `update --check --json` prints one object: `{"installed":{"version","commit","channel"},"available":{"version","ref","commit","notes"}|null,"error":string|null}`
- `update --yes --json` prints JSON lines `{"phase":"fetch|build|verify|switch|migrate|integrate|service|done|error","message":string}`. The last line is `{"phase":"done","installed":"0.3.0","reload_chats":bool,"restart_windows":bool}` or `{"phase":"error","message":...,"rolled_back":bool}`.

Release trust: `release/allowed_signers` (SSH allowed-signers format), compiled into the binary. While it is empty, unsigned tags are accepted with a warning.

### 16.4 `src/service_manager.rs` (wave 2)

```rust
pub enum Kind { Systemd, Launchd, ScheduledTask }
pub struct ServiceSpec { pub launcher: PathBuf, pub port: u16, pub token_file: PathBuf }
pub fn definition_text(kind: Kind, spec: &ServiceSpec) -> String;       // pure; carries MANAGED_MARKER
pub enum Status { NotInstalled, Installed { running: bool, customised: bool, path: PathBuf } }
pub fn status(dirs: &Dirs) -> Status;
pub fn install(dirs: &Dirs, spec: &ServiceSpec) -> Result<String, String>;
pub fn uninstall(dirs: &Dirs) -> Result<String, String>;
pub enum Restart { NotInstalled, Restarted, Skipped(String) }
pub fn restart_if_installed(dirs: &Dirs) -> Result<Restart, String>;
```
Names: systemd `crtalo-headless.service`, launchd label `app.crtalo.headless`, Windows task `Crtalo Headless`. CLI `crtalo service install|uninstall|restart|status [--port N]`.

### 16.5 `src/migrate.rs` (wave 2)

```rust
pub const DATA_VERSION: u32 = 1;   // today's layout; a missing schema.json means 1
pub struct Ctx { pub config: PathBuf, pub data: PathBuf }
pub type Step = fn(&Ctx) -> Result<(), String>;       // moves data_version from N to N+1; idempotent
pub enum State { Current, Behind { from: u32, to: u32 }, Ahead { found: u32, known: u32 } }
pub struct Outcome { pub from: u32, pub to: u32, pub snapshot: Option<PathBuf> }
pub fn state(ctx: &Ctx) -> State;
pub fn ensure_current(ctx: &Ctx) -> Result<Outcome, String>;   // lock, snapshot, apply, write schema.json
pub fn dry_run(ctx: &Ctx) -> Result<Outcome, String>;          // on a temp copy
pub fn snapshots(data: &Path) -> Vec<PathBuf>;                  // newest first, keep 3
pub fn restore(snapshot: &Path, ctx: &Ctx) -> Result<(), String>;
pub fn write_allowed() -> Result<(), String>;                   // the forward guard used by every user-file writer
```
CLI `crtalo migrate [--dry-run] [--status] [--json]`. Called at startup of the window and of `--serve` only.

### 16.6 Drawing feature tags (wave 1)

`Document.requires: BTreeSet<String>` (`#[serde(default, skip_serializing_if = "BTreeSet::is_empty")]`). `scene::KNOWN_FEATURES: &[&str]` starts **empty**: everything that exists today is baseline. A document with an unknown tag opens read-only (view and export only, autosave off, MCP edits refused).

### 16.7 Integration rules
- Every branch keeps Linux behaviour identical unless its brief says otherwise.
- Platform code is checked with `~/.cache/crtalo-cross/cross-check.sh win|mac` (type-check only, no linking).
- Generated text (units, plists, desktop entries, task XML) comes from pure functions with unit tests that run on Linux.
