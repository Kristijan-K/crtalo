# Project folders for MCP drawings

Status: being built on `feat/project-folders`.

## Goal

A drawing an MCP chat makes is saved in the project the chat works in, not only in Crtalo's
private job folder:

```
<folder>/.crtalo/
  drawings/
    fox.rune-canvas.json          editable drawing; the app opens it directly
    fox.assets/                   its images (same convention as the app)
    export/
      fox-drawing-001.png         every export; never overwritten
      fox-drawing-002.png
      fox-intro-001.mp4
```

`<folder>` is the chat's working directory, passed by the agent as the `folder` argument. The
service is one shared HTTP process, so it cannot know the chat's directory by itself. MCP roots
were considered and rejected: they are deprecated (2026-07-28), legacy-only, and would need
server-to-client requests that `/mcp` does not support.

## Rules

- **`folder` argument.** `canvas_open` (new drawing) and `create_drawing` take an optional
  `folder`: an absolute path to an existing directory. It is recorded with the drawing, so later
  calls (`draw`, `export`, …) do not repeat it. With `id` (reopen) or `live:true`, `folder` is
  refused, except together with `file` (below), which never goes with `id` or `live`.
- **No `folder`** keeps today's behaviour (everything in the job folder) and the result carries
  the warning: `Saved in Crtalo's private folder. Pass folder (your working directory) to keep
  drawings and exports in <folder>/.crtalo/drawings.`
- **Folder checks** (`project::check_folder`), refused with a clear message and nothing written:
  relative path; does not exist or is not a directory; the filesystem root; any component that
  starts with a dot (after canonicalising); inside one of Crtalo's private folders
  (`crate::paths::private_folders`, canonicalised); on Unix, not owned by the service's effective
  user (`libc::geteuid()`). The canonical path is what gets recorded.
- **Creating the folders** (`project::prepare`): create `.crtalo`, `.crtalo/drawings` and
  `.crtalo/drawings/export` one level at a time with `fs::create_dir` (AlreadyExists is fine), and
  after each step check with `fs::symlink_metadata` that it is a real directory, not a symlink.
  Normal permissions (umask), not 0700.
- **Re-check on every use** (`project::verify`): whenever a drawing with a location is resolved
  (in `headless::dir`), check again that `.crtalo`, `.crtalo/drawings` and (if present)
  `.crtalo/drawings/export` are real directories, not symlinks. Refuse the call otherwise.
- **Names.** The file name comes from the title (`project::slug`): lowercase ASCII letters and
  digits; any run of other characters becomes one `-`; trimmed of `-`; at most 48 characters;
  `drawing` when empty. A name is taken when `<name>.rune-canvas.json` or `<name>.assets` exists;
  then `<name>-2`, `<name>-3`, … The first save uses `create_new`, so a race fails safely.
  Renaming the drawing later does not rename its file.
- **Exports** of a project drawing go to `.crtalo/drawings/export/<name>-<label>-<nnn>.<ext>`,
  where `<label>` is today's export label (crop, plus scope when not `everything`), sanitised as
  today, and `<nnn>` counts up from `001` so nothing is overwritten. Drawings without a location
  keep `export-<label>-<nnn>.<ext>` in the job folder.
- **Bookkeeping stays private.** The job folder `~/.local/share/crtalo/jobs/<id>/` keeps
  `job.json`, `canvas.json`, `review.json`, baselines, `preview.png`, before-save backups,
  `.headless-embedded-assets/`, replay temp files and leases. It gains `location.json`:
  `{"folder":"/abs/project","name":"fox"}`. The project gets only the editable file, its
  `.assets/` folder, the document lock file the app also makes, and exports.
- **Before-save backups** (`preserve_before_save`) are written to the job folder, never beside
  the project file.
- **Opening an existing project file.** `canvas_open {folder, file:"fox.rune-canvas.json"}`
  edits a drawing already in `<folder>/.crtalo/drawings` (for example from a fresh clone).
  `file` is a plain name ending `.rune-canvas.json`: no `/`, `\`, `..` or leading dot; the file
  must be a regular file. If a job already records that folder and name, its id is returned (a
  reopen). Otherwise a new job is made with `job.json` (status succeeded, document set) and
  `location.json` but no `canvas.json`; `load()`'s existing record-less branch then makes the
  first baseline without rewriting the file.
- **Results.** `canvas_open` (new, reopen, adopt) returns `document_path` and, for a project
  drawing, `folder`. `export` returns `path` (absolute) and, for a project drawing,
  `relative_path` (e.g. `.crtalo/drawings/export/fox-drawing-001.png`).
- **`list`** takes optional `folder` (checked like above). With it, only drawings recorded in that
  folder are listed, plus `.rune-canvas.json` files in its `.crtalo/drawings` that no job records,
  as `{"file":"x.rune-canvas.json","status":"not opened"}`. Every project drawing in a list carries
  `folder` and `document_path`.
- **`place`** may read images from the drawing's own `<folder>/.crtalo/drawings` (so an export
  can be placed and annotated), though `.crtalo` is a hidden folder.
- **HTTP** `GET /v1/jobs/{id}/files/{name}` serves the project document for
  `drawing.rune-canvas.json`, and project export names (`<name>-<label>-<nnn>.<ext>`) from the
  project export folder, through the same non-following bounded read as today.
- **Live windows** are unchanged: they draw into the window's own file.
- **Existing drawings** stay where they are; nothing is moved.

## Code layout

- `src/canvas_api/project.rs` (new): `Location`, `check_folder`, `prepare`, `verify`, `slug`,
  `claim_name`, `read`/`write` of `location.json`, `export_file`, `is_export_name`.
- `src/canvas_api/headless.rs`: `document_path(dir)`, `asset_dir(dir)` and `export_dir(dir)`
  resolve through `location.json`; every `dir.join("drawing.rune-canvas.json")` uses
  `document_path`.
- `src/service.rs`: `create_drawing` / `POST /v1/jobs` `folder`, `get_file`.
- `src/canvas_api/render.rs`: `place` allowance.
- Schema descriptions, server instructions, `skills/crtalo/*`, `docs/files.md`,
  `docs/agents.md`, `CHANGELOG.md`.
