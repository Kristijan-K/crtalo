# Templates: starter boards and user templates

A **template** is a reusable starter drawing: built-in starters (`flowchart`, `swimlanes`, `erd`, `kanban`, `roadmap`, `meeting`, `wireframe`, `storyboard`) or a person's own template stored globally in `<data dir>/templates/<slug>/`. Unlike styles (which are written guidance), a template is an actual canvas — elements, scenes, viewport, paper/theme, and embedded images — that is copied into a new drawing when you open it.

List templates with `crtalo.templates.list()`.

## Starting a new drawing from a template

Pass `template` to `crtalo.open(...)` in a service-level run:

```js
return crtalo.open({
  folder: '/path/to/project',
  title: 'Q1 Architecture',
  template: 'flowchart'
})
```

- `template` can be a built-in slug or a user template slug.
- It opens a **new** drawing pre-populated with a copy of the template's canvas (elements, scenes, viewport, paper/theme, and materialised assets). The template itself is untouched.
- The answer includes `template: { slug, name }` alongside `id`, `revision`, `title`, `canvas`, and `document_path`.
- It composes cleanly with `style`:

  ```js
  return crtalo.open({
    folder: '/path/to/project',
    title: 'Q1 Architecture',
    template: 'architecture-brief',
    style: 'blueprint'
  })
  ```

- `template` is refused if `id`, `file`, or `live: true` is passed, so existing work is never overwritten.

## Creating and editing templates

Templates are managed in service-level runs (with no `id`):

1. **Create a template** with `crtalo.templates.create({ name, from?, from_id?, summary? })`:
   - Blank board: `return crtalo.templates.create({ name: 'Architecture Brief', summary: 'System context + key decisions' })`
   - Copy an existing built-in or user template: `return crtalo.templates.create({ name: 'Team Flowchart', from: 'flowchart' })`
   - Snapshot an existing open drawing: `return crtalo.templates.create({ name: 'Architecture Brief', from_id: '<drawing_id>' })`
   - (`from` and `from_id` are mutually exclusive.)

   The answer has `slug`, `name`, `id`, `revision`, `mode`, `board` (path to `board.rune-canvas.json`), `canvas`, and `next`.

2. **Design the template board** in drawing runs on the returned `id` and `revision` using `canvas.*`. Every save writes directly to `board.rune-canvas.json` — there is no compile step. Preview with `canvas.look` or `crtalo.export({ id, format: 'png' })` (exports go to `<templates dir>/<slug>/export/`).

3. **Edit an existing user template** with `crtalo.templates.open({ slug })`:
   ```js
   return crtalo.templates.open({ slug: 'architecture-brief' })
   ```
   This opens the template board in draw mode (reopening returns the existing drawing `id`). Built-in templates cannot be edited directly; copy them with `crtalo.templates.create({ name, from: '<slug>' })`.

4. **Delete a user template** with `crtalo.templates.delete({ slug })`:
   ```js
   return crtalo.templates.delete({ slug: 'architecture-brief' })
   ```
   Answers `{ deleted: slug, name }`. Refuses built-ins and refuses if an active job or editor currently holds a lock on that template board.

## Rules for the agent

- Do not call `crtalo.templates.create`, `crtalo.templates.open`, or `crtalo.templates.delete` inside a drawing run: they change something outside the drawing and are refused there. Run them in a service-level `script` call (no `id`).
- `crtalo.templates.list()` is read-only and works in service-level, drawing, and scoped editor runs.
- Never write `<data dir>/templates/` files by hand; use `crtalo.templates.*` so slugs, `meta.json`, and embedded assets stay valid.
