# Local drawing-quality benchmark harness (`bench/`)

A reproducible, local-only harness for measuring drawing quality and
performance. No CI is added and no model is ever called implicitly.
Full how-to: `bench/README.md`.

## Usage contract

```sh
python3 bench/run.py validate                                   # offline checks
python3 bench/run.py examples --skip-video [--only a,b]         # 18 skill examples, isolated service
python3 bench/run.py fixtures [--update-references]             # deterministic fixtures + reference PNGs
python3 bench/run.py perf [--sizes 100,500,1000,5000] [--repeat N]
      [--compare-baseline bench/baselines/perf.json --strict]
      [--update-baseline bench/baselines/perf.json]
python3 bench/run.py quality plan [--model-label X]             # skeletons, spends nothing
python3 bench/run.py quality run --confirm-spend --transport '<driver>' --model-label X
python3 bench/run.py compare OLD.json NEW.json [--strict]
python3 bench/run.py image-compare A.png B.png [--tol 8 --max-share 0.01]
```

- `--binary PATH` picks the crtalo binary (default `crtalo` on PATH);
  `--out DIR` picks the scratch root (default fresh `/tmp/opencode/crtalo-bench-*`).
- Exit codes: `0` pass, `1` check/regression failure, `2` refused run
  (selected-model run without `--confirm-spend`/`--transport`).
- Every service run is isolated: own token file, data dir, XDG dirs, port,
  project folders; a fake `opencode` shim fails the run if a model is called.

## MCP example (what a quality transport driver does)

The transport receives `{prompt, expect, service:{url, port, token_file}, folder}`
on stdin, drives the model/agent against that service, then prints one
transcript JSON (or writes `transcript.json` in its cwd):

```json
{"model": "…", "drawing_id": "<from canvas_open>",
 "usage": {"input_tokens": 0, "output_tokens": 0},
 "tool_calls": [{"tool": "canvas_open", "ok": true}, {"tool": "shapes", "ok": true}, {"tool": "look", "ok": true}],
 "exports": [{"format": "png", "path": "…"}]}
```

Ordinary MCP calls inside a driver use `$folder` only on the creating call,
e.g. `crtalo.open({title: "…", folder: "<payload folder>", mode: "diagram"})`,
then `canvas.shapes`/`canvas.draw` with the returned `id`+`revision`, `canvas.look`, `canvas.finish`, `crtalo.export`. The bench sends each of these calls as a `script` program (`canvas.<tool>(args)` or `crtalo.<fn>(args)`), so the names above are the functions its recorded calls run.
Script-tool runs start the service with `CRTALO_SCRIPT=1` set explicitly (the harness does; a default service needs no setting) and
the engine via `CRTALO_SCRIPT_ENGINE=ts|rust` (fixtures do this per fixture).

## Scorecard schema (v1, `crtalo-bench/1`)

Entries carry: completeness (labels 50% / kinds+counts 30% / process 20%),
visual proxies + human rubric (1–5 per criterion, merged and validated),
warnings, tool/script/look counts, seconds, tokens (**null unless the
transport reports usage**), export verification, corrections (edits after
first look), failed calls. Perf files carry per-size median/min build,
get_state and headless-export milliseconds plus machine/binary metadata.
`compare` flags regressions: completeness drop > 0.05, time ×1.25 (+1s),
warnings +3, human mean −0.5; perf median ×1.25 (+20ms).

## UX

No new window, menu entry, command palette item, or keyboard shortcut: this
is developer tooling invoked from the shell (`bench/run.py`). Nothing to
learn in the app; no key names are introduced.

## Limitations

- Perf baselines are machine-specific (`bench/baselines/perf.json` records
  its machine; `compare` warns on mismatch). Export timings include process
  startup — use `--repeat 3+` for export-sensitive comparisons.
- Reference PNGs are exact on the generating machine; regenerate with
  `fixtures --update-references` after intended render changes.
- Deterministic visual proxies detect blank/broken output only; aesthetic
  quality is the human rubric.
- TS-engine examples/fixtures are explicit SKIPs (counted, with reason) when neither bun nor node is on PATH; ordinary examples run with scripting off. Reference PNGs live in bench/references/ (examples, capped at 600000 bytes) and bench/fixtures/references/ (fixtures). Perf workloads are N shapes + N-1 connectors; the committed baseline records the binary by base name only.
- Selected-model runs measure whatever the user's transport drove; the
  harness neither chooses a model nor calls one itself.
