# Crtalo drawing-quality benchmark harness (local only)

Reproducible, offline-first measurement of drawing quality and performance.
No CI, no network, and **no model calls unless you explicitly opt in**
(`quality run --confirm-spend` with your own transport command). Everything
runs against an isolated headless service (own token, data dir, XDG folders,
ports and project folders under a scratch root) — never your installed
service, token, or drawings. A fake `opencode` shim is put first on PATH
for every run: if anything tried to call a model, the run is marked failed.

## Quick start

```sh
# Offline checks (no service): prompts, examples are script-only and carry $folder, fixtures valid
python3 bench/run.py validate
python3 -m unittest discover -s bench -p 'test_*.py'

# Replay the 30 shipped skill examples on a real isolated service, on both script engines (`paused-run` included)
# (every call is a script call on the default, script-only surface; see skills/crtalo/examples/README.md)
python3 bench/run.py examples --skip-video            # add --only fox-sleeping,login-sequence
python3 bench/run.py examples --update-references --only sales-chart   # regenerate one reference PNG

# Deterministic fixtures (ordinary tools + script tool on both engines),
# with reference-PNG comparison
python3 bench/run.py fixtures
python3 bench/run.py fixtures --update-references      # regenerate references after an intended render change

# Workload/perf baselines: N shapes + N-1 connectors at N = 100 / 500 / 1000 / 5000
python3 bench/run.py perf --repeat 2
python3 bench/run.py perf --sizes 100,500 --compare-baseline bench/baselines/perf.json --strict
python3 bench/run.py perf --update-baseline bench/baselines/perf.json   # regenerate (machine-specific)

# Selected-model quality runs: plan first (spends nothing)
python3 bench/run.py quality plan --model-label "<your model>"
python3 bench/run.py quality run --confirm-spend --transport '<driver command>' --model-label "<your model>"

# Regressions between two scorecards or two perf files
python3 bench/run.py compare old.json new.json --strict
python3 bench/run.py image-compare a.png b.png --tol 8 --max-share 0.01
```

`--binary` selects the crtalo binary (default: `crtalo` on PATH, else
`./target/debug/crtalo`). `--out DIR` chooses the scratch root; by default a
fresh `/tmp/opencode/crtalo-bench-*` folder is used and summarised in the
output. Exit codes: 0 pass, 1 check/regression failure, 2 refused opt-in run.

## Pieces

| Path | What |
|---|---|
| `run.py` | CLI (subcommands above) |
| `crtalo_bench/service.py` | Isolated service lifecycle, MCP client, placeholder substitution, call-sequence runner, model-call shim |
| `crtalo_bench/runner.py` | Example replay + expectations, fixture replay + assertions + reference compare |
| `crtalo_bench/assertions.py` | JSON assertion mini-language over `{document, results, meta}` |
| `crtalo_bench/images.py` | Pure-stdlib PNG decode/compare, tiny fixture picture, ink/colour stats |
| `crtalo_bench/scorecard.py` | Completeness scoring, human rubric merge, visual proxies, regression comparison |
| `crtalo_bench/perf.py` | N shapes + N-1 connectors workloads (N=100/500/1000/5000), build/read/render timings, baselines (binary recorded by base name only) |
| `crtalo_bench/quality.py` | Prompt catalogue handling, opt-in transport runs, transcript scoring |
| `prompts.json` | Fixed representative prompts (10) with deterministic expectations + human rubrics |
| `expectations.json` | Per-example invariants for the 30 skill examples (each runs once per engine its `engines` lists, which for the script examples is both `rust` and `ts`): counts, labels, assertions, expected failures, engine, reference |
| `references/*.png` | Compact rendered reference PNG for every skill example (regenerate with `examples --update-references`) |
| `fixtures/*.json` + `fixtures/references/*.png` | Offline deterministic scenarios (ordinary diagram/hand/chart; script on TS and Rust engines) |
| `fixtures/app-screenshot.png` + `fixtures/stage-app-screenshot.py` | Real Crtalo app-window PNG staged offscreen from a scratch drawing (isolated service + `--snap`, no user files); supplied as `$image` to examples declaring `image` in expectations. Re-stage after UI changes and re-measure the screenshot example's fractions |
| `baselines/perf.json` | Perf baseline generated on one machine (see its `note`) |

## Scorecards

`quality plan` writes skeleton entries; `quality run` writes scored entries.
Each entry: `completeness` (0–1: requested labels 50%, kinds/counts 30%,
process — tools/looks/export — 20%), `visual` (deterministic PNG proxies +
a per-prompt human rubric scored 1–5 by a person; `human_mean` when filled),
`warnings`/`warning_count`, `tools`/`tool_counts`, `scripts`, `looks`,
`seconds`, `tokens` (**null when the transport reports none — never
invented**), `export`, `corrections` (edit calls after the first look;
a documented heuristic), `failed_calls`.

Fill a rubric by editing the `human_rubric` scores in a copy of the
scorecard (or pass scores through `scorecard.merge_rubric` in Python);
scores outside 1–5 are rejected.

## Model transport contract (`quality run`)

Your command receives one JSON object on stdin:
`{prompt_id, category, prompt, mode, size, expect, assets, service:{url, port, token_file}, folder}`.
It runs your chosen model/agent against that isolated service (ordinary MCP
or script tool), then reports one JSON transcript — as `transcript.json`
in its working directory or as JSON on stdout:

```json
{"model": "…", "drawing_id": "…", "document_path": "…" (optional),
 "usage": {"input_tokens": 0, "output_tokens": 0} or null,
 "tool_calls": [{"tool": "canvas_open", "ok": true, "warnings": []}],
 "exports": [{"format": "png", "path": "…"}], "notes": "…"}
```

The harness then re-reads the document, verifies exports (exporting a PNG
itself only if the transport did not), and scores deterministically.
A worked fake (non-model) transport is just any script that drives the
service the same way and prints a transcript.

## Examples and fixtures: expectations, engines, expected failures

An expectations entry (or a fixture) may carry `assertions` (the mini
language over document/results/meta/exports), `expected_failures`
(`[{index, contains}]`: that call must fail and its failure must contain
the substring; undeclared failures fail, declared non-failures fail),
`engine` (`ts`/`rust` to force a script engine; a `ts` item with no
bun/node runtime is an explicit SKIP with a reason, counted in the
summary), `image` (a plain .png file name under `bench/fixtures/` staged as the run's `$image`; absent = the generated tiny block picture) and `reference` (`{png, pixel_tolerance, max_differing_share}`;
examples resolve under `bench/references/`, fixtures under
`bench/fixtures/references/`). Every example declares a reference;
`validate` fails on a missing or >600000-byte reference PNG, and
`examples`/`fixtures` compare renders unless `--skip-reference` is given
(recorded as skipped, never silent). The shipped examples are script-only:
every call is a `script` call, so the isolated service runs on the default
surface (only `script` listed), with `CRTALO_SCRIPT=1` set by the harness. Their assertions read
the script answers (`results[i].result.value...`, `results[i].result.status`
for a needs_decision handoff, `results[i].error` for a declared failure), and
`meta.script_looks` counts the pictures `canvas.look` returned. `code` may be
written as a list of lines (joined with newlines before sending). Placeholders
the replay fills: `$folder`, `$image`, `$drawing`, `$job`, `$revision` (in
arguments, or as a whole value), and `$workspace` / `$workspace_N` (the
workspace the Nth `crtalo.workspace.begin` answered). A service-level answer
hands on its drawing id, revision and workspace (and a finished background
job's revision). Video exports, and the waits on them, are skipped under
`--skip-video`. The fixtures, `perf` and `quality` send their calls as `script` programs too: `Service.tool` in `crtalo_bench/service.py` maps a direct-style call to `canvas.<tool>(args)` or `crtalo.<fn>(args)`, so every run goes through the one tool the server lists.

## Fixture format

Same call format as `skills/crtalo/examples/*.json` (title/about/calls,
`$folder` on the creating call), plus: `engine` (`null`/`ts`/`rust`),
`assertions` (path/op/value over document/results/meta), and `reference`
(`{png, pixel_tolerance, max_differing_share}`). New *examples* belong in
`skills/crtalo/examples/` (see its README); fixtures belong here.

## Limitations

- Perf numbers are machine- and binary-specific; `compare` warns when the
  recorded machine differs. `export_ms` includes process startup.
- Reference PNGs are exact on the generating machine; tolerances absorb
  small font/renderer variation, not a different machine's fonts. Regenerate
  with `--update-references` after intended render changes and review the diff.
- Visual proxies (ink coverage, colour variety) detect blank/broken renders;
  they do not judge quality — that is the human rubric's job.
- `corrections` is a heuristic over the transcript tool sequence.
- TS-engine examples/fixtures are reported as explicit SKIPs (counted in
  the summary, with the reason) when neither bun nor node is on PATH;
  they are never silently passed. The examples run with scripting on
  on the default surface (the harness sets CRTALO_SCRIPT=1; a default service is on without it); the fixtures run the full
  direct-tool surface.
