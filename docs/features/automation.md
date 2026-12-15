# Automation panel: PsychoScript and recipes in the editor

Status: implemented, and hidden in this build. The Automation panel (top-right Scripts button or
Ctrl+Alt+A) brings scripting into the editor window itself: a script editor,
Run / Run-selection, a recipe gallery, console and session variables, and a
canvas preview that is applied unchanged or discarded. It runs on the same
scoped claim mechanism as Ask AI (docs/features/scoped.md); recipes come from
the library in docs/features/recipes.md. Nothing runs on open, on load, or
from a file: every execution starts from an explicit button press in the
panel, in this window only.

> Entry points currently hidden: the Scripts pill button, the palette's
> Automation actions, the Settings scripting block, the help row and the
> Ctrl+Alt+A shortcut are gated behind `SHOW_AUTOMATION_UI = false` in
> `src/app/automation.rs` (scripts are an agent surface for now) — with the flag
> false there is no editor entry point, not even a secret shortcut. The panel,
> engine, recipes, internal commands and MCP/script tools are intact — set the
> flag true to re-expose the UI.

## Free-form scripts are on by default

Free-form scripts run through the scoped runner. They are on unless this
editor process was launched with `CRTALO_SCRIPT` set to an off value (`0`,
`false`, `off` or `no`):

    CRTALO_SCRIPT=0 crtalo

- While off, the panel says so, Run refuses with that instruction in the
  console, and nothing is claimed or changed. Launch without the off value to
  turn them on again.
- Recipes (built-in and saved) do not need the setting and do not need the
  headless service: Preview on canvas is itself the explicit action for that
  one resolved program. Ask AI agent scripts and the headless service's
  `script` tool follow the same `CRTALO_SCRIPT` setting; see
  docs/features/scoped.md. The Settings scripting block that shows the
  copyable instructions is hidden in this build along with the panel; the instructions never change anything by being copied.

## Scopes: selection, region, whole

The scope chips pick what a run may touch, resolved at Run time and claimed
the same way Ask AI claims (claims.rs), so a busy area refuses the run with
the blocking job named, locks refuse edits (unlock-only, as everywhere), and
your own edits inside the claimed area are refused while a preview is live:

- Auto — the Ask AI rule: marked region, else the selection plus room around
  it, else the whole drawing.
- Selected — the current selection (free elements only); refuses when nothing
  is selected.
- Region — the Region-tool rectangle (grown to its elements); refuses when no
  region is marked.
- Whole — the entire drawing.

Inner calls run on a scoped draft (scoped_script::scoped_draft), so scope,
region and locks check every canvas.<tool> call inside the program, and the
commit rechecks them. The host cannot read files by path, generate images or
export (image bytes, drawing assets and saved stamps still work). A version
preview being shown, a presentation, a canvas gesture, or a read-only
(newer-build) document refuses every run.

## Preview, Apply (once), Discard, Undo, stale guard

1. Run (or a recipe's Preview on canvas) executes the program exactly once,
   in a background worker — the window stays responsive; the engine's own
   20 s budget bounds it. While it runs, the panel shows Running… with a
   Cancel button (the claim is released; the late result is ignored).
2. On success with changes, the result is rendered on the actual canvas as a
   preview (the proposal patch against the frozen base). The real document
   is untouched, the claim is held, and the panel offers Apply / Discard.
3. Apply commits that exact patch — the program is not run again — as one
   history step (Ctrl+Z, or the panel's Undo, removes the whole proposal).
4. Discard clears the preview, releases the claim, and restores the script
   session to what it was before that run.
5. Stale guard: if the drawing changed since the run and a touched element
   (or the drawing meta) differs from the preview's base, Apply refuses and
   keeps the proposal for Discard. Unrelated edits elsewhere rebase and
   apply cleanly, exactly like an AI run's finish.

A failed run rolls the draft and the session back whole (the scoped runner's
default), releases the claim, and reports the failure — message, line/column
when the engine gives one, engine, and calls — in the panel console and the
status line. A successful run with no changes simply says so.

## Script page

- Editor: multiline PsychoScript (canvas.<tool>(args), layout helpers,
  memory, console.log). Enter is a newline; Ctrl+Enter runs the whole
  script. The first open seeds a batching example (one canvas.shapes call).
- Run selection runs only the text selected in the editor, against the same
  scope/claim/preview flow.
- Session (variables): memory.set/get keys persist for the panel job in
  memory only (never in the drawing file, mirroring scoped.md), listed under
  the editor; the Library field holds helper code run before each script;
  Clear session forgets library, memory and TS declarations.
- Save as recipe: titles the current script and saves it as a user recipe
  (see below). Saving never runs it.

## Recipes page

A searchable gallery of the catalog from recipes.md: all eleven built-ins
plus the person's saved recipes in the app data recipes folder, each row with
a thumbnail tile drawn from the recipe's bundled SVG colours (user recipes
without one show a title tile). Invalid saved files surface as dismissible
warnings at the top of the gallery, never silently, and never run on load.

Selecting a recipe opens its parameter form — one control per ParamDef kind:

- text / number / integer / color: a text field (color with a swatch);
  numbers parse at validate time, so a typo reports on its own field.
- textarea / csv: a multiline field.
- boolean: an On/Off toggle. select: a row of its options.
- string_list: one field per item, add/remove.
- object_list: one repeatable group per item, with a control per item field.

Preview on canvas validates first (recipes::validate_params; problems are
listed per field in the form and nothing runs), then resolves and runs the
program once under the chosen scope as described above. Load code in editor
puts the resolved program (current values, placement at the origin) into the
script editor without running it.

Selected-table-to-linked-chart: selecting it prefills table_id from the
selected ordinary table (or the document's only one) via
recipes::table_chart_params, says why when that cannot work, and offers
"Use selected table" to re-pick. Preview pins the checked table and inserts
the linked chart beside it.

User recipes: Save as recipe on the Script page (template = the script; the
format's required one parameter is an optional, unused Note), Delete recipe
on a user recipe's detail. Built-ins cannot be deleted. Saved recipes run
through the same validated Preview; because they insert through
recipes::insert_recipe with a fresh script context, a saved script that
relied on session memory or top-level helpers from the editor will not have
them in the recipe run — bundle such helpers into the script itself.

## Commands and keys (for the palette)

- AppState::toggle_automation_panel / open_automation_panel /
  open_automation_recipes / close_automation_panel.
- Command::ToggleAutomation and Command::OpenAutomationRecipes (AppState::can
  guards modal/gesture/presentation), so the command palette can wire these
  names directly.
- With the UI shown (flag true), Ctrl+Alt+A toggles the panel (no clash with
  Ctrl+Shift+P, Ctrl+F, Alt+I/J/K or Alt+Shift+L/R), Esc closes it from any
  field, the Scripts button sits beside AI at top right, and Settings →
  Advanced links straight to the panel. While the flag is false none of these
  entry points exists.

## Rust API

In src/app/automation.rs (AppState methods above, plus):

    open_automation_panel / toggle_automation_panel / open_automation_recipes
    run_automation_script / run_automation_selection / run_automation_recipe
    apply_automation_proposal / discard_automation_proposal / cancel_automation_run
    undo_automation_apply / clear_automation_session
    refresh_recipes / select_recipe / prefill_linked_table
    load_selected_recipe_into_editor / save_automation_script_as_recipe
    delete_selected_recipe
    proposal_stale_reason(current, revision, proposal) -> Option<String>
    thumb_colors(svg) -> Vec<String>

State lives in AppState::automation (AutomationState): open/tab/scope,
script + library TextEdits, console lines, memory keys, the running job, the
pending AutomationProposal (base, patch, preview document, scope, claim),
and the recipe catalog/form. The background worker is run_automation_job in
the same module; results arrive through poll_automation (called from the
window poll) and are installed as proposals — no program executes on the UI
thread.

## Limitations

- Panel free scripts are on unless the editor process has CRTALO_SCRIPT set to
  an off value (`0`, `false`, `off` or `no`), the same rule as Ask AI agent
  scripts; recipes need neither. There is no in-window switch, by design (see
  Settings).
- Recipe thumbnails are tiles in the bundled SVG's colours, not re-renders
  of the current parameters; the canvas preview after Preview is the real
  render.
- A discarded run's images (placed from bytes) can leave an orphan asset
  file, exactly as a rolled-back scoped script can (see scoped.md).
- Cancelling a running job only ignores its result when it finishes; the
  worker itself is bounded by the engine timeout.
- The panel job's session (library/memory/declarations) is in memory only
  and dies with the window; it does not travel with the drawing file.
