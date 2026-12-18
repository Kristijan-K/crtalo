# Performance and size budgets

Use this reference to keep a drawing cheap to build, look at, save and export. Limits below are the server's (see the Limits, Errors and Warnings tables in `function-reference.md` for the full list); the budgets are how to stay comfortably inside them.

## Stroke and element budgets

- Hand drawings: a simple animal 15–60 strokes, an object 10–40, a person 30–60, a detailed animal up to about 90. More strokes do not make it better — clumps of fur at the turns of a form, not a fringe everywhere.
- One `canvas.draw` call: at most 200 strokes. One stroke: `d` at most 20,000 bytes, at most 4,000 points. A document holds at most 10,000 elements.
- Prefer `d` with `C`/`Q` curves for organic lines over thousands of `points`; with `points`, one every 15–30 units where the line bends is enough. A long curve with too few points raises `few_points` and looks angular; a stroke with points everywhere costs save, look and replay time for no visible gain.
- Split long work by stage and group (one `canvas.draw` per object), so a failed call loses one object, not the picture.

## Batching beats chatter

- Every function call is checked and applied to the drawing, and each mutating call re-validates it. Prefer one `canvas.shapes` call with many shapes and arrows, one `canvas.fill` with many `fills`, one `canvas.layout_align`, `canvas.tidy` or `canvas.revise` with many ids, over dozens of single edits. In a program, the same rule applies at program scale (see `automation.md`): large chunks per program, then correct.
- Read cheaply: `canvas.state()` (the summary) by default; `canvas.state({detail: 'full'})` or `ids`/`region` only when you need styles, parents, ERD field ids or bindings. `canvas.element(id)` is one element — do not pull full state per element.
- Inside a program, batch to each function's per-call cap (200 shapes or strokes), then chunk: 260 rects are two `canvas.shapes` calls (200 + 60), and 60 one-shape calls cost 60 revisions and 60 revalidations where one batched call costs one of each. For bulk edits use `canvas.query({..., projection: 'ids'})` — it matches the draft directly with no 120 KB response cap in between — then revise in ~100-id chunks and re-query to prove completion. A paged full-state answer filtered in the program can silently miss matches on large drawings.
- Script execution itself is pooled and per-drawing: TS workers are a bounded pool (default 4, `CRTALO_SCRIPT_WORKERS` 1–8) so programs on independent drawings run in parallel while runs on one drawing serialize (queue wait is reported as `queue_ms`); the pool is separate from the export/render job pool below. Memory bounds differ by runtime: Node enforces its heap flag (default 128 MiB); Bun is bounded by the host RSS watchdog (default 512 MiB, Linux only — elsewhere `peak_rss_bytes` is `null`); the Rust engine has its own 128 MiB heap cap. Every answer's `engine_info.budgets` states the active numbers.
- `canvas.look` renders a picture every time. Look at stage boundaries and before finishing, not after every stroke. A program returns at most six look pictures; make them count.

## Colour and fill cost

- Marker fills clip to their region; a region too intricate for the clipping budget raises `marker_clip_budget` and paints as one wash. Fewer points and fewer tight turns in a fill region are both cheaper and prettier.
- A fill region must close: strokes meeting end to start within 40 units. Chasing a gap with many tiny strokes costs more than extending one stroke or passing a closed SVG path.
- Solid fills hide what is under them (`covers_ink`); marker passes are translucent. Choose the cheaper-looking correct one first (see `hand-drawing.md`).

## Pictures, saves and exports

- Images: PNG, JPEG, WebP or SVG, each at most 32 MB (SVG 4 MB), at most 8,192 px per side and 48 megapixels total — checked before a picture is stored. Do not place images you will not show; every placed image rides in the saved file when the drawing embeds (all new editor drawings and every service save do), and in the shared embedded cache while open.
- Saving an embedded drawing rewrites each image's base64 text (cached, not re-encoded, up to a 512 MiB text cache). Very image-heavy drawings save slower; that is inherent, so keep placed pictures to the ones the drawing uses.
- Exports: stills default to a 1,600 px longer side (wide stills up to 4,096 px so the short side is readable); `scale` is 0.05–8 and `width`/`height` are 16–4,096 px. Asking for more pixels than the crop needs buys file size, not clarity.
- Video replays reconstruct every stroke: long durations and many strokes take real time (a 12 s replay of a 63-stroke drawing took about 5 s on a release build). Choose `seconds` (2–300) or `speed` (0.25–10), not both; if a render is slow, shorten `seconds` or lower the stroke count, and poll with `crtalo.wait` while it is `running` rather than submitting a second export.
- Export and render jobs: at most four run at once on the service; a fifth is refused until one finishes. Do not pile up exports. (The script worker pool above is a separate bound.)

## When a result is slow or refuses

- `has 201 items; send at most 200 per call` — split the call.
- `must be at most 20000 bytes` or `has 4500 points` — split the stroke, or simplify with curves.
- `marker_clip_budget` — simplify the region (above).
- `small` coverage, `off_canvas`, overlaps — composition problems, not performance problems; fixing them with `canvas.revise` is cheaper than rebuilding.
- A refused function call changes nothing and spends no revision: fix all listed problems and send the program again. A failed program may keep earlier work — check `kept` or `rolled_back` before repeating anything (see `automation.md`).
