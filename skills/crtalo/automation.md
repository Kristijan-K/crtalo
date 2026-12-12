# Automation and batching

Use this reference when one step would take many calls: a diagram built from a list, a slide deck, a grid, bulk restyling, or reading the drawing and acting on what you found. The full `script` contract is in `scripting.md` — this reference is when to batch, how to structure a batch, and how to recover when a batch partly runs. Read `scripting.md` before your first `script` call.

## First: is there a script tool?

- `script` exists only when the server lists it (the headless service runs with `CRTALO_SCRIPT=1`; the in-app editor agent always lists it unless `CRTALO_SCRIPT` is set to an off value in the editor process). If it is not listed, do not invent it: batch with the normal tools instead (below) — except in the editor agent, whose only editing surface is `script`, so there it is always listed.
- `script` works on headless drawings, and - when agent scripting is allowed in that process (on by default; off only with an explicit `CRTALO_SCRIPT=0`/`false`/`off`) - through the scoped runner on a drawing open in a window (live chat) and in the editor Ask AI agent. A turned-off window refuses at once and never queues. Scoped runs default to `on_error: "rollback"`, keep state in memory for the job only, and cannot read files. See `live-editing.md` and `scripting.md`.
- A script is one transaction per call, not a session with the person. You still `look` between stages, especially for freehand work: never draw a whole picture in one program with no look.

## Batch without script (normal tools)

- One `shapes` call can carry every shape and every bound arrow of a diagram. Compute positions from one list so gaps stay equal (`layout.md`).
- One `fill` call can carry several `fills`. One `edit_content` call can carry up to 200 edits. One `scenes` call can set up to 50 scenes.
- One `draw` call takes at most 200 strokes; split by object or stage, one group per object.
- `revise` takes lists of actions, so a bulk move/restyle is one call with many entries — build the id list from `get_state` first.

## Batch with script

Unit of work: one stage, one deck, one logical group per call. Inside the call, build from data:

```js
const steps = ["Order received", "Check stock", "Pack", "Ship", "Delivered"];
const slots = layout.row({ count: steps.length, at: [40, 320], size: [160, 90], gap: 80 });
const shapes = steps.map((label, i) => ({ id: "step" + i, kind: "rect", at: slots[i].at, box: slots[i].box, label }));
const arrows = steps.slice(1).map((_, i) => ({ id: "link" + i, from: "step" + i, to: "step" + (i + 1) }));
canvas.shapes({ shapes, arrows });
return { shapes: shapes.length, arrows: arrows.length };
```

- Data first, calls second: an array plus `map` beats copy-pasted calls. Give every element a stable id (`step0`, `slide1_title`) before an arrow or a later call needs it.
- Batch up to each tool's per-call cap, then chunk: one `shapes` call carries at most 200 items (one `draw` at most 200 strokes), so 260 rects are two calls of 200 + 60, not 260 calls. Every mutating inner call is +1 revision and revalidates the drawing, so batching is measurably faster and keeps revision arithmetic obvious (`60` one-shape calls = +60 revisions; one batched call = +1). Read-only calls and `layout.*` helpers cost no revision.
- Bulk edits start with `canvas.query(...)` (projection `ids`), never with filtering a paged `canvas.state({detail: "full"})` answer, which can silently omit matches on large drawings. Revise in chunks of about 100 ids, then query again to prove none is left:

      const pending = canvas.query({ kind: 'rect', label_prefix: 'Pending', projection: 'ids' });
      for (let i = 0; i < pending.length; i += 100) canvas.revise({ style: [{ ids: pending.slice(i, i + 100), fill: '#112233' }] });
      return canvas.query({ kind: 'rect', label_prefix: 'Pending', style: { fill: '#eeebff' }, projection: 'ids' }).length; // 0 when done

- For a risky batch, dry-run it first: `script` with `preview: true` and `on_error: "rollback"` saves nothing and returns a `preview_token` (plus added/modified/deleted ids, warnings and before/after pictures); `apply_preview` then commits exactly that result once, or goes stale if anything moved. Creating a script preview needs the script tool; applying does not.
- End the program with `canvas.look(...)` when a picture would change what you do next, and `return` a small summary (ids made, revision note). Do not return the whole state.
- Limits: 20 seconds, 2,000 tool calls, 200,000 characters of source, 64 KiB of logs and of the returned value, at most six look pictures retained during the run. Every answer's `engine_info.budgets` carries the exact numbers (heap, RSS/workers on the TS engine, memory and session sizes); trust it over remembered figures. If a batch approaches these, split it by stage.
- Keep helpers honest: top-level declarations persist between calls only on the TypeScript engine (`engine: "ts"`, `session: true`). On the Rust fallback (`engine: "rust"`) they do not — reuse a saved `library` and `memory` instead (see `scripting.md`). Never invent a helper merely to exercise the session.

## Partial state: what a failure kept

A program error does not always mean "nothing happened". Read the answer before retrying:

| Answer | Meaning | Next step |
|---|---|---|
| `kept: true` | Work before the error was saved at a consistent checkpoint; the answer's `revision` is current. With `"on_error":"rollback"` this does not happen. | Run **only the remaining operations** with the new revision. Do not replay the kept part — ids already exist. |
| `rolled_back: true` | Nothing from this call was saved; the revision is unchanged. Includes explicit rollback and failures with no consistent checkpoint. | Fix the failing line ( `error.location` / `error.message` name it), then rerun the corrected call. |
| Ordinary tool refusal (outside `script`) | Nothing was changed; every problem is listed with its path. | Fix every listed problem, then resend the same call. |

- Use `on_error: "rollback"` only for a risky change you want to trial as a whole. The default `keep` is faster to recover from: fix one line, send the rest.
- Failures keep their warnings, tagged `when: "current"` (describes the saved drawing: success or kept failure) or `when: "historical"` (describes a rolled-back attempt that is no longer on the canvas - do not chase those as if present). Errors the program caught are in `caught_errors`, separate from `failed_call`.
- A refused call inside a program throws; `try/catch` around one call lets the program continue past it, with `e.message` naming the tool and its problems.
- After any failure, `look` or `get_state` before assuming what exists. Erase mistakes by id or group (`canvas.erase`) and redraw just that part; a fill is its own element in the outline's group, so erase the group to remove outline and colour together.

## Effort budgets

Planning guidance, not server parameters (see `scripting.md`): **minimal** — up to 3 scripts and 1–2 looks, every requested element present and legible; **standard** (default) — up to 6 scripts and 2–4 looks, correct the biggest visible defects; **polished** — up to 12 scripts and 3–6 looks, refine until satisfying or the budget ends. Safety and required looks come first at every level; if the brief cannot fit, say so rather than silently omitting it.

## Fallback safety

- If `script` is absent, too slow, or failing without a checkpoint: fall back to the normal tools in stage-sized calls (above). The drawing, ids and revision rules are the same.
- If the TypeScript engine has no runtime (no Bun 1.4+ or Node 24+), the Rust engine runs and says why in `note`. Write programs that also work there: no reliance on persisted declarations unless you stored a `library`.
- Never run a script to discover whether it works on the person's real drawing. Trial risky batches on a new drawing or with `rollback`.
