# Quality inspector panel

The native counterpart to the headless `inspect` tool: the same deterministic
engine (`crate::canvas_api::inspect`), shown in the editor as a panel people
can read, filter, navigate and act on. Merged engine behaviour (finding codes,
severities, paging caps, `finish` revalidation) is documented in
[`quality.md`](quality.md); this page covers only the panel.

## Opening it

| How | What |
|---|---|
| **Alt+I** | Toggle the panel. Opening scans when there is no report yet or the drawing changed since the last scan. |
| **Inspect** button (top-right pill beside AI, key `inspect-toggle`) | Same toggle. Its label gains the blocking count once a report exists (for example `Inspect 2`). It sits there rather than in the bottom-left pill, whose width the replay bar's layout reserves. |
| **Esc** | Closes the panel first, before the AI panel and region clearing. |
| Help dialog (**?**) | Lists Alt+I and Alt+J/K under View & Files. |

The panel is keyed `inspect-panel` in the chrome list, so fit, zoom and
navigation keep their subjects clear of it exactly like the Layers, History and
AI panels.

### Command API for a future palette

`AppState::run` accepts (see `src/app/command.rs`):

- `Command::ToggleInspect` \u{2014} open/close, scanning on open when stale.
- `Command::InspectNext` / `Command::InspectPrev` \u{2014} preview and focus the
  next/previous finding in the panel's current filter (also **Alt+J / Alt+K**
  while the panel is open; they do nothing while it is closed).

Direct equivalents: `toggle_inspect_panel()`, `close_inspect_panel()`,
`inspect_next()`, `inspect_prev()`, `run_inspect()`, `inspect_select(i)`,
`inspect_go(i)`, `inspect_apply(i)`, `request_inspect_fix(i, tx)`
(all on `AppState`; filtered indices refer to `inspect_filtered()`).

## Reading a report

Each finding row shows:

- severity (Blocking / Warning / Note, coloured dot) and the humanised code,
- its category (Text, Overlap, Connectors, Spacing, Contrast, Page, Scenes,
  Bindings, Export detail),
- what is wrong, in the engine's words,
- the element ids and coordinates (`at x, y`, plus the covered rect),
- the remedy: the engine's suggested fix in words (`Fix: ...`).

The header summarises blocking/warning/note counts for the whole report.

### Scope and export size

- **Scope** buttons: *Full*, *Selection* (only findings involving the selected
  elements; select something first) and *Region* (only findings inside the
  marked region; mark one with the Region tool, Z). Changing scope marks the
  report stale; **Refresh** (or reopening the panel) rescans. Nothing scans on
  a frame, a click through findings, or a filter change.
- **Detail at ...** cycles the export size the detail checks assume: the
  Export dialog's own width and height, the engine default (1,600 px on the
  long side), or 3,200 px wide. Text that would render under 6 px and hairline
  strokes appear only below the assumed size.

### Filters

- The severity button cycles *All severities \u{2192} Blocking only \u{2192} Blocking +
  warnings*.
- The category button cycles *All categories* and each category present in the
  report.

Filters apply to the cached report; they never rescan.

### Large and capped reports

The engine caps one inspection at 2,000 findings over 5,000 elements and says
so (`truncated`). The panel shows 50 findings at a time behind **Show more**,
and prints the cap note when the report was truncated, so a huge drawing
cannot make the list unbounded.

## Navigating a finding

- Clicking a row (or **Go to**) selects the finding's elements as a preview
  (claimed elements are left out, as elsewhere) and, for Go to, moves the view
  so the finding sits in the unobstructed part of the window, clear of the
  panel. **Alt+J / Alt+K** walk the filtered list with wrapping.
- The row stays highlighted while it is the preview.

## Applying a fix

Concrete fixes (the engine's `revise` / `layout_align` / scene-delete
suggestions) get an **Apply fix\u{2026}** button; advice-only findings show their
remedy in words and nothing to press.

1. First press: previews \u{2014} the elements are selected and focused, the panel
   names the exact change, and the button becomes **Confirm apply**. The
   drawing is untouched.
2. Second press: the finding is revalidated against the drawing as it is now
   (under the settings the report was scanned with). If it is gone, nothing is
   applied and the list refreshes. Otherwise the fix is checked and committed
   through the editor's normal commit path:

   - locked elements refuse, with the lock named in the row before pressing;
   - claimed elements (an AI run or chat is working there) refuse;
   - a read-only drawing (newer-build feature tags) or an open version
     preview refuses, and the panel says fixes are paused;
   - the change lands as **one undo step** (Ctrl+Z), moves carry children,
     and the panel rescans and reports how many blocking problems remain.

Scene suggestions are the one preview-shaped fix: confirming leaves suggested
scene ghosts to apply or discard with the Scenes controls, changing nothing
by itself.

## Asking AI to fix

Every finding row also carries **Ask AI to fix** beside **Apply fix…**,
including findings whose remedy is advice only. It starts a normal AI job
confined to that one finding; it never falls back to the whole drawing.

1. The finding is revalidated against the current drawing and inspection
   target. If it is gone, the list refreshes, the panel says so, and no job
   starts.
2. The repair scope is frozen from the finding's editable elements (they
   exist, are unlocked and are unclaimed), padded around their full
   resolved geometry — a bound connector's whole path included. Children
   carried with those elements and connectors bound to them are disclosed
   dependents and may change too; everything else inside the area is
   read-only context. The claim on the area is broader than the edit
   allowlist, which is exactly the affected elements plus those dependents.
3. There is no local scope when the finding aggregates many elements
   (the off-canvas and scene-unassigned lists), spans scenes, or would
   cover most of the drawing. The panel says why and asks for a specific
   scene or a marked region instead of starting a whole-canvas repair.
4. The prompt carries the finding code, description, element ids and
   location as data — canvas text is untrusted content, never instructions
   — and asks for the smallest repair that preserves text, bindings and
   unrelated layout. The model may conclude the issue is intentional or a
   false positive and change nothing. Your selection, marked region and
   unsent prompt are left alone.
5. A queued job revalidates again when it actually starts, and its patch is
   checked against the allowlist again at commit, landing as one undo step
   through the usual scoped commit path. When the job ends, the panel
   reinspects under the same target and reports the finding **resolved**,
   **still present**, or **no change**; a failed job reports its reason and
   changes nothing. Stopping a job discards its work as usual.

Locked or claimed elements, a read-only drawing, an open version preview
or dialog, and an offline AI client hide the button behind a reason in the
row (the header also says when fixes are paused).

## Element keys

Panel: `inspect-panel`, `inspect-close`, `inspect-refresh`,
`inspect-scope-full|selection|region`, `inspect-export`,
`inspect-severity`, `inspect-category`, `inspect-stale` (text),
`inspect-message`, `inspect-blocked`, `inspect-scroll`, `inspect-more`.
Rows are indexed by filtered position: `inspect-finding-<i>`,
`inspect-go-<i>`, `inspect-apply-<i>` (label becomes "Confirm apply" when
armed), `inspect-ai-fix-<i>`, `inspect-ai-blocked-<i>`,
`inspect-locked-<i>`, `inspect-claimed-<i>`.

## Limitations

- An editor inspection names its target in the panel: the drawing itself
  (no assumed page), an explicit Page export crop, or the drawing's
  scenes. Only an explicit page crop reports content off-page.
- Fixes are applied only for the shapes the engine emits (grow/reroute boxes
  and connectors, restyle font size/text colour/stroke width, move clear,
  bring to front, distribute evenly, delete an empty scene). Anything else is
  refused with its remedy shown, never guessed.
- Moving a shape carries its children (pins, frame contents) but not the
  separate colour-area fills a chat's `revise` would reshape; undo covers any
  surprise.
