# Shipped examples and their reference testing

Every `skills/crtalo/examples/*.json` file is a complete, runnable MCP
call sequence for a finished picture (21 today). This page is the usage
contract for replaying them, regenerating their reference renders, and
adding the next ones. The format itself lives in
`skills/crtalo/examples/README.md`; how the harness scores runs is in
`docs/features/bench.md` and `bench/README.md`.

## Running the examples

```sh
python3 bench/run.py validate
python3 bench/run.py examples --skip-video [--only a,b]
python3 bench/run.py examples --binary ./target/debug/crtalo --skip-video --only sales-chart
python3 -m unittest discover -s bench -p 'test_*.py'
```

- Exit `0` pass, `1` failure. A TS-engine item with no bun/node on PATH is
  printed as `SKIP <name>: <reason>` and counted in the summary line
  (`N passed, M skipped, T total`) — never a silent pass. Any other
  skipped reference comparison (`--skip-reference`) is likewise recorded
  per example in the summary JSON.
- Each run uses a fresh isolated service (own token, data dir, ports and
  project folders under a scratch root), a fake `opencode` shim that
  fails the run if a model is called, and a `$image` picture staged into the scratch root: the PNG the example declares as `image` in `bench/expectations.json` (a plain file name under `bench/fixtures/`), else a generated tiny block picture. `screenshot-pins-callouts` declares `app-screenshot.png`, a real Crtalo app window staged offscreen from a scratch drawing (see `bench/fixtures/stage-app-screenshot.py`: no user files, accounts or windows). For a screenshot of your own, replace `$image` with its absolute path and re-measure the example's fractions and pin centres from the grid look.
- Ordinary examples run with the script tool explicitly off (`CRTALO_SCRIPT=0`), so their checks do not depend on it. Examples whose calls use the `script` tool run their isolated service with `CRTALO_SCRIPT=1` set explicitly; the run fails if the tool is not listed. A default service needs no setting, because scripting is on unless `CRTALO_SCRIPT` holds an off value. To replay a script example by hand, start a service with scripting on (engine via `CRTALO_SCRIPT_ENGINE=ts|rust`; unset picks TS when a bun/node runtime exists, else Rust).

## Expectations, assertions, expected failures, engines

`bench/expectations.json` carries one entry per example:

| Field | Meaning |
|---|---|
| `min_elements`, `min_looks`, `must_finish`, `must_export`, `labels_present`, `kinds_present` | Generic invariants (unchanged from before) |
| `assertions` | Mini-language checks over `{document, results, meta, exports}` (`path`/`op`/`value`); `meta` includes `document_bytes`, `script_engines`, `tool_counts`, `failed_calls` |
| `expected_failures` | `[{index, contains}]`: that call MUST fail and its failure must contain the substring (for example a script `kept` checkpoint or a `rolled_back` attempt). The runner takes the new revision from a kept failure so later calls continue in sequence. Undeclared failures fail the run; a declared failure that succeeds also fails it |
| `engine` | `"ts"`/`"rust"` forces a script engine; portable script examples leave it null and are checked through `meta.script_engines` if needed |
| `requires_script` | Set on script examples; the runner verifies the service listed the `script` tool |
| `image` | Plain .png file name under `bench/fixtures/` supplied as `$image` (copied into the scratch run root); absent means the generated tiny block picture. Validated as a plain PNG file name that exists and is a PNG |
| `reference` | `{png, pixel_tolerance, max_differing_share}` under `bench/references/` |

Fixtures in `bench/fixtures/` use the same fields plus their own
`assertions`/`reference` under `bench/fixtures/references/`.

## Reference renders

`bench/references/<example>.png` holds one compact render per example
(all 21). Examples cap their PNG export with `width` so each reference
stays under 600000 bytes; `validate` enforces that cap and fails on a
missing or non-PNG reference.

```sh
python3 bench/run.py examples --only sales-chart --update-references
python3 bench/run.py fixtures --only script-recovery-rust --update-references
python3 bench/run.py image-compare bench/references/sales-chart.png <candidate.png>
```

Regenerate only after eyeballing the diff: references absorb small
font/renderer variation through their tolerance, not a changed picture.

## The seven examples added with reference testing

| File | Shows |
|---|---|
| `presentation-five-slides.json` | Five differently designed slides, scene timing/transitions/notes, slide intros (`slides.intro`), per-scene looks, PNG + one-page-per-scene PDF |
| `dashboard-linked-charts.json` | Table linked by `data_from` to a bar and a line chart (no bar value labels); `edit_content` moves both; KPI cards corrected; callout arrow bound to the edited bar data point and to a note box in the clear band under the KPI cards |
| `timeline-milestones.json` | Milestone callouts bound to timeline diamonds; a pin with its note on an unlabelled milestone (no label covered); `timeline_edit` promotes an event to a meaningful third milestone in place |
| `screenshot-pins-callouts.json` | Native `pins` and `callouts` on a real app-window screenshot fixture (no hand-drawn note boxes); fractions measured from the fixture, re-measured from the grid look for your own screenshot |
| `script-restyle-existing.json` | Existing fully-connected drawing (queue -> worker -> cache) restyled by layer via portable `canvas.query` + `canvas.revise`, queue layer included |
| `large-document-bulk-edit.json` | Document over the 120000-byte page budget: `get_state` paging (`page.total`/`next_offset`) and a script bulk edit proving every Pending match was reached |
| `script-rollback-recovery.json` | Portable recovery: `library` + `memory`, kept-checkpoint failure then recovery, `on_error: "rollback"` undone whole (both declared in `expected_failures`) |

Engine-specific recovery variants are fixtures, not shipped examples:
`bench/fixtures/script-recovery-ts.json` (persistent top-level
declarations, TS) and `bench/fixtures/script-recovery-rust.json`
(library+memory, Rust, with a rollback).

## Adding the next examples

`auto-layout-diagram.json`, `component-library.json` and
`inspector-repair.json` have shipped with the API wave they were reserved
for. `component-library.json` exercises the `components` tool (master,
token and style, per-instance label parameter and override, a port-bound
arrow, and a library export/import round trip); both script engines
support `canvas.components` for the script form of such a sequence, and
which engine a script example runs on is whatever
`bench/expectations.json` selects. For a new example, follow
`skills/crtalo/examples/README.md`: `{title, about, calls}` only,
`"folder": "$folder"` on the creating call alone, register in
`src/canvas_api/skill.rs` `FILES`, a row in the examples table, an
expectations entry with reference + assertions, and a generated,
eyeballed `bench/references/<name>.png`.

## Limitations

- Reference PNGs compare exactly on the generating machine; tolerances
  absorb font variation, not a different renderer.
- `cargo test` schema-checks and in-process-runs every example (script
  programs run on the Rust engine there, declarations via `library`);
  engine-specific behaviour (TS persistence) is proven by the bench
  fixtures on a real service, not by unit tests.
- Perf baselines are machine-specific; see `docs/features/bench.md`.
