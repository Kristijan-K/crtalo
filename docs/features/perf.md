# Performance: cheaper tool calls on large drawings

Pure-engine work in `canvas_api::draft`, `canvas_api::shapes`, `canvas_api::mod::call`,
`scene::Document::validate` helpers, and connector bounds. No document-format, schema,
tool-name or tool-argument changes: every call that worked before behaves the same,
including refusals, rollback, scope, locks, ids and validation errors.

## What changed

- **`canvas_api::call` no longer clones the whole draft per call.** It takes a
  `Draft::checkpoint` (the small fields: revision, scope, selection, counters, the id
  counter, receipt, and so on). When a tool accepts a change, `Draft::accept` moves the
  pre-call document into a rollback slot instead of dropping it, so a failed call puts
  that document back. Read-only calls (`get_state`, `look`, `stamps`, ...) clone no
  documents at all. Host side effects (files written, renders requested) are not undone,
  exactly as before.
- **Indexed lookups inside batch operations.** `Draft::resolve` builds id/group indexes
  once per call instead of rescanning per name. The `shapes` tool builds document and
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

## Limits

- Tools construct the next document by cloning the current one and `accept` replaces it;
  that clone remains (it is the existing tool architecture). The win is removing the
  *second* whole-draft clone per call plus the quadratic scans around it.
- `Draft::base` is not part of a checkpoint: only the script engine resets it, between
  calls, and that engine already rolls the whole draft back on failure.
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
counts by about 2x. (The harness in `feat/r9-bench` is not merged yet; when it merges,
its README and `perf.py` docstring should say this.)

## Measuring

Ignored regression harness in `src/canvas_api/draft.rs` (`perf_workloads`): builds the
workload above through the `shapes` tool in batches of 200, then reads `get_state`,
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

Build is shapes batches + arrows batches through the `shapes` tool; get_state is one
summary read. Remaining build cost at 5000 is dominated by cloning the document to
stage each batch and by the per-batch index/diff passes in `accept`, which are linear
in the document size; the quadratic terms (per-arrow index builds, per-element scans,
all-pairs overlap checks) are gone.
