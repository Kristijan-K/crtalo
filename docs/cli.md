# Command line

[Back to README](../README.md)

## Starting

| Command | Effect |
|---|---|
| `crtalo` | Start with a blank, unsaved drawing |
| `crtalo --version` (or `-V`) | Print the version, commit and platform, then exit. No window opens |
| `crtalo --file PATH` | Open a drawing |
| `crtalo --file OURS --merge THEIRS...` | Open `OURS` and merge each `THEIRS` drawing in turn, straight into the merge review; several `--merge` files make a queue ("1 of 3"). A clean or unrelated merge applies as it would from the window. The headless command `crtalo merge`, which writes a result file, is below |
| `crtalo --join "crtalo://join/…"` | Open a window and join the Live Share room the link names (a quick link or a persistent link served by the running Crtalo service; see [Live Share](features/live-share.md)). A `crtalo://join/…` argument does the same. With `--snap`, `--tree`, `--video` or `--script` the window waits up to 30 s for the room to connect or refuse before its events run, so the picture shows the joined window; a refusal or a timeout is shown in the picture. Ignored with `--canvas-only` |
| `crtalo annotate FILE` | Open a picture as a new untitled drawing. `-` reads the picture from standard input |
| `crtalo --serve --token-file PATH [--port N] [--data-dir DIR] [--import-root DIR]` | Run the headless service. Default port 7332; default data folder `$XDG_DATA_HOME/crtalo/jobs`. `--import-root DIR` (optional; absolute, real folder, off by default) is the one folder tree the service may read source files from: `crtalo.import_copy` copies a `.rune-canvas.json` from it, the Smart Import document functions (`crtalo.documents.inspect/status/prepare/discard`) admit `.pptx`, `.pdf`, `.xlsx` and secondary document formats from it, and a merge may read a drawing named by absolute path inside it. Links, `..` parts and special files are refused; without `--import-root` those path reads are off |
| `crtalo --smoke-ai` | Check the configured model. Calls the real model and can use credits |

Environment variables:

| Variable | Effect |
|---|---|
| `CRTALO_BACKEND=auto` (default) | Use XWayland when a tablet is connected at launch and XWayland is available; otherwise native Wayland |
| `CRTALO_BACKEND=x11` | Force XWayland (or X11) |
| `CRTALO_BACKEND=wayland` | Keep native Wayland |
| `CRTALO_PRESSURE=0` | Turn the stylus backend off (`false`, `no` or `off` do the same). By default a verified pen on XWayland (or X11) is picked up automatically: its pressure varies pen and highlighter stroke width, a firmer press makes a Pencil stroke darker, tilt widens Pencil, and the eraser end erases. The **Pen pressure** switch in Settings → Drawing & input drops pressure and tilt from new strokes, so they keep the tool's uniform width; the backend keeps running |
| `CRTALO_SERVICE_PORT=N` | The port of the Crtalo service for `crtalo share`, `crtalo mcp`, `crtalo selftest` and the Share window. The order is `--port` (where a command takes it), then this variable, then the installed service's port, then 7332. A value that is not a port from 1 to 65535 is refused with a message that names it (the window reports it on stderr and uses the records on disk). Use it with a sandbox `CRTALO_HOME` and a spare port to run a second service; the real service is not touched |
| `CRTALO_SCRIPT=0` | Turn scripting off. Scripting is on by default; the off values are `0`, `false`, `off` and `no`. With it off the headless `script` tool still lists, and every call fails with that reason: nothing falls back to direct tools. Ask AI's `script` tool follows the same setting (the editor's Automation panel is hidden in this build) |
| `CRTALO_SCRIPT_ENGINE=ts\|rust` | Select the script engine explicitly (default: TS sidecar if Bun 1.4+ or Node 24+ is found, else Rust) |
| `CRTALO_SCRIPT_RUNTIME=PATH` | Override the JS runtime executable used for the TS script engine |
| `CRTALO_HOME=DIR` | Isolate Crtalo's config, data, cache and launcher folders under `DIR` (useful for tests or parallel installs) |
| `CRTALO_PROJECT_INDEX=FILE` | Override the shared `projects.json` index file used by the Open/Save dialog's **Projects** view and `Ctrl+O` badges |
| `CRTALO_TEMPLATE_DIR=DIR` | Override the global templates folder (default: `<data dir>/templates`) |
| `CRTALO_STYLE_DIR=DIR` | Override the styles folder (default: `<data dir>/styles`) |
| `CRTALO_WEB_PROVIDER=opentunnel\|off` | Tunnel provider for publishing browser Live Share links. Unset defaults to OpenTunnel (nothing is published until an explicit **Publish** or `tunnel: true`); `off` disables publishing service-wide |
| `CRTALO_WEB_DIR=DIR` | Override the built browser viewer folder served by the service's loopback web listener |
| `CRTALO_WEB_ORIGIN=URL` | Exact public origin presented by a tunnel for the browser viewer listener |
| `CRTALO_WEB_API=URL` | Override the OpenTunnel provider API endpoint |
| `CRTALO_WEB_PROFILE_DIR=DIR` | Override the OpenTunnel host profile directory |
| `CRTALO_WEB_BIND=ADDR` | Loopback socket address for the browser viewer listener (default: an ephemeral loopback port) |

## Merging drawings

| Command | Effect |
|---|---|
| `crtalo merge OURS THEIRS... [--base FILE] [--out FILE] [--take ours\|theirs] [--separate] [--json]` | Merge other drawings into this one, in the order given: each THEIRS is merged into the result of the one before, so unrelated drawings land in a row beside OURS. THEIRS can be any drawing. When two share lineage (THEIRS was copied from OURS, or both from one drawing, and the copy recorded the state it came from), the merge combines changes to different parts of an element and asks only about the same part; otherwise elements that match by content merge two-way, and anything else is placed beside OURS as one framed group. Exit 0: merged (with `--take`, every conflict took that side). Exit 1: a conflict is left at one of the files; the merge stops there, nothing is written, and the summary lists the files not merged (`--json` for a script). Exit 2: a usage or file error, or a file that is not a drawing; every file is read before any merge starts. `--base` gives the state both started from when the copy carries none, and takes exactly two drawings. `--separate` places THEIRS beside OURS as one framed group instead of merging. With several THEIRS, `--json` prints `status`, one summary per file in `steps`, and `not_merged`. Without `--out` the summary is printed only |

The window review (File → Merge drawing…, with several files at once) and the `canvas.merge` script functions are built; see [features/merge.md](features/merge.md). The command line is headless and always writes only with `--out`; it has no review. The non-blocking review with auto-apply, filters and the Choosing panel shipped in 0.15.0, and `crtalo merge --review` is not built yet.

## Recipes

Parameterized PsychoScript templates for common diagrams, slides and dashboards. See [recipes](features/recipes.md).

| Command | Effect |
|---|---|
| `crtalo recipes list [--json]` | List built-in and user recipes |
| `crtalo recipes show <id> [--json]` | Print a recipe's metadata, parameters and source |
| `crtalo recipes defaults <id>` | Print a recipe's default parameter JSON |
| `crtalo recipes validate [PATH]` | Validate built-in recipes or a user recipe file |
| `crtalo recipes resolve <id> [--params JSON\|@FILE]` | Render a recipe with parameters into a runnable PsychoScript program |
| `crtalo recipes thumbs [--out DIR]` | Export SVG preview thumbnails for recipes |
| `crtalo recipes import <FILE>` | Install a user recipe into Crtalo's data folder |

## Shape packs

Manage local shape packs (bundled and user). Pack files are local; nothing is downloaded. See [shape packs](features/shape-packs.md).

| Command | Effect |
|---|---|
| `crtalo pack validate FILE` | Validate a pack file without installing it |
| `crtalo pack install FILE` | Validate and install a user pack |
| `crtalo pack remove ID` | Remove an installed user pack |
| `crtalo pack list [--json]` | List bundled and user packs (plus any broken user packs) with source, enabled state and shape count |
| `crtalo pack build --svg-dir DIR --id ID --name NAME [--license NAME --license-url URL --attribution TEXT] [--categories-from dirs\|prefix] [--keywords-from filename] -o OUT` | Build a pack file from a directory of SVG assets |

## Persistent Live Share links

A persistent link is a `crtalo://join/…` link for one drawing that anyone with it can join while this computer's Crtalo service runs. The design is in [persistent-share-links.md](next/persistent-share-links.md). While the Crtalo service runs, these commands go through it, so a pause, revoke or stop drops the guests connected now. With the service stopped they edit the records directly, and the change applies at the next join.

| Command | Effect |
|---|---|
| `crtalo share create FILE [--label L] [--view-only\|--edit] [--lifetime 1d\|7d\|30d] [--max-guests N]` | Create a native persistent link for the drawing and print it. Defaults: **Can edit**, 30 days, 8 guests (the limit is 1 to 64). Links expire unless renewed; there is no "never". `--view-only` sets the native guests' starting access; it does not create a browser link (see below) |
| `crtalo share list [--json]` | List every link with its state, access, status, expiry and drawing. No secrets are printed |
| `crtalo share link ID` | Print a link's `crtalo://join/…` text (the secret is in it, so treat the output as a password) |
| `crtalo share pause ID` / `resume ID` | Stop or allow joins to one link |
| `crtalo share renew ID` | Restart the link's expiry from today, keeping the same link |
| `crtalo share rotate ID` | Give the link a new secret. The old link stops working |
| `crtalo share revoke ID` | Delete the link's record and join log |
| `crtalo share stop-all` | Pause every link at once |

Persistent links can also be made and managed from a headless chat, in a service-level script run only: `crtalo.share.create({id})` (view-only by default; `web: true` for browser access — local loopback only on its own — `tunnel: true` with it to publish), `crtalo.share.list({id})` (no secrets), `crtalo.share.link({id, wait_ms})`, `crtalo.share.pause`/`resume`/`disable_web`/`revoke({id})`. Otherwise create and manage persistent links from the Share UI (or `File → Live connections…`) or with these `crtalo share …` commands. Browser access has no CLI create command: in the persistent-share UI the owner chooses **Enable browser…**, which mints a separate web credential (`/#v1.<link>.<secret>`) served from the service's loopback listener (the viewer is bundled with a standard install); **Publish** sends that address through OpenTunnel — available by default with zero setup (`CRTALO_WEB_PROVIDER=off` turns publishing off) — attaches only to that browser listener, and is the explicit opt-in that exposes anything: nothing is public before it. All published drawings share the one host profile and hostname, each with its own separate web secret, and the tunnel disconnects again once the last published link is unpublished; the host computer must stay awake with the service running. Browser guests are always view-only (including hidden layers); native guests keep the link's Can edit/View only switch. See [Live Share](features/live-share.md#browser-guests-and-the-tunnel-provider).

Records live in `share/links/` under the Crtalo data folder, with owner-only permissions. The service serves active links from one endpoint key in `share/endpoint.key` (see [privacy](privacy.md)); it re-reads the link records every 15 seconds, so a change written directly to disk comes online without a restart. A record that is a symlink, is larger than 64 KiB, or is readable by other users is ignored and reported. Expired links stay on disk for 30 days so `crtalo share renew ID` can bring the same link back, then they are purged.

## Installing, updating and services

These run without a window and without a display. See [Installing Crtalo](install.md) for the step-by-step guide.

| Command | Effect |
|---|---|
| `crtalo install [--from-checkout DIR] [--channel stable\|edge\|checkout] [--skip-integration]` | Install a managed copy of the program, the launcher entry, icon and the Crtalo skill (one shared copy, linked into each present agent's skills folder), and record what was installed. `bin/install` and `bin\install.ps1` build first and then run this |
| `crtalo update [--check] [--channel stable\|edge] [--to vX.Y.Z] [--yes] [--json]` | Check for a newer release, or install it: stable downloads the prebuilt archive and verifies its SHA-256 against `SHA256SUMS.txt` (falling back to signed source tags if GitHub Releases cannot be reached and a source is recorded); edge builds the tip of the default branch from source (not signature-checked); a checkout install must name `--channel stable` or `--channel edge`, or rerun `bin/install` in its checkout. `--to` applies to stable only. Your settings and drawings are kept. Nothing is installed without your go-ahead |
| `crtalo rollback [--yes] [--json]` | Go back to the build before the last update, and restore the settings saved before its migrations |
| `crtalo uninstall [--remove-data] [--yes]` | Remove the program and its launcher, icon, skill links and shared skill copy, and service. Keeps your settings and data unless `--remove-data` is given. Drawings are not in those folders and are never removed |
| `crtalo doctor [--json]` | Check the paths, installed and data versions, the service, the skill for each present agent and the OpenCode entry, and say what to fix |
| `crtalo service install [--port N] [--create-token]`, `uninstall`, `start`, `stop`, `restart`, `status` | Manage the background service for OpenCode chats: a systemd user unit on Linux, a LaunchAgent on macOS, a logon task on Windows. The service always runs the installed launcher |
| `crtalo mcp [--port N] [--token-file PATH]` | Stdio MCP bridge for agents that start a command (Claude Code, Codex, Antigravity, Gemini CLI). Reads newline-delimited JSON-RPC from standard input and forwards it to the background service on `127.0.0.1` with the token from the token file, which is never printed. Default port: the installed service's port, else 7332. Agents run it; you normally do not |
| `crtalo connect --agent <slug>\|all [--dry-run]` | Register the bridge with an agent by running that agent's own add command (`claude`, `codex`, `agy`, `gemini`), for one agent or every agent on PATH. `--dry-run` prints the commands and runs nothing. OpenCode has no add command, so its setup entry is printed instead |
| `crtalo selftest [--json] [--port N]` | Prove the drawing service works: open an MCP session with the running service, draw a small three-box diagram, wait for the job and print the PNG path and the time. Exit code 0 means it works. A failure prints the one step to take next. `--json` prints one object (`ok`, `service_version`, `url`, `png`, `document`, `seconds`, or `error` and `hint`). Default port: the installed service's port, else 7332. It needs no display and never prints the token |
| `crtalo migrate [--status] [--dry-run] [--json]` | Show or apply upgrades of the settings files. This normally happens by itself at start; the snapshot is kept under `backups/` |

## Pictures and exports (no window)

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
| `--assets DIR` | The image folder of a legacy version 2 drawing, when it is not beside the drawing |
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
| `--replay-speed N` | With `--replay`: drawing speed relative to natural hand pace, 0.25 to 10 |
| `--replay-camera fixed\|scenes` | With `--replay`: `scenes` follows the drawing's scenes in order; `fixed` keeps one frame (the default) |
| `--replay-style draw\|slides` | With `--replay` and `--replay-camera scenes`: `draw` (default) shows the pen drawing each scene; `slides` shows the finished drawing, moving between scenes and waiting for each slide time |
| `--replay-captions` | With `--replay --replay-camera scenes`: label each scene as a lower-third while that scene is on screen |
| `--replay-rest overview\|first\|skip` | With `--replay --replay-camera scenes`: draw elements in no scene in the closing overview (default), before the first scene, or not at all |
| `--replay-hold S` | With `--replay`: seconds that replace every scene's own hold: 0 to 30 with `--replay-style draw`, 0.5 to 120 with `slides` (slide time) |
| `--replay-narration FILE` | With `--replay --replay-camera scenes`: read narration timing JSON (described below), stretch each listed scene to its spoken span and burn its caption cues if `burned` is true. It speaks nothing and contacts no service |
| `--replay-flow on\|off` | With `--replay`: animate connector flow particles (default `on`). MP4/GIF exports pass `off` when `flow: false` |
| `--video OUT.mp4 --fps 30 --frames N` | Render a video with `ffmpeg` and `libx264` on PATH |
| `--video-jobs N` | With `--video`: draw the video in up to 2N segments, N processes at a time, then join them with `ffmpeg` without re-encoding. The frames match one run's. A document with a picture or a semi-transparent element is drawn in one run, as before. The service and the replay export pass N = a quarter of the cores (1 to 4) |
| `--replay-from S` | With `--replay`: draw nothing before S seconds. `--video-jobs` sets it for each segment |
| `--script FILE.json` | Drive the window with scripted input (clicks, keys, paste, drags). Used for tests and demos |
| `--keys`, `--pointer`, `--duration S` | With `--script` and `--video`: show key presses, show the pointer, set the length |

The `--video`, `--script`, `--keys`, `--pointer` and `--duration` flags come from Rune. The others are Crtalo's.

`--replay-narration FILE` (with `--replay --replay-camera scenes`) expects the timing plan `crtalo.export` writes beside its render part file: `{"scenes": {"<scene id>": seconds}, "cues": [{"start": seconds, "end": seconds, "text": "..."}], "burned": true}`. `scenes` gives each narrated scene's spoken span (`lead_in + clip + tail` in seconds) and stretches that scene's hold or slide time to it; `cues` are caption lines in video time; `burned` defaults to `true` and burns the active cue into the frames. Without the flag the replay uses each scene's own timing and draws no narration captions. Synthesizing the clips, normalizing them and muxing the audio into an MP4 are done by `crtalo.export` (or the Export dialog), not by this flag.
