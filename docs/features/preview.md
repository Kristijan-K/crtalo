# Edit previews and apply (headless MCP)

A preview dry-runs one headless edit — a drawing tool call, or a whole `script`
program — without saving anything. The reply shows what would change and carries
a one-shot `preview_token` (also returned as `commit_id`). Applying that token
commits exactly the previewed result; the script is never re-run.

## Preview an edit

Pass `preview: true` with the same arguments the edit normally takes, including
the current `revision`:

```js
// The program of a script call with preview: true, at the drawing's latest revision.
canvas.shapes({shapes: [{id: 'box', kind: 'rect', at: [5, 5], box: [80, 50]}]});
```

```js
// The same kind of call with on_error: "rollback" as well: the program is
canvas.shapes({shapes: [{id: 'b0', kind: 'rect', at: [0, 0], box: [80, 50]}]}); return 1;
```

The reply keeps the tool's own answer (for `script`: `ok`, `value`, `logs`,
`calls`, `engine`, ...) and adds:

- `preview: true` and `revision` — the drawing's current revision, unchanged
  because nothing was saved. The proposed revision is `after_revision`.
  For a script, `after_revision` advances once per mutating inner call exactly as a
  real run would (one batched `shapes` call is +1; three chunked `revise` calls are
  +3); a sidecar-only preview proposes no change to the revision. Applying lands on
  `after_revision`; the token is stale if the revision, file or sidecars move first.
- `preview_token` / `commit_id` — the token to apply, or `null` with
  `nothing_to_apply: true` when the run changes nothing.
- `added`, `modified`, `deleted` — element ids; `changed` is added + modified.
- `warnings` — the run's warnings, as a normal reply carries them.
- `before_image` / `after_image` — whether the reply's pictures are the rendered
  before and after pictures (in that order). If the renderer is unavailable the
  reply says so in `preview_image_error` instead of inventing a picture.
- `expires_at` — Unix seconds; tokens live 15 minutes.

Nothing is saved by a preview: not the drawing file or its record, not a
script's library, memory or TS session, not the review counters file, and not
the cached preview image. Images a previewed run places are staged in a private
folder beside the drawing and only join it when the preview is applied. A TS
script preview runs under a preview-scoped engine session key seeded from the
saved session, so the drawing's live session is not mutated either.

## Apply or discard

```js
// In a service-level run, with the token the preview reply gave:
return crtalo.preview.apply({id: '<drawing>', preview_token: '<token from the preview reply>'})
```

with `crtalo.preview.apply({id, preview_token})` in a service-level run, or with the
`script` call that has `apply_preview` set to the token and no `code`. Discard a
preview the same way with `discard: true`. `token` and `commit_id` are accepted
as aliases of `preview_token`.

Apply commits the stored draft and, for a script preview whose library, memory
or session changed, the stored sidecars through the same journaled transaction a
normal script run uses. The reply is the normal edit reply (new `revision`, the
preview's added/modified/deleted ids and warnings).

A token is 244 bits of randomness; only its SHA-256 hash is stored, in the drawing's private job folder. It applies exactly once, only to its own drawing, and only while all of
these still match the preview: the drawing's revision, the exact editable file
bytes, and the script sidecar checkpoint. An intervening edit makes it stale; an
external change to the file is reported as a conflict for the usual owner-approved
recovery; a fresh window lease refuses the write and leaves the token in place
for a later retry. Stale, drifted and expired tokens are discarded when refused.
At most four previews are kept per drawing (15-minute expiry); creating a fifth
evicts the oldest.

## Rules and limits

- `preview: true` is only for editing functions (`canvas.draw`, `canvas.fill`, `canvas.letter`, `canvas.shapes`,
  `revise`, `place`, `pins`, `scenes`, `callouts`, `layout_align`, `tidy`,
  `diagram`, `picture`, `edit_content`, `timeline_edit`, `chart_edit`) and for
  `script`. On `look`, `get_state`, `finish` and other tools that save nothing
  it is refused. `preview: false` is a normal call.
- A script preview requires `on_error: "rollback"` (the default in preview): a
  kept partial run has nothing defined to apply. A failed previewed script
  reports its error with `rolled_back: true` and no token.
- Previews are a headless-service feature. On a drawing open in a live window,
  and in the editor, `preview: true` is refused explicitly; editor previews are
  a separate feature. Applying never runs a script, so it works whether or not
  `CRTALO_SCRIPT` is on — but creating a script preview needs the script
  tool, which refuses while `CRTALO_SCRIPT` holds an off value.
- A script run that changes only its sidecars (library, memory, session or checklist) keeps
  the drawing revision, previewed or not. Its sidecars are saved through the sidecar generation
  (see storage.md), and a preview made against the old library, memory or checklist is refused
  as changed. Every TypeScript run re-saves the session, so a run in between that changed only
  the session does not make the preview stale: applying it keeps the drawing's newer session and
  the answer carries `session_kept_newer`. The Rust engine keeps no session, so its preview applies.
- A previewed `clear: ["memory", "library", "declarations"]` rides the token's
  sidecar checkpoint: the preview answer echoes `clear` with
  `clear_persisted: false` (nothing is saved yet), and applying the token
  persists the cleared pieces exactly as previewed. If a real run moves the
  sidecars first, the token is stale and its cleared checkpoint never replays.
