# Script tool: one MCP call runs a program against a drawing

Experimental, behind `CRTALO_SCRIPT=1`. Proposal and build spec, 2026-12-11. Branch `feat/script-tool`.

**Historical initial proposal - not the current contract.** The shipped tool has since gained:

- a persistent TypeScript session with a bounded worker pool, and the Rust engine as fallback;
- `on_error` (headless default `keep`: a consistent checkpoint is saved and only the rest is rerun; `rollback` for all-or-nothing), `canvas.erase`, `canvas.query`, typed `layout.*` helpers (`stack/wrap/flow/tree/graph/radial/fit/distribute/measureText/avoidCollisions/routeOrthogonal`, plus counted `canvas.auto_layout`), granular `clear`, `engine_info` on every answer, and failure warnings tagged `when: "current"`/`"historical"`;
- revisions advancing per mutating inner call (not one per program), and not for sidecar-only changes, which save through their own generation (script-generation);
- `preview: true` dry-runs with one-shot `preview_token`s applied via `apply_preview` (headless only); and
- scoped runs for drawings open in a window and for the editor Ask AI agent when scripting is enabled in that process too (in-memory job state only, no sidecars, default rollback).

Current behaviour: `skills/crtalo/scripting.md` (usage) and `docs/features/{engine,scoped,preview,jshelpers,query,storage}.md` (contracts). Rollback-only, one-revision-per-program, Rust-only and "no live windows" claims below describe the original proposal, not the shipped default.

## 1. Why

Today an agent makes a drawing with many MCP calls (`canvas_open`, then `shapes`, `scenes`, `revise`, `get_state`,
`look` …), passing `id` and the latest `revision` every time. Code Mode in OpenCode lets an agent loop on its side, but
every call is still its own MCP round trip, its own revision and save, and a failure halfway leaves a half-edited drawing.

The `script` tool runs a JavaScript program **inside Crtalo** with [psychoscript](https://github.com/anomalyco/psychoscript)
(a confined JS interpreter: no files, network, timers or imports; only the functions Crtalo gives it). The program calls
the drawing tools as functions on a `canvas` object. The whole program is **one transaction**:

- one load and one save; the agent gets one new revision back;
- an uncaught error, timeout or limit rolls every edit back, and nothing is saved;
- a tool error is thrown as a catchable `Error`, so a program can try something and carry on;
- reads (`canvas.get_state`) see the program's own edits at once.

## 2. Flag

`CRTALO_SCRIPT` set to `1`, `true` or `on` (`script::enabled()`) adds `script` to the **headless** MCP server's tool list
and lets `tool_as` route it. Every normal tool stays. Without the flag the tool is not listed and a call is answered as an
unknown tool. For the installed service use a systemd drop-in (survives updates, which rewrite the managed unit):

```ini
# ~/.config/systemd/user/crtalo-headless.service.d/script.conf
[Service]
Environment=CRTALO_SCRIPT=1
```

## 3. The MCP tool

```jsonc
{ "name": "script", "input": { "id": "drawing id", "revision": 7, "code": "JavaScript, at most 200000 characters" } }
```

`id`, `revision` and `code` are required (code may be omitted with `library` or a
`clear` list). A drawing open in a live window delegates to that window's scoped
runner when scripting is enabled in the window process too (see
`docs/features/scoped.md`); `preview: true` and `apply_preview` on it are refused
instead of delegated.

Success (text content, JSON):

```jsonc
{ "ok": true,
  "value": <what the program returned, as JSON; null when nothing>,
  "logs": ["console.log lines"],
  "calls": 12,                                         // tool calls the program made
  "warnings": [ { "call": 3, "tool": "shapes", "warning": "..." } ],
  "revision": 19 }                                     // pass this to the next edit
```

Failure: `isError: true` and

```jsonc
{ "ok": false, "rolled_back": true,
  "error": { "kind": "ExecutionFailure", "message": "Error: revise: No element zz\n    at <program>:4:3", "location": {"line":4,"column":3} },
  "logs": [], "calls": 4, "failed_call": { "call": 4, "tool": "revise" },
  "revision": 7 }
```

Pictures: each `canvas.look(...)` keeps its PNG; the result carries the **last six** as MCP image content. Warnings are collapsed to the latest of each kind, with `repeated`. After each successful call the draft's base moves to the current drawing, so ids deleted earlier in the program are free again, as between separate tool calls.

## 4. The program's API

Globals: `canvas`, `layout`, `console`. Everything else is standard JavaScript (no timers, `fetch` or `import`).
Top-level `await` and `return` work; host calls are synchronous, so `await` is optional.

### `canvas.<tool>(args)`

One function per drawing tool, taking **the same arguments as the MCP tool without `id` and `revision`**, and returning
the tool's result value (the JSON the MCP tool returns as text). A tool error throws `Error("<tool>: <message>")`.

`draw fill letter shapes revise place pins scenes callouts layout_align tidy diagram picture edit_content timeline_edit
chart_edit get_state look inspect` (the read-only quality inspector; the canonical
list is the registry's script bindings in `src/canvas_api/registry.rs`)

Not inside a script: `canvas_open`, `finish`, `export`, `wait`, `list`, `import_copy`, `open_in_editor`.

### Shorthands

| Call | Same as |
|---|---|
| `canvas.state(opts?)` | `canvas.get_state(opts ?? {})` |
| `canvas.element(id)` | the element `id` from `get_state({ids:[id]})`, or `null` |
| `canvas.ids()` | the ids of every element |

### `layout` (pure geometry, draws nothing)

| Call | Returns |
|---|---|
| `layout.row({count, at:[x,y], size:[w,h], gap})` | `count` slots `{at:[x,y], box:[w,h]}` left to right |
| `layout.column({count, at, size, gap})` | top to bottom |
| `layout.grid({count, cols, at, size, gap})` | row-major (`gap` a number or `[gx,gy]`) |
| `layout.center({box:[w,h], in:[x,y,w,h]})` | one slot `{at, box}` centred in the rectangle |

Example: a three-slide deck in one call.

```js
const titles = ["Problem", "Approach", "Results"]
const slots = layout.row({ count: 3, at: [0, 0], size: [1280, 720], gap: 160 })
slots.forEach((s, i) => {
  canvas.shapes({ shapes: [
    { id: `slide${i}`, kind: "frame", at: s.at, box: s.box, label: titles[i] },
    { id: `title${i}`, kind: "text", at: [s.at[0] + 80, s.at[1] + 60], box: [1120, 80], label: titles[i], font_size: 48 },
  ] })
  canvas.scenes({ set: [{ at: s.at, box: s.box, label: titles[i] }] })
})
return canvas.ids().length
```

## 5. Limits

| Limit | Value |
|---|---|
| source | 200 000 characters |
| time | 20 s (`Limits::timeout_ms`) |
| heap | 128 MiB (`Limits::max_heap_bytes`) |
| tool calls | 2 000 per run (the next throws; uncaught, it rolls back) |
| logs and result | 64 KiB (`Limits::max_output_bytes`) |

## 6. Implementation

- `Cargo.toml`: `psychoscript = { version = "0.7", default-features = false }` (no ICU locale tables).
  `rust-toolchain.toml` moves to 1.99.1, the crate's minimum.
- `src/canvas_api/script.rs`: the engine. psychoscript host closures must be `Send + Sync + 'static`, but the draft and
  host are borrowed, so the program runs on a **scoped worker thread** (`std::thread::Builder::spawn_scoped`, 16 MiB
  stack). Each host function sends `(tool, args, reply)` over an `mpsc` channel to the calling thread, which owns
  `&mut Draft` and `&mut dyn Host`, runs `canvas_api::call` and sends the result back. The loop ends when the runtime
  drops its senders. The draft is cloned before the run and restored when the program fails.
- `src/canvas_api/schema.rs`: `script_tool()`; listed for `Profile::Headless` when `script::enabled()`.
- `src/canvas_api/headless.rs`: `"script"` in `tool_as` (only when enabled) → `script_call`, which locks and loads like
  `drawing_call`, refuses live windows, checks `revision`, runs `script::run`, then commits once through the same save
  path as `drawing_call` (a shared helper) and writes `preview.png` from the last picture.
- Server instructions mention the tool when enabled. `skills/crtalo/scripting.md` documents it for agents.

## 7. Not in v1

Live windows; saved, reusable scripts kept with a drawing; `export` inside a program; suspend and resume.
