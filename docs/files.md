# Files and folders

[Back to README](../README.md)

The paths below are for Linux. On macOS and Windows the same folders are under `~/Library/Application Support/Crtalo` and `%APPDATA%\Crtalo` / `%LOCALAPPDATA%\Crtalo`, as [Installing Crtalo](install.md) lists. Setting `CRTALO_HOME` moves all of them under one folder, which is how the tests and scratch installs run.

| Path | What it is |
|---|---|
| `name.rune-canvas.json` | A saved drawing, with its images inside (format version 3). Older drawings (versions 1 and 2) open and upgrade on the first edit or save |
| `name.assets/` | Legacy, for version 2 drawings only: the images that drawing kept beside it, named by SHA-256. Nothing makes this folder any more. The next save writes the images into the drawing, and the folder is left for you to delete after checking |
| `<project>/.crtalo/drawings/name.rune-canvas.json` | A drawing an MCP chat made with a `folder`, or opened with `file`. The app opens it directly, in the same format as above |
| `<project>/.crtalo/drawings/export/` | Every export of a project drawing, named `<name>-<label>-<nnn>.<ext>`. An export is never overwritten |
| `name.history/` | Named versions of that drawing. Automatic "Before restore" versions end in `-auto` |
| `~/Pictures/Crtalo/` | Default folder for Save, and the Crtalo place in Open and Save As. Files are named with the date and an index, such as `2026-12-03-1.rune-canvas.json` |
| `Drawings/` | Made inside a general folder when a drawing is saved there in Save As, so drawings do not mix with other files |
| `Exports/` | Where an export of a saved drawing starts, beside its `Drawings` folder |
| `~/.local/share/crtalo/recovery/` | Recovery copies of unsaved drawings. `trash/` holds discarded copies and is emptied after seven days |
| `~/.local/share/crtalo/embedded-assets/` | Images read from drawings, named by SHA-256. A drawing that uses one marks it as used; at start, one unused for 30 days is deleted and restored from its drawing the next time that opens |
| `~/.local/share/crtalo/recent.json` | Recent drawings and folders for Open, Save As and the File menu |
| `~/.local/share/crtalo/thumbnails/` | Preview pictures of recent drawings. Safe to delete; they are drawn again |
| `~/.local/share/crtalo/stamps/` | Saved stamps |
| `~/.local/share/crtalo/jobs/` | Service jobs (default; set with `--data-dir`). For each MCP drawing, its bookkeeping: `job.json`, `canvas.json`, review record, baselines, previews, locks, and `location.json` when it has a project folder. Without a `folder`, the whole drawing and its exports are here too |
| `~/.config/crtalo/settings.json` | Settings: the OpenCode server, the model, and `mcp_port` (default 7331) |
| `~/.config/crtalo/hand.json` | Your calibrated hand, from Settings > My hand |
| `~/.config/crtalo/service-token` | The service's bearer token (you create it; keep it private) |
| `~/.config/crtalo/schema.json` | The data version the settings files were written for. Written by the app; a missing file means the oldest layout |
| `~/.local/share/crtalo/install.json` | The install record: installed version and commit, channel, the source remote and the previous builds. Written by `crtalo install` and `update` |
| `~/.local/share/crtalo/versions/` | Previous builds kept for rollback. The newest two are kept |
| `~/.local/share/crtalo/backups/` | Copies of your settings, `recent.json`, stamps and recovery copies, taken before a settings upgrade. The newest three are kept |
| `~/.local/share/crtalo/source/` | A clean clone of the repository that `crtalo update` builds from on the edge and checkout channels. Your own checkout is never touched |
| `~/.local/state/crtalo/service.json` | How the background service was installed and last started |
| `~/.local/state/crtalo/update.log` | A log of updates and rollbacks |
| `~/.cache/crtalo/target/` | Build output of `crtalo update` on those channels. Safe to delete; the next update rebuilds it |

Environment variables `XDG_CONFIG_HOME`, `XDG_DATA_HOME`, `XDG_STATE_HOME` and `XDG_CACHE_HOME` change these locations as usual, and `HOME` sets where they start. `CRTALO_HOME` puts every folder under one directory instead.

Settings files with a newer data version than this build knows are read where possible but not written. The app then says that they were upgraded by a newer Crtalo, and that you can update or run `crtalo rollback`.

Autosave replaces the file with a new one, so it does not follow a symlink. Open the real file directly.

**Drawings from newer builds.** A drawing that uses a feature this build does not know opens read-only, with a note that says which version to update to. You can still view and export it. Autosave is off, and OpenCode chats cannot edit it, until you update.
