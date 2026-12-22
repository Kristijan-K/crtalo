# Components panel (project)

The user-facing panel for reusable components, design tokens and named styles,
built on the component data model in src/components.rs (see
docs/features/components.md for that contract). This note is the usage
contract for the panel itself, including the exact command and key names
it is wired to. Masters and tokens live in the open drawing only; stamps
are a separate, snapshot-based reuse mechanism (see below).

## Opening the panel

- Insert menu (toolbar "/" or the Insert button): "My components".
- Keyboard: Ctrl+Alt+Shift+L toggles it (Command::ComponentLibrary;
  Cmd replaces Ctrl on macOS). This is the component panel — do not
  confuse it with Alt+Shift+L, which is Auto-layout.
- Context menu (right-click): "Components".
  (There is deliberately no toolbar button: the wide toolbar is full at
  1200 pt, and the Insert menu is where insert actions live.)
- Command name: ComponentLibrary ("Components"). The panel title and action
  label are Components; this rename is in the development build after 0.14.0.
  The command variant and shortcut are unchanged.
  It is a toggle: running it while the panel is open closes the panel.
  Escape also closes it, like every popover.
- The panel is a popover at the left of the canvas, capped to the window and
  scrollable on small screens; the canvas fit keeps clear of it.

## What the panel does

Every action is one commit through the pure operations in crate::components,
so every change is exactly one undo step (Ctrl+Z) and a failed operation
changes nothing.

### Masters

- Create from selection: type a name (blank = an automatic "Component N"
  name) and press "Create from selection" or Enter in the name field. The
  selection is replaced in place by a linked instance, and the new master
  becomes the panel's selected master.
- Picker rows show a live preview of the master's parts, its part / port /
  parameter / instance counts, and its description when it has one.
- Insert places a linked instance of that master in the centre of the
  unobstructed canvas (cascading repeats a little) and selects it; the panel
  stays open so parameters can be edited at once.
- Details selects the master below. Rename edits the name in place (Enter or
  Save; Escape cancels; blank or duplicate names are refused with the reason
  and the field stays open). Delete asks once ("Delete it?") and then removes
  the master: its instances stay on the canvas as ordinary shapes, and one
  undo brings the master and the links back.
- "Update all components" re-derives every instance from its master, keeping
  manual edits as overrides.

### Selected instance

Shown whenever the selection belongs to an instance:

- Each master parameter (text, number, colour, bool) shows its current value
  (the instance's own, else the master default) with its kind and the property
  it drives. Text/number/colour values have an Edit field (Enter or Set
  applies, Escape cancels; a bad number is refused with the reason). Bool
  parameters toggle directly. Colour values show a swatch resolved through
  tokens.
- Update from master re-derives this instance keeping manual edits as
  overrides. Reset to master clears parameters and overrides. Adopt to master
  ("edit/adopt master") is the only explicit way an instance edit reaches
  the master: it writes this instance back into its master and updates
  every instance of it. Detach unlinks the instance; the shapes stay.
- If the master is missing from the drawing only Detach is offered.

### Master detail: parameters and named ports

- Parameter defaults are listed read-only (they are set per instance above).
- Connection points are listed with the part they sit on and their fractions.
  Rename edits a point in place and connectors bound to it follow. Remove
  leaves bound connectors at their place as plain fraction anchors.
- Add a connection point: name it, pick the template part it sits on (chips;
  the root part is preselected), optionally type x/y fractions of that part's
  box (blank = 1 / 0.5, the right-middle). Errors (duplicate name, fraction
  outside 0-1) are shown and nothing changes.
- "Update all its instances" re-derives only this master's instances.

### Design tokens

- Define: name + value + kind (the Colour/Text button toggles the kind of the
  next token). Colour values must be colours or $token references; the core
  checks this.
- Each token row shows its resolved swatch (colour tokens), its kind and
  value. Edit value re-resolves every style (and instance) that uses it in the
  same undo step. Rename rewrites every reference. Delete is refused while a
  named style references the token, with the reason shown.

### Named styles

- Save selection as style takes the first selected shape's style under the
  typed name.
- Apply to selection links the style to the selection (resolving $token
  colours; component overrides on instance elements still win). Update from
  selection redefines the style from the selection, keeping its name, and
  re-resolves its users. Delete removes the style; elements keep their
  resolved look. "Remove style link from selection" (shown when the selection
  has one) unlinks without changing the look.

### Shared library import / export

- Export whole library… writes every master plus every token and style
  (referenced or not) to a chosen .crtalo-components.json file; pictures the
  masters use are copied beside it into a sibling "<file>.assets" folder.
  Export <master>… writes just that master with the tokens and styles it
  references. Exports refuse to run on a drawing with nothing to share, and
  failures are shown with the reason. An export is a manual snapshot: it
  creates no link to the other drawing, and later edits on either side
  diverge until someone exports and imports again.
- Import library… asks for a file and opens a preview instead of importing:
  the file's components with previews, token/style counts, name clashes with
  this drawing, and any media that is in neither the file's .assets folder,
  this drawing's assets, nor the drawing itself. The chosen policy decides
  clashes: Keep both (default; fresh ids and suffixed names), Replace, or
  Keep existing (the imported copy is skipped). For masters, Replace only
  swaps a compatible same-id definition, and its instances update safely
  (their overrides and pending edits are kept); a same-name,
  different-id master under Replace is refused — choose Keep both or
  Keep existing for that clash. Import then applies atomically as one undo
  step: on any failure (including missing media) the drawing is unchanged
  and the preview stays open. Cancel discards the preview. Imported
  masters live in this drawing only from then on; there is no automatic
  cross-drawing synchronisation.
- Files are read as plain regular files of at most the core limit
  (16 MiB); symlinks and folders are refused. Asset names must be the
  content-addressed names the core validates, so a library file cannot name
  arbitrary paths.

## Commands and keys

Exact names. Command variants are in src/app/command.rs and all go through
AppState::can / run, so availability and keyboard behaviour stay in one place.
Ctrl is Cmd on macOS:

| Label | Command | Key |
|---|---|---|
| Components | ComponentLibrary (toggle panel) | Ctrl+Alt+Shift+L |
| Make reusable component | CreateComponent | Ctrl+Alt+Shift+M |
| Insert component | InsertComponent (newest master, at the pointer) | (none) |
| Update component from master | UpdateComponents | Ctrl+Alt+Shift+U |
| Update all components | UpdateAllComponents | Ctrl+Alt+Shift+A |
| Update master from instance | AdoptComponent | (none) |
| Reset component | ResetComponent | (none) |
| Detach component | DetachComponent | Ctrl+Alt+Shift+D |

Notes: InsertComponent inserts the most recently created master at the
pointer position; planting a specific master uses the picker, which the
panel's per-master Insert buttons provide (insert at the visible centre,
cascading repeats). Update master from instance is the adopt: it is the
only edit that writes an instance back into its master. The Commands above
are the menu/palette surface; panel-only operations (rename, ports, tokens,
styles, import/export) are AppState methods documented in
src/app/components.rs and are intentionally not Commands.

## Scope and safety

- The panel works on the open drawing only: masters, tokens and styles live
  in that drawing, and there is no automatic cross-drawing sync. A shared
  library file (with its sibling .assets folder for pictures) is the manual
  snapshot exchange; the panel never scans folders.
- Editing an instance changes only that instance. Its pending manual edits
  are kept as overrides on the next update and on token/style propagation,
  so a shared change does not silently discard local work; only Adopt
  (Update master from instance) writes an instance back to its master, and
  only Reset deliberately clears overrides/parameters. A scoped AI or live
  chat follows the same rule at the window level: it may change instances
  inside its scope, but shared master/token/style definitions need a
  whole-drawing claim — the scope is never silently widened to fit.
- A stamp is not a component instance: placing a stamp puts down an
  independent snapshot (visible look, group and internal connections kept;
  master and style links dropped, including for older component-origin
  stamps), so later component edits never reach a placed stamp.
- No file is read or written except through the desktop open/save dialogs the
  person drives, the library's own sibling .assets folder, and this drawing's
  assets folder. Importing never executes anything in the file: it is data,
  validated by the core before the preview shows, and again on import.
- Drawings using components carry the "components" feature tag, so an older
  build opens them read-only instead of dropping masters on save (see
  scene.rs required_features, unioned with the slides / slide-intros /
  speaker-notes tags). Old drawings without the fields load unchanged with
  empty lists.
- Incremental (draft) validation falls back to a full validation whenever
  masters, tokens or styles change, or a changed element carries a component
  link, a style reference or a named port, so the fast path never skips
  component checks (src/canvas_api/draft.rs).
