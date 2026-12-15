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

## Reading the review

- **Green outline:** added by the other copy.
- **Blue outline:** changed by the other copy (and applied, because only they changed it).
- **Red dashed box with "deleted by them":** removed by the other copy.
- **Orange numbered box:** a **conflict**. Both copies changed the same thing in different ways. Each conflict box has a bar:
  - **Ours** keeps your version.
  - **Theirs** takes their version.
  - **Both** keeps both, with theirs placed next to yours.
  - **AI merge** asks for a merged version of the box (see the limits below).
  - **Edit** lets you change the elements inside the box by hand. Done editing makes the result the box's choice.
  - **Compare** shows the base, ours and theirs versions of the box in the Merge panel.
- **Merge panel** (right): a summary, filters (All, Conflicts, Theirs, Ours), one row per conflict and per applied change. Clicking a conflict row brings its box into view. **Keep ours** on an applied change puts your version back.
- **Bottom bar:** **Take all theirs**, **Take all ours**, **Apply merge**. While a conflict has no choice, Apply reads **Apply and keep ours for N unresolved**.

While the review is open, editing the drawing is paused. Apply or Cancel first.

## Pictures

Pictures the other drawing uses are copied into this drawing's picture folder, and each is checked against its content hash first.

## Live Share and read-only windows

In a live session the merged drawing is sent as one change, so the other people see one edit. A window whose session has ended is read-only, so Apply is refused with the window's message ("Session ended · Save a local copy to keep editing"), and the review stays open. Save a local copy first, then merge into that copy.

## Copies keep where they came from

**Save as** and **Save local copy** in a live session write a *copy* that remembers the drawing it came from and the state it was copied at. That is what lets a later merge tell the two apart and combine their changes instead of asking about every element. The original file is not changed by Save as. A drawing gets its id the first time it is saved.

## Limits in this version

- Merge one drawing at a time. Merge a second drawing after the first is applied.
- **AI merge** is not connected yet: the button says so. Choose Ours, Theirs, Both or Edit for now.
- **Compare** lists the three versions of a box as text, not as pictures.
- The merge is not yet shown in a live room to other people as a claimed area, and the command line does not open the review yet (`crtalo merge --review` comes later). The command line merge does work: see `crtalo merge --help`.
- The history panel does not label the merge; the undo entry is the whole merge.
