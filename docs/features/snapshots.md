# Copy-on-write document snapshots (internal)

Pure-engine work in `canvas_api::draft` (plus the refresh passes that read bounds
through it). No document-format, schema, tool-name or tool-argument changes: every
call that worked before behaves the same, including refusals, rollback, scope,
locks, ids and validation errors. The caches below are never serialized.

## What is shared

`Draft::base` and `Draft::document` are `Arc<Document>` snapshots.

- `Draft::new(document)` wraps the document once and shares it as both base and
  document: creating a draft copies nothing. (Callers that already cloned a
  document to hand in still pay their own clone; the draft adds none.)
- Cloning a draft shares both snapshots. The script engines' rollback snapshot
  (`let before = draft.clone()`) and the live window's copy-out therefore copy no
  documents; restoring one is an assignment back.
- `Draft::rebase()` (the script engine, between inner calls) makes the current
  document the new base by sharing it, not by `draft.document.clone()` per call.
- A tool stages its next document with `Draft::stage()` (the one intentional
  clone per accepted change) and `Draft::accept` wraps it in a fresh `Arc`;
  the previous snapshot moves into the checkpoint rollback slot as before.
  The base snapshot is never mutated, which is what scope/lock checks read.
- `Draft::document_mut()` is the copy-on-write escape hatch for the rare
  non-staging change (a page's paper on reopen, test setup): it clones the
  snapshot first only while it is still shared.

The editor `Store` history needs none of this: undo/redo already move documents
between the store and its stacks without cloning.

## Remembered arrow bounds

`Draft::bounds_with(index, element)` reports the same bounds as
`geometry::element_bounds_with`, with one shared index. Only arrows are
remembered (bounded to 16,384 entries, emptied when full, as the ink cache in
`geometry` does): every other kind's bounds are its own box, read directly.
Arrow bounds are the expensive ones to recompute (routing between bound shapes,
chart/timeline marks), and receipts, `coverage`, queries (`query::Context`),
the `get_state` summary, off-canvas/finish checks and script `erase` refresh
them again and again on one draft.

Validity is by dirty closure, not by comparing results:

- `Draft::accept` names the ids it changed or removed and drops remembered
  bounds for everything reachable from them: arrows bound to a changed shape,
  elements housed in a changed parent, and elements bound to a chart that
  reads its rows from a changed table (transitively). Untouched arrows keep
  their entries across calls — that reuse is the saving.
- A checkpoint rollback drops every remembered bound, so nothing computed for
  an undone document can be served for the restored one. Restoring a whole
  cloned draft (script rollback) restores its cache with it.
- A document changed behind the draft's back is caught by the same shape
  fingerprint the incremental validation uses (element count, elements
  allocation, snapshot allocation): a push or a copy-on-write replacement
  drops the entries. An in-place field edit on an unshared snapshot with the
  same shape is the known limit of that fingerprint, exactly as for
  incremental validation; tools never do this (they stage and `accept`).

## Limits

- Staging a changed document is still one deep clone per `accept`. Removing it
  needs `Document.elements` itself to become shared, which this change
  deliberately does not do.
- Headless saves still clone once per save (`Stored::from_draft`, the embedded
  file), once per call rather than once per inner script call.
- The bounds cache lives on the draft: a fresh draft per headless call starts
  cold, a script's many inner calls on one draft stay warm.

Measured effect and targets: see the snapshot section of
`docs/features/perf.md`.
