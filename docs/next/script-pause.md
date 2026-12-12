# Script pause, preview and REPL: investigation

**Historical investigation, not the current contract.** The TS engine now has persistent per-drawing sessions and checkpoint-on-error; see [the scripting guide](../../skills/crtalo/scripting.md). The proposed in-program pause/resume API below was not shipped. (The useful part of the preview idea shipped differently: `preview: true` dry-runs with a one-shot token applied by `apply_preview`, headless only - see `docs/features/preview.md`.)

2026-12-11, branch `feat/script-tool`. What psychoscript 0.7 (Rust) can do for three wishes: a REPL across script
calls, a preview of a run in progress, and a run that pauses so the agent can look, change something and continue the
same program.

## 1. What was tested

A scratch program against `psychoscript = 0.7.0` (no default features), outside Crtalo:

| Test | Result |
|---|---|
| A program loops over stages, calls a sync host `draw`, and at one stage `await pause({stage, drawn})`; `pause` is an async, idempotent host function that never resolves on the first run. From another thread `program.suspender().suspend(None)` | Suspended at the await after 1 `draw`; snapshot **2071 bytes**; suspend took **4 to 18 ms** |
| `to_bytes` / `from_bytes`, then `Runtime::resume` in a **fresh runtime** whose `pause` returns `{note: "..."}` | The program continued from the await: `pause` returned the reply, the 2 remaining `draw` calls ran, the first was **not** repeated |
| Same snapshot resumed with `{skip: true}` | The program took the other branch and ended early: the reply steers the rest of the run |
| `Runtime::session`: top level returns an object of functions; `Session::call` twice; `Session::save` then `Runtime::restore_session` | State in the top level's closures persists across calls and across save/restore (snapshot 1.7 KB) |
| `Session::eval_module` cells: a function or `var` in cell 1, read in cell 2; cell 3 reads the top level's `shared` | **Not shared.** Each cell is its own scope (`typeof brick` is `undefined` in the next cell); a top-level binding is unknown in a cell; `export` is refused ("Exports aren't available") |

The TypeScript reference has an experimental cell session (`runtime.experimental.session`, persistent top-level `let`,
`const`, `function`) and a `globalObject` option; the Rust engine has neither yet (`Runtime::global_object` panics).

OpenCode's own Code Mode (current build) runs long scripts as background jobs with a recovery record per job and ships
psychoscript's suspend machinery; no REPL tool was found in that build.

## 2. Pause and continue: feasible now

```js
canvas.draw({ stage: "contour", strokes: [...] })
const reply = await canvas.pause({ note: "contour done", look: { crop: "drawing" } })
if (reply.arm) canvas.revise({ scale: [{ ids: ["arm"], by: reply.arm }] })
canvas.draw({ stage: "detail", strokes: [...] })
```

- `canvas.pause(opts)`: an async, idempotent host function. On the first run it never resolves; the host notices the
  pending pause, calls `suspend`, and gets the snapshot. Every other `canvas.*` stays synchronous (a suspend is refused
  only while a synchronous call is in progress, which a pause never is).
- **Checkpoint at the pause.** The draft is committed as a normal revision (one save, the same path as `script`), so
  the drawing on disk, `look`, the normal tools and an open window all show the run so far: this is the **preview**.
  The snapshot bytes go to the job folder (`paused-<run>.bin`, a few KB) with the run id and the revision.
- The `script` answer is `{status: "paused", run, revision, value: <what pause was given>, logs, warnings}` plus the
  pictures of `opts.look`.
- **Continue:** `script {id, revision, resume: run, reply}`. The service loads the draft at the current revision,
  restores the run, and `pause` returns `reply` (any JSON). The agent may have changed the drawing in between with
  normal tools or another script; the resumed program sees the current drawing through `canvas.state()`.
- **Rollback** after a resume goes back to the pause's checkpoint, not to the start: each segment is its own
  transaction.
- **Steering instead of editing code.** A snapshot cannot take new source (resume checks the source compiles the
  same), so "modify and continue" means: the reply carries data the program acts on (parameters, flags, ids to fix),
  and/or the agent edits the drawing directly before continuing. A program written as a loop over replies
  (`while (!(r = await canvas.pause(...)).done) helpers[r.op](...r.args)`) turns the paused run into a REPL over its
  own helper functions.
- **Limits:** `timeout_ms` counts active time summed across resumes (waiting is free), so a paused run keeps its
  20 s compute budget in total. Snapshots are pinned to the psychoscript build: a Crtalo update invalidates paused
  runs (answer "the paused run is from an older build; run the script again"). Paused runs expire (e.g. 24 h) and
  `script {cancel: run}` drops one.
- **Cost:** about 150 lines in `script.rs` (run as a `Program` with a `Suspender` instead of `execute`, the pause host
  function, resume path), 60 in `headless.rs` (checkpoint commit, snapshot file, `resume`/`cancel` arguments), docs.

## 3. Preview of a run in progress

- Runs are capped at 20 s and usually take well under a second, so watching a single run live is of little use;
  the **pause checkpoint above is the preview** (and works for the person in an open window once scripts can run on
  live drawings).
- Optional later: MCP progress notifications (`notifications/progress`) per tool call with a short text, if clients
  show them.

## 4. REPL across script calls

Not possible with Rust psychoscript's cells today (no shared bindings). Two options that work now:

1. **A helper library kept with the drawing**: `script {id, revision, library: "function brick(x, y) {...}"}` saves
   the source in the job; every later script runs with it prepended (`Runtime::program_lines` keeps error locations on
   the agent's own lines). Deterministic, survives restarts, costs nothing per call.
2. **`canvas.memory`**: a JSON object kept with the drawing (ids made, parameters, a palette) that every script can read
   and write.

When the Rust engine gains cell sessions (the TypeScript reference has them as experimental), the library can become a
real session per drawing.

## 5. Recommendation

Build pause/continue first (it gives the preview too), then the helper library and `canvas.memory`. Both stay behind
`CRTALO_SCRIPT`.
