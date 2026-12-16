# Performance: cheaper tool calls on large drawings

Pure-engine work in `canvas_api::draft`, `canvas_api::shapes`, `canvas_api::mod::call`,
`scene::Document::validate` helpers, connector bounds, and the bounds refresh
passes (receipts, queries, the state summary, final checks). No document-format, schema,
tool-name or tool-argument changes: every call that worked before behaves the same,
including refusals, rollback, scope, locks, ids and validation errors.

## What changed

- **`canvas_api::call` no longer clones the whole draft per call.** It takes a
  `Draft::checkpoint` (the small fields: revision, scope, selection, counters, the id
  counter, receipt, and so on). When a tool accepts a change, `Draft::accept` moves the
  pre-call document into a rollback slot instead of dropping it, so a failed call puts
  that document back. Read-only calls (`canvas.get_state`, `canvas.look`, `canvas.stamps`, ...) clone no
  documents at all. Host side effects (files written, renders requested) are not undone,
  exactly as before.
- **Indexed lookups inside batch operations.** `Draft::resolve` builds id/group indexes
  once per call instead of rescanning per name. `canvas.shapes` builds document and
  batch indexes once: explicit-id checks, lane-parent checks, parent checks, ERD field
  anchors and arrow endpoint checks/placement are map lookups, not scans. Auto-generated
  ids are reserved in one pass (`Draft::reserve_ids`), which also avoids the explicit
  ids in the same batch. `settle_arrows`, receipts, `off_canvas`, coverage and content
  bounds resolve every new arrow against one shared `geometry::Index` instead of
  building an index of the whole document per arrow. Overlap warnings use a uniform
  grid (with a fallback list for boxes too large for the grid) and report pairs in the
  same order as the previous all-pairs comparison.
- **Incremental validation in `Draft::accept`.** The first accepted change of a draft
  fully validates the document. Later changes are proven valid by checking the document
  header, the changed elements, duplicate ids involving them, and their bindings;
  unchanged elements of a valid document stay valid. Anything not covered by that proof
  - a binding to a deleted element, or a document whose element list changed shape
  behind the draft's back (length/allocation fingerprint) - falls back to full
  `Document::validate`. Error strings are unchanged. Name-clash checks likewise only
  examine names a changed element introduced.
- **Scope/lock checks** build their id sets once per patch instead of rescanning the
  document per edit.
- **Copy-on-write snapshots** (`docs/features/snapshots.md`): `Draft::base` and
  `Draft::document` are shared `Arc<Document>` snapshots. Creating or cloning a
  draft, the script engines' rollback snapshot, and the script rebase between inner
  calls (`Draft::rebase`) copy no document any more; a tool still stages exactly one
  clone per accepted change (`Draft::stage`).
- **Remembered arrow bounds**: `Draft::bounds_with` caches arrow bounds (bounded,
  dropped by the dirty closure in `Draft::accept` and wholesale on rollback) and
  the refresh passes — receipts, `coverage`, queries, the `get_state` summary,
  off-canvas/finish checks, `layout_align`, script `erase` — now build one index
  and reuse them instead of routing every arrow again (the query beforehand built
  a fresh whole-document index per element).

## Interaction on large drawings (pan, zoom, drag)

The window itself stays cheap on a drawing with thousands of elements:

- **Tiles and the spatial cache are keyed by the committed document.** A view commit
  that changes only the selection, the window size or the zoom reuses the tile snapshot
  and the spatial index under the store's cache key (its identity plus revision)
  instead of re-fingerprinting every point of the drawing; a plain pan settle mounts
  only the tiles entering the window. Anything that may mutate the document in place
  (a pointer gesture, a style-slider drag, a replay, a preview) still takes the
  fingerprint path, so an uncommitted edit is never served stale geometry.
- **Navigation adapts to measured work, not zoom alone.** The tile layer records how
  many element-instances each pan/zoom sync built and how long it took. A pan drafts
  on the coarse overview tiles only on the two established static triggers (zoomed
  in on a big drawing, or a window covering very many crisp tiles): measured work
  never drafts a pan, because drafting a dense low-zoom view spent the whole
  gesture on half-resolution tiles. Tiles just past the leading edge are prepared
  ahead of the crossing, and empty tiles are remembered so oscillating over sparse
  space does not re-query them. A pressured zoom keeps stretching the cached tiles
  further
  (a wider rebuild ratio, latched for the gesture) and rests a little longer before
  the crisp rebuild, so a wheel burst that resumes in time never pays for the rebuild
  it skipped; light scenes keep the established ratios exactly.
- **Drags freeze the background.** Move, resize, rotate, connector-endpoint and
  new-shape drags tile the drag-start document and redraw only the affected elements
  (the ones being dragged plus the bound connectors and pins that reshape with them)
  from the live document, so untouched tiles keep their keys for the whole drag and
  no frame rebuilds the background. A rigid Move's layer is built once per drag.
- **Ink is a bounded cache with a budgeted pre-warm.** Prepared ink shapes live in an
  LRU cache with a soft cap, and the idle pre-warm plans nearest-first once per
  content snapshot, walking the plan a budgeted tick at a time instead of rescanning
  the drawing every idle frame.
- **The layers panel and the minimap reuse their scans.** Layer rows are cached under
  the store cache key (plus the element list's shape), so an unchanged commit costs
  O(1) in the row count; the minimap's content bounds are cached by the identity of
  the spatial cache they were read from. In-place edits (a rename, a hide toggle)
  still read fresh on every build.

No document format, protocol or API changes: the same drawings, edits and undo
behaviour, with the same rendered result once a gesture settles.

## Limits

- Tools construct the next document by cloning the current one and `accept` replaces it;
  that one staging clone remains (it is the existing tool architecture, and removing it
  needs `Document.elements` itself shared, which was deliberately not done). Draft
  creation, draft clones, script rollback snapshots and script rebases copy nothing;
  the win is removing every other whole-document clone per call plus the quadratic
  scans and repeat arrow routing around it.
- `Draft::base` is not restored by a call checkpoint: it is a shared snapshot that no
  tool changes; only the script engine rebases it, between calls, and that engine
  already rolls the whole draft back on failure.
- Remembered arrow bounds follow the validated fingerprint's contract: a change made
  behind the draft's back that keeps the element count and allocations (an in-place
  field edit on an unshared snapshot) is not detected. Tools never do this; they
  stage and `accept`, which invalidates exactly what the change reaches.
- A tool that mutated `draft.document` in place (none do; they go through `accept`)
  would not roll its document back. External code that pushes elements into
  `draft.document` between calls is detected by the validation fingerprint and fully
  validated on the next accept.
- Numbers below are debug-build, in-process (`canvas_api::call`) timings on one machine;
  they are for before/after comparison, not absolute expectations.

## Workload sizes - read this before comparing labels

The bench harness sizes (100 / 500 / 1000 / 5000) are **shape counts**: each workload is
N labelled rectangles plus N-1 bound arrows, i.e. 2N-1 stage elements (199 / 999 / 1999 /
9999). Docs or baselines that label these simply as element counts overstate element
counts by about 2x. In `bench/baselines/perf.json` the field named `elements` is
this requested shape count N; the drawing's true element count is the sibling
field `elements_seen` (2N-1). The harness README and `perf.py` docstring say the
same.

## Measuring

Ignored regression harness in `src/canvas_api/draft.rs` (`perf_workloads`): builds the
workload above through `canvas.shapes` in batches of 200, then reads `canvas.get_state`,
printing `PERF ...` lines to stderr.

```sh
cargo test --locked --bin crtalo perf_workloads -- --ignored --nocapture
```

Before/after on this machine (debug build, same harness):

| shapes (elements) | build before | build after | get_state before | get_state after |
|---|---|---|---|---|
| 100 (199) | 72 ms | 33 ms (2.2x) | 5.3 ms | 0.9 ms |
| 500 (999) | 778 ms | 182 ms (4.3x) | 90 ms | 2.7 ms (33x) |
| 1000 (1999) | 3,119 ms | 330 ms (9.5x) | 335 ms | 4.3 ms (78x) |
| 5000 (9999) | 133,578 ms | 4,371 ms (31x) | 7,016 ms | 22.7 ms (309x) |

Build is shapes batches + arrows batches through `canvas.shapes`; get_state is one
summary read. Remaining build cost at 5000 is dominated by cloning the document to
stage each batch and by the per-batch index/diff passes in `accept`, which are linear
in the document size; the quadratic terms (per-arrow index builds, per-element scans,
all-pairs overlap checks) are gone.

### Snapshots and remembered bounds (this change)

Same harness, same machine, debug build. The `before` column is the harness above
on the pre-snapshot code; `query_arrows_ms` is new (average of ten
`get_state` queries for kind `arrow` — the first remembers every arrow's bounds,
the rest reuse them). Build and summary times move run-to-run under load on this
shared machine and are unchanged within that noise; the clone and query figures
are the structural wins.

| shapes (elements) | draft clone before | draft clone after | get_state after | query arrows after |
|---|---|---|---|---|
| 100 (199) | 0.1 ms | 0.0 ms | 0.8 ms | 4.1 ms |
| 500 (999) | 0.3 ms | 0.0 ms | 2.1 ms | 11.1 ms |
| 1000 (1999) | 0.7 ms | 0.1 ms | 3.1 ms | 12.9 ms |
| 5000 (9999) | 3.6 ms | 0.3 ms | 6.4 ms | 27.8 ms |

Before this change the query built one whole-document index per element
(quadratic insertions at 9,999 elements) and routed every arrow on every
refresh; that pass is now one index plus remembered bounds, linear in the
drawing. Not re-measured for the table above, so no before number is claimed
for it. A script's rebase between inner calls was one whole-document clone per
call (the same cost class as one half of the draft-clone column); it is now a
snapshot assignment.

Realistic targets (same harness, debug build, one unloaded machine):

- Draft clone and script rebase stay sub-millisecond at 10,000 elements
  (allocations for the non-document fields only).
- `get_state` summary under ~10 ms and an arrow-only query under ~30 ms at
  9,999 elements, scaling linearly from there.
- Build of a 9,999-element drawing through batched `shapes` calls in a few
  seconds at most; the remaining cost is the one staging clone per accepted
  batch, which removing would need shared `Document.elements`.
- A script making hundreds of inner calls on a large drawing spends its
  document clones only on the calls that change something (one staging clone
  each), never on rebases, rollbacks or read-only refreshes.
