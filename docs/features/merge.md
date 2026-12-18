# Merge drawings

**File → Merge drawing…** (or "Merge drawing…" in the Command Palette; also found by "compose", "combine", "add drawing" and "diff") brings another drawing into the one you have open. Use it to take back the changes from a copy you edited on your own, or to put two drawings together.

**File → Compare with…** shows the same review without anything to apply. It is read-only: it opens straight into the review list, and the review footer says *Compare only · nothing can be applied*.

The window review and merge functions first shipped in 0.14.0. The redesigned review below — auto-apply for clean merges, the non-blocking Choosing panel, Ours/Theirs filters and previews, on-demand AI, the queue changes and the `auto_apply` option of `canvas.merge.begin` — is in the development build after 0.14.0 and not in the 0.14.0 tag.

## What happens

1. Pick the other drawing in the file dialog (headed **MERGE** or **COMPARE**), including another open drawing tab from the dialog's sidebar. The drawing you are merging into is refused. Several drawings can be chosen: see [Several drawings at once](#several-drawings-at-once).
2. Crtalo reads it and decides right away:
   - **Auto-applied, no review:** a blank canvas adopts the other drawing's content; a different (unrelated) drawing is placed beside yours as one framed group to the right; a drawing with no conflicts or overlaps merges cleanly (or reports that the drawing is already up to date when there are no new changes). The merge is committed at once as one undo step, and a non-blocking **Merge notice** banner confirms what happened (with **No conflicts** and an **Undo** button).
   - **Review needed** (conflicts or overlaps, or any compare): a non-blocking **Merge panel** opens on the right and the proposed result is shown on the canvas. There is no modal dialog: you can still pan, zoom and fit the canvas. The panel's first stage offers **Manual merge**, **AI merge** (on demand, only when there is a spatial conflict; shown as *AI merge (AI offline)* when no AI service is configured), **Place side-by-side** (commits the separate placement at once; not in compare) and **Cancel**.

   While the review is open, editing the drawing itself is paused (Apply or Cancel first); **Edit** on a conflict box is the one editing mode.
3. **Manual merge** opens the review list (the rest of this page); **AI merge** opens it and starts an AI merge job on every unresolved spatial conflict. Review the result on the canvas, resolve what needs a choice, then press **Apply merge**. The whole merge is one undo step: **Undo** puts the drawing back exactly as it was.

**Cancel** at any point leaves the drawing as it was and restores the view. Nothing is saved until you apply.

You can also drop a `.rune-canvas.json` file on the canvas and choose **Open** or **Merge into this drawing**.

## Several drawings at once

Choose a drawing, press **Add to merge**, choose the next one, and so on, then press **Merge**; the dialog lists them in the order chosen. Double-clicking a drawing merges just that one. Each drawing gets its own review in turn, marked "· 2 of 3" after the title in the panel. **Apply merge** moves on to the next drawing, and clean or unrelated ones in the queue auto-apply and move straight on. **Cancel** stops the queue, leaving the rest unmerged. Each applied merge records its source (the other drawing's id and its title) in the drawing's history.

## Reading the review

The panel header shows the source line, for example:

- *Same drawing, Ana's copy from 3 days ago · 23 changes apply cleanly · 4 conflicts*
- *Different drawing · it will be placed to the right of this one*
- *These look like versions of the same drawing · …* (matched by content, no shared history)
- *Same drawing, no shared history · …*

On the canvas:

- **Green outline:** added by the other copy. Pure additions are marked only when there are no conflicts, or when the **Theirs** filter is active or the change row is expanded.
- **Blue outline:** changed by the other copy and applied automatically.
- **Red dashed box with "deleted by them":** removed by the other copy.
- **Orange numbered box:** a hunk that needs a choice: a **conflict** (both copies changed the same thing in different ways) or an **overlap** (two additions in the same place, kept by default). A decided box turns grey and its label shows the choice (*ours*, *theirs*, *both*, *AI* or *edited*). On an unresolved box a translucent blue ghost shows the other side's bounds, and hovering **Ours**, **Theirs** or **Both** previews that choice on the canvas.
- Each box has a bar:
  - **Ours** keeps your version.
  - **Theirs** takes their version.
  - **Both** keeps both, with theirs placed next to yours under a fresh id.
  - **AI merge** starts an AI job on the box (*AI working…* while it runs). Its result is shown in the box as the **AI** choice, with its one-line explanation in the panel. Nothing is applied until you press Apply merge. The AI may change only elements inside the box; an answer outside it or that changes the library is refused and changes nothing.
  - **Edit** puts the box's elements on the canvas to change with the normal tools (select, move, resize, text, style) and pre-selects them. Bound connectors and attached marks reshape automatically with the box's elements; unrelated elements outside the box stay locked, and nothing is recorded in the undo history until Apply. **Done** keeps the result as the box's choice (**edited**) when you made changes; **Cancel** restores the box. Changes to unrelated elements or moving a box element outside the box are refused with an inline message.
  - **Compare** shows the box's base (or "No shared history"), ours and theirs side by side, drawn at one scale beside the box. Press Compare again, Escape or **×** on the card to close it.

The **Merge panel** (right) has filters with live counts — **All**, **Conflicts**, **Clean**, and **Ours** — then one row per hunk and per applied clean change (or an explicit empty-state note when a filter has no matching items):

- The first view frames the changes; clicking a hunk row brings its box into view and toggles its Compare card. **Conflicts** is the starting filter when there are hunks, else **All**. **Conflicts** lists hunks (conflicts and overlaps); **Clean** shows the clean applied changes from theirs; **Ours** shows items currently kept as ours (both hunks decided as ours and clean changes reverted to Keep ours); **All** shows everything.
- A spatial conflict or overlap row shows its kind, changed fields, and current choice. Metadata and library conflicts (drawing settings such as paper, a component master, token or named style) have no box on the canvas: their row shows the Ours and Theirs values and offers **Ours** / **Theirs** only.
- An applied change row says what changed (added, changed or deleted). Clicking expands its fields and small Ours/Theirs pictures. **Keep ours** puts your version back for that change (and changes to **Take theirs** to undo that); a kept-ours change is left out of the preview and the merge.

The **bottom bar** has **Take all theirs** / **Take all ours** (when there are multiple conflicts), **AI merge all conflicts** (when spatial conflicts are open and an AI service is configured), and Apply: it reads **Apply merge** when nothing is unresolved, or **Apply and keep ours for N unresolved** to take ours for the rest. Selecting a conflict or arriving in the review pans the box into the unobstructed canvas beside the panel without zooming in past your zoom.

Apply copies any pictures the other drawing uses that this one lacks (each checked against its content hash) and records the merge in the drawing's history.

## Live Share and read-only windows

In a live session (quick link or persistent link served by the service) the merged drawing is sent as one change, so the other people see one edit. Once the review list is open it holds its area in the room: the others see a dashed frame "Merging <their title>" and their edits inside it are refused until Apply or Cancel. **Apply merge** sends the result and releases the frame; **Cancel** releases it and changes nothing. A merge cannot start in a view-only or ended window; the window says why. If the live session ends while the review is open, the review is cancelled and the drawing is left as the room last had it.

The frame waits behind an overlapping AI job or another claim: the panel shows **Waiting for <job>** and Apply is off until the frame runs. Stopping the frame's job in the Jobs list cancels the review. While an AI merge job works on a single box, the review temporarily gives up its own room claim so that the box's job can run, and takes it again when no box is with an AI job.

**Live connections → Merge a copy…** does the same for a persistent link: it opens the linked drawing in the window (as its owner) and asks which copy to merge in.

If the connection drops and comes back while the room has changed an element your unconfirmed edits also change, the window opens **Your changes while reconnecting** instead of sending them again: the room's drawing is ours, your drawing is theirs, and the last confirmed state is the base. Apply sends the result as one change. Cancel asks **Discard N unconfirmed changes?** first; **Keep reviewing** stays, and discarding drops the unconfirmed edits.

## Copies keep where they came from

**Save as** and **Save local copy** in a live session write a *copy* that remembers the drawing it came from and the state it was copied at. A local copy of a live session records the room's last confirmed state as its base, not the window's own unconfirmed edits, so it merges back three-way. That is what lets a later merge tell the two apart and combine their changes instead of asking about every element. The original file is not changed by Save as. A drawing gets its id on first save (and on first share), and the original records the same id.

**Import copy** (the `crtalo.import_copy` script function) makes a copy the same way: it records the file it was read from (`how: import-copy`) with that file's content as its base, so the copy can merge back three-way. It keeps no path to the original. This needs the file to carry a drawing id, that is, to have been saved with lineage. A file without one merges as an unrelated or matched drawing.

A copy forgets its embedded base once it has been merged back. The next copy made from it records a fresh base. Each merge record names the other drawing's id (`from`, absent when it had none) and its title (`label`).

## Limits in this version

- **AI merge** needs an AI agent set up in Settings. Without one, the box says AI is offline and nothing changes. Metadata and library conflicts cannot use AI merge: pick Ours or Theirs.
- **Edit** changes the box's elements only; a change outside the box is refused with a message.
- The command line does not open the review yet (`crtalo merge --review` is not built); the command line merge itself does work: see `crtalo merge --help` and [Command line](../cli.md#merging-drawings).
- The history panel does not label the merge; the undo entry is the whole merge.
- A copy made by **Import copy** from a file without a drawing id cannot merge back three-way into that file, because the file never gets an id.
- A pending script merge (`canvas.merge.begin`) is stored in the drawing's lineage and resumes as a review when the drawing is opened in a window; if the drawing changed since it began, it is cleared as stale.
