# Automation and batching

Use this reference when one step would take many calls: a diagram built from a list, a slide deck, a grid, bulk restyling, or reading the drawing and acting on what you found. Every drawing change is a program run through `script`, so batching is how you structure the program: this reference covers when to batch, how to structure a batch, and how to recover when a batch partly runs. The full contract is in `scripting.md`. Read it before your first program.

## What a program is

- The `script` tool is the only tool the server lists. A program runs on the headless drawing (`{id, revision}`), on a workspace (`{id, workspace}`, see `scripting.md`), or with no drawing at all (a service-level run: `crtalo.open`, `crtalo.export`, `crtalo.wait` and the rest).
- A drawing program is one transaction per call, not a session with the person. You still `canvas.look` between stages, especially for freehand work: never draw a whole picture in one program with no look.
- In a window (a live chat or the editor's Ask AI agent) the same functions run through that window's scoped runner, when scripting is allowed there. Scoped runs default to `on_error: "rollback"`, keep state in memory for the job only, and cannot read files. See `live-editing.md`.

## Batch in one program

Unit of work: one stage, one deck, one logical group per program. Inside the program, build from data:

```js
const steps = ["Order received", "Check stock", "Pack", "Ship", "Delivered"];
const slots = layout.row({ count: steps.length, at: [40, 320], size: [160, 90], gap: 80 });
const shapes = steps.map((label, i) => ({ id: "step" + i, kind: "rect", at: slots[i].at, box: slots[i].box, label }));
const arrows = steps.slice(1).map((_, i) => ({ id: "link" + i, from: "step" + i, to: "step" + (i + 1) }));
canvas.shapes({ shapes, arrows });
return { shapes: shapes.length, arrows: arrows.length };
```

- Data first, calls second: an array plus `map` beats copy-pasted calls. Give every element a stable id (`step0`, `slide1_title`) before an arrow or a later call needs it.
- Batch up to each function's per-call cap, then chunk: one `canvas.shapes` call carries at most 200 items (one `canvas.draw` at most 200 strokes), so 260 rects are two calls of 200 + 60, not 260 calls. Every mutating inner call is +1 revision and revalidates the drawing, so batching is measurably faster and keeps revision arithmetic obvious (60 one-shape calls = +60 revisions; one batched call = +1). Read-only calls and `layout.*` helpers cost no revision.
- Build one call's arguments as a whole: one `canvas.fill` call can carry several `fills`, one `canvas.edit_content` call up to 200 edits, one `canvas.scenes` call up to 50 scenes, and `canvas.revise` takes lists of actions, so a bulk move or restyle is one call with many entries.
- Bulk edits start with `canvas.query(...)` (projection `ids`), never with filtering a paged `canvas.state({detail: 'full'})` answer, which can silently omit matches on large drawings. Revise in chunks of about 100 ids, then query again to prove none is left:

```js
const pending = canvas.query({ kind: 'rect', label_prefix: 'Pending', projection: 'ids' });
for (let i = 0; i < pending.length; i += 100) canvas.revise({ style: [{ ids: pending.slice(i, i + 100), fill: '#112233' }] });
return canvas.query({ kind: 'rect', label_prefix: 'Pending', style: { fill: '#eeebff' }, projection: 'ids' }).length; // 0 when done
```

- For a risky batch, dry-run it first: run the program with `preview: true` and `on_error: "rollback"` (a `script` call with those arguments). It saves nothing and returns a `preview_token` (plus added/modified/deleted ids, warnings and before/after pictures). `crtalo.preview.apply({id, preview_token})` then commits exactly that result once, or goes stale if anything moved. Apply it in a service-level run.
- End the program with `canvas.look(...)` when a picture would change what you do next, and `return` a small summary (ids made, revision note). Do not return the whole state.
- Limits: 20 seconds by default (`timeout_ms` up to 120 seconds, and a background run up to 300), 2,000 tool calls, 200,000 characters of source, 64 KiB of logs and of the returned value, at most six look pictures retained during the run. Every answer's `engine_info.budgets` carries the exact numbers (heap, RSS and workers on the TS engine, memory and session sizes); trust it over remembered figures. A batch that approaches these, or a long background job (`background: true`), is split by stage.
- Keep helpers honest: top-level declarations persist between calls only on the TypeScript engine (`engine: "ts"`, `session: true`). On the Rust fallback (`engine: "rust"`) they do not — keep reusable helpers in a saved `library` and data in `memory` instead (see `scripting.md`). Never invent a helper merely to exercise the session.

## Partial state: what a failure kept

A program error does not always mean "nothing happened". Read the answer before retrying:

| Answer | Meaning | Next step |
|---|---|---|
| `kept: true` | Work before the error was saved at a consistent checkpoint; the answer's `revision` is current. With `"on_error":"rollback"` this does not happen. | Run **only the remaining operations** with the new revision. Do not replay the kept part — ids already exist. |
| `rolled_back: true` | Nothing from this call was saved; the revision is unchanged. Includes explicit rollback and failures with no consistent checkpoint. | Fix the failing line (`error.location` / `error.message` name it), then rerun the corrected program. |

- Use `on_error: "rollback"` only for a risky change you want to trial as a whole. The default `keep` is faster to recover from: fix one line, send the rest.
- Failures keep their warnings, tagged `when: "current"` (describes the saved drawing: success or kept failure) or `when: "historical"` (describes a rolled-back attempt that is no longer on the canvas - do not chase those as if present). Errors the program caught are in `caught_errors`, separate from `failed_call`.
- A refused function call inside a program throws; `try/catch` around one call lets the program continue past it, with `e.message` naming the function and its problems.
- After any failure, `canvas.look` or `canvas.state()` before assuming what exists. Erase mistakes by id or group (`canvas.erase`) and redraw just that part; a fill is its own element in the outline's group, so erase the group to remove outline and colour together.

## Effort budgets

Planning guidance, not server parameters (see `scripting.md`, "Effort"): **minimal** — up to 3 programs and 1–2 optional looks, every requested element present and legible; **standard** (default) — up to 6 programs and 2–4 optional looks, correct the biggest visible defects; **polished** — up to 12 programs and 3–6 optional looks, refine until satisfying or the budget ends. Required stages and the look before each finish come first at every level and are not counted against the budget; if the brief cannot fit, say so rather than silently omitting it.

## Engines and fallbacks

- If the TypeScript engine has no runtime (no Bun 1.4+ or Node 24+), the Rust engine runs and says why in `note`. Write programs that also work there: no reliance on persisted declarations unless you stored a `library`.
- Never run a program to discover whether it works on the person's real drawing. Trial risky batches with `preview` and `rollback`, or on a new drawing.
