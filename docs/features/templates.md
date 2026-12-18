# Templates

A **template** is a reusable full-canvas drawing: elements, scenes, viewport, paper and theme, and embedded images. Unlike [Styles](styles.md) (which are written guidance for the AI), a template is an actual drawing board that you start new drawings from or paste into an existing drawing.

Every template is made from a **template board** — a clean Crtalo drawing tab with a **Template board** bar at the bottom. There is no compile step: saving writes directly to `board.rune-canvas.json`, and Crtalo ships no built-in templates.

## Making a template

1. Open the command palette with **Ctrl+Shift+P**, press **Shift+Tab** twice to reach **Templates** (Commands → Styles → Templates), or click the **Templates** tab, and choose **New template…** (or run the palette command **New template…**). Type a name.
2. Crtalo creates the template folder with a clean board and opens it in a tab.
3. Draw on the board as you would on any drawing: shapes, freehand ink, text, scenes, tables, charts and pictures.
4. Click **Save template** on the bottom **Template board** bar (or press **Ctrl+S**) to save the board.

A template board is a normal drawing. You can undo, redo, zoom and edit it like any other tab, and its files live in the global templates folder (see below).

## Using a template

Open Templates mode (**Ctrl+Shift+P**, then **Shift+Tab** twice from Commands, or click the **Templates** tab) and pick a template:

| Keys / Click | Does |
|---|---|
| `Click` / `Enter` / `Alt+I` | Pastes the template's elements into the current drawing at the pointer, with new ids, groups, parents and bindings, as one undo step |
| `Ctrl+click` / `Ctrl+Enter` | Starts a fresh untitled drawing pre-populated from the template (the template itself stays untouched) |
| `Edit` button / `Alt+E` | Opens the template's board in a tab so you can edit it directly |
| `Alt+D` | Duplicates the template into a new template and opens its board |
| `Delete` button / `Alt+Delete` | Deletes the template. The first click/press asks for a second one to confirm |

The same actions are also available as palette commands (**New template…**, **Edit template board**, **Duplicate template**, **Delete template**).

## Where the files live

| Path | What it is |
|---|---|
| `<data dir>/templates/<slug>/board.rune-canvas.json` | The template board, an ordinary drawing file |
| `<data dir>/templates/<slug>/meta.json` | The template's name and optional summary |
| `<data dir>/templates/<slug>/export/` | Exports made from the template board over MCP |

The data folder is `~/.local/share/crtalo/` on Linux (see [Files and folders](../files.md)). Set `CRTALO_TEMPLATE_DIR` to use another folder for templates, which is how tests and demos keep their templates apart.

Templates are plain files. You can copy a template folder to another machine, or delete one by hand. Nothing in the templates folder is written by the installer or by an update, so your templates stay when Crtalo updates. New template boards embed their pictures in `board.rune-canvas.json`, so a template folder needs no separate assets folder.

## Migrating older templates

Earlier builds kept templates in two flat layouts. Both are still readable in the templates folder:

- **Global (My) templates:** `<data dir>/templates/<slug>.rune-canvas.json`, with any pictures in the sibling `<data dir>/templates/<slug>.assets/` folder.
- **Project-shared templates:** `<project>/.crtalo/templates/<slug>.rune-canvas.json`, with pictures in `<project>/.crtalo/templates/<slug>.assets/`. This build no longer reads project template folders, so they must be migrated to the global templates folder to appear in Templates mode or in `crtalo.templates.list()`.

To migrate from a project (or from an old global flat template), **copy** each `<slug>.rune-canvas.json` and its sibling `<slug>.assets/` folder, if present, into `<data dir>/templates/` (or the folder named by `CRTALO_TEMPLATE_DIR`). The legacy flat reader picks them up by slug, lists them in Templates mode, and copies the pictures from `<slug>.assets/` into a new drawing, pasted copy or duplicated board. Keep the originals until you have checked the migrated templates; delete them by hand when you no longer need them. To move a legacy flat template into the current folder layout, press **Alt+D** on it in Templates mode: the copy is a template folder with its pictures embedded, and the original flat file can then be deleted. To keep it flat but self-contained, open its board with **Alt+E** and save with **Save template**.

## Making & using templates over MCP

An agent can manage and use templates over MCP with the `script` tool:

- **List templates:** `return crtalo.templates.list()` returns `{ templates: [{ slug, name, summary, elements }] }`.
- **Start a new drawing from a template:** `return crtalo.open({ folder: '<working directory>', title: 'Q1 Architecture', template: 'architecture-brief', style: 'blueprint' })` opens a new drawing pre-populated from the template (and composes with `style`).
- **Paste into an existing drawing:** inside a drawing run, `canvas.place({ template: 'architecture-brief', at: [120, 80], box: [800, 500], group: 'brief' })` pastes fresh copies of the template's elements onto the canvas.
- **Create a template board:** `return crtalo.templates.create({ name: 'Architecture Brief', summary: 'System context and key decisions' })` (optionally with `from: '<slug>'` to copy another template) creates the folder and opens its board as a drawing. Draw in stages with `canvas.look`, finish with `canvas.finish({ summary })`, and preview with `crtalo.export({ id, format: 'png' })`.
- **Edit or delete later:** `return crtalo.templates.open({ slug: 'architecture-brief' })` reopens the template board; `return crtalo.templates.delete({ slug: 'architecture-brief' })` removes it.

The agent workflow is in the crtalo skill's `templates.md`.

## Limits

- A template board file larger than 16 MiB is refused.
- Template names are capped at 60 characters.
- Slugs are generated from the name (lower-case letters, digits and hyphens), up to 48 characters; a slug already in use gets the next free number (`architecture-brief-2`).
- Symlinked template directories or files are refused.
