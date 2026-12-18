# Script-only agents, workspaces and self-correcting scripts: design

**Status: built on `feat/script-next` (2026-12-14), with the exceptions listed below.** Builds on [script-tool.md](script-tool.md),
[script-ts-engine.md](script-ts-engine.md) and the earlier pause investigation in [script-pause.md](script-pause.md).

What is built (section numbers refer to this design):

- **Section 2, script-only surface.** `script` is the only tool listed by default, and the headless service refuses every other Crtalo tool name by name, including from cached lists. `CRTALO_MCP_PROFILE=full` or `compact` are the operator's opt-ins for direct tools (bench and tests). The `crtalo.*` service functions (open, list, export, wait, job, create_drawing, import_copy, preview, stamps, stamp_add, skill, workspace, jobs, recipes, ask, runs) and `canvas.finish`, `canvas.set_mode`, `canvas.generate_image` are script functions. `crtalo selftest` runs a `script` program.
- **Section 2.3, documentation and parity.** Every skill reference, `guide.md`, the examples and the feature docs show `script` programs only. `skills/crtalo/functions.md` is generated from the registry (`CRTALO_REGEN_DOCS=1 cargo test --locked functions_md`); the parity test in `headless/functions_tests.rs` checks every registry operation is bound or exempt with a reason, has a section and an example, and runs every example through the script tool on both engines. The 21 shipped examples and the seven advanced ones (`examples/`) are replayed by `bench/run.py examples` and by `example_replay_tests.rs`.
- **Section 3, workspaces.** Begin, edit over many calls, commit as one rebased revision, discard, list and status, with region leases (shown in `get_state` and in an open window), a TTL renewed by each call, and a journal beside the drawing. A workspace has its own session, library and memory.
- **Section 3.2, leases in an open window.** A window that has the drawing open reads the drawing's leases about every two seconds and treats each as a claim (`Holder::Headless`): it frames the area as `workspace <short id>` with the time left, refuses the person's edits there and any AI job's or chat's result that would change it, and lists each lease with a Release in the AI panel. Release marks the lease `released` in its record; the workspace's next call and its commit are then refused with the reason, its area is free, and it can still be discarded. `crtalo.workspace.status` shows `released` and `holds`. `crtalo.open_in_editor` warns about a drawing's active leases. A workspace may begin on a drawing open in a plain window (its commit waits until the window closes, since the window owns the file). Live-chat windows (`live: true`) still refuse a begin.
- **Sections 4 and 5, self-correction and the validation toolkit.** Savepoints, restore, diff, applyFixes, score, expect, the checklist (`spec.set`) that gates finish and commit, graph, texts, pixels, validate, help and handoff. `examples/` has the savepoint search, the auto-repair loop, the checklist finish and the handoff.
- **Section 6, lifetimes.** Each workspace has its own session; a drawing keeps its own. Lifetime is by TTL, not by chat.
- **Section 7, pause and resume (both engines).** `await crtalo.ask(...)` pauses a drawing run, a workspace run or a background run; `script {resume, answer}` continues it at the await; `script {cancel: run}` drops it; `crtalo.runs.list` lists the waiting runs. A waiting run is saved to bytes beside the drawing (`paused/`), with its draft in an implicit workspace (a drawing run) or the workspace (a workspace run), so the drawing file does not change until the run ends. The snapshot is pinned to the engine build: after an update the run is refused by name and removed. A refused final save (a conflict, a failing checklist, a changed script state) leaves the run waiting. Each run lasts `ttl_minutes` (default 30, at most 1440) from its last pause, at most 8 wait on one drawing, and the time limit is summed across resumes (`engine_info.active_ms`, `resumes`). The design's "interrupted calls run again" rule is not needed in practice: only `crtalo.ask` is asynchronous, so a suspend never interrupts another call, and no call before the pause runs again. `examples/paused-run.json` replays it; `functions.md` has its section.
- **Section 8, time limits and background jobs.** A per-call `timeout_ms` (up to 120 s), background script runs (`background: true`, up to 300 s), and saved recipes with parameters (`program: true` recipe files; older builds skip them).

Limits that remain (built, but with these edges):

- **Limits of leases in a window.** A window reads the leases in the service's default data folder (`paths::jobs_dir`), so a service started with `--data-dir` is not seen from a window. A window sees a new lease up to about two seconds after it begins; an edit started in that moment can land before the window has read it (a drag that starts on a leased area reads the leases again first). A lease does not revoke an AI job that was already running in its area: the job keeps working, and its result is refused at commit with the workspace named. Live-chat windows still refuse `crtalo.workspace.begin`.
- **Limits of resumed runs.** The final save merges the library whole: a part only one side changed keeps that side's value, and a part both sides changed differently is refused as `library_conflict`. Memory merges key by key. On TypeScript the session is one saved state, so when another run saved it while the run waited, the drawing keeps its newer session, the run's declarations are not saved, and the `session_kept_newer` warning does not name the declarations it left out.
- **Not built, outside the repository:** the global `~/.config/opencode/AGENTS.md` and the `crtalo-dev` skill still describe direct tool calls; they were not edited here.
- **Not measured:** the small-model evaluation in section 9 (call count, refused calls, tokens) before and after. The bench replays the examples; it does not evaluate a model.

Three goals:

1. Agents use **only** the `script` MCP tool. The other Crtalo MCP tools are neither listed nor callable, and every
   skill example is JavaScript run through `script`.
2. Agents work on an **uncommitted copy of a slice of the canvas** (a workspace), possibly over many script calls, and
   apply it only when it passes their checks.
3. Scripts can **check and correct themselves** without the model (try, inspect, fall back), and **pause to ask the
   model** when they cannot decide, then continue from the same line.

## 1. Why: the evidence

Session `ses_d8b8076c4ffd5tglxbauZ5WqVI` (a small model, `opencode-go/muse-ember-1.1-free`, a hot air balloon plus a
chart) made 32 direct Crtalo calls before the person asked why, 8 of them refused for corrupted argument names
(`color2`, `points3`, `d ITS`, `colorcopy`, `atx`). After the question it made 3 script calls, all successful, plus
direct `look`, `inspect`, `finish` and `export`.

The model followed its guidance. That guidance is mixed:

- `skills/crtalo/SKILL.md:10-12`: prefer scripts for multi-step work, **use ordinary tools for single edits**.
- `skills/crtalo/scripting.md:15-25`: do not script one or two edits; `canvas_open`, `finish` and `export` are normal tools.
- `skills/crtalo/examples/README.md:3,80`: examples are MCP `tools/call` sequences; **prefer ordinary tools**.
- All 21 example files contain direct calls; only 4 contain any `script` call, and those mix in direct calls.
- `charts.md`, `timeline.md`, `presentations.md`, `export-and-replay.md`, `src/canvas_api/guide.md`, the server
  instructions and the three MCP prompts in `src/canvas_api/schema.rs` all teach direct calls.
- Outside the repo: `~/.config/opencode/AGENTS.md:161` and the `crtalo-dev` skill say the same.

The running service (0.12.0, `CRTALO_SCRIPT=1`) advertises 33 tools, about 67 KB of schema.

Building arguments from data in JavaScript removes the corrupted-argument failures; one listed tool removes the choice
a small model gets wrong.

**Language:** scripts are JavaScript. "TS engine" names the implementation of the default interpreter (psychoscript
in a Bun/Node sidecar), not the language agents write. The Rust psychoscript engine is the fallback. Examples use the
JavaScript both engines run: no type annotations, imports, timers or network.

## 2. Script-only MCP surface

### 2.1 One tool

For the headless service and the in-app editor endpoint:

- `tools/list` returns only `script`.
- `tools/call` refuses every other Crtalo tool name, including from clients holding a cached old list. This must be
  enforced in dispatch (`src/canvas_api/headless/dispatch.rs`, `src/mcp.rs`, the live path in
  `src/canvas_api/live.rs`), not only by hiding names: the editor dispatcher accepts some unadvertised names today.
- `tool_reference` goes away; its job moves inside JavaScript (`canvas.help`, section 5).
- `get_state.capabilities` stops presenting the old operations as MCP tools; it lists the JavaScript functions.
- If scripting is off, fail closed with an actionable error. Do not fall back to advertising the direct tools.
- The HTTP job API (`/v1/jobs`) is separate and can stay.

The registry (`src/canvas_api/registry.rs`) already derives lists, dispatch, modes and script bindings from one
table, and already has a script-first editor profile and a compact headless profile; the cutover is a third, stricter
profile that becomes the default.

### 2.2 Lifecycle inside JavaScript

Today a script needs an open drawing and cannot open, finish, export, wait, list, import, open in the editor, apply a
preview, create a planned drawing or read a job. Add a service namespace:

| Where | Functions |
|---|---|
| Service level (no drawing transaction) | `crtalo.open`, `crtalo.list`, `crtalo.import_copy`, `crtalo.create_drawing`, `crtalo.job(id)`, `crtalo.wait`, `crtalo.export`, `crtalo.open_in_editor`, `crtalo.preview.apply` / `discard`, `crtalo.stamps`, `crtalo.stamp_add` |
| Drawing transaction | the existing `canvas.*` functions, plus `canvas.finish` and a read of current state and revision |
| Editor agent | scoped `canvas.*`, plus `canvas.set_mode`, `crtalo.skill(file)` (was `read_skill`), `canvas.finish` and image generation where the editor allows it today |

Rules:

- Service actions with outside effects (files, exports, jobs, stamps) run in their own script calls and report
  results plainly; a drawing rollback never claims to have undone an export.
- `canvas.finish()` is terminal for editor and live runs and keeps their claim checks and one-undo-step commit; the
  claim is released only after the commit succeeds.
- Scope, locks, file-read limits, generation permissions and the live-window opt-in stay exactly as strict. One tool
  must not become a way around them.
- After a stale-revision refusal, reading is still allowed; unchecked writes are not.

### 2.3 Documentation, examples and parity

- Rewrite all 21 examples as script-only sequences: every call is `script`, every program is JavaScript. Chart and
  timeline source text appears inside JavaScript strings or objects.
- Rewrite every skill reference so no executable example shows a standard tool call.
- Generate a parity table from the registry: every operation, its JavaScript function, a runnable JavaScript example,
  and where it works (headless, editor, live). A test fails when an operation lacks a binding, a doc section or a
  passing example.
- Resolved, was a known gap: `stamp_add` is scriptable as the service function `crtalo.stamp_add` in a service-level
  run. It is not a `canvas.stamp_add` binding on purpose: it saves a stamp file outside the drawing, and a drawing
  run's rollback must never claim to undo that (registry.rs, the `stamp_add` entry). The engine's tool list is sent
  with every run, so the "needs a rebuild" comment was stale, but the choice is by effect, not by rebuild.
- Resolved, was a known drift: `function-reference.md` lists `stamps` as callable (`canvas.stamps({})` in a drawing run,
  `crtalo.stamps()` in a service-level run).
- Ship a signature sheet for `canvas.*`, `layout.*` and `crtalo.*`, generated from the registry.
- Update `guide.md`, server instructions, MCP prompts, README, `docs/agents.md`, `release/skill.md`,
  `crtalo selftest` (it calls `create_drawing` and `wait` directly), the example validator in `src/canvas_api/skill.rs`
  and `bench/` (which replays most examples with scripting off). Outside the repo: global `AGENTS.md`, `crtalo-dev`.
- Advanced examples to add: workspace and commit, savepoint search, auto-repair loop, checklist-gated finish,
  handoff and resume, paused run, background loop job, two workspaces on separate regions.

## 3. Workspaces: an uncommitted slice of the canvas

Today a headless script edits the real drawing; `preview: true` gives a one-shot dry run (15 minutes, at most 4 per
drawing) that cannot be built on by a second call. Editor and live runs already build a draft and commit it once.

### 3.1 Shape

```js
// Proposed. One script call.
return crtalo.workspace.begin({
  id: "<drawing>",
  region: [0, 0, 800, 600],   // or scene, elements, or "whole"
  ttl_minutes: 30,
  lock: true,
});
// -> { workspace, base_revision, region, expires_at }
```

- Later script calls name the `workspace` instead of a revision. Every `canvas.*` call edits the workspace draft; the
  drawing on disk does not change.
- Reads, `look` and `inspect` see the whole drawing with the workspace on top; writes are confined to the slice (the
  existing `Scope::within(region)` rule).
- `crtalo.workspace.commit(ws)` checks the draft and the lock, then applies everything as one revision and one undo
  step, rebased on the current drawing (`commit_rebased`, as live runs do). A conflict inside the region is refused,
  never merged silently.
- `crtalo.workspace.discard(ws)` drops it. `crtalo.workspace.list()` shows open ones.
- Each workspace has its own script session (section 6), so experiments never leak into the drawing's session.
- Storage: a journal beside the drawing, like `script-transaction.json`, so a restart keeps the workspace. Caps on
  size and count, a TTL, garbage collection of expired ones.
- Preview tokens become a special case: an unlocked workspace committed once.

### 3.2 Region locks for headless drawings

Headless locks a drawing only for the length of one call. Workspaces add leases:

- Reuse the live claim model (`src/claims.rs`): whole, region, scene or padded elements; overlapping claims refused.
- A lease with a TTL that each call on the workspace renews, so a crashed agent cannot hold a region forever.
- Visible in `get_state` and in an open window (built, with the limits under "Deviations and not built").
- No waiting queue: refuse at once and name the holder, as live claims do, so agents cannot deadlock.
- Shared definitions (masters, tokens, named styles, library import) need a whole-drawing claim, as now.

### 3.3 Workflow

1. Begin a workspace on a slice.
2. Build, check and correct over as many script calls as needed.
3. Commit when the checks pass.
4. Look at the whole drawing; if another part needs work, begin a new, smaller workspace there.
5. Several agents can work on separate regions of one drawing at once.

## 4. Self-correction inside one run

### 4.1 Savepoints

`on_error: "rollback"` undoes a whole call; nothing undoes one attempt inside a run. Add:

```js
const sp = canvas.savepoint();   // cheap: the draft shares its document by Arc
canvas.restore(sp);              // back to that point, the run continues
canvas.diff(sp);                 // added / modified / deleted since then
```

Try-then-fall-back:

```js
// Proposed: savepoint, restore, handoff.
const sp = canvas.savepoint();
try {
  layoutA();
  if (canvas.inspect({ min_severity: "blocking" }).findings.length) throw new Error("A not clean");
} catch (e) {
  canvas.restore(sp);
  layoutB();
  const r = canvas.inspect({ min_severity: "blocking" });
  if (r.findings.length) {
    canvas.restore(sp);
    return canvas.handoff({
      question: "Neither layout fits. Shrink labels or widen the page?",
      crops: r.findings.slice(0, 4).map(f => f.rect),
    });
  }
}
return { ok: true };
```

Search: try several layouts, sizes or label wraps, score each, keep the best.

### 4.2 Auto-repair with what exists today

`inspect` already returns a ready fix per finding (`{tool, ...arguments}` without `id` and `revision`). Untested sketch
using only existing calls:

```js
for (let pass = 0; pass < 5; pass++) {
  const r = canvas.inspect({ min_severity: "blocking" });
  if (r.findings.length === 0) return { clean: true, passes: pass };
  for (const f of r.findings) {
    if (!f.fix || !f.fix.tool) continue;
    const args = Object.assign({}, f.fix); delete args.tool;
    canvas[f.fix.tool](args);
  }
}
const left = canvas.inspect({ min_severity: "blocking" });
return { clean: false, remaining: left.summary, crops: left.findings.slice(0, 4).map(f => f.rect) };
```

### 4.3 Loop safety

- A maximum number of passes, and stop when the score stops improving.
- Detect fixes that undo each other (A moves into B, B moves back) and stop.
- Restore a savepoint when a pass made things worse.
- `inspect` re-inspects the whole drawing each call: call it once per pass, not in a tight loop over an unchanged
  drawing.

### 4.4 Limits of mechanical checks

Inspection catches clipped text, overlaps, off-page content, missing colours, broken bindings, connector problems and
detail lost at export size. It cannot judge whether a drawing looks right. Hand drawings still need the model to look
between stages; loops pay off most for diagrams, layout, text fitting, decks and bulk edits.

## 5. Validation toolkit

All deterministic, all JSON, all meant to reduce how often the model must look.

| Function | Purpose |
|---|---|
| `canvas.applyFixes(findings, {codes})` | Apply the fixes `inspect` suggests (section 4.2 as one call). |
| `canvas.score({weights})` | Findings reduced to a number plus counts, so a loop can tell it is improving. |
| `canvas.expect(spec)` | Declarative checks: ids exist, an arrow from `a` to `b`, no `text_clipped`, all inside a region, these colours used, a label contains a word. Returns passed and failed checks. |
| `canvas.spec.set(spec)` | Saves the checklist with the drawing; `finish` and workspace commit refuse until it passes. The brief becomes acceptance criteria. |
| `canvas.diff(savepoint)` | What changed since a savepoint, so only that is checked. |
| `canvas.graph()` | The diagram as nodes and edges: connectivity, orphans, cycles. |
| `canvas.texts()` | Every label with its box: completeness and spelling checks. |
| `canvas.pixels({crop})` | Image statistics without an image: ink coverage, ink bounds, dominant colours, blank areas, contrast. |
| `canvas.validate(tool, args)` | Dry-run one call's arguments; returns problems, changes nothing. |
| `canvas.help(tool)` | A function's schema and a short example, from inside JavaScript (replaces `tool_reference`). |
| `canvas.handoff({question, crops, findings})` | End the run with a standard "needs a decision" result: only the problem areas as crops, plus what was tried. |

Already available and worth documenting for loops: `canvas.inspect`, `canvas.query`, `canvas.element`,
`layout.measureText` (the renderer's own metrics), `layout.avoidCollisions`, `layout.routeOrthogonal`, and `look` with
`crops`, `problems`, `highlight_changed` and `before`/`compare`.

## 6. The persistent session (REPL)

### 6.1 What persists today

| Kept between calls | Notes |
|---|---|
| Top-level `function`, `const`, `let`, `class` | TS engine; functions and captured state survive calls and service restarts. Not on the Rust fallback. |
| `memory` (JSON, 256 KiB) | Both engines. |
| `library` (saved helper source) | Both engines; reruns whenever a session is rebuilt. |
| The drawing | Every completed edit; on error, work before it is kept by default (`kept: true`). |
| A run in progress | **Not kept.** Each call runs to the end or fails. |

So a model can already work in steps: write code, see a partial failure, and fix only the broken part with
`canvas.erase` / `canvas.revise` using helpers and data from earlier calls. It never has to start over.

Lifetimes today:

- Headless: per drawing, sidecar files in the private job folder, never cleaned up when a chat ends (the service has
  no "chat ended" signal). Cleared only by `reset` or `clear`.
- Editor and live: in memory for the job, dropped when the job ends.
- The TS engine keeps at most 32 live sessions and 256 MiB; older ones are evicted and restored from bytes on the next
  call.

### 6.2 Proposed lifetime model

```
workspace (region locked, uncommitted copy)
 └─ session (helpers and memory, kept across calls)
     └─ paused run (optional, resumed with the model's answer)
commit           -> applies once as one revision, releases the lock, ends the workspace and its session
discard / expiry -> throws all of it away
```

The drawing's own long-lived session stays for reusable helpers. Experiments, half-done attempts and paused runs live
in the workspace and disappear with it. Lifetime is by TTL renewed on every call, not by chat, because MCP gives no
reliable end-of-chat signal.

## 7. Pause and resume: the model as a step in the loop

**Status (2026-12-14): built** on both script engines (`crtalo.ask`, `script {resume}`, `script {cancel}`, `crtalo.runs.list`), as sections 7's requirements say, with these choices: the implicit workspace of a drawing run is `paused/` beside the drawing; a refused final save leaves the run waiting; the drawing's script state compared at the final save is library, memory and checklist (not the session, which every run re-saves); the Rust engine pauses too, by psychoscript's suspend (script_rust_pause.rs), and each run resumes on the engine that paused it. A refused resume or final save (including a resume after the person released the run's workspace lease) records `last_refusal`. The guide's "Pause and ask" section is the reference.

psychoscript can suspend a run waiting on a host call, save it to bytes and resume it later from the same line. The
earlier investigation ([script-pause.md](script-pause.md)) tested this on the Rust crate 0.7: a 2 KB snapshot,
suspend in 4 to 18 ms, resumed in a fresh runtime without repeating earlier calls, and the reply steered which branch
ran. The bundled TS psychoscript (0.17.1) documents the same suspend, resume and session suspend. At the time of that
investigation Crtalo did not use it: host calls were synchronous and the engine notes said programs must not need `await`. Section 7's status says what is built now.

```js
// Proposed.
const plan = buildPlan();
for (const part of plan.parts) {
  drawPart(part);
  const r = canvas.inspect({ ids: part.ids, min_severity: "blocking" });
  if (r.findings.length) {
    const answer = await crtalo.ask({
      question: `Part ${part.name} has ${r.findings.length} problems`,
      crops: r.findings.map(f => f.rect),
    });
    if (answer.action === "skip") continue;
    applyAdvice(part, answer);
  }
}
await crtalo.ask({ question: "Commit?", crops: ["drawing"] });
```

Over MCP:

1. `script` returns `{status: "waiting", run: "r_123", question, crops}` with the crop pictures.
2. The model decides.
3. `script {resume: "r_123", answer: {...}}`.
4. The loop continues with its variables, position and draft intact.

A resumed run cannot take new source. "Change the code" means the answer carries data the program acts on, or the
model cancels the paused run and sends new code to the same session, which keeps its helpers. A run written as a loop
over answers (`while (!(a = await crtalo.ask(...)).done) helpers[a.op](a.args)`) becomes a REPL over its own helpers.

Requirements:

- **Asynchronous host calls** in the TS engine for `crtalo.ask` (the main engineering work); other `canvas.*` calls
  can stay synchronous, since a suspend is refused only while a synchronous call is in progress.
- **The draft waits in a workspace** while paused. This changes script-pause.md, which committed the draft as a
  revision at each pause; a workspace keeps it uncommitted until the agent commits.
- **Safe replay:** a call interrupted by a suspend runs again on resume; only idempotent (read-only) calls may be
  interrupted.
- **Budgets:** active time is summed across resumes; waiting is free.
- **Build pinning:** snapshots are tied to the psychoscript build, so an update invalidates paused runs ("run the
  script again").
- **Cleanup:** TTL renewed by each call, `crtalo.runs.list()`, `script {cancel: run}`. Expiry drops the run, its
  uncommitted workspace and its lock.

## 8. Time limits

The 20-second limit is Crtalo's: `MAX_TIMEOUT_MS` in `src/canvas_api/script.rs`, passed to psychoscript as its time
limit (psychoscript has no default), plus 5 s of grace in `src/canvas_api/script_ts.rs` (`Timing::standard`) before an
unresponsive engine is killed. It counts interpreter time; per the scripting guide a slow host call (`inspect`, `look`
on a big drawing) is not cut off by it (not re-verified).

It is short because a run holds the drawing lock, occupies one of 4 default TS workers, and a stuck loop should fail
fast.

Proposal:

- Keep 20 s as the default for interactive calls.
- Allow a per-call `timeout_ms` up to a cap (for example 120 s).
- Longer work runs as a background job: `crtalo.jobs.script({workspace, code, max_seconds: 300})`, polled with `wait`
  like video exports, ending in a result or a handoff.
- With workspaces, a long run holds only its own copy and region, so it no longer blocks others.
- Saved recipes (building on the Automation panel's recipes): a validated script saved at user level, run with
  parameters on any drawing.

## 9. Verification

- Endpoint tests (not only `canvas_api::call`): a one-item tool list; old names refused, including from cached lists;
  full open, edit, look, finish and export over `script`; both engines; previews; kept and rolled-back failures;
  stale revisions; live claims; file and generation restrictions.
- Workspace tests: commit rebases, conflicting commit refused, lease expiry releases the lock, restart recovers the
  journal, overlapping claims refused.
- Pause tests: suspend and resume across a service restart, interrupted mutating call refused, build-pinned snapshot
  refused after an update, expiry cleans up.
- Every example replayed by `bench/run.py examples` on both engines, with reference PNGs.
- Small-model evaluations before and after: call count, refused calls, time, tokens, visual quality. The session in
  section 1 is evidence of the routing problem, not a controlled comparison.

## 10. Order of work

1. Script-only MCP cutover: lifecycle functions, rewritten skill and examples, parity tests.
2. Savepoints, `applyFixes`, `score`, `expect`, `diff`, `handoff`, `help`, `validate`. Small, inside one run, gives
   most of the self-correcting value.
3. Per-call timeout and background script jobs.
4. Workspaces with headless region locks and rebased atomic commit.
5. Pause and resume (`await crtalo.ask`) on top of workspaces.
6. `canvas.pixels`, checklists that gate `finish` and commit, user-level recipes.
