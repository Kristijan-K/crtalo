# Headless storage: layout, locking and revisions

The headless service (the crtalo-headless MCP server) persists each drawing as an
editable document plus a private job record. This page is the storage contract:
where the code lives, what serializes what, and how callers use revisions. It is
documentation for integrators; the shipped user docs link to it later.

## Module layout

src/canvas_api/headless.rs is loaded by src/service.rs as the staged module and
is now only the routing root. Each concern is one file under src/canvas_api/headless/:

| File | Owns |
|---|---|
| persistence.rs | The on-disk record (Stored), baseline snapshots, load with conflict detection, save/commit, owner-approved conflict recovery (accept_external), file leases (claim_for_writing), preview invalidation. |
| lifecycle.rs | crtalo.open, i.e. canvas_open (create, adopt, reopen), project-name claims, import_copy, and the read-side tools list, wait, stamps, open_in_editor. |
| script_tx.rs | The script tool as a transaction: journal file tying script sidecars to a revision, and crash recovery of that journal. |
| export_orch.rs | Still and video exports of one drawing at one revision. |
| dispatch.rs | The tool_as routing table the service calls, and the shared one-drawing call path for edit tools. New tools are added by routing here to a function in a sibling module. |
| tests.rs, project_tests.rs | Service-level integration tests (job folders, project folders, conflicts, concurrency). |

## Concurrency contract

Three independent mechanisms, each scoped as narrowly as possible:

1. **Catalogue lock** (Service::catalogue_lock, in service.rs). Serializes only
   *publishing a job in the catalogue*: adopting a project file (scan-and-create must
   be atomic, or two jobs would record one file) and claiming a project file name
   until its location.json and job record are written. It is never held during
   scripts, rendering, exports or other drawing IO. A name claim also treats
   already-published locations as taken (claim_project_location scans job folders),
   so the lock can be dropped as soon as the location is written, before the first
   save. The legacy create_drawing path (submit in service.rs) follows the same
   rule: the guard is held from claim until the queued job record is published, then
   dropped before the worker renders.
2. **Per-drawing lock** (Service::drawing_lock). One mutex per drawing id, resolved
   through a brief map lock that is never held during drawing work. Every
   read-modify-write path for a drawing (edits, scripts, exports, metadata changes,
   preview writes) holds its drawing's lock for the whole operation; unrelated
   drawings proceed in parallel. A video export releases it while its worker renders
   (the job record reads running, so edits are refused meanwhile) and re-acquires
   it only to publish the finished job.
3. **Document file lock and leases** (unchanged). The flock from
   persistence::lock_document serializes writers across processes, and the file
   lease registry still refuses headless writes while an editor window holds the
   drawing. Conflict checks on load (record digest vs. editable file, baseline
   checks) are unchanged and run under both locks.

Read paths: get_state/look on a drawing serialize with that drawing's writers
(a consistent snapshot), but never wait on another drawing. wait and the HTTP file
routes are lock-free (job records are replaced atomically). list does not stall
behind a busy drawing in this service: it reports the drawing with status "busy"
from its record instead of waiting for that drawing's lock. (A writer in another
process can still delay the one list entry it is writing, via the file lock.)

Proved by tests in headless/tests.rs: a_busy_drawing_does_not_block_reads_of_an_unrelated_drawing
(holds one drawing's lock and the catalogue lock, reads and lists another drawing,
and shows the busy drawing listed as busy), and
concurrent_edits_to_one_drawing_serialize_on_its_lock (two racing edits at one
revision: exactly one saves). service.rs unit tests cover per-drawing lock identity
and pruning of dead lock entries.

## Revisions and metadata changes

Every save is a new revision, and revision counts saves at the granularity
of accepted mutating calls: a direct edit call is one revision, while a
script program advances once per mutating inner tool call (read-only calls
and pure `layout.*` helpers advance by zero), so a program's revision can
jump by more than one even though it saves once. A script run that changes
only its sidecars (library, memory, TS session or checklist) keeps the revision. Its journal names
the sidecar generation instead, and the generation file is its commit point (see Script transactions). Reopening with size, paper or mode is a metadata
change and follows the same rule:

- It requires the drawing's current revision. Without it, or with a stale one, the
  call is refused and nothing is written.
- With it, the change commits as one new revision through the normal save path.
- A mode-only or paper-only change keeps the current page size; only an explicit
  size resizes.

    return crtalo.open({id: '<id>', size: [800, 600], revision: 3})
    return crtalo.open({id: '<id>', mode: 'diagram', revision: 4})

The reply's revision is the new revision; use it for the next edit. Reopening with
the values the drawing already has is not a change and does not bump the revision
(a given revision is still checked when present).

## Preview invalidation

A commit (any revision-changing save, including metadata changes and conflict
recovery) deletes the cached preview.png and review.json and clears the job's
PNG/video pointers, so no stale rendering of the old page, paper or mode can be
served as current. wait only attaches a preview picture when the job's PNG is
that preview itself. A subsequent look (or an export) writes a fresh preview and
re-points the job.

## Conflict recovery (unchanged contract)

load never silently reconciles a file that differs from its record; it reports a
conflict with the recorded revision and the exact digest of the current file. After
the owner approves that exact file:

    return crtalo.open({id: '<id>', accept_external: true, revision: <recorded_revision>, external_digest: '<digest from the conflict>'})

Recovery bumps the revision, preserves backups of the old record and document, and
invalidates the preview as above.

## Script transactions

A run that changes an element writes a journal (script-transaction.json) before the drawing and
its sidecars are saved. The journal names the drawing revision before and after, and recovery on
load picks the checkpoint matching the revision the drawing file shows, so a crash cannot mix the
old drawing with the new sidecars.

A run that changes no element but saves sidecars writes the same journal, with the sidecar
generation before and after instead. script-generation holds the committed generation (absent
means 0). The generation file, written after the journal, is the commit point: if it names the
"after" generation the new sidecars win, otherwise the old ones do, and the drawing revision does
not move.

The sidecars themselves (script-library.js, script-memory.json, script-session.bin,
script-spec.json) live in this private job folder, never inside the drawing file: copying or
moving the .rune-canvas.json alone does not carry library, memory, session or checklist with it,
and a fresh job for the same file starts with empty script state. Scoped (editor/live) runs write
no sidecars at all. The script engine itself is out of scope here; only its storage transaction
moved.

## Limitations

- The catalogue lock is in-process. Two services (or a service and an editor)
  creating project drawings with the same title concurrently can still race on the
  file name; the first save uses create-new semantics and refuses to overwrite, so
  the loser fails loudly rather than corrupting a file.
- A creation that fails after its location is published leaves that job folder (and
  its reserved name) behind. The file, if written, stays adoptable with
  crtalo.open + folder + file; the name is skipped by later claims.
- Reads of one drawing serialize with its writers by design; there is no snapshot
  read that observes a drawing mid-script.
- list entries for drawings being written by another process wait on the document
  file lock, as before.
