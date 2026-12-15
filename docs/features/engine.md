# Script engines: reliability, budgets, pool and clear

The `script` tool runs a program on one of two engines against one drawing. This note is the
contract for what an answer reports, what bounds a run, how TypeScript workers are pooled, and
what the granular clear does. See `skills/crtalo/scripting.md` for how to write programs and
`docs/next/script-tool.md` / `docs/next/script-ts-engine.md` for the original designs.

## Engines and versions

- **Rust** (`engine: "rust"`): the `psychoscript` crate (0.7.0) on a worker thread. No
  declarations persist between calls; `library` and `memory` still do. Selected with
  `CRTALO_SCRIPT_ENGINE=rust`, or automatically when no JavaScript runtime is found (the answer
  then carries a `note`).
- **TypeScript** (`engine: "ts"`): a Bun (>= 1.4) or Node (>= 24) child process running the
  committed `script-engine/dist/engine.mjs` bundle (`psychoscript` 0.17.1). Top-level
  declarations persist per drawing in a saved session.
- Every answer carries the script API version (`engine_info.api`, currently **2**) and the
  engine's own version (`engine_info.version`). API v2 adds failure warnings, `engine_info`,
  and the `clear` argument over v1.

## The answer

`engine_info` is present on success and failure:

| Field | Meaning |
|---|---|
| `name`, `version`, `api` | Engine name, engine version, script API version |
| `duration_ms` | Wall-clock run time, excluding queue wait |
| `queue_ms` | Time waiting for the drawing's key lock plus a pool worker (TS; 0 for Rust) |
| `calls`, `caught_errors` | Tool calls made; tool errors the program caught |
| `pictures`, `pictures_dropped` | Previews retained; previews dropped by the bound below |
| `session_bytes` | Saved session size this answer reports (unchanged saved session after a rollback); `null` when none |
| `memory_bytes` | Saved memory size as JSON, on the same basis |
| `pid`, `peak_rss_bytes` | TS worker pid and its highest observed RSS; `null` for Rust / where unmeasured |
| `budgets` | Every bound below, as numbers (`rss_bytes` and `workers` are 0 where they do not apply) |

Failures also carry `warnings` (previously dropped). Each warning is tagged `when`:
`"current"` when it still describes the saved drawing (a successful run, or a failure kept by
`on_error: "keep"`), `"historical"` when the run rolled back and the warning describes an
attempt that is no longer on the canvas. Tool errors the program caught and carried on past
are listed in `caught_errors` (latest 50 retained, total in `engine_info.caught_errors`),
distinct from `failed_call`, the error that ended the run uncaught.

## Bounds

| Bound | Value | Enforced by |
|---|---|---|
| Program length | 200,000 chars (`code`), 100,000 (`library`) | Host, before anything runs |
| Run time | 20 s by default (`MAX_TIMEOUT_MS`); a call may ask for `timeout_ms` up to 120 s; a background job (`background: true`) up to `max_seconds`, 300 s | psychoscript (both engines), counting host call time too; host silence watchdog stops a TS worker that goes silent past its run's own limit plus 5 s grace |
| Tool calls | 2,000 | Host (`Progress`) |
| Output (result + logs) | 64 KiB | psychoscript `maxOutputBytes` (both engines) |
| Heap | 128 MiB | Rust: psychoscript `max_heap_bytes`. TS: see below |
| Worker RSS | 512 MiB (`CRTALO_SCRIPT_MAX_RSS_MB`, 64-4096) | Host watchdog (Linux `/proc`); see below |
| Memory JSON | 256 KiB | Both engines' `memory` global |
| Saved session | 64 MiB | TS engine refuses the save (`SessionTooLarge`); host re-checks before saving |
| Retained sessions (in one worker) | 32 sessions / 256 MiB total | TS engine, oldest evicted; a forgotten session is restored from the bytes the host sends next run |
| One engine line | 96 MiB | Host reader; an over-long line fails the run as a stopped engine |
| Preview images | Latest 6 retained at any moment | Host (`Progress`), counted in `pictures_dropped` |

### The TypeScript heap, honestly

The JavaScript psychoscript limits are time and output only; there is no heap budget to pass
it. What bounds a TS worker's memory in practice:

- **Node**: the host starts it with `--max-old-space-size=<heap MiB>`
  (`CRTALO_SCRIPT_HEAP_MB`, default 128), which V8 enforces. A program that exhausts it kills
  the worker process; the host reports a stopped engine and the next run starts a fresh one.
- **Bun**: Bun accepts `--max-old-space-size` but ignores it (JavaScriptCore has no such flag;
  verified: an allocating program runs past the flag under Bun and aborts under Node). The
  hard bound on Bun is the host RSS watchdog: the host polls the worker's `/proc/<pid>/status`
  VmRSS every 100 ms during a run and, past the cap, stops the worker, fails the run as
  `MemoryExceeded` (no checkpoint, so it rolls back), and starts fresh next run.
- On non-Linux hosts there is no `/proc` RSS to poll; Node's flag and the protocol budgets
  (output, memory, session, line length) still apply, and `peak_rss_bytes` reports `null`.

## The worker pool

TypeScript runs on a bounded pool of worker processes (`CRTALO_SCRIPT_WORKERS`, default 4,
range 1-8), started lazily. Independent drawings run in parallel on different workers; runs
for one drawing serialize on a per-key lock (its session must not race itself), on top of the
per-document file lock every headless call takes. A worker that times out, crashes, exceeds
its RSS cap, or was started with a different runtime/bundle is stopped, killed and reaped
before its slot is reused; dropping a worker process always kills and reaps it, so no worker
outlives its slot. Queue wait (key lock + worker wait) is reported as `queue_ms`.

At the service layer, `script_call` (headless/script_tx.rs) never takes a global canvas
lock: the drawing's own lock plus the per-document file lock (taken by every mutating
call on that drawing) serialize one drawing against its other calls, while scripts on
other drawings proceed in parallel. A drawing open in a window delegates to the
window's scoped runner instead (docs/features/scoped.md); previews of it are refused.

## Revisions

Revision advances **per accepted mutating inner call**, not per program (headless draft: each applied change increments the revision). A program with one batched `canvas.shapes` call advances by one however many shapes it carried; sixty one-shape calls advance by sixty; read-only calls (`look`, `get_state`, `canvas.query/element/ids`) and pure `layout.*` helpers advance by zero. Inner calls take no `id`/`revision` of their own - the host strips them. Two further rules complete the contract:

- **Sidecar-only runs keep the revision**: a run that changes no element keeps it even when its saved checkpoint (library, memory, TS session or checklist) changes. Those sidecars are saved through their own generation (`script-generation`, the commit point of their journal), so an interrupted save settles to one checkpoint on the next open. Every TypeScript run re-saves its session, so a read never makes another agent's revision stale.
- **Metadata changes behave the same outside scripts**: reopening with a new page `size`, `paper` or `mode` requires the current revision and commits as one new revision (see storage.md); a no-op reopen does not bump.

A rolled-back run leaves the revision unchanged; a kept run reports the advanced revision and only the remaining work should be resent. Per-call tool caps still apply inside a program (for example `shapes` at most 200 items per call), so large batches chunk - each chunk is its own inner call and its own revision increment.

## Granular clear

`clear: ["memory", "library", "declarations"]` (any subset, duplicates ignored) clears those
saved pieces **as part of the run's transaction**:

- `memory`: the run starts with empty memory; what it sets is saved instead.
- `library`: the run starts with no library (and a fresh session); the saved library becomes
  empty. Conflicts with a non-empty `library` argument.
- `declarations`: the run starts a fresh session, as `reset: true` does (a saved library, if
  any, runs again).

Clears are saved only with the run's checkpoint: a successful run, a kept partial failure, or
a crash between the drawing commit and the sidecar write (the existing journal picks the
before/after checkpoint by revision, where "before" is the pre-clear state; a run that changed no element picks it by the sidecar generation). A rolled-back
run clears nothing. The answer echoes `clear` and `clear_persisted` (true exactly when the
checkpoint was saved). With only `clear` and no `code`, the call runs an empty program and
persists the clears by itself.

`reset: true` remains exactly "clear declarations": it drops the top-level declarations,
reruns a saved library, and keeps memory unless `clear` also names it. `library: ""` remains
an alias for clearing the library.

## Errors

Kinds a caller can rely on: `SourceTooLong`, `TimeoutExceeded` (engine silent too long, or
psychoscript's own timeout), `MemoryExceeded` (RSS watchdog), `SessionTooLarge` (session save
over the cap), `SnapshotError`/`Internal` (engine faults, including a worker that stopped),
and the program's own execution kinds. A failure with no consistent checkpoint rolls back
(`rolled_back: true`, revision unchanged); a kept failure saves drawing, memory and session
together or not at all.

## Environment

| Variable | Default | Meaning |
|---|---|---|
| `CRTALO_SCRIPT` | on | Scripting is on unless set to an off value (`0`, `false`, `off` or `no`); with an off value the `script` tool still lists and every call fails |
| `CRTALO_SCRIPT_ENGINE` | `ts` when a runtime exists | `rust` forces the Rust engine |
| `CRTALO_SCRIPT_RUNTIME` | discovered | Path to a Bun/Node binary |
| `CRTALO_SCRIPT_WORKERS` | 4 (1-8) | TS worker pool bound |
| `CRTALO_SCRIPT_HEAP_MB` | 128 (16-1024) | `--max-old-space-size` for workers (Node only in effect) |
| `CRTALO_SCRIPT_MAX_RSS_MB` | 512 (64-4096) | Host RSS watchdog cap per worker |

## Tests

- Rust unit tests in `script.rs` (picture bound, warnings current/historical, caught errors,
  granular clear, sizes/versions) and `script_ts.rs` (real bundle, pool parallelism,
  same-key serialization, crash recovery, hang recovery, protocol rules).
- Service-level tests in `headless/tests.rs` (script_call lives in
  `headless/script_tx.rs`): scripts on two drawings rendezvous in parallel
  through a fake engine; clears persist only with their checkpoint; a crashing runtime fails
  cleanly and the next script recovers; a live drawing's script delegates to its window
  while preview:true and crtalo.preview.apply stay headless-only.
- TS tests in `script-engine/test/` (`bun test`): protocol, sessions (including the session
  budget), memory, layout, loop. Rebuild the committed bundle with `bun run build` after
  changing `script-engine/src/`.
- Layout helpers and query/preview integration: `script_layout.rs` tests (both engines,
  including `canvas.auto_layout`), `query.rs` paging/bulk-edit tests, and
  `headless/preview_tests.rs` (preview saves nothing, apply commits exactly it, stale
  tokens refused, clear-carrying previews).
- Guardrails for the shipped text: the schema-size caps in `schema.rs`
  (`each_server_lists_its_tools_compactly`, run with scripting on and off) bound every
  tool description including `script`, and `skill.rs` tests schema-check the JSON
  examples in `skills/crtalo/examples/` against the tool schemas. JS snippets in the
  markdown guides are not covered by those tests - verify them against a real binary
  on both engines before publishing a change.
