# Drawing quality inspection

A deterministic inspector over a drawing, shared by the tools and the editor UI panel (Alt+I; see inspectui.md).
It measures the document as the renderer draws it and reports actionable findings, each
with affected element ids, a world position and rectangle, a severity, measured details,
and a suggested fix. It never changes the drawing.

## What it checks

| Code | Severity | Meaning |
| --- | --- | --- |
| blank_result | blocking | No visible content at all |
| text_clipped | blocking (warning for squeezed table cells) | A label needs more lines (or more height) than its box shows, measured with the renderer's own text placement at the drawn font size; table/ERD cells that need more lines than their squeezed row allows |
| text_awkward_wrap | warning / info | A word split across lines, a lone short last line, or a label that only fits by being shrunk well below its font size |
| shapes_overlap | blocking at 50% of the smaller shape, warning from 15% | Two boxes partly covering each other (pictures only against pictures) |
| shape_hidden | blocking | A shape wholly covered by a later opaque shape |
| label_overlap | blocking from 35% of the smaller label | Labels running together, or a label mostly buried under a later opaque shape |
| timeline_label_overlap | warning | Two labels inside a timeline element overlap each other (also reported by finish) |
| arrow_label_overlap | warning | A connector's label runs into a shape box (also reported by finish) |
| opposite_arrows | warning | Two arrows between the same bound pair drawn on top of each other in opposite directions (also reported by finish) |
| duplicate_arrows | warning | Two arrows in the same direction between the same bound pair drawn on top of each other (also reported by finish) |
| callout_covers_label | warning | A callout/note box or connector covers a chart or timeline label/value (also reported by finish) |
| connector_crossing | warning | Two connectors crossing away from any shared junction |
| connector_crosses_shape | warning | A connector passing through a box it is not attached to |
| spacing_tight | info | Top-level shapes nearer than 6 units apart |
| spacing_uneven | info | A row or column of 3+ shapes whose gaps differ wildly |
| low_contrast | warning | Label colour below 4.5:1 (3:1 for large text) against its fill, the paper, or the shape under it |
| off_canvas | blocking | Visible content reaching outside the page (aggregate finding, per-element move fix) |
| scene_unassigned | info | Elements in no scene when the drawing has scenes (they fall to the closing overview) |
| scene_empty | info | A scene framing no elements |
| broken_binding | blocking for a missing connector end, warning otherwise | A connector or pin bound to a missing or hidden element, or a zero-length connector |
| orphan_parent | warning | An element whose parent no longer exists |
| excessive_detail | warning / info | Text under 6 projected pixels at the assumed export size, hairline strokes that vanish, or strokes sampled far denser than their length |
| label_clipped | warning | A UML class label (name, stereotype or member) is clipped with an ellipsis because the box is too narrow; the fix widens the box |
| uml_inheritance_cycle | warning | Generalization relationships between UML classes form a cycle |
| uml_composition_two_owners | warning | A UML class is the part of two different composition relationships |
| uml_unnamed_class | warning | A UML class has no name |
| uml_relation_heads_mismatch | warning | A connector's relationship preset no longer matches its start/end heads |

UML findings point at the class or connector ids and carry ready fixes where one exists (for example widening a clipped class box). Use `canvas.uml_edit` to repair a class's members, name or kind without losing member mark bindings, and `canvas.sequence_edit` to repair sequence source or add messages without losing participant/message marks; both refuse removing a mark an arrow or pin still uses. The `label_clipped` warning from `canvas.shapes` also covers a UML class narrower than its name, stereotypes or members. See `skills/crtalo/uml.md`.

Intentional arrangements are skipped: frames and lanes as containers, parent/child
nesting, a shape wholly inside a later-drawn panel it sits on, pictures under annotation
marks, connectors meeting at their bound ends or inside their own boxes, shared junctions,
and scrollable code/markdown cards (their clipped overflow is reachable by scrolling, by
design).

## The inspect function

Read-only; available in headless, editor and live runs, in every working mode, as `canvas.inspect(args)` in a script, with the arguments minus `id`/`revision` and no revision spent.

    canvas.inspect({})
    canvas.inspect({limit: 50, offset: 50})
    canvas.inspect({codes: ["text_clipped", "shapes_overlap"]})
    canvas.inspect({min_severity: "blocking", ids: ["title"]})
    canvas.inspect({region: [0, 0, 600, 400], export_width: 1600})

Returns the page, export scale, element count, tallies by severity and code, and one page
of findings (default 50, at most 200) with next_offset when more follow. Findings sort
deterministically: severity, code, then position. Each finding carries code, severity,
ids, at, rect, say, fix and details. A fix is either a ready tool call
({a `canvas.revise(...)` call with the function's ordinary arguments, minus id and revision, or a scenes /
layout_align call) or {"action": "..."} in words when no tool call expresses it.

Inside a program the inspect function is a normal read-only call: `canvas.inspect({codes: ["text_clipped"]})` returns the report for the drawing as the calls before it left it. It never changes the drawing and spends no revision; applying a finding's `fix` is a separate, explicit `revise` (or other) call, in or out of a program.

## finish

`canvas.finish` revalidates the actual document through the inspector. Blocking findings keep a
drawing unfinished (headless: any final warning does, as before; editor/live: the look is
asked once, then blocking findings refuse on every later call) until they are fixed or
named in accept, e.g. finish {"accept": ["text_clipped", "off_canvas"]}. In an editor or
live run only elements the run added or changed are finish-blocking, so pre-existing
faults elsewhere do not block unrelated work; `canvas.inspect` always reports the whole
document. A blank result blocks only a run that changed something (headless: always).

## Rust interface (for the editor UI panel and other callers)

In canvas_api::inspect:

- inspect_document(document, page, &options) -> Report — page is [x, y, w, h] world units.
- inspect_draft(draft, &options) -> Report — the draft's page/view and look; tidy runs
  skip the off-page check.
- Report { findings, total, blank, truncated, elements_checked, page, export_scale },
  with count(severity), by_code(), blocking(), page(limit, offset) and to_json(limit, offset).
- Finding { code, severity, ids, at, rect, say, fix, details } — plain data, no MCP types.
- InspectOptions { dark, paper, export_width, export_height, codes, min_severity,
  only_ids, region, off_page }.

## Limits

- Advisory findings are capped at 2000 (blocking findings never are, so a blocker is
  never lost to the cap); summary.advisory_truncated says when that happened. Pair
  checks cover the first 5000 elements (document order), crossings share a 300k
  segment-test budget, and each overlap/spacing sweep stops after 300k candidate
  pairs (reporting itself incomplete, so the overlap checks set summary.truncated).
  Per-element blocking checks (text clipping, off-page, broken
  bindings) always cover every element. When pair checks could not cover everything,
  summary.truncated is set and finish refuses a clean finish unless the caller accepts
  inspection_incomplete.
- One inspection's own work is bounded as above, but there is no end-to-end clock
  across script host calls: a program's 20-second budget and the TypeScript engine's
  silence deadline bound program/engine time, the silence deadline starts again
  after each answered call, and the 2000-call cap bounds only the number of calls.
  Repeated `canvas.inspect` calls in one program therefore each re-inspect the whole
  drawing at full cost; inspect once per stage, not per element or in a loop over an
  unchanged drawing. (A single host-time budget across calls would belong in the
  script runner; the inspector itself cannot see it.)
- Label rectangles ignore element rotation; shape bounds include it.
- Contrast over pictures is skipped (their pixels are not sampled); text over a picture
  is not judged.
- Export detail assumes the given export size, else a 1600px long-side still.
- Overlapping freehand drawing (the artist's overlapping_outlines warning) is unchanged
  and separate from this inspector.
