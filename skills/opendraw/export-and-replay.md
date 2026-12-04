# Export and replay

Use this reference to get a drawing out of OpenDraw: a picture, an SVG, a replay video or GIF, and where the files are. Each export is a call on the drawing's `id`. Copy from the `export` and `wait` calls at the end of the examples.

## Formats

| `format` | Call | What comes back |
|---|---|---|
| `png` | `export` | At once. `export.path` is the absolute path of the file. |
| `svg` | `export` | At once, the same shape. |
| `pdf` | `export` | At once, the same shape: the same drawing as `svg`, as a PDF file. |
| `mp4` | `export`, then `wait` | `status` `running` at first. `wait` until it is `succeeded`, then read `mp4_path`. |
| `gif` | `export`, then `wait` | The same, with `gif_path`. |

## Options

- `crop`: `drawing` (the default: the ink, with padding), `all` (the same as `drawing`), `page` (the whole canvas), or an element id or group name (that element's bounds). A video cropped to an element includes the pen's travel to it.
- `scale`: pixels per world unit, from 0.05 to 8, for `png`. Without it the longer side of the picture is 1600 pixels; the answer's `frame.pixels` shows the size.
- `theme`: `light` or `dark`. Pass it explicitly when the result must repeat.
- `paper`: a colour such as `#fbf8f1`, or `none` for a transparent background (the PNG is RGBA).
- `seconds`: the length of a replay, from 2 to 60 (default 8), for `mp4` and `gif`.
- `show_tip`: shows the moving pen in a replay, and widens the crop to take it in.

## Waiting for a video

`wait` takes `id`, `seconds` (up to 60; default 20) and `preview` (default true). It returns the job as soon as it is no longer `queued` or `running`, or when `seconds` runs out. Check its fields:

- `status`: `queued`, `running`, `succeeded` or `failed`. On `failed`, read `error`.
- `stage`: where the job is (`exporting`, then `complete`).
- `png_path`, `mp4_path`, `gif_path`, `document_path`: absolute paths of the files that exist.

Rendering takes time and can be longer than one `wait`. A 12-second replay of the 63-stroke fox took about 5 seconds on a release build on a 16-core machine, where long replays are drawn in parallel segments, and about 50 seconds on a debug build. A long replay or a slow machine can still need a second `wait`. Call `wait` again while `status` is `running`, and shorten `seconds` if the render is too slow for you.

## Where files go

Each drawing has a folder, `jobs/<id>/`, inside the service's data folder. The default data folder is `$XDG_DATA_HOME/opendraw` (usually `~/.local/share/opendraw`); `--data-dir` changes it for the service. The folder holds:

- `drawing.rune-canvas.json`: the document. The person can open it in the app.
- `export-<crop>-001.png` (or `.svg`, `.pdf`, `.mp4`, `.gif`): one file per export, numbered so an earlier export is never overwritten.
- `preview.png`: the last picture that `look` made.
- For a `create_drawing` plan with `video`: `replay.mp4` and `preview.png`.

Results give absolute paths. Report the path you were given. Do not build one yourself.

## Replays

- A replay plays the strokes in the order they were drawn. Shapes appear as their outline first and then as their final form.
- Choose `seconds` for the length of the drawing: 8–12 for a short hand drawing is a reasonable start.
- `crop` `page` gives the whole picture; a crop to one element gives a close replay of that element.

## Opening in the app

`open_in_editor` with `id` starts OpenDraw on the drawing (it runs `opendraw --file <path>`). It needs a desktop session, which the service does not have. Call it only when the person asks to see or edit the drawing. The answer is `{"opened": true, "pid": ..., "path": ...}`.

## Checking before you report

- `look` at the drawing, or open the exported picture with your client's image viewer, before you say it is finished.
- Check the size and crop against the request: a page export shows the whole canvas, including empty space; a drawing export shows only the ink.
