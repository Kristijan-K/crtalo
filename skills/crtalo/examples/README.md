# Examples

Each file is one complete call sequence for a finished picture, and every call is a `script` call. Copy the calls in order. The first call opens the drawing with `crtalo.open` in a service-level run (no `id`); the drawing calls that follow name the drawing and its latest revision and edit it with `canvas.<tool>(args)`; the export is a service-level run again.

## Format

```json
{
  "title": "Sleeping fox",
  "about": "What the example shows.",
  "calls": [
    {"note": "Why this call", "tool": "script", "arguments": {"code": ["return crtalo.open({", "  folder: '$folder', title: 'Fox', size: [1200, 800]", "});"]}},
    {"note": "Draw one stage and look", "tool": "script", "arguments": {"id": "$drawing", "revision": "$revision", "code": ["canvas.draw({ ... });", "canvas.look({ crop: 'page' });"]}}
  ]
}
```

- `note` is for you. Leave it out of the call.
- `tool` is always `script`. `arguments` holds the script tool's own fields: `code`, and `id` with `revision` for a drawing run, or neither for a service-level run. The `code` value is one JavaScript program, written as a string or, in these files, as a list of lines that you send joined with newlines. A resume or cancel call carries no `code`.
- A drawing run names `id` and the latest `revision`. A workspace run (see the workspace examples) names `id` and `workspace` instead: it takes no revision.
- A resume call has no program: `{"resume": "$run", "answer": {...}}` continues the paused run whose waiting answer gave `$run` (see `paused-run.json`). It names nothing else.

## Placeholders

Replace these as you go. They are not literal values. They can appear in an argument or inside a program.

| Placeholder | Replace with |
|---|---|
| `$drawing` | the `id` of the drawing: the `id` the `crtalo.open` (or `crtalo.create_drawing`) answer carries in its `value` |
| `$revision` | the `revision` of the latest answer: a drawing run's top-level `revision`, or the `value.revision` a service-level answer carries (a `crtalo.open`, a workspace commit, or a finished background job's `value.result.revision`) |
| `$job` | the job id a `crtalo.create_drawing` answers, which is the drawing's id |
| `$folder` | your working directory: an absolute path to an existing folder you own, with no hidden part. The creating program (`crtalo.open` or `crtalo.create_drawing`) passes `folder: '$folder'`, so the drawing and its exports are kept in `<folder>/.crtalo/drawings`. Never pass `$folder` to a program that continues an existing drawing: the service refuses it there |
| `$image` | the absolute path of the picture the person gave you (not in a hidden folder). In the bench replay, `screenshot-pins-callouts` declares `"image": "app-screenshot.png"` in `bench/expectations.json` and gets the committed app-window fixture; other picture examples get a generated tiny block picture |
| `$workspace` | the workspace the most recent `crtalo.workspace.begin` answered (its `value.workspace`) |
| `$workspace_1`, `$workspace_2` | the first and the second workspace the example begins, when it has two open at once |
| `$run` | the run id (`r_...`) of the most recent answer with `status` `waiting`: a paused `crtalo.ask`. Only a resume or cancel call uses it |

## The examples

The examples are grouped by what they show. The first group is the drawing work; the second the service functions (`crtalo.*`) and the checks; the third the advanced flows.

### Drawing

| File | Shows |
|---|---|
| `fox-sleeping.json` | A hand drawing of an animal in stages, with two looks, marker colour, shade, a png and a replay mp4 |
| `teapot-still-life.json` | An object: pencil construction, one group per part, a fill by group name, highlights |
| `cloud-architecture.json` | Horizontal swimlanes, a database cylinder, arrows across lanes, `layout_align` |
| `auto-layout-diagram.json` | A 29-component architecture placed by `auto_layout`: a preview that changes nothing (its answer reports what it would move), then the same flow layout applied with obstacle-routed bound connectors |
| `orders-erd.json` | Four ERD tables with field ids, cardinalities, and a `diagram` edit that keeps relationships |
| `login-sequence.json` | A sequence diagram: boxes, dashed lifelines, arrows between points |
| `login-wireframe.json` | UI kinds: navbar, card, inputs, button, text; `layout_align` in a column |
| `annotate-screenshot.json` | Annotate mode: a picture, a grid look, a circle tied to the picture, a note |
| `import-diagrams.json` | Imports: a Mermaid flowchart sized with `box`, an SQL schema and a CSV table, each at its top-left `at`; then `look` and an export |
| `inspector-repair.json` | Quality inspection and repair: a box whose label is clipped is read back, `inspect` reports the blocking `text_clipped` finding with its exact taller box as the fix, that fix is applied verbatim (`fix.tool` and its arguments), a second `inspect` proves the drawing clean, then `look`, `finish` and a PNG export |
| `sales-chart.json` | A combo bar+line chart with a right `y2` axis, `chart_edit`, mark-bound callout and pin, and a speed-driven replay |
| `feature-tour-scenes.json` | Two chapters framed with `scenes` (`hold`, `speed`, `transition`) for presentation mode (`F5`) and a captioned scene-camera replay |
| `effects-and-flows.json` | Richer connector flows (`surge` with `end_color` and `width_pulse`, `beam`, `chevrons`) paired with element effects (`orbit`, `arrival` `ripple`, `glow`, `sheen`, and a `trace`/`vortex` spiral), queried via `canvas.query({has_effect: true})` |
| `presentation-five-slides.json` | A five-slide deck with per-slide `scenes` timing and transitions, private speaker `notes`, slide `intro` configuration read back from `get_state`, a PNG still and a one-page-per-scene PDF |
| `dashboard-linked-charts.json` | An editable table with a bar chart and a line chart both linked to it by `data_from`; editing one cell moves both charts, then KPI cards and a callout arrow bound to the edited bar follow |
| `timeline-milestones.json` | Named on-track milestones with callouts bound to the diamonds, a pin on an unlabelled milestone, and an in-place `timeline_edit` promoting an event to a third milestone |
| `screenshot-pins-callouts.json` | Native annotation only on a real Crtalo app-window screenshot (the `$image` fixture): numbered `pins` bound to the picture and `callouts` on fractions of its box |
| `component-library.json` | A reusable Button master (token and named style, label parameter, auto ports), two linked instances, a manual override kept through update, an arrow bound to a port, a library export and import, and a token change the instances follow. Runs unchanged on both engines |
| `script-restyle-existing.json` | An existing grey architecture restyled by layer in one program: `canvas.query` reads the layers, `canvas.revise` restyles them, and a `get_state` read checks the result |
| `large-document-bulk-edit.json` | A 384-task board over the 120000-byte `get_state` page budget: a bounded `get_state` query page (`page.total`, `next_offset`) beside a program whose `canvas.query` returns every Pending match for a chunked bulk restyle |
| `stamp-colours.json` | Three parts saved as a stamp with a named palette (`crtalo.stamp_add`, a service-level run), placed twice with `canvas.place` (the second copy with `colors`), one copy's Accent part recoloured with `canvas.revise` `recolor`, the stamp listed with `crtalo.stamps`, and a PNG export |

### Service functions, checks and recovery

| File | Shows |
|---|---|
| `checkout-plan.json` | One `crtalo.create_drawing` call, then `crtalo.wait`, `crtalo.job` and `crtalo.open` on the job, and a PNG export |
| `script-rollback-recovery.json` | Recovery walkthrough: a program-level `library` helper and `memory`, a kept-checkpoint failure (EXPECTED FAILURE: run only the rest from the new revision), and an `on_error: "rollback"` attempt undone whole (EXPECTED FAILURE) |

### Advanced flows

| File | Shows |
|---|---|
| `workspace-commit.json` | A workspace over the top band of a page: a three-step flow built in it, a saved checklist, `crtalo.workspace.status`, and one commit as one revision |
| `two-workspaces.json` | Two locked workspaces on the left and right halves of one drawing, each built and committed; the second commit is rebased over the first. A third begin that overlaps is refused by name (EXPECTED FAILURE) |
| `savepoint-search.json` | Try four layouts for a row of steps: each from the same `canvas.savepoint()`, scored with `canvas.score`, the best kept and redrawn |
| `auto-repair-loop.json` | A bounded repair loop: inspect, savepoint, `canvas.applyFixes`, score; a worse pass is undone and the loop stops, an unchanged score stops it too |
| `checklist-finish.json` | A checklist saved with `canvas.spec.set`: the first `canvas.finish` refuses (`spec_failed`), the title is corrected, and the second finish marks the drawing finished |
| `handoff-decision.json` | `canvas.handoff` when the script cannot decide: the run ends `needs_decision` with the question and the crops, and a follow-up call carries the model's choice as data |
| `background-loop-job.json` | A sixty-card loop started with `crtalo.jobs.script`, polled with `crtalo.wait` until its result is in, and the revision the job left, which the next calls use |
| `paused-run.json` | A drawing run that calls `await crtalo.ask`: the answer is `waiting` with `$run`, nothing is saved, then `script {resume, answer}` continues the same program at the await, the answer steers the branch, and the run is saved as one revision. Both engines pause the same way: the bench replays it on each. |

## Running them locally (repeatably)

`bench/run.py examples` (see `bench/README.md`) replays these files against a real, isolated headless service on the default, script-only surface, once per engine (`engines` in `bench/expectations.json`: every script example lists `rust` and `ts`): it supplies `$drawing`, `$revision`, `$job`, `$workspace`, `$image` and `$folder` (a fresh project folder per example under a scratch root), then checks `bench/expectations.json` (calls succeed, the declared failures fail with their text, assertions over the answers, element counts, labels, and the reference picture). It never uses your running service, your token, or a model. Video exports are rendered unless `--skip-video` is given.

Every example also ships a rendered reference PNG in `bench/references/<name>.png` (a compact thumbnail: each example caps its PNG export width so the file stays under 600000 bytes). `bench/run.py validate` fails when one is missing or oversized. After an intended render change, review the new picture, then regenerate with `python3 bench/run.py examples --update-references` (add `--only <name>` for one example).

Deliberate failures are declared, not hidden: `expected_failures` in `bench/expectations.json` lists the call index and a substring the failure must carry (for example `kept`, `rolled_back` or `holds`). A declared failure that succeeds, or an undeclared failure, fails the run.

The Rust test `every_shipped_example_replays_through_the_script_only_service_on_each_engine` (in `src/canvas_api/example_replay_tests.rs`) replays the same files through the service's own entry point on both engines, with the same placeholders and declared failures. `every_example_program_parses_on_each_engine` parses every program on both engines. Pictures are not rendered there (a test binary cannot render), which the bench covers.

## Adding an example

New examples are added after the API they show exists and is documented in `scripting.md`. One file per example, in this folder:

1. JSON with exactly `title`, `about` and `calls`; every call has `tool` set to `script` and `arguments` holding only script-tool fields (`code`, `id`, `revision`, `workspace`, `background`, `max_seconds`, `timeout_ms`, `on_error`, `library`, `clear`, `reset`, `preview`, `recipe`, `params`, `cancel`; or `resume` with `answer` and no code). `cargo test` (`every_example_is_a_script_only_call_sequence`) rejects anything else.
2. The creating program passes `folder: '$folder'`. No other call does.
3. Every placeholder is one of the table above. Do not invent new ones; if a value must come from an earlier answer, say so in the `note`.
4. Register the file in `FILES` in `src/canvas_api/skill.rs` (the skill tests fail while a file on disk is unlisted, and `SKILL.md` must point to every reference file but not to individual examples). Add a row to the table above.
5. Keep the sequence runnable end to end: a drawing run after a look or a finish uses the then-current `$revision`, and a wait or an export must make sense without a video (the bench can skip videos with `--skip-video`).
6. Add an entry to `bench/expectations.json`: `requires_script: true`, `engines: ["rust", "ts"]`, minimum elements and looks, the exports that must produce files, a `reference` (a PNG under `bench/references/`), `assertions` over `results[i].result.value` (the program's return value), and `expected_failures` for any call that must fail. Generate the reference with `bench/run.py examples --update-references --only <name>`, look at the PNG, then run `bench/run.py validate` and `bench/run.py examples --only <name>` without update flags.
7. A program returns what the assertions check (`return { ... }` at its end). A `canvas.look` answers its picture in the call's content; it does not return one.
