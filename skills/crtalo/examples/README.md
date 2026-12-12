# Examples

Each file is one complete call sequence for a finished picture. Copy the calls in order; each one is an MCP `tools/call` with the tool name and arguments shown.

## Format

```json
{
  "title": "Sleeping fox",
  "about": "What the example shows.",
  "calls": [
    {"note": "Why this call", "tool": "canvas_open", "arguments": {"title": "Fox", "brief": "...", "size": [1200, 800]}}
  ]
}
```

- `note` is for you. Leave it out of the call.
- `arguments` contains only documented fields (see tools.md). The checks in `cargo test` reject unknown names.

## Placeholders

Replace these as you go. They are not literal values.

| Placeholder | Replace with |
|---|---|
| `$drawing` | the `id` returned by `canvas_open` (or the job id from `create_drawing`) |
| `$revision` | the `revision` in the latest result of an edit call, or from `canvas_open` |
| `$job` | the `id` returned by `create_drawing` |
| `$image` | the absolute path of the picture the person gave you (not in a hidden folder) |
| `$folder` | your working directory: an absolute path to an existing folder you own, with no hidden part. The creating call (`canvas_open` for a new drawing, or `create_drawing`) carries `"folder": "$folder"` so the drawing and its exports are kept in `<folder>/.crtalo/drawings`. Never put `$folder` on a call that continues an existing drawing (`id` given, or `live`): the service refuses it there. |

## The examples

For a multi-call script example covering persistent helpers and recovery after an error, see `../scripting.md` under **Worked session and recovery**. It requires the experimental script tool and the TS engine; the examples below use ordinary tools.

| File | Shows |
|---|---|
| `fox-sleeping.json` | A hand drawing of an animal in stages, with two looks, marker colour, shade, a png and a replay mp4 |
| `teapot-still-life.json` | An object: pencil construction, one group per part, a fill by group name, highlights |
| `cloud-architecture.json` | Horizontal swimlanes, a database cylinder, arrows across lanes, `layout_align` |
| `orders-erd.json` | Four ERD tables with field ids, cardinalities, and a `diagram` edit that keeps relationships |
| `login-sequence.json` | A sequence diagram: boxes, dashed lifelines, arrows between points |
| `login-wireframe.json` | UI kinds: navbar, card, inputs, button, text; `layout_align` in a column |
| `annotate-screenshot.json` | Annotate mode: a picture, a grid look, a circle tied to the picture, a note |
| `checkout-plan.json` | One `create_drawing` call, then `wait`, `get_drawing` and `canvas_open` on the job |
| `import-diagrams.json` | Imports: a Mermaid flowchart sized with `box`, an SQL schema and a CSV table, each at its top-left `at`; then `look` and an export |
| `sales-chart.json` | A combo bar+line chart with a right `y2` axis, `chart_edit`, mark-bound callout and pin, and a speed-driven replay |
| `feature-tour-scenes.json` | Two chapters framed with `scenes` (`hold`, `speed`, `transition`) for presentation mode (`F5`) and a captioned scene-camera replay |

## Running them locally (repeatably)

`bench/run.py examples` (see `docs/features/bench.md`) replays these files against a real, isolated headless service: it supplies `$drawing`, `$revision`, `$job`, `$image` (a generated picture) and `$folder` (a fresh project folder per example under a scratch root), then checks the invariants in `bench/expectations.json` (calls succeed, revisions move forwards, the finish/export steps produce files, element counts). It never uses your running service, your token, or a model.

## Adding an example (for the next builder)

New examples are added **after** the API they show exists and is documented in `tools.md`. One file per example, in this folder:

1. JSON with exactly `title`, `about` and `calls`; every call has `note`, `tool` and `arguments` and nothing else. `arguments` uses only documented fields — `cargo test` (`every_example_is_a_valid_call_sequence`) rejects unknown names and bad values.
2. The creating call carries `"folder": "$folder"` (see the placeholder table). No other call carries `folder`.
3. Every placeholder is one of `$drawing`, `$revision`, `$job`, `$image`, `$folder`. Do not invent new ones; if a value must come from an earlier result, say so in the `note` instead.
4. Register the file in `FILES` in `src/canvas_api/skill.rs` (the skill tests fail while a file on disk is unlisted, and `SKILL.md` must point to every reference file but not to individual examples). Add a row to the table above.
5. Keep the sequence runnable end to end: edits after `look` must use the then-current `$revision`, and `export`/`wait` calls must be satisfiable by the bench runner (it can skip mp4/gif with `--skip-video`, but the example must still make sense without them).
6. Add an entry to `bench/expectations.json` (minimum elements/looks, exports that must produce files) and run `bench/run.py validate` plus the named example through `bench/run.py examples --only <name>`.
7. Prefer ordinary tools in examples. Script-tool sequences belong in `bench/fixtures/`, which carry their own assertions and reference images.
