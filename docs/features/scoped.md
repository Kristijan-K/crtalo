# Scoped PsychoScript for the editor and live drafts

Status: implemented in this branch for the editor Ask AI agent and the live bridge.
The headless service needs the small delegation snippet at the end of this file after
merge (the storage follow-up owns headless.rs); until then a live drawing's script call
is refused by the headless service, while the window-side runner below is ready.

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

    {"code": "..."}                                  # required unless library is given
    {"revision": 3, "code": "..."}                   # optional; must match the draft
    {"library": "function helper() {...}", "code": "..."}
    {"on_error": "keep", "code": "..."}              # default is rollback here
    {"reset": true, "code": "..."}                   # fresh session for this job

- revision, when given, must equal the draft's revision (the editor/live revision of
  the frozen base, from get_state or the live open reply). A stale revision refuses
  before anything runs. Omitting it is accepted, as for the other editor/live tools.
- on_error defaults to rollback for scoped runs (stricter than the headless default):
  a failed program changes neither the draft nor the job's script state and announces
  no strokes. With "keep", what ran before the error stays in the draft and the job's
  memory/session, previewed like any other kept work, and the reply says kept:true.
- reset drops this job's saved TypeScript declarations, as headless reset does.
- Unknown fields, a non-string code, an over-long code/library, and a bad on_error or
  revision refuse the call before anything runs.

The program surface is the headless one minus the doors a scoped draft must not open:
canvas.shapes/revise/draw/fill/letter/place/pins/scenes/callouts/layout_align/tidy/
diagram/picture/edit_content/timeline_edit/chart_edit/get_state/look, plus
canvas.state/element/query/ids, canvas.erase, layout.row/column/grid/center, memory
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

## Rust API (for the local Automation panel builder)

Module: src/canvas_api/scoped_script.rs. The panel builder keeps one session per job
beside the draft it built, and calls it directly instead of going through MCP:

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
                               through the panel's existing commit path */ }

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

Rules for the panel builder:

- Create the draft with scoped_draft, or set draft.scope = editor_scope(...) and
  draft.selection yourself. The session never widens a scope; it only refuses to run
  on a Headless-profile draft or a finished one.
- Pass a plain Host (LocalHost with files=false and ai=None is enough; the scoped
  wrapper refuses file paths, generation and export regardless of the host).
- Keep one session per panel job and drop it with the job. Do not persist its
  library/memory/session anywhere; that boundary is the point of the scoped runner.
- Commit through the draft: preview/commit exactly as an Ask AI run does (the patch
  is one undo step). Selection comes from draft.selection/scope, console lines from
  ScopedRun.logs (run_console forwards each line to your callback after the bounded
  run finishes).

## Follow-up needed after merge: headless live delegation

src/canvas_api/headless.rs is owned by the storage follow-up and is intentionally
untouched here. Today its script_call refuses live ids. After merge, replace that
refusal block in script_call (the block that looks up s.live by id and returns the
"script works on headless drawings" error) with the delegation drawing_call already
uses for ordinary live tools:

    let window = s
        .live
        .lock()
        .map_err(|_| failure("Live canvas unavailable"))?
        .get(&id)
        .cloned();
    if let Some(window) = window {
        // Scoped live script (docs/features/scoped.md): rest already has the
        // headless-only id removed by split_id. The window rechecks that scripting
        // is enabled in its own process, the revision, claim scope and locks, and
        // refuses file/generation access; its in-memory per-draft session never
        // touches this drawing's script sidecars.
        return match live::call(&window, &id, "script", &rest) {
            Ok(answer) => Ok(answer),
            Err(error) => {
                if let Ok(mut windows) = s.live.lock() {
                    windows.remove(&id);
                }
                Err(failure(error))
            }
        };
    }

Notes for that follow-up:

- Do not add "script" to drawing_call's tool list; script_call above it is the only
  entry, and it now delegates before the headless revision/sidecar path.
- rest carries revision/code/library/reset/on_error from the headless-shaped call, all
  of which the window-side runner validates itself. The window refuses when scripting
  is off in its process, so enabling only the service is not enough to run one.
- script can never finish a draft, so no finish/bookkeeping branch is needed here.
- The live call timeout (CALL_TIMEOUT, 120 s) comfortably bounds an engine run
  (20 s budget plus render time for any looks the program makes).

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
- src/canvas_api/schema.rs: scoped tool listed for editor/live only when enabled, no
  id field, honest wait wording.
