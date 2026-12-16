# Finishing Live Share, persistent links and merge: design

**Status: built for 0.14.0 (2026-12-16); Tracks A–C below are integrated.** Follows [persistent-share-links.md](persistent-share-links.md) and
[merge-drawings.md](merge-drawings.md), which are built on `main` (fb3d940) with the gaps listed here.
Three tracks, split so they touch different files where possible. The per-track status notes below record what was built on each branch.

## Track A: merge inside live sessions

**Status (2026-12-16, `feat/live-merge`): done.** Items 1–4 are implemented and every test listed under Track A exists and passes. Not done: a picture of a second peer's window with the claim frame (no offscreen path joins a room), so the frame was checked on the merging window only. Two choices made while building it: a reconnect's review holds its claim with the name "Merging Your changes while reconnecting"; and stopping the review's job in the Jobs list cancels the review. A merge's AI box temporarily releases the review's claim and takes it again after (`reclaim_merge`), because the box's job would otherwise queue behind its own review.

1. **Others see a merge in progress.** While a person reviews a merge in a quick room or a persistent
   link room (host, owner or editing guest), the review takes one room claim: an `Area::Region` that is
   the union of the review's changed areas (all hunk boxes and applied changes), labelled
   **"Merging <their title>"**, through the same path AI jobs use (`request_local_ai_claim` /
   `AiClaimRequest`). Everyone sees the dashed frame; their edits inside it are refused until the
   merge ends, exactly as for an AI claim. **Apply** sends the result as one op and releases the claim;
   **Cancel** releases it. A merge cannot start in a view-only or ended window (refused with its
   message). If the claim is queued behind another, the review shows "Waiting for <job>" and Apply is
   disabled until it runs.
2. **Save local copy records its source.** Save local copy (and the Open/Stay copy) writes a fork with
   `how: LiveCopy`, `by` = display name, base = the room's last confirmed document
   (`collab.confirmed_doc`), via `merge::lineage::fork`. The copy then merges back three-way.
3. **Edits during a reconnect.** When a guest reconnects and the room changed any element the guest's
   unconfirmed edits also touch, the guest does **not** resend blindly: its window opens the merge
   review with ours = the room's current document, theirs = the guest's local document, base = the
   last confirmed document, titled "Your changes while reconnecting". Apply sends one op; Cancel
   drops the unconfirmed edits (after a confirm: "Discard N changes?"). When nothing overlaps, resend
   as today.
4. **Persistent link entry.** Each row in **File → Live connections** gets **Merge a copy…**: it opens
   the drawing as owner (if no window has it) and starts **Merge drawing…** on it.

Tests: claim visible on a second peer and released on Apply/Cancel; another peer's edit inside the
claim refused; merge refused when view-only/ended; Save local copy has a LiveCopy fork whose base
matches the room state, and merging it back is three-way; reconnect with overlapping edits opens the
review and does not resend; reconnect without overlap resends; Merge a copy… opens the review.

## Track B: lineage everywhere and engine gaps

**Status (2026-12-16): built on `feat/lineage-gaps`, items 1–5.** Tests: `merge/track_b_tests.rs` (engine and CLI),
`canvas_api/headless/merge_tests.rs` (import copy round trip, `from` in the apply record) and `app/merge_tests.rs`
(the queue). Notes on what was decided:

- Item 2: `from` is absent from the file when the other drawing has no id (null in the design); `label` is its title.
- Item 3: a three-way merge drops `base_doc` from the result. The base manifest stays, so the record of the copy's origin is kept.
- Item 4: the reference table already listed a chart's `data_from`. The merge now also ends a chart's link when a choice removes its table: the chart keeps the table's last rows (as deleting a table does). A master or named style removed on one side while elements on the other side still use it is a library conflict (kept by default); taking the removal detaches those elements.
- Item 5: the command line stops at the first file with conflicts (nothing written); `--base` takes exactly two drawings. The window adds drawings with **Add to merge**, then **Merge** (double-click merges one).
- Hashes (reported after item 5): an element hashed in memory differed from the same element read back from a file when it had the retired plan default fill, so an unchanged copy merged back with changes. Lineage now hashes each element in its loaded form (`scene::retire_default_fill`), in the manifest, the document hash and the embedded base. The pinned element hash changed (`ec1af2d8dc0e8060` to `616b4a686d439439`) because that element has the default fill, which a load retires: the canonical form changed on purpose. Lineage is unreleased, so no saved file carries the old hashes.
- Limit: a copy made from a file with no drawing id cannot merge back three-way into that file, which never gets an id.

1. **`crtalo.import_copy` writes a fork** (`how: ImportCopy`, base = the source file's content) so an
   imported copy can merge back three-way.
2. **Merge records name their source**: `MergeRecord.from` = the other drawing's `drawing_id` (or
   `null` for unrelated), and `label` = its title. Engine, CLI, UI and `canvas.merge.*` all write it.
3. **A copy forgets its base once merged back** (design §3): when ours is the drawing a copy was
   forked from and the merge is three-way, the result does not keep the copy's `base_doc`, and the
   copy's next fork records a fresh one.
4. **Dangling references are conflicts**: a chart whose `data_from` table (and any other reference the
   references table lists) was deleted on the other side becomes a conflict hunk, never a dangling link.
5. **Several files at once**: `crtalo merge OURS THEIRS... ` merges each in turn (unrelated ones placed
   in a row); the window's **Merge drawing…** accepts several files and reviews them one after another
   ("2 of 3").

Tests: import_copy fork round trip and three-way merge back; `from` present everywhere; base_doc dropped
after merge back; deleted table vs chart is a conflict; CLI with three files (exit codes); UI queue of
two files.

## Track C: polish and test gaps

**Status (2026-12-16, branch feat/polish): built; items 1–6 done.** Item 5 differs from the plan: the window's Install and Start buttons run `crtalo service install|start` through an injectable `ServiceCommand` (`src/app/share_links.rs`), and the tests use a fake for it. They do not go through `service_manager`'s `Runner` trait. Item 6 was checked by hand in a sandbox (pictures in `target/sandbox/`, see `docs/features/live-share.md`, "Checking it by hand").


1. **"deleted by them" tag** sits above the ghost's top-left corner (outside it), never over content;
   same for other change tags.
2. **`canvas.merge.look` captions**: each panel captioned **Before** (or "No shared history") · **Ours** ·
   **Theirs**, drawn into the picture.
3. **`--snap` honours `--join`** (and persistent links), waiting until connected or rejected, so a
   guest or owner window can be snapshotted.
4. **Service port override for sandboxes**: `CRTALO_SERVICE_PORT` (env) is used by the window's
   ServiceBackend, the `crtalo share` CLI and `bridge::target` before the installed port. Documented in
   docs/cli.md.
5. **Tests for Start service / Install**: drive `service_manager`'s `Runner` trait with a fake so the
   Live connections and banner buttons are tested without touching the real service.
6. **Owner window picture**: with 3 and 4, snapshot an owner window (sandbox `CRTALO_HOME`, sandbox
   service on a spare port, one guest joined) with the Share popover showing "Live via Crtalo service"
   and the participant; and a guest window. Kept as a documented manual check in docs/features/live-share.md.

## Integration

Each track works on its own branch from `main`, commits and stops. The integrator reviews, runs a
real sandbox check (`CRTALO_HOME` + spare port), combines the three on one branch, runs the full suite
and queues that branch.
