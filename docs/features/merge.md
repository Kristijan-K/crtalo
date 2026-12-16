# Merge drawings

**File → Merge drawing…** (or "Merge drawing" in the Command Palette; also found by "compose", "combine", "add drawing" and "diff") brings another drawing into the one you have open. Use it to take back the changes from a copy you edited on your own, or to put two drawings together.

**File → Compare with…** shows the same review without anything to apply. It is read-only.

## What happens

1. Pick the other drawing in the file chooser. Crtalo reads it and shows one line before anything changes, for example:
   - *Same drawing, Ana's copy from 3 days ago · 23 changes apply cleanly · 4 conflicts*
   - *Different drawing · it will be placed to the right of this one*
2. Press **Review**, or **Add as separate content** to place the other drawing beside yours instead of merging it.
3. Review the result on the canvas (see below), then press **Apply merge**. The whole merge is one undo step: **Undo** puts the drawing back exactly as it was.

**Cancel** at any point leaves the drawing as it was. Nothing is saved until you apply.

You can also drop a `.rune-canvas.json` file on the canvas and choose **Open** or **Merge into this drawing**.

## Several drawings at once

Choose a drawing, press **Add to merge**, choose the next one, and so on, then press **Merge**; the dialog lists them in the order chosen. Double-clicking a drawing merges just that one. Each drawing gets its own review in turn, marked "2 of 3" in the panel. **Apply merge** moves on to the next drawing, and **Cancel** stops the queue, leaving the rest unmerged. Each applied merge records its source (the other drawing's id and title) in the drawing's history.

## Reading the review

- **Green outline:** added by the other copy.
- **Blue outline:** changed by the other copy (and applied, because only they changed it).
- **Red dashed box with "deleted by them":** removed by the other copy.
- **Orange numbered box:** a **conflict**. Both copies changed the same thing in different ways. Each conflict box has a bar:
  - **Ours** keeps your version.
  - **Theirs** takes their version.
  - **Both** keeps both, with theirs placed next to yours.
  - **AI merge** starts an AI job on the box. Its result is shown in the box as the **AI** choice, with its one-line explanation in the panel. Nothing is applied until you press Apply merge.
  - **Edit** puts the box's elements on the canvas to change with the normal tools (select, move, resize, text, style). Everything else is locked, and nothing is recorded in the undo history until Apply. **Done** keeps the result as the box's choice (**edited**); **Cancel** restores the box.
  - **Compare** shows the box's base (or "No shared history"), ours and theirs side by side, drawn at one scale beside the box. Press Compare again, or Escape, to close it.
- **Merge panel** (right): a summary, filters (All, Conflicts, Theirs, Ours), one row per conflict and per applied change. Clicking a conflict row brings its box into view. The first view shows the first box and every marked change. **Keep ours** on an applied change puts your version back.
- **Bottom bar:** **Take all theirs**, **Take all ours**, **Apply merge**. While a conflict has no choice, Apply reads **Apply and keep ours for N unresolved**.

While the review is open, editing the drawing is paused. Apply or Cancel first.

## Pictures

Pictures the other drawing uses are copied into this drawing's picture folder, and each is checked against its content hash first.

## Live Share and read-only windows

In a live session the merged drawing is sent as one change, so the other people see one edit. While the review is open it holds its area in the room: the others see a dashed frame "Merging <their title>" and their edits inside it wait until Apply or Cancel. A window that is view-only or whose session has ended cannot start a merge; the window says why. A window whose session has ended is read-only, so Apply is refused with the window's message ("Session ended · Save a local copy to keep editing"), and the review stays open. Save a local copy first, then merge into that copy.

**Live connections → Merge a copy…** does the same for a persistent link: it opens the linked drawing in the window (as its owner) and asks which copy to merge in.

If the connection drops and comes back while the room has changed an element your unconfirmed edits also change, the window opens **Your changes while reconnecting** instead of sending them again: the room's drawing is ours, your drawing is theirs, and the last confirmed state is the base. Cancel asks before it drops the edits.

## Copies keep where they came from

**Save as** and **Save local copy** in a live session write a *copy* that remembers the drawing it came from and the state it was copied at. A local copy of a live session records the room's last confirmed state as its base, not the window's own unconfirmed edits, so it merges back three-way. That is what lets a later merge tell the two apart and combine their changes instead of asking about every element. The original file is not changed by Save as. A drawing gets its id the first time it is saved.

**Import copy** (the `crtalo.import_copy` script function) makes a copy the same way: it records the file it was read from, with that file's content as its base, so the copy can merge back three-way. This needs the file to carry a drawing id, that is, to have been saved with lineage. A file without one merges as an unrelated or matched drawing.

A copy forgets its embedded base once it has been merged back. The next copy made from it records a fresh base.

## Limits in this version

- **AI merge** needs an AI agent set up in Settings. Without one, the box says the AI is offline and nothing changes.
- **Edit** changes the box's elements only; a change outside the box is refused with a message.
- In a live room the review's claimed area is built (see "Live Share and read-only windows" above). The command line does not open the review yet (`crtalo merge --review` is not built); the command line merge itself does work: see `crtalo merge --help`.
- The history panel does not label the merge; the undo entry is the whole merge.
- A copy made by **Import copy** from a file without a drawing id cannot merge back three-way into that file, because the file never gets an id.
