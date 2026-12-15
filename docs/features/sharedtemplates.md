# Project-shared templates

Editable template libraries that live in the project itself, listed alongside the
built-in starters and My templates in the command palette's Templates mode. A shared
template is an ordinary Crtalo drawing file other people in the project can open,
copy and reuse; inserting one pastes fresh, editable copies, exactly like a stamp.

## Where they live and how the project is found

Shared templates are kept as plain files in the project folder:

    <project>/.crtalo/templates/<slug>.rune-canvas.json
    <project>/.crtalo/templates/<slug>.assets/<pictures>

That is the same small-document format as stamps and My templates: one JSON document
plus a sibling folder with the pictures it uses. There is no database and no lock-in;
the files can be read, edited, copied or deleted with any tool.

The project for the current window is resolved in this order:

1. An explicitly chosen project (AppState::set_shared_template_project; the folder
   picker that will call it is a later wave — see Limitations).
2. The CRTALO_TEMPLATE_PROJECT environment variable, when set to an existing folder.
   This is meant for demos and snapshots.
3. The project of the current drawing: a drawing file inside
   <project>/.crtalo/drawings (including its export subfolder) belongs to <project>.

An explicit project must be an absolute, existing folder, not the filesystem root and
not inside Crtalo's private data folders. Rows are labelled by folder name only —
"Shared · proj · N elements · .crtalo/templates" — never by full path.

## Using them in the palette

Templates mode (Ctrl+Shift+P, then Tab to Templates, or the "Templates" quick start)
lists built-ins first, then My templates, then shared templates. Shared rows search
by their name, slug and owner label ("shared", "project", the folder name).

| Action | How |
| --- | --- |
| Insert a shared template | Enter on its row, or click it; also the palette command "Insert shared template: NAME (Shared · folder)" |
| Save selection to project | "Save selection to project…" in Templates mode, or the palette command "Save selection as project template"; type a name, then Save. With no selection the whole drawing is saved, as with My templates |
| Switch destination while saving | The "Save to: …" button next to the name field, or Alt+S |
| Copy My template to the project | Select the row, then "Copy selected to project (Alt+C)" or Alt+C |
| Copy shared template to My templates | Select the row, then "Copy selected to My templates (Alt+C)" or Alt+C |

Inserting pastes fresh copies (new ids, groups, parents and bindings) centred on the
pointer, selected, as one undo step. The template file never changes, and inserting
the same template twice gives two independent copies. Pictures come along into the
drawing's own picture store.

## Overwrite rules

Nothing in the other library is ever replaced silently:

- Saving to the project under a taken name does not write anything the first time.
  The status line says the name already exists in the named library and asks for a
  second Save press; only that second press (the button then reads "Replace project
  template") replaces the file and its pictures. Renaming therefore also disarms a
  pending replace, and switching destination forgets it.
- Copying a My template to the project follows the same two-press rule.
- Copying a shared template to My templates never replaces, following the existing
  My-templates behaviour: a taken name lands under the next free suffix (name-2,
  name-3, …) and the status line says which slug it used.
- At the file level the saver additionally claims a new template's file name with a
  hard link, so a racing writer loses cleanly instead of being overwritten, and a
  deliberate overwrite keeps the old pictures until the new file has landed.

## Privacy and safety

Shared templates are project files. Anyone who can read the project can read them,
so do not save private material into the project library — that is what My templates
(app data folder) is for. Saving copies only the pictures the saved elements use.

Reading a library is defensive, because a project folder may come from someone else:

- Templates live in plain folders only. A ".crtalo" or "templates" folder, a template
  file, or a pictures folder that is a symlink is refused or skipped, never followed
  out of the project. Nothing is executed: files are parsed as documents, and text
  inside them (code cards, Markdown, source blocks, file links) stays inert text.
- Parsing is bounded: a template file over 16 MiB, a malformed file, or a file past
  the first 512 template files in the folder is not read. Unreadable files are
  skipped and counted in a line above the list; the rest of the library still works.
- A template whose pictures cannot be read is refused whole: nothing is placed on
  the canvas with a broken picture standing in for the real one.

## Self-contained templates, and the links an old file may still carry

Saving makes a template self-contained, as a stamp is. Every save writes copies of the elements, to the project library and to My templates alike, with the component link (`component`), the named-style reference (`style_ref`) and the connector ports (`start_port`, `end_port`) removed. The resolved look (colours, stroke, font and so on), geometry, groups, parents, bindings and fractional anchors stay, so a placed copy looks the same and a connector still attaches at the same point. No master, token or named style is written with the template, and the file never gets a `components` tag in `requires`. The source drawing is not changed.

So a selection with component instances, named styles or connector ports saves as a template that lists as usable, copies to My templates and inserts as plain elements with the resolved look.

Files saved before this fix, or by another build, can still carry such links. The reader refuses them rather than stripping them: the file is listed greyed with the reason, and inserting it (or copying it to My templates) is refused with that reason. A file is refused when it has:

- a key containing "component" at any depth, matched without regard to case: an element's `component` link, or a `components` list;
- a `tokens` or `named_styles` list, an element's `style_ref`, or a connector's `start_port` or `end_port`;
- a top-level key that is not a document field (`version`, `meta`, `viewport`, `elements`, `embed_assets`, `embedded_assets`, `requires`), or an element key this reader does not list.

The reason for a link says the file carries component or style links that templates cannot hold, and that saving the same artwork again from a drawing in this version makes a usable copy. The other refusals name the field the reader does not understand and say that inserting it would drop that data.

A `requires` tag this build does not know means a newer Crtalo wrote the file, and that refusal says to update Crtalo. `components` is a known tag, so that tag alone does not block a file.

To repair an old file, save the same artwork again from a drawing in this version, under the same name, and confirm the replace (see Overwrite rules). The new file takes the old one's place with its own pictures. If the drawing is gone, remake the artwork as plain elements.

## What saving refuses, and what a file records

- Saving refuses a selection whose parents, connector bindings or chart tables point outside the saved set. The status names the missing links; include those elements, or save the whole drawing. Links inside the set (parents, bindings, chart-to-table data links) are remapped to the fresh ids in the file.
- Owning-build compatibility is recorded in the file's "requires" (for example for slide settings), so an older build refuses to edit the template instead of losing data when it writes it back. Otherwise a shared template is a version 2 document and opens in older builds exactly like a stamp.

## Rust API

The library is one module, src/app/templates/shared.rs, hanging off the templates
module so no other app wiring was needed. Window state lives in the palette state
(shared_templates, shared_project, shared_project_label, shared_error), refreshed
when the palette opens and after every save or copy.

- resolve_project(explicit, file) — the project resolution above.
- project_for_file(file) — the .crtalo/drawings derivation, pure and testable.
- library(project) — list a project (bounded, symlink-refusing), templates sorted
  by name, each with owner_label and an optional blocked reason.
- load_shared(project, slug) — read one template whole (bounded, validated, refs
  checked) or refuse with the reason.
- save_shared(project, name, elements, source_assets, overwrite) — write a template
  with fresh ids; overwrite=false refuses a taken slug.
- copy_user_to_shared(project, user_dir, slug, overwrite) and
  copy_shared_to_user(project, user_dir, slug) — move copies between libraries.
- AppState::insert_shared_template(slug), save_as_shared_template(name, overwrite),
  copy_user_template_to_shared(slug, overwrite),
  copy_shared_template_to_mine(slug), set_shared_template_project(folder),
  refresh_shared_templates(), shared_project().

Palette integration points are TemplateRowKind::Shared, confirm_save_template
(destination branch), copy_selected_template, and the Alt+S / Alt+C keys in Templates
mode. The action registry gains "canvas.save-shared-template" and one
"template.shared:SLUG" action per listed shared template, so Commands mode search
finds shared templates by the same owner label.

## MCP and scripting

No MCP or script function lists or saves shared templates: the palette is an editor window
feature, and its actions are the registry entries a later list_actions-style
function could surface (shared templates included, with their owner labels). Meanwhile,
an agent working in a project can put a template into the library directly by
writing an ordinary document file plus its pictures folder under
<project>/.crtalo/templates — the editor will list it on the next palette open,
subject to all the bounds and refusals above. Agents must not overwrite an existing
template file to do this; pick a fresh name, as the editor's own save does.

## Limitations

- One project at a time: the current drawing's project, or one explicitly chosen
  project. There is no multi-project merge list yet.
- No folder-picker UI yet for choosing a project; the hook is
  set_shared_template_project, plus CRTALO_TEMPLATE_PROJECT for demos. A drawing
  that is not kept in a project's .crtalo/drawings folder has no shared library
  until a project is chosen that way.
- The list refreshes when the palette opens and after saves and copies; a template
  added by hand or by another tool while the palette is open appears next time it
  opens. At most 512 template files and 16 MiB per file are considered.
- Embedded-picture template files are understood on insert and copy (their pictures
  are materialised into the drawing), but the editor's own saves always write the
  stamps-style layout: one JSON file plus a pictures folder.
