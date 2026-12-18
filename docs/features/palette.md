# Command palette, Find & replace, quick starts, templates and styles

One modal, four modes, opened from the keyboard, the blank canvas and the app's own
actions. The palette is the searchable front door to everything the editor can do; Find &
replace works on the drawing's text; quick starts offer way-in buttons on a blank canvas;
templates are reusable drawing boards saved by the person.

## Opening it

| Keys | Opens |
| --- | --- |
| Ctrl+Shift+P | Command palette, Commands mode (also toggles it shut) |
| Ctrl+F | Command palette, Find & replace mode |
| Shift+Tab from Commands | Goes back one mode to **Styles**, and a second press to **Templates** (Commands → Styles → Templates) |
| Tab / Shift+Tab in Templates, Styles or Commands | Next / previous mode: Commands, Find & replace, Templates, Styles. Tab from Commands enters Find & replace |
| Tab / Shift+Tab in Find & replace | Switches between the **Find** and **Replace** fields; the mode stays Find & replace and the input keeps the keys |
| Click a mode tab | Switches directly to Commands, Find & replace, Templates or Styles, keeping the search text |

While the palette is open: Up/Down and PageUp/PageDown move, Home/End jump to the ends,
Enter runs or inserts, Esc closes. In Find mode Enter jumps to the next hit, Shift+Enter to
the previous, Alt+Enter replaces the current hit, and Ctrl+Enter replaces all of them.
Typing goes to the focused field. Result lists are windowed around the selection, so the
highlighted row is always on screen; the counts line above the hits says where you are in
the full list.

The four mode tabs are clickable buttons as well as keyboard stops, and the footer hint
changes with the mode. Find consumes Tab and Shift+Tab for its Find / Replace fields, so
the reliable keyboard path from Commands to the other modes is **Shift+Tab**: once for
Styles and twice for Templates. From Commands, **Tab** enters Find & replace; click a
tab (or press Esc) to leave it.

## Commands mode

Every action the editor has today is one row: file and window actions, all edit and
arrange commands, tools, inserts, view toggles, recent drawings, and template inserts.
Search matches whole words across the title, category, keywords and id; several words must
all match, and title matches rank above keyword matches. Shortcuts the person already knows
are shown as keycaps. An action that cannot run right now stays listed, greyed, with the
reason beside it ("Nothing to undo", "Select at least two elements", "Locked"); pressing
Enter on it shows the reason in the status line instead of closing.

## Find & replace mode

Search covers labels, code card text and titles, table cells, Markdown notes, timeline,
chart and kept source text, and picture alt text and kept source, in drawing order. Scopes
cycle All drawing, Selection, Visible, and the marked Region (Z tool; skipped with an
explanation when no region is marked). Case-sensitive and whole-word toggles narrow matches.
Enter (or clicking a hit) jumps to it: the element is selected and centred. The hits list
shows a window around the current hit. Replace changes
the current hit; Replace all changes every editable hit in a single commit, so one undo
restores the drawing exactly. Locked elements and elements an AI job currently owns are
found and listed but never changed; the status line counts how many were skipped and why.
Replace writes plain text into those surfaces, so replacing inside a chart or timeline
source edits that source: it stays undoable, and the chart or timeline editors validate it
when opened.

## Quick starts

A blank canvas (no elements, no tour, no dialog) shows a Start something card instead of the
old one-line hint: Draw (pen), Open file, Insert image and Ask AI in two balanced rows,
Commands on its own full-width row (without the shortcut in its label; Ctrl+Shift+P still
opens the palette), up to three recent drawings that still exist, and Dismiss. Templates
are not offered on this card (the palette's Templates mode and every other template entry
point are unchanged, and the stored recent-template history is kept). Dismiss is remembered in quick-start.json in the app data folder;
the classic one-line hint remains underneath it, and the palette action "Show quick starts"
brings the card back. The guided tour always wins over the card.

A recovery copy waiting from a closed window is offered inside the top of this card —
timestamp, Recover and Discard, in normal layout — instead of under a floating banner;
when the card is not showing, the standalone window-bounded banner offers it instead.
Dismissing the card never dismisses the offer, opening a recent drawing never discards
the orphaned copy implicitly, and Discard affects only the offered copy (the next waiting
copy may then be offered). Recovery never overwrites work in progress: where it cannot
run, the offer explains that the person must first return to a blank drawing.

Recent drawings are one keyboard-accessible row each — thumbnail on the left (prepared
in the background through the same thumbnail cache and worker as File/Open, refreshed
when the recent list or theme changes), name on the right with long names truncated and
the full name/path in the row's accessible label and help. The whole row opens via the
usual guarded open path. A pending, empty, oversized, unreadable or failed preview
shows the fallback tile, a missing file is skipped, and loading a thumbnail only reads
the drawing — it never writes it.

## Templates

Templates mode lists your saved templates by name, mirroring Styles mode (there are no built-in templates). Open it with Ctrl+Shift+P then **Shift+Tab** twice from Commands (or click the Templates tab, or run **New template…**). See [Templates](templates.md).

- **Click** or **Enter** (or **Alt+I**) pastes fresh copies of the template's elements with new ids, groups, parents and bindings into the current drawing at the pointer, selected, as one undo step; the template itself never changes.
- **Ctrl+click** or **Ctrl+Enter** opens a fresh untitled drawing pre-populated from the selected template.
- **Edit** (or **Alt+E**) opens the template's board directly in a tab with a bottom **Template board** bar and **Save template** (no compile step).
- **Alt+D** duplicates the template into a new template and opens its board.
- **Delete** (twice) or **Alt+Delete** (twice) deletes a template.
- **New template…** creates a clean template board and opens it for editing.

Templates live in `<data dir>/templates/<slug>/` (`CRTALO_TEMPLATE_DIR` overrides the folder), right beside `<data dir>/styles/<slug>/`, each with `board.rune-canvas.json` and `meta.json` (legacy flat `<slug>.rune-canvas.json` files are also read). Because they are plain `.rune-canvas.json` files they can be edited, copied between machines, or deleted by hand.

## Styles mode

Styles mode opens with Ctrl+Shift+P then **Shift+Tab** once from Commands (or the Styles tab, or **New style…**). It lists the built-in **Default** style first, then the person's styles by name. Each row shows the name, the summary and a badge: `built-in`, `needs compile` (its board has changed since it was last compiled) or nothing. The default style, the one Ask AI and agents read when no style is named, also shows a `default` badge. A style is a short written guide the AI reads before it draws; see [Styles](styles.md).

| Keys | Does |
| --- | --- |
| Enter | Opens Ask AI with that style already chosen in its Style picker |
| Alt+S | Makes the style the default: Ask AI and agents read it when no style is named. On the default already, the status line says so |
| Alt+E | Opens the style's board in the window. On Default the status line says it cannot be edited and offers Alt+D |
| Alt+D | Duplicates the style, Default included, into a new style and opens its board |
| Alt+Delete | Deletes a person's style. The first press asks for a second one |

**New style…** asks for a name (as **New template…** does), creates the style from the starter board and opens its board. The same actions are palette commands: "New style…", "Duplicate style", "Edit style board" and "Delete style".

## Rust API for later waves

The palette is three small modules plus two views; other features register without touching
the palette itself.

- src/app/action_registry.rs — the registry. Add an Action (stable dotted id, title,
  category, keywords, known shortcut) to builtin_actions(), or to extension_actions(), which
  is the reserved hook other waves append to. Kinds: Command (goes through AppState::run and
  AppState::can, no new dispatch code), Tool, InsertStatic, InsertShape, ConfigureInsert,
  Template, Recent, or Ui(UiAction). A Ui action needs one variant, one arm in execute, and
  one rule in availability, which returns Ok or the user-facing disabled reason. Dynamic
  lists (recents, templates) are joined in all_actions(); register_action() adds or replaces
  by id for runtime-built lists.
- src/app/drawing_search.rs — pure search/replace over a Document: find_hits with
  SearchOptions (query, case, whole word, scope), replace_hits, replace_one. Locked and
  claimed elements are flagged on the hit; the caller commits once. usable from tests, the
  palette, or a future MCP tool unchanged.
- src/templates.rs — global template store (`<data dir>/templates/<slug>/` with `board.rune-canvas.json` and `meta.json`, plus legacy flat-file read compatibility): listing, creating, loading, duplicating and deleting templates.
- src/app/templates.rs — app-level template actions (new drawing from template, paste into drawing, open/duplicate/delete template board).
- src/app/template_ui.rs — the bottom **Template board** bar and **New template…** prompt.
- src/app/command_palette.rs — palette state and behaviour (open modes, keys, jump and
  replace, quick-start visibility and dismissal). AppState::open_command_palette,
  open_find_mode and open_templates_mode are the entry points other
  features call; quick_start_visible says whether the blank-canvas card shows.

Command::can treats the palette modal as the canvas behind it (see app/command.rs), which is
what lets the registry answer availability while the palette is open; the palette closes
before executing, so handlers still see a plain canvas.

## MCP and scripting

The palette is an editor window feature; the headless service does not open it. Templates are exposed directly through `script`: `crtalo.templates.list`, `crtalo.templates.create`, `crtalo.templates.open` and `crtalo.templates.delete` manage global template boards, `crtalo.open({ template })` starts a new drawing pre-populated from a template, and `canvas.place({ template, at?, box?, group? })` pastes a template's elements into an existing drawing. Palette action listing (`action_registry::all_actions`) and text search (`drawing_search::find_hits`) remain editor-only Rust APIs.

## Limitations

Find does not search element ids, styles, or a document's title, and freehand strokes have
no text. Replace is literal text: regular expressions are not supported, and a replacement
inside structured sources (chart, timeline) is the person's responsibility, guarded by one
undo. The palette does not open while a gesture, presentation or another dialog is active.
