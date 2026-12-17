# Files and folders

[Back to README](../README.md)

[Open images](features.md#open-images) keeps each open drawing’s file, undo history, view and recovery copy separate. Opening the same file again focuses its existing drawing. **Ctrl+W** closes one drawing; closing the whole window flushes saved files and keeps recovery copies of changed untitled drawings, including those in the background.

The paths below are for Linux. On macOS and Windows the same folders are under `~/Library/Application Support/Crtalo` and `%APPDATA%\Crtalo` / `%LOCALAPPDATA%\Crtalo`, as [Installing Crtalo](install.md) lists. Setting `CRTALO_HOME` moves all of them under one folder, which is how the tests and scratch installs run.

| Path | What it is |
|---|---|
| `name.rune-canvas.json` | A saved drawing. New editor drawings and every service/headless save embed their images in the file (format version 3; in memory the drawing stays version 2). Version 1 drawings load unchanged in memory. Version 2 drawings keep their images in the sidecar folder below: on open the editor copies every referenced image to the shared embedded cache when all of them copy cleanly, so the next save writes a version 3 file; if a copy fails the drawing keeps its sidecar and may still save as version 2 |
| `name.assets/` | Legacy sidecar, for version 2 drawings only: the images that drawing kept beside it, named by SHA-256. The headless service only reads it (a project folder never gains one from a chat), and a migrated drawing's next save writes version 3 and leaves it for you to delete after checking. An editor drawing that could not migrate (an image would not copy) may still be saved as version 2 with its images copied here. This `<name>.assets` shape is also how a saved stamp keeps its own images (`<slug>.assets` under `stamps/`, below) — that use is current, not legacy |
| `<project>/.crtalo/drawings/name.rune-canvas.json` | A drawing an MCP chat made with a `folder`, or opened with `file`. The app opens it directly, in the same format as above |
| `<project>/.crtalo/drawings/export/` | Every export of a project drawing, named `<name>-<label>-<nnn>.<ext>`. An export is never overwritten |
| `name.history/` | Named versions of that drawing, beside it: files `<timestamp>-<n>.rune-canvas.json`, automatic "Before restore" versions `<timestamp>-<n>-auto.rune-canvas.json` (made before a restore, which itself is one undo step and keeps the current title, paper and palette). A version's displayed name is its document's title; names are edited in place. Versions are written as the document as given — images embedded when the drawing embeds them, otherwise referring to the shared cache or sidecar — and saving never prunes them |
| `~/Pictures/Crtalo/` | Default folder for Save, and the Crtalo place in Open and Save As. Files are named with the date and an index, such as `2026-12-03-1.rune-canvas.json` |
| `Drawings/` | Made inside a general folder when a drawing is saved there in Save As, so drawings do not mix with other files |
| `Exports/` | Where an export of a saved drawing starts, beside its `Drawings` folder |
| `~/.local/share/crtalo/recovery/` | Recovery copies of unsaved drawings. `trash/` holds discarded copies and is emptied after seven days |
| `~/.local/share/crtalo/embedded-assets/` | Images read from drawings, named by SHA-256. A drawing that uses one marks it as used; at start, one unused for 30 days is deleted and restored from its drawing the next time that opens |
| `~/.local/share/crtalo/recent.json` | Recent drawings and folders for Open, Save As and the File menu |
| `~/.local/share/crtalo/thumbnails/` | Preview pictures of recent drawings. Safe to delete; they are drawn again |
| `~/.local/share/crtalo/stamps/` | Saved stamps |
| `~/.local/share/crtalo/styles/` | Your styles, one folder per style: `board.rune-canvas.json` (the style board), `style.md` (what the AI reads) and `meta.json`. `CRTALO_STYLE_DIR` moves the folder. An update never writes here. See [Styles](features/styles.md) |
| `~/.local/share/crtalo/templates/` | Your templates, one folder per template: `board.rune-canvas.json` (the template board) and `meta.json` (name and optional summary). `CRTALO_TEMPLATE_DIR` moves the folder. An update never writes here. See [Templates](features/templates.md) |
| `~/.local/share/crtalo/jobs/` | Service jobs (default; set with `--data-dir`). For each MCP drawing, every record lives here: `job.json`, `canvas.json`, `review.json`, `baseline-<revision>-<digest>.rune-canvas.json` baselines, `drawing-before-save-*.rune-canvas.json` backups, script sidecars (`script-library.js`, `script-memory.json`, `script-session.bin`, `script-spec.json`, the `script-transaction.json` journal and `script-generation`, the sidecar commit counter; see storage.md), previews, locks, `location.json` when it has a project folder, and `.headless-embedded-assets/` (the job's private embedded-image cache). Two folders hold work in progress: `paused/` (script runs waiting on `crtalo.ask`, as `<run>.json` and `<run>.bin`, with the implicit workspace of a drawing run) and `workspaces/` (a workspace's `<ws>.lease.json` and `<ws>.json`, so a restart keeps it). Without a `folder`, the whole drawing and its exports are here too |
| `~/.local/share/crtalo/skills/crtalo/` (+ `VERSION`) | The one shared copy of the Crtalo skill every agent links to (or copies, where links are unavailable). Written by `crtalo install`/`update`; `VERSION` inside it names the build that wrote it, which is how staleness is told apart from a folder of your own |
| `~/.local/share/crtalo/script-engine/engine-<12 hex>.mjs` | The materialised TypeScript script-engine bundle, one file per bundle hash, verified against the copy built into the app and rewritten if it differs. Written on first script use |
| `~/.local/state/crtalo/live/` | Registrations of windows currently allowing live chat drawing: one owner-only JSON file per window (window id, pid, loopback port, title, and the secret a chat must present). Files of windows that are gone are removed when the folder is read. Nothing here is kept when the window closes or the switch is turned off |
| `~/.config/crtalo/settings.json` | Settings: the OpenCode server and model, the chosen panel agent and its model, theme, update-check choices, the pen keys `pen_pressure` (on by default), `stroke_smoothing` (on by default) and `hold_to_shape` (off by default, a missing key is off), and the editor endpoint's `mcp_port` (default 7331 — the in-window per-run endpoint, distinct from the installed headless service's port 7332, which the service record below names) |
| `$XDG_RUNTIME_DIR/` (else the system temporary folder) | Temporary files for this session: `crtalo-export/` holds the export snapshots the app renders through, `crtalo-recovery/` is the fallback recovery folder when the data folder refuses a copy, and `crtalo-recovery-<pid>/` under the temporary folder is the last-resort fallback. Safe to clear once Crtalo is closed |
| `~/.config/crtalo/hand.json` | Your calibrated hand, from Settings > My hand |
| `~/.config/crtalo/service-token` | The service's bearer token (you create it; keep it private) |
| `~/.config/crtalo/schema.json` | The data version the settings files were written for. Written by the app; a missing file means the oldest layout |
| `~/.local/share/crtalo/install.json` | The install record: installed version and commit, channel, the source remote and the previous builds. Written by `crtalo install` and `update` |
| `~/.local/share/crtalo/versions/` | Previous builds kept for rollback, each in a folder named by its version and commit, such as `0.12.0-e094d0c`. Windows and macOS builds are named the same way (`versions\0.12.0-e094d0c` on Windows); a build whose version cannot be read is named `unknown-<date>`. The newest two are kept |
| `~/.local/share/crtalo/backups/` | Copies of your settings, `recent.json`, stamps and recovery copies, taken before a settings upgrade. The newest three are kept |
| `~/.local/share/crtalo/source/` | A clean clone of the repository that `crtalo update` builds from on the edge and checkout channels. Your own checkout is never touched |
| `~/.local/state/crtalo/display.json` | The monitor the open window is on: its size in physical pixels, the scale and when it was recorded. Written by a window when the monitor changes; every process reads it for the default size of a new drawing, so a headless service with no display uses the same size. Safe to delete: the next window writes it again. Untouched new drawings use the recorded size at once; drawings already saved keep their content |
| `~/.local/state/crtalo/service.json` | How the background service was installed and last started |
| `~/.local/state/crtalo/update.log` | A log of updates and rollbacks |
| `~/.cache/crtalo/target/` | Build output of `crtalo update` on those channels. Safe to delete; the next update rebuilds it |

**Drawing fields.** A freehand stroke drawn with stroke smoothing off carries `"smooth": false`; a stroke drawn with it on has no such field. An SVG picture whose colours were swapped carries `colors`, a list of the swaps, and is drawn in them when it is shown and exported.

Environment variables `XDG_CONFIG_HOME`, `XDG_DATA_HOME`, `XDG_STATE_HOME` and `XDG_CACHE_HOME` change these locations as usual, and `HOME` sets where they start. `CRTALO_HOME` puts every folder under one directory instead.

Settings files with a newer data version than this build knows are read where possible but not written. The app then says that they were upgraded by a newer Crtalo, and that you can update or run `crtalo rollback`.

Autosave replaces the file with a new one, so it does not follow a symlink. Open the real file directly.

**Drawings from newer builds.** A drawing whose `requires` names a feature this build does not know (today: `scene-slides` and `scene-slide-intros`) opens read-only, with a note naming the missing features; you can still view and export it, autosave is off, and agent chats cannot edit it, until you update. A file with a document version newer than 3 goes further: it is refused at load, so neither the editor nor a chat can open it in this build.
