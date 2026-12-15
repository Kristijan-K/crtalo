# Platform release-validation kit (manual, no CI)

A small, reusable kit for proving a Crtalo release on Windows, macOS and
Linux before anyone relies on it. It is deliberately manual: there is no CI
job, nothing is published, and no window is opened or driven. The kit has
three parts plus this document:

| File | What it does |
|---|---|
| `release/validate-assets.py` | Offline validation of a downloaded release asset set (checksums, packaging formats, glibc floor, signing status). Python 3 standard library only; no network. |
| `release/platform-smoke.sh` | Isolated smoke test of the *installed* app and service on Linux/macOS (bash). |
| `release/platform-smoke.ps1` | The same smoke test on Windows (PowerShell). |
| `docs/features/platform.md` | This file: usage contract, per-platform developer checklist, and the coverage actually exercised. |

## Offline release-asset validation

Download the assets once (any OS), then validate the folder offline:

```sh
mkdir -p /tmp/crtalo-assets-v0.12.0
gh release download v0.12.0 --repo Kristijan-K/crtalo --dir /tmp/crtalo-assets-v0.12.0
python3 release/validate-assets.py --dir /tmp/crtalo-assets-v0.12.0 --version 0.12.0
```

On Windows, `py release\validate-assets.py --dir C:\path\to\assets --version 0.12.0`
(Python from python.org or `winget install Python.Python.3.13`). `--version`
may be omitted: it is inferred from the asset file names. Exit code is 1 on
any FAIL. The validator never downloads anything itself.

Self-test (synthetic assets, no downloads; proves the checker catches a
tampered checksum, a glibc requirement above the floor, and wrong PE
architectures):

```sh
python3 release/validate-assets.py --self-test
```

What is checked:

| Asset | Checks |
|---|---|
| all | Each file in `SHA256SUMS.txt` exists, is non-empty and hashes to the listed SHA-256; the folder contains no unlisted files; the full expected set for the version is present (Linux tarball, both macOS DMGs, Windows zip, Windows Setup, `install.sh`, `install.ps1`, `skill.md`). |
| Linux tarball | `crtalo` and `install.sh` are in the stage folder with executable bits; `crtalo` is ELF64 x86_64; its required glibc versions (parsed from `.gnu.version_r`, string-scan fallback) stay within the floor (`--glibc-floor`, default `2.35`). |
| Windows portable zip | Exactly `crtalo.exe` and `crtalo.com`, both PE32+ for AMD64 (machine `0x8664`). |
| Windows Setup exe | A PE image. Inno Setup bootstraps are 32-bit (PE32, machine `0x14c`) even when installing the 64-bit payload; the validator reports which architecture it found instead of failing the expected stub. |
| macOS DMGs | The `koly` trailer is present. **On a Mac only**, the image is also `hdiutil verify`-checked and mounted read-only: `Crtalo.app/Contents/MacOS/crtalo` executable, `Info.plist` executable name/package type/version/icon agree, the Mach-O architecture matches the file name (arm64 vs x86_64), and `codesign --verify --deep` passes. Off macOS this is reported as SKIP, never silently passed; `--require-platform-checks` turns those SKIPs into failures. |
| `install.sh` / `install.ps1` | Shebang / checksum step / asset names / x64 gate present. This is a text check, not an install rehearsal. |
| `skill.md` | No unresolved `{{VERSION}}` placeholder. |

Signing status, honestly: the validator *reports* signing, it does not
upgrade it to a pass. The portable EXEs and the Setup exe carry no
Authenticode certificate table, so they are unsigned and Windows SmartScreen
may warn. Linux has no signature scheme in this kit: `SHA256SUMS.txt` proves
the download is intact, not who built it. Release *tags* are SSH-signed
(`release/allowed_signers`); check those separately, for example with
`git -c gpg.ssh.allowedSignersFile=release/allowed_signers verify-tag v0.12.0`
(see [Releasing Crtalo](../releasing.md)). The macOS app is ad-hoc signed at
build time (`codesign --sign -`) and is not notarised; on a Mac the
validator runs `codesign -dv` and notes an ad-hoc signature as such.

## Installed-app smoke test (isolated)

Linux/macOS:

```sh
./release/platform-smoke.sh
./release/platform-smoke.sh --binary /path/to/crtalo --keep
CRTALO_EXPECT_VERSION=0.12.0 ./release/platform-smoke.sh
```

Windows (PowerShell):

```powershell
powershell -ExecutionPolicy Bypass -File release\platform-smoke.ps1
powershell -ExecutionPolicy Bypass -File release\platform-smoke.ps1 -Binary C:\path\to\crtalo.exe -Keep
$env:CRTALO_EXPECT_VERSION = '0.12.0'; .\release\platform-smoke.ps1
```

Binary discovery: `crtalo` on PATH, then the per-user install location
(`~/.local/bin/crtalo` on Linux, `~/Applications/Crtalo.app/...` or
`/Applications/Crtalo.app/...` on macOS, `%LOCALAPPDATA%\Programs\Crtalo\`
on Windows), or `--binary`/`-Binary`. On Windows the `crtalo.com`
console shim is preferred for CLI commands whenever it sits beside
`crtalo.exe` (PATHEXT picks `.com` first for the same reason: the GUI
exe does not wait in a terminal); see `src/bin/crtalo-cli.rs`. The
macOS script is bash-3.2 compatible (the stock `/bin/bash`).

Isolation guarantees, on both scripts:

- `CRTALO_HOME` is pointed at a fresh scratch folder for every invocation;
  real settings, tokens and service definitions are never read or written.
- The background service runs only as a child process (`crtalo --serve`) on
  an ephemeral loopback port with a scratch token file in the scratch
  folder. No service is installed, started or stopped on the real system.
  Every service request is time-bounded (a 60 s timeout per request in the
  bash kit's helper, a 10 s timeout in PowerShell), so a hung service cannot
  hang the kit.
  The PowerShell script restores the caller's original `CRTALO_HOME` on
  exit, prefers the `crtalo.com` console shim for CLI commands (see
  below), quotes service arguments that contain spaces, and stops the
  whole process tree so a shim-started server is not left listening.
- No GUI window is opened; drawing/PNG checks use the headless export path.
- The scratch folder is deleted afterwards (`--keep`/`-Keep` retains it and
  prints its path, including per-check logs).

Checks, in order (PASS / FAIL / SKIP each; exit 1 if any FAIL):

1. `--version` has the `crtalo X.Y.Z (commit, platform)` shape, and matches
   `--expect-version` when given.
2. `--mcp-tools-digest` is a 64-hex digest.
3. `doctor --json` parses and reports no `fail` checks in the scratch home.
   Warnings are expected and listed (a scratch home has no skill links or
   agent registrations); failures are not.
4. `service status` under the scratch home reports not installed (and, where
   printed, the scratch-home note) instead of describing any real service.
5. `install --skip-integration` into the scratch home succeeds and the
   installed launcher there answers `--version`.
6. A fixture drawing copied into a folder and file name with spaces and
   Unicode (`draw ings ünïcode ☃/smoke drawing — ünïcode.json`) opens and
   exports to SVG. The default fixture is
   `demo/region/checkout-messy.rune-canvas.json`, looked up relative to the
   script; override with `--fixture`/`-Fixture`.
7. The same drawing exports to PNG; the PNG signature and IHDR dimensions
   are verified (1200x800 at the default size).
8. The isolated service is started three times, once per scripting mode:
   off (`CRTALO_SCRIPT=0`, set by the kit so an ambient value cannot turn it
   on), on (`CRTALO_SCRIPT=1` with `CRTALO_SCRIPT_ENGINE=rust`) and default
   (both variables unset, which is the shipped default: scripting is on, with
   the TypeScript engine when Bun 1.4+ or Node 24+ is found, else Rust). The
   kit removes any ambient `CRTALO_SCRIPT` and `CRTALO_SCRIPT_ENGINE` before it
   starts a service. In every mode `tools/list` offers exactly one tool,
   `script`; a direct tool call such as `get_state` is refused with the
   "Crtalo is script-only" message; and the `script` input schema is identical
   across the three modes.
9. In the same three runs, a service-level `script` call runs `crtalo.open` on
   a scratch folder. Off, that call is refused with the scripting-off reason
   and nothing runs. On and default, it opens a drawing; a second `script` run
   against that drawing adds a rectangle with `canvas.shapes` and reads it back,
   and must return `['rect', 1]`, on the Rust engine in the on mode and on the
   engine the default selects in the default mode. The kit reports checks 8 and
   9 as one check, `service script surface (off, on, default)`, and lists every
   problem it finds on that line. Run with `CRTALO_MCP_PROFILE=full`, the direct
   tools are listed and the check fails, which is the intended result.

   The Editor and Live profiles are not reachable from the CLI; their tool lists
   are covered by the Rust tests (`each_server_lists_its_tools_compactly` in
   `src/canvas_api/schema.rs`), and the headless list is pinned by the
   digest in check 2 (the digest reflects the current environment: with
   `CRTALO_SCRIPT=1` ambient it includes the `script` tool, so check 2
   verifies shape, not a fixed value).

When a helper is missing (`python3` for the bash kit) the affected check is
SKIP, loudly. The PowerShell kit needs no helper. On a machine without a GPU/driver the PNG check may fail while
SVG passes; treat that as a driver finding, not a drawing bug, and say so in
the release notes.

## Manual UI checklist (developer, per platform)

The smoke scripts deliberately do not drive the window. A person validates
the window once per platform per release. Tick these off on the machine
being proved; note anything that needed a workaround.

Core, every platform:

- [ ] Launch from the installed entry point (app launcher / Launchpad / Start
  menu), not from a terminal or an extracted folder. The window opens.
- [ ] `Ctrl+N` (macOS: `Cmd+N`) new drawing; insert a rectangle and a text
  label; drag to move; `Ctrl+Z` undoes.
- [ ] Save with `Ctrl+S`/`Cmd+S` into a folder whose name has spaces and
  Unicode, through Crtalo's own file dialog; the file lands there.
- [ ] Reopen that exact file (Recent or the dialog); the drawing is intact.
- [ ] `Ctrl+Shift+E`/`Cmd+Shift+E` Export: PNG downloads and opens as an
  image; `Ctrl+Shift+C` copy-as-PNG pastes into another app.
- [ ] `F5` presents, arrows/Space advance, `Esc` leaves with the view
  unchanged; `Ctrl+,` (`Cmd+,`) opens Settings and closes again.
- [ ] Close the window; double-clicking the saved drawing opens it in
  Crtalo (file association), where the platform registers one.

Linux:

- [ ] Launch from the desktop entry; `crtalo doctor` (real home) shows the
  install, service and skill state expected after a real install.
- [ ] `getconf GNU_LIBC_VERSION` reports 2.35 or newer; on an older or musl
  system the tarball's `install.sh` refuses and says why.
- [ ] Wayland session works; X11/XWayland works if available. Note which.
- [ ] `crtalo service install --create-token`, then `crtalo service status`
  shows running; an agent chat can open a drawing with `crtalo.open` without errors. Stop or
  leave installed per release policy, and say which.

macOS:

- [ ] The DMG for this Mac's architecture matches `uname -m` (arm64 on Apple
  silicon, x86_64 on Intel); drag `Crtalo.app` to Applications.
- [ ] First launch: macOS may refuse the quarantined, ad-hoc-signed copy.
  Confirm System Settings > Privacy & Security > Open Anyway works. Expect
  the warning; it is not notarised. Record whether it appeared.
- [ ] `Cmd+N/O/S`, `Cmd+Shift+E`, `Cmd+,` all work (the command key is Cmd;
  Ctrl is also accepted).
- [ ] LaunchAgent path: `crtalo service install --create-token` then
  `crtalo service status` shows running.
- [ ] On a Mac, re-run the asset validator with
  `--require-platform-checks` so the DMG mount/bundle checks must pass.

Windows:

- [ ] Setup installs per-user with no admin prompt; the Start-menu shortcut
  launches the window. SmartScreen may warn (unsigned): confirm
  More info > Run anyway proceeds.
- [ ] In a *new* terminal `crtalo --version` prints through the `crtalo.com`
  shim (the PATH task was selected); `crtalo doctor` agrees.
- [ ] Portable zip: extract to a folder with spaces in its path, run
  `crtalo.exe` from there, open/save a drawing there. No install needed.
- [ ] `crtalo service install --create-token` creates the logon task;
  `crtalo service status` in a new terminal shows running after sign-in.
- [ ] If an update rehearsal is done, close running windows first (Windows
  cannot replace a running exe; the updater renames and retries, and
  antivirus can hold the file briefly).

## Coverage actually exercised

Recorded 2026-12-15 after the script surface checks moved to three modes
(off, on, default): `platform-smoke.sh` ran against a debug build of
`crtalo 0.12.0 (5b3bb92, linux-x86_64)` built from this branch, with an
ephemeral port and a scratch `CRTALO_HOME` for every service, and the
user's own service on port 7332 was not touched. Result: **8 passed, 0
failed, 0 skipped**, the script check reporting `off: refused with the
scripting-off reason; on (rust) and default (ts): crtalo.open and script
returned ['rect', 1]; only 'script' listed and direct names refused in all
three`. The same kit run with `CRTALO_MCP_PROFILE=full` fails the script
surface check with the direct tools listed, as intended. `platform-smoke.ps1`
was not run that day (no PowerShell on this machine); it was reviewed against
the bash kit line by line, and it still needs its first real run.

Earlier record, from 2026-12-12 while building this kit, against the then-current
installed build on the development Linux PC (`crtalo 0.8.0 (5af45ca,
linux-x86_64)`, `~/.local/bin/crtalo`). No global configuration was changed;
all runs used scratch `CRTALO_HOME` folders.

- `platform-smoke.sh`: **9 passed, 0 failed, 0 skipped** — version, digest,
  doctor (17 checks, 0 fail, warnings only in scratch), scratch service
  status, scratch install, Unicode-path SVG open, PNG 1200x800, service
  parity (`off=28 on=29 schemas-identical`), and the Rust-engine script
  evaluation with the off service refusing the same call. The same run
  with `CRTALO_SCRIPT=1` already set in the environment also passes 9/9:
  the kit sets `CRTALO_SCRIPT=0` explicitly for its off service. A
  deliberately wrong `CRTALO_EXPECT_VERSION=0.9.0` correctly produced
  1 failure and exit 1, and a missing `--binary` correctly exited 2.
- `validate-assets.py --self-test`: all cases pass (synthetic complete set,
  glibc floor via `.gnu.version_r`, tampered checksum detected, glibc 2.41
  rejected, PE32+/AMD64 and PE32/i386 parsing, Mach-O arm64 parsing).
- `validate-assets.py` against the published v0.8.0 assets downloaded with
  `gh`: **19 passed, 0 failed, 2 skipped**. The skips are the two DMG
  mount/app-bundle checks, which need a Mac. Real-binary facts confirmed:
  Linux `crtalo` is ELF64 x86_64 needing glibc up to exactly 2.35; portable
  `crtalo.exe`/`crtalo.com` are unsigned PE32+ AMD64; the Setup exe is an
  unsigned PE32 Inno bootstrap; both DMGs carry a `koly` trailer (format
  version 4).

Not exercised here, and still owed at v0.9.0:

- `platform-smoke.ps1` on Windows (no Windows or PowerShell on the build
  machine; the script is pure ASCII for Windows PowerShell 5.1 encoding
  safety and mirrors the bash checks step for step, including the three
  scripting modes, the direct-tool refusal, the Rust-engine evaluation in the
  on mode, `.com`-shim-first CLI commands, quoted service arguments and
  process-tree stop). First run is the proof.
- DMG mount, app bundle and codesign checks on a real Mac (validator SKIP
  off macOS by design).
- The manual UI checklist above (by design: no GUI automation).
- Linux ARM, musl/Alpine, and distros older than the glibc floor (expected
  refusals; see [Installing Crtalo](../install.md)).

## Limitations

- The validator proves asset integrity and packaging *shape*. It does not
  prove publisher identity (see Signing above), cannot run the Windows or
  macOS binaries, and only mounts DMGs on macOS.
- The smoke scripts prove the installed binary and headless service, not
  the window, graphics drivers beyond the headless PNG path, file
  associations, or the live Editor/Live MCP profiles (unit-tested in Rust).
- Checksums are only as trustworthy as the channel they arrived over;
  downloading the assets and `SHA256SUMS.txt` from the same release page
  detects corruption and truncation, not a fully compromised release.
