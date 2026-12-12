# Scoped PsychoScript for the editor and live drafts

Status: implemented for the editor Ask AI agent, the live bridge, and the headless
service's live delegation (headless/script_tx.rs::script_call). A script call naming a
drawing open in a window delegates to that window's scoped runner over the live
bridge; preview:true and apply_preview on such a drawing are refused at the headless
gate and never delegated (previews stay headless-only).

## What it is

One JavaScript program (PsychoScript, the existing script engine) run against a draft
that already lives in this process:

- the Ask AI run in the editor (src/mcp.rs, Profile::Editor), and
- a chat drawing in an open window with live:true (src/canvas_api/live.rs,
  Profile::Live).

It is the scoped counterpart of the headless script tool: same engine, same
canvas.<tool>(args) surface, but no drawing id, no saved drawing and no script
sidecars. Every inner call still goes through the draft's normal checks, and the
result reaches the canvas only through the commit the caller already had.

## Turning it on

Off by default. The owner enables scripting for the process that will run it:

    CRTALO_SCRIPT=1 crtalo        # the editor / window process

- Editor Ask AI: the editor process is the MCP server, so CRTALO_SCRIPT=1 there both
  lists the tool and allows the call.
- Live: both processes must allow it. The headless service lists the (headless-shaped)
  script tool when its own CRTALO_SCRIPT=1 is set; the window rechecks its own process
  setting at call time and refuses when it is off. Fail closed, never queue.
- While off, neither profile lists a script tool (the editor agent's permission list
  still names crtalo_script, which Rust's EDITOR_TOOLS force; the server simply does
  not offer the tool, and a direct call is refused with "not enabled").

There is no per-drawing switch and no setting stored in the drawing. A drawing file
cannot turn scripting on, and opening one never runs anything stored beside it.

## The call

Editor/live shape (no id):

    {"code": "..."}                                  # required unless library or clear is given
    {"revision": 3, "code": "..."}                   # optional; must match the draft
    {"library": "function helper() {...}", "code": "..."}
    {"on_error": "keep", "code": "..."}              # default is rollback here
    {"reset": true, "code": "..."}                   # fresh session for this job
    {"clear": ["memory","library","declarations"]}  # clear-only call; code may be omitted

- revision, when given, must equal the draft's revision (the editor/live revision of
  the frozen base, from get_state or the live open reply). A stale revision refuses
  before anything runs. Omitting it is accepted, as for the other editor/live tools.
- on_error defaults to rollback for scoped runs (stricter than the headless default):
  a failed program changes neither the draft nor the job's script state and announces
  no strokes. With "keep", what ran before the error stays in the draft and the job's
  memory/session, previewed like any other kept work, and the reply says kept:true.
- reset drops this job's saved TypeScript declarations, as headless reset does.
- clear:["memory","library","declarations"] clears those pieces of this job's in-memory
  state with the run's checkpoint, exactly as headless clear does for the saved sidecars:
  a rolled-back run clears nothing and the reply says clear_persisted:false. A preview
  field is not a scoped field at all: it is refused as unknown, never run as a real call.
- Unknown fields, a non-string code, an over-long code/library, and a bad on_error or
  revision refuse the call before anything runs.

The program surface is the headless one minus the doors a scoped draft must not open:
canvas.shapes/revise/draw/fill/letter/place/pins/scenes/callouts/layout_align/tidy/
diagram/picture/edit_content/timeline_edit/chart_edit/get_state/look, plus
canvas.state/element/query/ids, canvas.erase, the layout helpers (row/column/grid/center/
stack/wrap/flow/tree/graph/radial/fit/distribute/measureText/avoidCollisions/
routeOrthogonal, docs/features/jshelpers.md), canvas.auto_layout, memory
and console.log. There is no canvas.script (no recursion: it is simply not defined),
no canvas.finish/canvas_open/export, and no canvas.generate_image.

## Safety contract

- Scope and locks: inner calls run on the caller's draft, so the run's scope checks
  every one of them: editor selection/owned/element scope and region, a live draft's
  claim rectangle and mode tool list, and locked elements (unlock-only, as everywhere).
  The final commit (editor finish, live finish) rechecks scope and locks again via
  Scope::commit_rebased, as before.
- One undo step: script edits accumulate in the draft and preview exactly like direct
  tool calls. Nothing touches the window's document. At finish the whole draft commits
  as the one existing undoable patch.
- No file access: the host a script sees refuses image paths outright ("Files cannot
  be read inside a scoped script"), even though the headless host allows them and the
  editor host could be given a file-capable variant later. Image bytes and assets
  already in the drawing still work, as do saved stamps (the app's own catalogue,
  offered to direct editor/live tools too).
- No generation or export: generate_image and export on the script host always error,
  even in the editor where a direct generate_image call uses the run's AI settings.
  They are also absent from the script tool surface, so this is defence in depth.
- No sidecars, ever: library, memory and the TypeScript session are held in one
  in-memory ScopedScriptSession per job (per Ask AI run, per live draft). They are
  never read from or written to script-library.js / script-memory.json /
  script-session.bin beside a drawing, and they die with the job. A rolled-back run
  saves none of them; a kept or successful run saves them in memory only.
- Bounded: existing engine budgets apply (200k characters of code, 100k library, 2,000
  tool calls, 20 s, heap/output limits, 256 KiB of memory). Scoped state adds two
  checks: kept memory over 256 KiB of JSON or a session over 64 MiB rolls the run
  back instead of being retained. The live socket timeout (120 s) and the editor pen
  gate (25 s waits) are unchanged and bounded; the script engine's own 20 s budget
  (which includes time spent waiting on the host) is what stops a program. If the person takes the pen during a call, the editor/live boundary discards that call's draft changes together with a snapshot of the session taken before it, so the repeated call does not see memory from a discarded run.
- No queued waiting: canvas_open's wait flag remains accepted-but-unused, as the
  window never queued (assist.rs drops it and refuses busy areas at once). The schema
  now says so; nothing about wait can block unboundedly, and scripting adds no queue.

Known limits inherited from the engine: a rolled-back run can leave an orphan image
file in the job's private assets folder (content-addressed, unreferenced, exactly as
a failed direct place call can today); the draft and the canvas are unaffected.
console.log lines are reported with the outcome, not streamed live.

## Rust API

Module: src/canvas_api/scoped_script.rs. Callers (the editor agent and the live bridge)
keep one session per job beside the draft they built, and call it directly instead of
going through MCP:

    use crate::canvas_api::scoped_script::{ScopedScriptSession, scoped_draft};

    // Selection/region-scoped draft, Profile::Editor by construction:
    let mut draft = scoped_draft(document, revision, &selection, &owned, region);
    draft.brief = brief;
    draft.selection = selection.clone();          // scoped_draft already sets this
    let mut session = ScopedScriptSession::new(job_key);
    let mut host = LocalHost::new(dir, assets, &draft.assets);  // files off, ai None

    // One MCP-shaped call:
    let result = session.run(&mut draft, &json_args, &mut host);
    // or, from a console box:
    let run = session.run_console(&mut draft, &code, &mut host, &mut |line| push_line(line));
    if run.ok || run.kept { /* draft holds the preview; commit it as one undo step
                               through the caller's existing commit path */ }

Signatures:

    ScopedScriptSession::new(key) -> Self            // fresh, in-memory only
    ScopedScriptSession::default() -> Self           // fresh unique key
    .run(&mut self, draft, arguments: &Value, host) -> ToolResult
    .run_code(&mut self, draft, code: &str, host) -> ToolResult
    .run_console(&mut self, draft, code, host, console: &mut dyn FnMut(&str)) -> ScopedRun
         ScopedRun { result: ToolResult, ok: bool, kept: bool, logs: Vec<String> }
    .library() / .memory_keys() / .set_library(String) / .forget()
    scoped_script::enabled() -> bool                 // the gate described above
    scoped_script::run_scoped_script(&mut session, draft, arguments, host) -> ToolResult
    scoped_script::scoped_draft(document, revision, selection, owned, region) -> Draft

Contract:

- The draft is created with scoped_draft, or by setting draft.scope = editor_scope(...)
  and draft.selection. The session never widens a scope; it only refuses to run on a
  Headless-profile draft or a finished one.
- The host is a plain Host (LocalHost with files=false and ai=None is enough; the scoped
  wrapper refuses file paths, generation and export regardless of the host).
- One session exists per job and is dropped with it. Its library/memory/session are
  never persisted anywhere; that boundary is the point of the scoped runner.
- Commits go through the draft: preview/commit exactly as an Ask AI run does (the patch
  is one undo step). Selection comes from draft.selection/scope; console lines come from
  ScopedRun.logs (run_console forwards each line to its callback after the bounded
  run finishes). Any future editor automation surface built on this API inherits the
  same scope, checkpoint and no-sidecar rules.

## Headless live delegation (implemented, headless/script_tx.rs)

script_call looks the id up in the live registry first. For a drawing open in a
window it delegates with live::call(window, id, "script", rest), exactly like
drawing_call delegates ordinary tools, and drops the window registration if the
call errors at the transport. It does not add "script" to drawing_call's list.
rest carries revision/code/library/reset/on_error/clear from the headless-shaped
call; the window rechecks scripting enabled in its own process, the revision,
claim scope and locks, and refuses file/generation access. Its in-memory
per-draft session never touches the drawing's script sidecars.

Two refusals happen at the headless gate before any delegation, so a preview can
never become a real window run: preview:true gets the same "not supported for a
drawing open in a window" refusal previews get elsewhere, and an apply_preview /
preview_token gets the headless-only apply refusal. preview:false is stripped
from rest and delegated as an ordinary call. Scripting off in the service means
the script tool is not even routed; scripting off in the window means the
delegated call is refused there and the draft survives.

## Tests

- src/canvas_api/scoped_script.rs: disabled/enabled, success + announcement flush,
  default rollback (draft, session, announcements), on_error keep, scope/region/locks,
  stale revision, headless/finished refusal, recursion/finish/generate/export/open
  absence, file-path refusal, bad arguments, oversized memory, console helper.
- src/mcp.rs (editor boundary): script draws and previews, finish commits as one undo
  step, disabled/failed/stale/recursive/out-of-scope/generation/file calls change and
  announce nothing.
- src/canvas_api/live.rs (bridge boundary over its registration socket): disabled
  refusal leaves the draft alive, enabled script stays inside its claim, finish
  commits as one undo step.
- src/canvas_api/scoped_script.rs: granular clear applies to the job checkpoint only
  (a rolled-back run clears nothing); a preview field is refused as unknown.
- src/canvas_api/headless/tests.rs (headless gate over the real live bridge): a live
  drawing's script call delegates to the window, preview:true and apply_preview are
  refused before delegation, preview:false delegates normally, and disabling
  scripting in the window refuses the delegated call while the draft and its job
  memory survive.
- src/canvas_api/schema.rs: scoped tool listed for editor/live only when enabled, no
  id field, honest wait wording.
