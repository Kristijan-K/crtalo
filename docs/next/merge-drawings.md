# Merge drawings: design

**Status: built for 0.14.0 (2026-12-16), phases 1–5 in §11; the git merge driver (§10, phase 6) is not built.** The body below is the 2026-12-15 proposal as decided, kept as the design record; §11 is the plan as written, not a status report. Sits beside Live Share
([features/live-share.md](../features/live-share.md)) and persistent links
([persistent-share-links.md](persistent-share-links.md)).

## 0. In short

Someone saves a copy of a drawing, edits it on their own, and later wants their work back in the
original. Or two people each made a drawing and want them in one. **Merge drawing…** takes any other
drawing and puts it on top of the current one. There is one command; Crtalo works out the
difference itself:

- **Different drawings:** their content is added as one group in free space beside yours.
- **Versions of the same drawing:** both sides' changes are combined, like a git merge. What only
  one side changed is applied on its own; what both sides changed differently is a **conflict**,
  shown as a box on the canvas where you pick **Ours**, **Theirs**, **Both** or **AI merge**.
- Nothing changes until you press **Apply merge**, and the whole merge is one undo step.

The same merge works between two local files, in a quick Live Share room, on a persistent link,
and from an agent over MCP (§8). To tell "same drawing, forked" from "different drawing" reliably,
the file gains a small **lineage** record (§3).

## 1. What exists

- Elements have ids, and the element list is the z-order. Ids are short and readable (`h_mon`,
  `rect-12`): a headless draft uses `<prefix><n>`, the editor `<prefix>-<n>`
  (`canvas_api/draft.rs::new_id`). **Two forks can both create `rect-12` for different things**, so
  "same id" does not mean "same element" without more information.
- `collab::SyncDelta::between(before, after)` already computes an element-level diff (upserts,
  deletes, z-order, meta, library) and `SyncDelta::apply` applies one.
- Paste already gives elements fresh ids and rewrites their references (`src/app/clipboard.rs`);
  components do the same (`components.rs`).
- Pictures are files named by their content hash, so two drawings' pictures merge by copying the
  missing ones.
- Workspaces (`crtalo.workspace.*`, `headless/workspace.rs`) hold an uncommitted copy over many
  calls, with a lease shown in an open window. Claims show other people's work areas in a room.
- Nothing records where a drawing came from. A **Save local copy** in a room is a plain **Save as**.

## 2. Words

- **Ours**: the drawing that is open, which the merge changes.
- **Theirs**: the drawing merged in. It is only read.
- **Base**: the state both started from, when it can be found.
- **Change**: one element (or the meta, or one library entry) that differs from the base.
- **Conflict**: an element both sides changed differently, or one side changed and the other
  deleted. Several related conflicts (one group, or a shape and its bound arrows) form one **hunk**,
  shown as one box.

## 3. Lineage: what the JSON must start keeping

New fields, all optional, so older files still open and older builds ignore them (they are not
added to `requires`):

```json
"meta": {
  "lineage": {
    "drawing_id": "d_7f3c9a1e2b4d",
    "fork": {
      "from": "d_7f3c9a1e2b4d",
      "at": "h_91ac04f2b7e3d5a8",
      "unix_ms": 0,
      "by": "Ana",
      "how": "live-copy"
    },
    "base": {
      "elements": { "h_mon": "9c1e44a0", "h_scr": "03bd71fe" },
      "order": ["h_mon", "h_scr"],
      "meta": "5e0a9b12",
      "library": { "component:card": "77aa01c3" }
    },
    "merges": [
      { "from": "d_7f3c9a1e2b4d", "at": "h_…", "unix_ms": 0, "conflicts": 4 }
    ]
  }
}
```

- **`drawing_id`**: made once when a drawing is created; kept by **Save as**, a Live Share local
  copy, a download and `crtalo.import_copy`. **Duplicate as new drawing** gets a new one. Every
  copy is a fork that can be merged back; any drawing at all can be merged in, with or without
  lineage (§4).
- **`fork`**: written when a copy is made: which drawing, which state (a content hash of the
  whole drawing), when, who, and how (`save-as`, `live-copy`, `download`, `import-copy`,
  `offline`).
- **`base` (the fork manifest)**: for the state at the fork, the content hash of every element,
  the element order, the meta and each library entry. About 20 bytes per element. With it the merge
  knows, for each element, whether ours changed it, theirs changed it, or both, and whether an id
  present on both sides is the same element or two separate additions.
- **`merges`**: the last 20 merges, for the record and so a second merge of the same copy starts
  from the right base.

### Content hashes ("preserving details")

A hash is only useful if the same element always serialises the same way. So:

- **Canonical form** for hashing: the element's JSON with keys sorted, `viewport` and transient
  fields left out, floats written with at most 3 decimals and `-0` as `0`. The saved file keeps
  its current layout; only the hash uses the canonical form.
- The hash is the first 8 bytes of SHA-256 (16 hex characters), the same function on every engine
  (Rust and the TS script engine). A test pins the hash of a fixture element so a serde change that
  would break lineage fails loudly.
- **Order is meaning.** The element array stays the z-order, and nothing may sort or rewrite it on
  save (no "tidy" pass reorders it). Library lists keep their order too.
- **Ids are never reused within a drawing.** A deleted id is not given to a new element in the same
  lineage: `new_id` skips ids in `base` as well as those on the canvas.

### Full base snapshots (local, optional)

The manifest tells *which* elements changed. To combine two changes to *different fields* of one
element (you moved it, they recoloured it) the merge needs the base element itself. So the app and
the service also keep **base snapshots** in the data folder, keyed by content hash:

```
<data>/lineage/<drawing_id>/<hash>.json.zst     whole-drawing snapshots, zstd
```

written at every fork, every merge and every 50th save, kept 90 days or 200 per drawing. When the
base snapshot is found, both-changed elements are merged field by field and conflict only on the
same field. When it is not (the copy came from another computer), both-changed elements are
conflicts, which is still correct, just less automatic.

So **every copy carries its own starting point**: Save as, Save local copy, a download and
`import_copy` embed the base snapshot in the copy (`meta.lineage.base_doc`, zstd + base64), so a
copy made or edited on another computer still merges field by field. Only copies carry it, never
the original drawing, and a copy drops it once it has been merged back (its next fork records a
new one). Compressed, it adds roughly a third to the file; a copy over 64 MiB with it keeps only
the manifest and says so.

## 4. Deciding what kind of merge it is

| Finding | Kind | What happens |
|---|---|---|
| Theirs has a `fork` from ours (or ours from theirs, or both from one `drawing_id`) and a base manifest matches a known state | **Three-way** | §5 |
| Same `drawing_id`, no usable base (lineage lost, older build) | **Two-way** | Same id and same hash: same. Same id, different content: conflict. An id on one side only: added. Nothing is deleted automatically. |
| No shared lineage, but at least 30 % of their elements match ours by content (same kind, label and geometry, ignoring ids) | **Matched two-way** | Matched pairs are treated as the same element; the rest as two-way. Offered as a choice: "These look like versions of the same drawing." |
| No shared lineage, no match | **Compose** | Their content is added beside ours (§6). |

The analysis is shown before anything changes: "Same drawing, Ana's copy from 3 days ago. 23
changes from them apply cleanly, 4 conflicts." The person can still choose **Add as separate
content** instead.

## 5. Three-way merge rules

Per element id, with B = base hash, O = ours, T = theirs:

| B | O | T | Result |
|---|---|---|---|
| x | x | x | unchanged |
| x | x' | x | take ours |
| x | x | x' | take theirs (auto) |
| x | x' | x' (same) | take either |
| x | x' | x'' | **conflict**, or field-merge when the base snapshot exists |
| x | gone | x | deleted |
| x | x | gone | delete (auto) |
| x | gone | x' | **conflict**: deleted here, changed there |
| x | x' | gone | **conflict**: changed here, deleted there |
| — | new | — | ours added |
| — | — | new | theirs added (auto) |
| — | new | new, same id | **two additions**: theirs gets a fresh id, both kept |

- **Field merge** (with the base snapshot): fields are compared one by one (`x,y,w,h` count as one
  "geometry" field, `points` as one, `style` key by key, `label`, `bindings`, `group`,
  `parent`, …). Different fields changed on each side combine; the same field changed on both is
  a conflict for that field only.
- **References:** an element is added only if what it points at exists in the result (`bindings`,
  `parent`, `group`, chart table rows, scene members, component instances). If it points at
  something the other side deleted, that is a conflict, not a dangling reference. One reference
  table (`scene::references(&Element)`) lists every id-bearing field; a test fails if a field
  holding an id is added to `Element` without being listed.
- **Fresh ids** rewrite every reference to them, using the paste remapper.
- **Z-order:** a three-way merge of the id lists (base order, our order, their order), as diff3 does
  with lines. Where both reordered the same run, ours wins and the hunk notes it.
- **Meta and library:** the same rules per key (title, paper, palette, slides) and per component,
  token or named style, by id.
- **Pictures:** the ones theirs uses and ours lacks are copied in, each checked against its hash.
- **Spatial overlap:** an element they added that overlaps one we added (both drew in the same
  spot) is not a conflict by the rules above, but it is flagged as an **overlap hunk** so the person
  can keep both, move theirs aside or keep one.

## 6. Unrelated drawings

- Their elements get fresh ids where they collide with ours, references rewritten.
- They are placed as one group, inside a frame titled with their drawing's title, in the first free
  area to the right of our content (gap 160), unless the person drags the ghost somewhere else
  before **Apply** (as paste places).
- Their components, tokens and named styles are added; a name already used gets " (2)".
- Several files at once: **Merge drawing…** accepts more than one; each is placed in turn, in a row.
- The result's lineage records the compose in `merges`; their `drawing_id` is not adopted.

## 7. Reviewing in the window

### Starting

- **File → Merge drawing…** and the Command Palette ("Merge drawing", also found by "compose",
  "combine", "add drawing", "diff"). It opens the file chooser (several files allowed), with a
  sidebar entry for **Live sessions** (a room you are in, §8) and **Recent copies** (files whose
  `fork.from` is this drawing, found in the recent list).
- Dropping a `.rune-canvas.json` on the canvas asks **Open** or **Merge into this drawing**.
- Also **Compare with…**: the same review, read-only, to see the differences without merging.

### The merge review mode

The canvas shows the **result** as it would be after Apply, with change marks:

- green outline: added (theirs); blue: changed by them and applied; red dashed ghost: deleted by
  them; orange box: a **conflict hunk**, numbered.
- A **Merge panel** on the right (like a git file list): the summary line, filters (All, Conflicts,
  Theirs, Ours), and one row per hunk and per applied change. Clicking a row frames it.
- **The box** of a hunk is the bounding box of every element in it, on all three sides (base, ours
  and theirs, so a moved element's old and new places are both inside), plus a margin of 10 % of
  its size and at least 32 px. It grows if a choice (Both, AI, Edit) needs more room, and it is
  the hunk's claim area in a live room.
- Each conflict box on the canvas has a small bar:
  **Ours · Theirs · Both · AI merge · Edit**. The box shows the current choice live. Hovering the
  choices previews them in place. **Compare** opens a three-up view in the box (Base · Ours ·
  Theirs, or a swipe slider between Ours and Theirs, or onion skin).
- **Edit** lets the person change the result by hand inside the hunk; it then counts as resolved.
- Applied (non-conflict) changes can be reverted one by one ("Keep ours") from the panel.
- Bottom bar: **Take all theirs**, **Take all ours**, **AI merge all conflicts**,
  **Apply merge** (enabled when no hunk is unresolved; or "Apply and keep ours for 2 unresolved"),
  **Cancel**.
- Apply commits the result as **one** history entry ("Merged Ana's copy"), updates lineage and
  saves. Cancel leaves the drawing as it was.

The review is held as a draft (in the service, a workspace; §8), so closing the window keeps it:
reopening the drawing asks "Continue the merge with Ana's copy?".

### AI merge

**AI merge** on a hunk (or all) starts an AI job, as the AI panel does, with a claim on the hunk's
area. The agent gets the base, ours and theirs elements of the hunk as JSON plus a picture of each,
and the drawing's surroundings, and returns merged elements through the same `canvas.merge`
functions an outside agent uses (§9). Its answer becomes a fourth choice, **AI**, shown in the box;
it is never applied without the person choosing it (or **Apply** with AI choices selected). The AI
works only inside the hunk's box (above): it may move, change, add or remove elements there, and a
result that touches anything outside the box is refused and retried once. The
prompt asks it to keep both sides' intent: positions from whoever moved, text from whoever wrote,
and to say in one line what it did, shown under the choice.

## 8. Where it works

| Situation | How the merge runs |
|---|---|
| **Two local files** | **Merge drawing…** in a window; the CLI (§10) without a window. |
| **Quick Live Share room** | Anyone who can edit merges into the room's drawing. The review is local to that person; the room sees a claim frame "Merging Ana's copy" over the affected area so others avoid it; **Apply** sends the result as one op (`SyncDelta`), refused in a view-only room. |
| **Persistent link** | The same as a room. The owner can also merge from **File → Live connections → Merge a copy into this link**. |
| **Guest's local copy** | **Save local copy** in a room writes a separate file: a fork (`how: live-copy`, base = the room state at that moment). While the session is still live, Crtalo asks **Open the local copy** (leave the room and edit the file) or **Stay in the live session** (the copy is saved and left alone). Either way they are two different files from then on; the copy can be merged back into the room or the host's file with three-way rules. |
| **Session ended** | When a quick session or persistent link ends for a guest (host stopped, kicked, link paused, revoked or expired), the guest's window turns **read-only**, showing the last synced state with "Session ended · Save a local copy to keep editing". Editing again means saving a local copy, which can be merged back later. A paused link that is resumed makes the window live (and editable) again. A short drop while reconnecting is not an end: edits are kept and resent as today. |
| **Edits during a reconnect** | Today a reconnecting guest resends unconfirmed edits blindly. With lineage, if the room changed the same elements meanwhile, the window offers **Review my changes** and runs a merge (ours = room, theirs = the guest's state) instead of overwriting. Ended sessions are read-only, so this only covers a drop that reconnects. |
| **Agents (MCP)** | Script functions in §9, on a workspace, with `crtalo.ask` to hand a hunk to the person. |
| **Open in a window from MCP** | `crtalo.open_in_editor` on a drawing with a pending merge opens the review mode on it, so an agent can prepare a merge and the person finishes it. |
| **git** | An optional git merge driver (§10) so a `.rune-canvas.json` in a repo merges three-way on `git merge`. |

## 9. MCP script functions

A merge in the service is a workspace (`crtalo.workspace` machinery) that holds ours, theirs, the
base and the choices; it is not saved into the drawing until `apply`.

```js
// in a drawing run
const m = canvas.merge.begin({ from: { path: "/abs/copy.rune-canvas.json" } })
//   from: {path} | {drawing: id} | {snapshot: hash}; mode: "auto" | "compose" | "compare"
// → { merge, kind: "three-way"|"two-way"|"matched"|"compose",
//     applied: 23, conflicts: [{ hunk: 1, ids: [...], kind: "both-changed", area: [x,y,w,h],
//                                fields: ["style.fill"], base, ours, theirs }], overlaps: [...] }
canvas.merge.look({ hunk: 1 })               // picture: base | ours | theirs side by side
canvas.merge.resolve({ hunk: 1, take: "theirs" })        // "ours" | "theirs" | "both"
canvas.merge.resolve({ hunk: 2, elements: [ /* merged */ ] })
canvas.merge.status()                        // unresolved hunks, current result summary
canvas.merge.apply({ unresolved: "ours" })   // one revision; refused while hunks are open unless told
canvas.merge.abort()
```

- Reading another file follows `import_copy`'s rules: the path must be under an allowed import
  folder (or be a drawing the service already holds); nothing is written beside it.
- `await crtalo.ask({question, hunk})` pauses the run for the person (shown in the window's review
  if open), and resumes with their choice.
- Service level: `crtalo.merge.analyze({ours, theirs})` says what kind of merge it would be and how
  many conflicts, without starting one.
- Registry entries, both engines, `functions.md` examples and service-level tests, as every new
  script function needs.

## 10. CLI

```
crtalo merge <ours> <theirs> [--base <base>] [--out <file>] [--take ours|theirs] [--separate] [--json]
    exit 0: merged cleanly; 1: conflicts left (written to <out> as a pending merge); 2: error
crtalo merge --review <file>          open the window on a pending merge
crtalo merge-driver %O %A %B          for .gitattributes: *.rune-canvas.json merge=crtalo
```

A pending merge in a file is `meta.lineage.pending` (theirs, base and the open hunks); opening that
file starts the review. Older builds ignore the field and show ours.

## 11. Phases

1. **Lineage.** `drawing_id`, `fork`, the base manifest, canonical hashes, no id reuse, base
   snapshots; written by Save as, Live Share copy, import_copy. No merge yet, but every copy made
   from then on can be merged later.
2. **Merge engine.** Kind detection, three-way and two-way rules, field merge, references, z-order,
   library, pictures, compose placement, `scene::references` with its completeness test; the CLI.
3. **Review UI.** File → Merge drawing…, palette, drop, the review mode, hunk boxes, compare views,
   Apply/Cancel as one undo step, Compare-only mode.
4. **MCP and AI.** `canvas.merge.*`, `crtalo.merge.analyze`, AI merge on a hunk, open_in_editor
   on a pending merge.
5. **Live Share.** Merging into a room with a claim, Save local copy as a fork, offline-changes
   review on reconnect, persistent-link merge entry.
6. **git driver** and matched two-way for files without lineage.

## 12. Tests

- Each row of the §5 table, as a unit test on small documents.
- Two forks both creating `rect-12`: both kept, theirs renamed, its arrows follow.
- Field merge: moved here, recoloured there → both applied with the base snapshot; a conflict
  without it.
- Deleted here, arrow added there bound to it: a conflict, never a dangling binding.
- Z-order merge with reorders on both sides.
- Compose: id collisions, placement to the right, components renamed, pictures copied.
- Canonical hash pinned for a fixture element on both engines.
- Merge into a quick room: other peers see the claim, then one op; refused view-only.
- A guest's local copy merged back three-way after the room moved on.
- `canvas.merge.*` round trip on both engines, including a paused `crtalo.ask` for a hunk.
- CLI exit codes; the git driver on a real repo with a three-way change.
- Undo after Apply restores the drawing exactly.

## 13. Decisions and open questions

Decided (2026-12-15):

- One command, **Merge drawing…**. Any drawing can be merged in; the merge works out the difference
  (three-way, two-way, matched, or unrelated) on its own.
- Every copy, including a plain **Save as**, keeps lineage and can be merged back.
- Saving a local copy of a live session asks whether to open the copy or stay in the session; the
  copy and the session's drawing are two different files.
- A guest's window is read-only once its quick session or persistent link ends.

- Every copy embeds its starting point (the base snapshot), so merges are as automatic on
  another computer as on this one.
- A conflict box fits every element of the hunk, on all sides, plus a margin; AI merge works only
  inside it.

No open questions.
