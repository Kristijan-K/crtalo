# Script tool: TypeScript engine (psychoscript for JS, in a sidecar)

2026-12-11, branch `feat/script-ts`. Builds on docs/next/script-tool.md (the `script` MCP tool, merged on main with
the Rust engine). This replaces the engine, not the tool: same `script` arguments and answer, same transaction.

**Superseded in part:** the shipped engine now runs on a bounded pool of TS workers (default 4,
`CRTALO_SCRIPT_WORKERS` 1-8; independent drawings in parallel, one drawing serialized), bounds
preview pictures during the run (latest six retained), reports `engine_info` on every answer,
and shares the Rust-computed `layout.*` helpers other than `row/column/grid/center` via host
forwarding. Node enforces the heap flag; Bun workers are bounded by a host RSS watchdog on
Linux. `reset` is exactly `clear: ["declarations"]` (memory and library retained), alongside
granular `clear`, `preview`/`apply_preview`, and scoped editor/live runs. Current contract:
`docs/features/engine.md` and `skills/crtalo/scripting.md`; the protocol and session design
below otherwise stands.

## 1. Why

The Rust psychoscript crate has no REPL: each program is separate, so agents re-send helpers (`library`) and keep data
in `memory`. The TypeScript psychoscript (npm `psychoscript@0.17.1`, the reference implementation) has persistent
sessions: top-level `let`, `const`, `function` and `class` from one call stay for the next, and a session saves to
bytes and restores. Verified 2026-12-11 on Bun 1.4.2: bindings persist across cells, save/restore keeps them (5 KB),
2000 host calls take 30 ms. A cell that throws keeps the bindings it changed; the host saves that checkpoint by
default, or restores the last checkpoint when `on_error: "rollback"` is selected (below).

## 2. Shape

- `script-engine/` (new, TypeScript, Bun for dev and tests): a long-lived child process of the Crtalo service that runs
  programs in per-drawing psychoscript sessions and forwards every `canvas.*` call to Crtalo over stdio.
- Crtalo (Rust) keeps everything else: the drawing, its lock, the transaction (clone, rollback), saving, limits on tool
  calls, warnings, pictures, the job folder. The tool calls are answered by the same `Progress::serve` code as now.
- The Rust engine stays as the fallback: `CRTALO_SCRIPT_ENGINE=rust`, or when no JavaScript runtime is found.

## 3. Protocol: JSON lines over the child's stdin/stdout

One JSON object per line, UTF-8, no pretty printing. stderr is for diagnostics only (Crtalo may log it).

Engine to Crtalo:

| Message | When |
|---|---|
| `{"type":"ready","engine":"psychoscript-ts","version":"0.17.1"}` | once, at start |
| `{"type":"call","run":R,"call":N,"tool":T,"args":{...}}` | a `canvas.*` call; N counts from 1 within the run. T is a drawing tool name (see TOOLS in src/canvas_api/script.rs), `get_state` (also for `canvas.state`), `element` (args `{"id":...}`) or `ids` (args `{}`) |
| `{"type":"done","run":R,"ok":true,"value":V,"logs":[...],"memory":{...},"session":B64}` | the run ended; V is the program's value as JSON (null when none); session is the saved session, base64 |
| `{"type":"done","run":R,"ok":false,"error":{"kind":K,"message":M,"location":{"line":L,"column":C},"in":"library"},"logs":[...],"memory":{...},"session":B64}` | the run failed; `location` only when known, `in` only for library failure; memory and session only when a checkpoint is available and keep was requested |

Crtalo to engine:

| Message | Meaning |
|---|---|
| `{"type":"run","run":R,"key":DRAWING_ID,"code":S,"library":S|null,"reset":bool,"keep":bool,"session":B64|null,"memory":{...},"timeout_ms":20000,"max_output_bytes":65536}` | run one program. Only one run at a time. |
| `{"type":"reply","run":R,"call":N,"ok":true,"value":V}` / `{"type":"reply","run":R,"call":N,"ok":false,"error":M}` | the answer to call N; on `ok:false` the program gets a thrown `Error(M)` (M already reads `"<tool>: ..."`) |
| `{"type":"check","check":N,"code":S}` | parse and compile S as a run would, without running it (psychoscript's `Runtime.compile`). Used before a script recipe is saved; it touches no session and no drawing. |

Engine to Crtalo, for a check: `{"type":"checked","check":N,"ok":true}` or `{"type":"checked","check":N,"ok":false,"error":D}`, where D is the diagnostic a run of S would fail with first. The worker is the one a run would use; a check takes no session, so it changes nothing that a later run sees.

## 4. Engine semantics

- **Session per drawing (`key`).** The engine caches live sessions by key, each with the SHA-256 of the bytes it last
  saved. For a run: `reset` or `library` given → a new session; else if `session` is given and its SHA-256 equals the
  cached one → reuse the live session; else if `session` is given → restore it; else → a new session.
- **Library.** When `library` is given (a new session was made), it runs first as its own cell. A failure there is a
  failed run with `"in":"library"`.
- **Code** runs as the next cell; `""` is allowed (value null). Top-level `return` gives the value; the last expression
  too (psychoscript's REPL rule).
- **Success:** save the session, base64 it, cache it with its digest, answer `done ok:true` with `session` and
  `memory`.
- **Failure:** with keep, save and return the session and memory as the program left them. With rollback, or a
  failed library or unavailable checkpoint, drop the cached session; Crtalo rolls the drawing back and restores
  the last saved checkpoint. A host timeout, interrupted pipe or invalid session also rolls back.
- **Globals:** `canvas.<tool>(args?)` for every TOOLS name (args default `{}`; drop `id` and `revision` keys);
  `canvas.state(opts?)` (= get_state), `canvas.element(id)`, `canvas.ids()`; `layout.row/column/grid/center` with the
  exact semantics and errors of the Rust engine (src/canvas_api/script.rs: row, column, grid, center); `memory.get/set/
  delete/all` over the `memory` object sent with the run (JSON values, 256 KiB cap as JSON, RangeError past it);
  `console` is psychoscript's own. Host functions are `Host.fn` (sync) and return the reply directly, so programs
  need no `await`.
- **Limits:** `timeoutMs` = `timeout_ms`, `maxOutputBytes` = `max_output_bytes`. Crtalo counts tool calls (2000).
- **Robustness:** a malformed line is ignored (stderr note); an exception inside the engine answers `done ok:false`
  with kind `Internal` and keeps the process alive.

## 5. Crtalo side

- **Engine choice:** `CRTALO_SCRIPT_ENGINE` = `ts` (default) or `rust`. With `ts`, the runtime is found in order:
  `CRTALO_SCRIPT_RUNTIME` (a path to bun or node), `bun` on PATH, `~/.bun/bin/bun`, `node` on PATH whose major
  version is at least 24, `~/.local/bin/node`. None found → the Rust engine, and the answer says `engine: "rust"`
  with a note. (The user service's PATH has `~/.local/bin` and mise shims, not `~/.bun/bin`.)
- **Bundle:** `script-engine/dist/engine.mjs` (built by `bun run build`, committed, runs on Bun ≥ 1.4 and Node ≥ 24)
  is embedded with `include_str!`, verified or written to `<data dir>/script-engine/engine-<sha256 prefix>.mjs`, and
  run as `<runtime> <file>`. A configured runtime and the local account remain trusted.
- **Process:** one child per service, started on first use, waiting up to 10 s for `ready`; restarted when it has
  exited. A run writes `run`, then answers `call` lines through `Progress` (same counting, warnings, pictures,
  failed_call as the Rust engine) until `done`. No line for `timeout_ms + 5000` ms → kill the child, failed run of
  kind `TimeoutExceeded`, rollback. Pipe writes are also watched so a child that stops reading cannot block the host.
- **Job folder:** `script-session.bin` (raw bytes) next to `script-library.js` and `script-memory.json`. Updated on
  success or a kept checkpoint; `reset` with success replaces it. A write-ahead `script-transaction.json` reconciles
  all sidecars after an interrupted save: against the checked drawing revision when the run changed an element, and
  against `script-generation` when it changed only sidecars (the revision does not move then).
- **Tool:** new optional argument `reset` (boolean). The answer adds `engine` (`"ts"` or `"rust"`) and, with ts,
  `session: true`.
- **Fallback compatibility:** the Rust engine has no persistent session; a saved Rust run invalidates the previous
  TS session so a later TS run rebuilds from the current library and memory.
