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
| `$image` | the absolute path of the picture the person gave you (not in a hidden folder). In the bench replay, `screenshot-pins-callouts` declares `"image": "app-screenshot.png"` in `bench/expectations.json` and gets the committed app-window fixture `bench/fixtures/app-screenshot.png` (staged offscreen by `bench/fixtures/stage-app-screenshot.py`); other picture examples get a generated tiny block picture |
| `$folder` | your working directory: an absolute path to an existing folder you own, with no hidden part. The creating call (`canvas_open` for a new drawing, or `create_drawing`) carries `"folder": "$folder"` so the drawing and its exports are kept in `<folder>/.crtalo/drawings`. Never put `$folder` on a call that continues an existing drawing (`id` given, or `live`): the service refuses it there. |

## The examples

For a multi-call script example covering persistent helpers and recovery after an error, see `../scripting.md` under **Worked session and recovery** (requires `CRTALO_SCRIPT=1` and the TS engine). Most examples below use ordinary tools; the last four exercise `script` (`CRTALO_SCRIPT=1`).

| File | Shows |
|---|---|
| `fox-sleeping.json` | A hand drawing of an animal in stages, with two looks, marker colour, shade, a png and a replay mp4 |
| `teapot-still-life.json` | An object: pencil construction, one group per part, a fill by group name, highlights |
| `cloud-architecture.json` | Horizontal swimlanes, a database cylinder, arrows across lanes, `layout_align` |
| `auto-layout-diagram.json` | A 29-component architecture placed by `auto_layout`: a preview that changes nothing, then the same flow layout applied with obstacle-routed bound connectors |
| `orders-erd.json` | Four ERD tables with field ids, cardinalities, and a `diagram` edit that keeps relationships |
| `login-sequence.json` | A sequence diagram: boxes, dashed lifelines, arrows between points |
| `login-wireframe.json` | UI kinds: navbar, card, inputs, button, text; `layout_align` in a column |
| `annotate-screenshot.json` | Annotate mode: a picture, a grid look, a circle tied to the picture, a note |
| `checkout-plan.json` | One `create_drawing` call, then `wait`, `get_drawing` and `canvas_open` on the job |
| `import-diagrams.json` | Imports: a Mermaid flowchart sized with `box`, an SQL schema and a CSV table, each at its top-left `at`; then `look` and an export |
| `inspector-repair.json` | Quality inspection and repair: `get_state` reads a box whose label is clipped, `inspect` reports the blocking `text_clipped` finding with its exact taller box as the suggested fix, one `revise` applies that fix verbatim, a second `inspect` proves the drawing clean, then `look`, `finish` and a PNG export |
| `sales-chart.json` | A combo bar+line chart with a right `y2` axis, `chart_edit`, mark-bound callout and pin, and a speed-driven replay |
| `feature-tour-scenes.json` | Two chapters framed with `scenes` (`hold`, `speed`, `transition`) for presentation mode (`F5`) and a captioned scene-camera replay |
| `presentation-five-slides.json` | A five-slide deck, each slide designed differently, with per-slide `scenes` timing/transitions, private speaker `notes`, slide `intro` configuration read back through `get_state`, a PNG still and a one-page-per-scene PDF |
| `dashboard-linked-charts.json` | An editable table with a bar chart and a line chart both linked to it by `data_from`; editing one cell moves both charts, then KPI cards and a callout arrow bound to the edited bar (its note box sits in the clear band under the KPI cards) follow |
| `timeline-milestones.json` | Named on-track milestones with callouts bound to the diamonds, a pin (with its note) on an unlabelled milestone so no label is covered, and an in-place `timeline_edit` promoting an event to a meaningful third milestone, then a callout on it |
| `screenshot-pins-callouts.json` | Native annotation only on a real Crtalo app-window screenshot (the `$image` fixture): numbered `pins` bound to the picture and `callouts` on fractions of its box, measured from that fixture (compare the hand-drawn `annotate-screenshot.json`) |
| `script-restyle-existing.json` | An existing fully-connected grey architecture (queue -> worker -> cache included) restyled by layer in one portable `script` program (`canvas.query` + `canvas.revise`), queue included; needs `CRTALO_SCRIPT=1` |
| `large-document-bulk-edit.json` | A 384-task board over the 120000-byte `get_state` page budget: ordinary query paging (`page.total` / `next_offset`) beside a script `canvas.query` bulk edit that proves no Pending task was missed; needs `CRTALO_SCRIPT=1` |
| `script-rollback-recovery.json` | Portable recovery walkthrough: a library helper plus `memory`, a kept-checkpoint failure (run only the rest), and an `on_error: "rollback"` attempt undone whole; needs `CRTALO_SCRIPT=1` |
| `component-library.json` | A reusable Button master (token + named style, label parameter, auto ports), two linked instances with different labels, a manual override on one instance kept through update, an arrow bound to its right port, a library export/import round trip, and a token change both instances follow (except the override); the id-dependent steps run in one `script` call; needs `CRTALO_SCRIPT=1` and runs unchanged on both script engines (the bench replay checks it on the default TS engine and on Rust) |

## Running them locally (repeatably)

`bench/run.py examples` (see `docs/features/bench.md` and `docs/features/examples.md`) replays these files against a real, isolated headless service: it supplies `$drawing`, `$revision`, `$job`, `$image` (the fixture the example declares under `image` in `bench/expectations.json`, else a generated tiny block picture) and `$folder` (a fresh project folder per example under a scratch root), then checks `bench/expectations.json` (calls succeed, revisions move forwards, finish/export steps produce files, element counts, labels, and per-example `assertions`). It never uses your running service, your token, or a model.

Every example also ships a rendered reference PNG in `bench/references/<name>.png` (a compact thumbnail: examples cap PNG export `width` so each stays under 600000 bytes). `bench/run.py validate` fails when one is missing or oversized, and `examples` compares the fresh render against it (tolerance/share per example in `expectations.json`). After an intended render change, review the new picture, then regenerate with `python3 bench/run.py examples --update-references` (add `--only <name>` for one example).

Ordinary examples are replayed against a service with scripting off, as a default service runs. The four `script` examples opt the isolated service into `CRTALO_SCRIPT=1` explicitly and fail loudly if the `script` tool is not listed; their programs are portable (everything they use is declared in the program, the drawing `library`, or `memory`), so they run unchanged on the TS and Rust engines. `component-library` declares `"engines": ["rust", "ts"]` in `bench/expectations.json`, so the replay runs it once per engine and checks the same assertions and reference PNG on both (a `ts` run with no bun/node runtime is an explicit SKIP for that engine only). Two engine-specific recovery fixtures live in `bench/fixtures/`: `script-recovery-ts.json` (top-level declarations persisting between calls, TS only; reported as an explicit SKIP, never a silent pass, when no bun/node runtime exists) and `script-recovery-rust.json` (the library+memory approach forced onto the Rust engine, including a rollback).

Deliberate failures are declared, not hidden: `script-rollback-recovery.json` has two calls that must fail (a kept checkpoint and a rollback). They are listed under `expected_failures` in `bench/expectations.json` with the substring each failure must carry (`kept` / `rolled_back`); the runner takes the new revision from a kept failure so the following calls continue in sequence. Any other failed call, or a declared failure that succeeds, fails the run.

## Adding an example (for the next builder)

New examples are added **after** the API they show exists and is documented in `tools.md`. One file per example, in this folder:

1. JSON with exactly `title`, `about` and `calls`; every call has `note`, `tool` and `arguments` and nothing else. `arguments` uses only documented fields — `cargo test` (`every_example_is_a_valid_call_sequence`) rejects unknown names and bad values.
2. The creating call carries `"folder": "$folder"` (see the placeholder table). No other call carries `folder`.
3. Every placeholder is one of `$drawing`, `$revision`, `$job`, `$image`, `$folder`. Do not invent new ones; if a value must come from an earlier result, say so in the `note` instead.
4. Register the file in `FILES` in `src/canvas_api/skill.rs` (the skill tests fail while a file on disk is unlisted, and `SKILL.md` must point to every reference file but not to individual examples). Add a row to the table above.
5. Keep the sequence runnable end to end: edits after `look` must use the then-current `$revision`, and `export`/`wait` calls must be satisfiable by the bench runner (it can skip mp4/gif with `--skip-video`, but the example must still make sense without them).
6. Add an entry to `bench/expectations.json`: minimum elements/looks, exports that must produce files, a `reference` (PNG name under `bench/references/`, tolerance and max differing share), meaningful `assertions` over document/results/meta (for `script` examples also set `"requires_script": true`; for deliberate failures set `expected_failures` as above, never just let a call fail), and `engine` only when the example is engine-specific (`"ts"`/`"rust"`; portable script examples leave it null), or `engines` (a list like `["rust", "ts"]`) to replay the same example once per engine under the same assertions and reference. Generate the reference with `bench/run.py examples --only <name> --update-references`, eyeball the PNG, then run `bench/run.py validate` plus `bench/run.py examples --only <name>` without update flags.
7. Prefer ordinary tools in examples. A `script` example is welcome when the script tool is the point (bulk query/edit, restyling, recovery): keep the program portable (declare helpers in the program or the drawing `library`, progress in `memory`; do not rely on TS-only persistent declarations in a shipped example), say `CRTALO_SCRIPT=1` in its `about`, and put engine-specific variants in `bench/fixtures/` (which carry their own assertions and reference images under `bench/fixtures/references/`).

### Reserved: the next example

One more skill example is planned after the API wave that adds its feature; it is not a stub to fill in early. When its API exists and is documented, add it in exactly this format (same JSON shape above, one file, registered in `src/canvas_api/skill.rs`, row in the table, expectations entry with reference + assertions, reference PNG generated and eyeballed):

| Reserved file | Will show |
|---|---|
| `component-library.json` | Placing saved/components repeatedly (stamps or the component API) and editing instances without disturbing siblings |
| `inspector-repair.json` | Reading a drawing with `get_state`, finding the defect the inspector reports, and repairing it in place |
