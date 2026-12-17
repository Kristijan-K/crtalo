# Templates: reusable template boards

A **template** is a reusable full-canvas drawing stored globally in `<data dir>/templates/<slug>/` (`CRTALO_TEMPLATE_DIR` overrides the folder). Unlike styles (which are written guidance), a template is an actual board (`board.rune-canvas.json` and `meta.json`, with exports in `export/`) — elements, scenes, viewport, paper/theme, and embedded images. There is no compile step: every save writes directly to `board.rune-canvas.json`, and there are no built-in templates.

List saved templates with `crtalo.templates.list()`. It returns `{ templates: [{ slug, name, summary, elements }] }`.

## Using templates

### Starting a new drawing from a template

Pass `template` to `crtalo.open(...)` in a service-level run (no `id`):

```js
return crtalo.open({
  folder: '/path/to/project',
  title: 'Q1 Architecture',
  template: 'architecture-brief'
})
```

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

### Pasting a template into an existing drawing

In a drawing run, `canvas.place(...)` pastes a template's elements into the current drawing with fresh ids, groups, parents, and bindings, without changing the template:

```js
return canvas.place({
  template: 'architecture-brief',
  at: [120, 80],
  box: [800, 500],
  group: 'brief'
})
```

`at`, `box`, and `group` are optional (without `at`, the template is centred on the page).

## Workflow: making and editing template boards

Each numbered step is one program. Look between drawing stages.

1. **Create the template and open its board.** A service-level run, with no `id`. Give the name the person chose; `from` (another template's slug) and `summary` are optional:

   ```js
   return crtalo.templates.create({
     name: 'Architecture Brief',
     summary: 'System context and key decisions'
   })
   ```

   The answer has `slug`, `name`, `id`, `revision`, `mode`, `board` (the path to `board.rune-canvas.json`), `canvas`, and `next`.

2. **Draw on the board in stages**, in drawing runs on the returned `id` and `revision` using `canvas.*`. Check progress between stages with `canvas.look({ crop: 'page' })` (or `canvas.inspect()`).

3. **Finish the board.** In the last drawing run (or its own):

   ```js
   return canvas.finish({ summary: 'Architecture Brief template board' })
   ```

4. **Export the board as a PNG** in a service-level run. Exports go to `<data dir>/templates/<slug>/export/`, and the answer gives the absolute `path`:

   ```js
   return crtalo.export({ id: '<id>', format: 'png' })
   ```

   Show the exported picture (and its `path`) to the person.

5. **Edit or delete later.** Both are service-level runs:
   - **Edit a template's board** with `crtalo.templates.open({ slug })`:
     ```js
     return crtalo.templates.open({ slug: 'architecture-brief' })
     ```
     This opens the template board as a drawing (reopening returns the existing `id`). Continue at step 2.
   - **Delete a template** with `crtalo.templates.delete({ slug })`:
     ```js
     return crtalo.templates.delete({ slug: 'architecture-brief' })
     ```
     Answers `{ deleted: slug, name }`. Refuses if an active job or editor currently holds a lock on that template board.

## Rules for the agent

- Do not call `crtalo.templates.create`, `crtalo.templates.open`, or `crtalo.templates.delete` inside a drawing run: they change something outside the drawing and are refused there. Run them in a service-level `script` call (no `id`).
- `crtalo.templates.list()` is read-only and works in service-level, drawing, and scoped editor runs.
- Never write `<data dir>/templates/` files by hand; use `crtalo.templates.*` so slugs, `meta.json`, and embedded assets stay valid.
