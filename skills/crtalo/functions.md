# Script functions

<!-- Generated from the registry by src/canvas_api/functions_doc.rs. Do not edit by hand: run CRTALO_REGEN_DOCS=1 cargo test --locked functions_md. -->

Every drawing action is a JavaScript function inside a `script` call. `canvas.<name>(args)` takes the arguments of the tool it names (without `id` and `revision`); `crtalo.<name>(args)` opens, exports, lists and reads things outside a drawing; `layout.<name>(...)` does geometry and draws nothing. Each example runs as written on both script engines, except where its section says the test suite runs it another way. Three placeholders stand for values a reader supplies: `<drawing>` is a drawing id, `<preview_token>` is the token of a preview made on that drawing (see scripting.md), and `<import file>` is the path of a drawing file in the import folder.

The sections are grouped as in the program: a drawing run (`canvas.*`) and a service-level run (`crtalo.*`) differ in what they may change, and the **Works in** line of each section says which. Read function-reference.md for each function's arguments in full.

## Registry parity

Each row is one registry operation and the function or functions that call it. A row marked `not bound` names the reason, and the test fails for any operation missing from this table.

| Registry operation | Kind | JavaScript | Works in | Effect |
|---|---|---|---|---|
| `canvas_open` | service | `crtalo.open` | service-level runs only: a drawing run refuses it | outside |
| `import_copy` | service | `crtalo.import_copy` | service-level runs only: a drawing run refuses it | outside |
| `get_state` | tool | `canvas.get_state` | headless drawing runs; editor agent runs; live window runs (every mode) | read |
| `draw` | tool | `canvas.draw` | headless drawing runs; editor agent runs; live window runs (every mode) | edit |
| `fill` | tool | `canvas.fill` | headless drawing runs; editor agent runs; live window runs (every mode) | edit |
| `letter` | tool | `canvas.letter` | headless drawing runs; editor agent runs; live window runs (every mode) | edit |
| `shapes` | tool | `canvas.shapes` | headless drawing runs; editor agent runs; live window runs (every mode) | edit |
| `stencils` | tool | `canvas.stencils` | headless drawing runs; editor agent runs; live window runs (every mode) | read |
| `diagram` | tool | `canvas.diagram` | headless drawing runs; editor agent runs; live window runs (every mode) | edit |
| `look` | tool | `canvas.look` | headless drawing runs; editor agent runs; live window runs (every mode) | read |
| `revise` | tool | `canvas.revise` | headless drawing runs; editor agent runs; live window runs (every mode) | edit |
| `edit_content` | tool | `canvas.edit_content` | headless drawing runs; editor agent runs; live window runs (draw, diagram, tidy) | edit |
| `place` | tool | `canvas.place` | headless drawing runs; editor agent runs; live window runs (draw, diagram) | edit |
| `pins` | tool | `canvas.pins` | headless drawing runs; editor agent runs; live window runs (draw, annotate, diagram) | edit |
| `scenes` | tool | `canvas.scenes` | headless drawing runs; editor agent runs; live window runs (draw, diagram, tidy) | edit |
| `picture` | tool | `canvas.picture` | headless drawing runs; editor agent runs; live window runs (draw) | edit |
| `callouts` | tool | `canvas.callouts` | headless drawing runs; editor agent runs; live window runs (draw, annotate, diagram) | edit |
| `stamps` | tool | `canvas.stamps`, `crtalo.stamps` | headless drawing runs; editor agent runs; live window runs (draw, diagram) | read |
| `stamp_add` | service | `crtalo.stamp_add` | service-level runs only: a drawing run refuses it | outside |
| `layout_align` | tool | `canvas.layout_align` | headless drawing runs; editor agent runs; live window runs (diagram, tidy) | edit |
| `tidy` | tool | `canvas.tidy` | headless drawing runs; editor agent runs; live window runs (diagram, tidy) | edit |
| `inspect` | tool | `canvas.inspect` | headless drawing runs; editor agent runs; live window runs (every mode) | read |
| `diagram_source` | tool | `canvas.diagram_source` | headless drawing runs; editor agent runs; live window runs (every mode) | read |
| `timeline_edit` | tool | `canvas.timeline_edit` | headless drawing runs; editor agent runs; live window runs (draw, diagram, tidy) | edit |
| `chart_edit` | tool | `canvas.chart_edit` | headless drawing runs; editor agent runs; live window runs (draw, diagram, tidy) | edit |
| `diagram_edit` | tool | `canvas.diagram_edit` | headless drawing runs; editor agent runs; live window runs (draw, diagram, tidy) | edit |
| `uml_edit` | tool | `canvas.uml_edit` | headless drawing runs; editor agent runs; live window runs (draw, diagram, tidy) | edit |
| `sequence_edit` | tool | `canvas.sequence_edit` | headless drawing runs; editor agent runs; live window runs (draw, diagram, tidy) | edit |
| `components` | tool | `canvas.components` | headless drawing runs; editor agent runs; live window runs (draw, diagram, tidy) | edit |
| `finish` | tool | `canvas.finish` | headless drawing runs; editor agent runs; live window runs (every mode) | edit |
| `export` | service | `crtalo.export` | service-level runs only: a drawing run refuses it | outside |
| `voices` | service | `crtalo.voices` | service-level runs and drawing runs | read |
| `narration_plan` | service | `crtalo.narration_plan` | service-level runs and drawing runs | read |
| `workspace` | service | `crtalo.workspace.begin`, `crtalo.workspace.commit`, `crtalo.workspace.discard`, `crtalo.workspace.list`, `crtalo.workspace.status` | see each function's section | see each function's section |
| `wait` | service | `crtalo.wait` | service-level runs and drawing runs | read |
| `list` | service | `crtalo.list` | service-level runs and drawing runs | read |
| `open_in_editor` | service | `crtalo.open_in_editor` | service-level runs only: a drawing run refuses it | outside |
| `apply_preview` | service | `crtalo.preview.apply`, `crtalo.preview.discard` | service-level runs only: a drawing run refuses it | outside |
| `create_drawing` | service | `crtalo.create_drawing` | service-level runs only: a drawing run refuses it | outside |
| `get_drawing` | service | `crtalo.job` | service-level runs and drawing runs | read |
| `generate_image` | tool | `canvas.generate_image` | editor agent runs | edit |
| `read_skill` | service | `crtalo.skill` | service-level runs, headless drawing runs, and editor and live window runs | read |
| `set_mode` | tool | `canvas.set_mode` | editor agent runs | read |
| `canvas_get_state` | legacy editor tool | not bound: A legacy editor tool, reached only through the editor's own dispatch. Replaced by `canvas.get_state`. | - | - |
| `canvas_layout_align` | legacy editor tool | not bound: A legacy editor tool, reached only through the editor's own dispatch. Replaced by `canvas.layout_align`. | - | - |
| `canvas_apply_patch` | legacy editor tool | not bound: A legacy editor tool, reached only through the editor's own dispatch. Scripts edit with canvas.revise and canvas.shapes. Replaced by `canvas.revise`. | - | - |
| `auto_layout` | tool | `canvas.auto_layout` | headless drawing runs; editor agent runs; live window runs (diagram, tidy) | edit |
| `script` | service | `crtalo.packs`, `crtalo.style`, `crtalo.styles.list`, `crtalo.styles.compile`, `crtalo.styles.create`, `crtalo.styles.open`, `crtalo.styles.set_default`, `crtalo.templates.list`, `crtalo.templates.create`, `crtalo.templates.open`, `crtalo.templates.delete`, `crtalo.documents.inspect`, `crtalo.documents.status`, `crtalo.documents.prepare`, `crtalo.documents.discard`, `crtalo.jobs.script`, `crtalo.jobs.cancel`, `crtalo.jobs.list`, `crtalo.recipes.save`, `crtalo.recipes.list`, `crtalo.recipes.get`, `crtalo.recipes.delete`, `crtalo.recipes.run`, `crtalo.ask`, `crtalo.runs.list`, `crtalo.share.create`, `crtalo.share.list`, `crtalo.share.link`, `crtalo.share.pause`, `crtalo.share.resume`, `crtalo.share.revoke`, `crtalo.share.disable_web`, `crtalo.merge.analyze`, `crtalo.help`, `crtalo.progress` | see each function's section | see each function's section |

## canvas: drawing tools

### `canvas.get_state`

Read the frozen canvas: elements, selection, pointer, groups, slide preferences and revision.

- Arguments: `detail` (string), `ids` (array), `limit` (integer), `offset` (integer), `pictures` (boolean), `projection` (string), `query` (object), `region` (array)
- Works in: headless drawing runs; editor agent runs; live window runs (every mode)
- Effect: read

```js
return canvas.state().canvas.total
```

### `canvas.draw`

Draw pen strokes in order, in world coordinates.

- Arguments: `behind` (string), `brush` (string), `color` (string), `group` (string), `hand` (string), `on` (string), `size` (number), `stage` (string), `strokes` (array, required)
- Works in: headless drawing runs; editor agent runs; live window runs (every mode)
- Effect: edit

```js
canvas.draw({ strokes: [{ group: 'tail', points: [[120, 300], [240, 180], [360, 300]], size: 3 }] }); return canvas.ids()
```

### `canvas.fill`

Colour a drawn region: a group, stroke ids (open strokes must meet within 40 units) or an SVG path.

- Arguments: `angle` (number), `color` (string), `d` (string), `element_id` (string), `fills` (array), `group` (string), `hand` (string), `opacity` (number), `points` (array), `region` (value), `size` (number), `stage` (string), `style` (string)
- Works in: headless drawing runs; editor agent runs; live window runs (every mode)
- Effect: edit

```js
canvas.draw({ strokes: [{ group: 'box', points: [[100, 200], [220, 200], [220, 300], [100, 300]], closed: true }] }); canvas.fill({ region: ['box'], color: '#ffe08a' }); return canvas.ids()
```

### `canvas.letter`

Editable handwritten text (font hand only; for typeset text use shapes kind text).

- Arguments: `align` (string), `at` (array, required), `color` (string), `font` (string), `group` (string), `hand` (string), `on` (string), `size` (number), `stage` (string), `text` (string, required), `width` (number)
- Works in: headless drawing runs; editor agent runs; live window runs (every mode)
- Effect: edit

```js
canvas.letter({ text: 'Hello', at: [60, 260], size: 40, element_id: 'hello' }); return canvas.ids()
```

### `canvas.shapes`

Shapes and bound arrows.

- Arguments: `arrows` (array), `on` (string), `shapes` (array)
- Works in: headless drawing runs; editor agent runs; live window runs (every mode)
- Effect: edit

```js
canvas.shapes({ shapes: [{ id: 'web', kind: 'rect', at: [40, 200], box: [120, 60], label: 'Web' }, { id: 'api', kind: 'rect', at: [220, 200], box: [120, 60], label: 'API' }, { id: 'db', kind: 'rect', at: [400, 200], box: [120, 60], label: 'DB' }], arrows: [{ id: 'web-api', from: 'web', to: 'api', flow: { look: 'comet' } }, { id: 'api-db', from: 'api', to: 'db', flow: { look: 'comet', scenes: ['s2'] } }] }); canvas.scenes({ set: [{ id: 's2', at: [0, 0], box: [600, 400], label: 'Part 2' }] }); return canvas.ids()
```

### `canvas.stencils`

Search installed shape packs for path stencils and icons.

- Arguments: `category` (string), `limit` (integer), `pack` (string), `query` (string)
- Works in: headless drawing runs; editor agent runs; live window runs (every mode)
- Effect: read

```js
return canvas.stencils({ query: 'gateway', pack: 'bpmn', limit: 5 }).length
```

### `canvas.diagram`

Edit ERD fields, lane membership and swimlane order atomically.

- Arguments: `lanes` (array), `parents` (array), `tables` (array)
- Works in: headless drawing runs; editor agent runs; live window runs (every mode)
- Effect: edit

```js
canvas.shapes({ shapes: [{ id: 'users', kind: 'erd_table', at: [40, 200], label: 'Users', fields: [{ id: 'pk', name: 'id', type: 'uuid', key: 'PK' }] }] }); canvas.diagram({ tables: [{ id: 'users', title: 'Users', fields: [{ id: 'pk', name: 'id', type: 'uuid', key: 'PK' }, { name: 'email', type: 'text' }] }] }); return canvas.ids()
```

### `canvas.look`

See the drawing.

- Arguments: `before` (value), `beside` (string), `columns` (integer), `compare` (string), `contact_sheet` (boolean), `crop` (value), `crops` (array), `grid` (boolean), `highlight` (value), `highlight_changed` (boolean), `highlight_color` (string), `highlight_width` (integer), `ids` (array), `max_bytes` (integer), `max_px` (integer), `problems` (value), `scale` (number), `scenes` (array), `size` (array), `theme` (string)
- Works in: headless drawing runs; editor agent runs; live window runs (every mode)
- Effect: read

```js
canvas.look({ crop: 'drawing' }); return canvas.ids()
```

_Run on a drawing draft by the test suite: Its picture is rendered by the renderer child, so the suite runs it on a draft with the test host's picture._

### `canvas.revise`

Change parts in place.

- Arguments: `back` (array), `backward` (array), `boolean` (array), `delete` (array), `duplicate` (array), `flip` (array), `forward` (array), `front` (array), `group` (array), `hide` (array), `lock` (array), `match` (array), `move` (array), `ports` (array), `recolor` (array), `replace` (array), `rotate` (array), `scale` (array), `show` (array), `stencil` (array), `style` (array), `ungroup` (array), `unlock` (array)
- Works in: headless drawing runs; editor agent runs; live window runs (every mode)
- Effect: edit

```js
canvas.revise({ move: [{ ids: ['left'], by: [20, 0] }] }); return canvas.ids()
```

### `canvas.edit_content`

Edit the text of Markdown cards, code cards and ordinary tables in place.

- Arguments: `edits` (array, required), `summary` (string)
- Works in: headless drawing runs; editor agent runs; live window runs (draw, diagram, tidy)
- Effect: edit

```js
canvas.place({ markdown: '# Title', at: [40, 200], box: [300, 160], element_id: 'note' }); canvas.edit_content({ edits: [{ id: 'note', markdown: '# New title' }] }); return canvas.ids()
```

### `canvas.place`

Put an image (absolute path or base64), code card, markdown card (scrolls in the window; exports show its top), saved stamp (colors recolour this copy), template, diagram block, native UML sequence or import on the canvas.

- Arguments: `alt` (string), `at` (array), `box` (value), `chart` (value), `code` (string), `colors` (object), `compose` (string), `diagram` (object), `element_id` (string), `excalidraw` (string), `group` (string), `hand` (string), `highlight` (array), `image` (value), `keep` (boolean), `lang` (string), `markdown` (string), `mermaid` (string), `openapi` (string), `plain` (boolean), `sql` (string), `stamp` (string), `svg` (string), `table` (string), `template` (string), `timeline` (string), `title` (string), `uml_sequence` (string)
- Works in: headless drawing runs; editor agent runs; live window runs (draw, diagram)
- Effect: edit

```js
canvas.place({ markdown: '# Notes', at: [40, 200], box: [300, 160] }); canvas.place({ uml_sequence: 'sequenceDiagram\nparticipant A as Alice\nparticipant B as Bob\nA->>B: Hello', at: [40, 420] }); return canvas.ids()
```

### `canvas.pins`

Numbered pins on anything: a picture, code card, table, shape or the canvas.

- Arguments: `pins` (array), `renumber` (array)
- Works in: headless drawing runs; editor agent runs; live window runs (draw, annotate, diagram)
- Effect: edit

```js
canvas.pins({ pins: [{ at: [200, 200], note: 'Check this' }] }); return canvas.ids()
```

### `canvas.scenes`

Replay and presentation scenes: invisible camera areas that export camera "scenes" and presentation mode (F5) visit in order; never painted or exported.

- Arguments: `aspect` (number), `delete` (array), `order` (array), `set` (array), `slides` (object), `suggest` (string)
- Works in: headless drawing runs; editor agent runs; live window runs (draw, diagram, tidy)
- Effect: edit

```js
canvas.scenes({ set: [{ id: 'overview', at: [0, 0], box: [600, 400], label: 'Overview' }] }); return canvas.ids()
```

### `canvas.picture`

Picture edits, draw only.

- Arguments: `action` (string, required), `index` (integer), `on` (boolean), `picture` (string, required), `rect` (array), `strength` (string or number)
- Works in: headless drawing runs; editor agent runs; live window runs (draw)
- Effect: edit

```js
const p = canvas.place({ image: 'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYAAAAAYAAjCB0C8AAAAASUVORK5CYII=', at: [40, 200], box: [120, 120] }); canvas.picture({ picture: p.ids[0], action: 'spotlight', rect: [40, 200, 60, 60] }); canvas.picture({ picture: p.ids[0], action: 'pixelate', rect: [40, 200, 30, 30], strength: 'strong' }); return canvas.ids()
```

### `canvas.callouts`

Callouts on anything: an arrow from a spot on a picture, code line, table row, shape or the canvas to a note box placed beside it automatically, or to another element such as a screenshot.

- Arguments: `callouts` (array, required)
- Works in: headless drawing runs; editor agent runs; live window runs (draw, annotate, diagram)
- Effect: edit

```js
canvas.callouts({ callouts: [{ on: 'left', at: [1, 0.5], note: 'Start here' }] }); return canvas.ids()
```

### `canvas.stamps`

List the saved stamps by name, size, kind (image, shape or drawing), detail and palette, to place with place {"stamp":"name"}.

- Arguments: none
- Works in: headless drawing runs; editor agent runs; live window runs (draw, diagram)
- Effect: read

```js
return canvas.stamps({})
```

### `canvas.layout_align`

Line elements up exactly: snap to the grid, place them in a row or column with equal gaps, align their edges or centres, or distribute them evenly.

- Arguments: `gap` (number), `ids` (array, required), `mode` (string, required)
- Works in: headless drawing runs; editor agent runs; live window runs (diagram, tidy)
- Effect: edit

```js
canvas.layout_align({ ids: ['left', 'right'], mode: 'top' }); return canvas.ids()
```

### `canvas.tidy`

Deterministic Tidy (the app's Region Tidy, not AI Tidy): snap to the grid, level nearly aligned boxes, space rows/columns of three or more, and straighten nearly straight loose connectors.

- Arguments: `ids` (array), `region` (array)
- Works in: headless drawing runs; editor agent runs; live window runs (diagram, tidy)
- Effect: edit

```js
canvas.tidy({ ids: ['left', 'right'] }); return canvas.ids()
```

### `canvas.inspect`

Deterministic quality check: clipped or awkward text, overlapping shapes and labels, connector crossings, uneven spacing, low contrast, off-page content, unassigned scene members, broken bindings, and detail lost at export size.

- Arguments: `codes` (array), `export_height` (integer), `export_width` (integer), `ids` (array), `limit` (integer), `min_severity` (string), `offset` (integer), `region` (array), `theme` (string)
- Works in: headless drawing runs; editor agent runs; live window runs (every mode)
- Effect: read

```js
return canvas.inspect({ min_severity: 'blocking' }).summary
```

### `canvas.diagram_source`

Print the source text of a diagram block or loose shapes as Mermaid or D2, without changing the drawing.

- Arguments: `element_id` (string), `ids` (array), `lang` (string)
- Works in: headless drawing runs; editor agent runs; live window runs (every mode)
- Effect: read

```js
return canvas.diagram_source({ ids: ['left', 'right'], lang: 'd2' }).text
```

### `canvas.timeline_edit`

Edit a timeline's lanes, tracks and events in place; keeps its id, box and arrows.

- Arguments: `element_id` (string, required), `ops` (array), `source` (string)
- Works in: headless drawing runs; editor agent runs; live window runs (draw, diagram, tidy)
- Effect: edit

```js
const p = canvas.place({ timeline: 'timeline\nlane work Work\ntrack ana #e03131 Ana\n2008 start ana work First job', at: [40, 200] }); canvas.timeline_edit({ element_id: p.ids[0], ops: [{ op: 'add_event', statement: '2012 event ana Promotion' }] }); return canvas.ids()
```

### `canvas.chart_edit`

Edit a chart's type, data, series and options in place; keeps its id, box and arrows.

- Arguments: `element_id` (string, required), `ops` (array), `source` (value)
- Works in: headless drawing runs; editor agent runs; live window runs (draw, diagram, tidy)
- Effect: edit

```js
canvas.place({ chart: { type: 'bar', categories: ['A', 'B'], series: [{ name: 'Sales', values: [3, 5] }] }, at: [40, 200], box: [400, 300], element_id: 'chart' }); canvas.chart_edit({ element_id: 'chart', ops: [{ op: 'set_value', series: 'Sales', category: 'A', value: 4 }] }); return canvas.ids()
```

### `canvas.diagram_edit`

Edit a diagram block in place: its source text, language, layout direction, dragged node positions, or convert it to loose shapes.

- Arguments: `convert` (string), `direction` (string), `element_id` (string, required), `lang` (string), `place` (object), `relayout` (boolean), `text` (string)
- Works in: headless drawing runs; editor agent runs; live window runs (draw, diagram, tidy)
- Effect: edit

```js
const p = canvas.place({ diagram: { lang: 'mermaid', text: 'flowchart LR\n  A[Start] --> B[End]' }, at: [40, 200], box: [400, 240], element_id: 'flow' }); canvas.diagram_edit({ element_id: 'flow', text: 'flowchart LR\n  A[Start] --> B[End]\n  B --> C[Done]', direction: 'down' }); return canvas.ids()
```

### `canvas.uml_edit`

Edit a UML class in place: add attributes or operations, remove members, rename the class, change its kind, or replace its whole editor text (#n markers keep member ids).

- Arguments: `add_attribute` (value), `add_operation` (value), `element_id` (string, required), `kind` (string), `remove` (value), `rename` (string), `text` (string)
- Works in: headless drawing runs; editor agent runs; live window runs (draw, diagram, tidy)
- Effect: edit

```js
canvas.shapes({ shapes: [{ id: 'Order', kind: 'uml_class', at: [100, 100], uml: { name: 'Order', kind: 'class', attributes: ['- id: OrderId'], operations: ['+ place(): void'] } }] }); canvas.uml_edit({ element_id: 'Order', add_attribute: '- total: Money' }); return canvas.ids()
```

### `canvas.sequence_edit`

Edit a UML sequence (uml_sequence or Mermaid sequence diagram) in place: replace its whole Mermaid sequenceDiagram source, or append one message.

- Arguments: `add_message` (object), `element_id` (string, required), `text` (string)
- Works in: headless drawing runs; editor agent runs; live window runs (draw, diagram, tidy)
- Effect: edit

```js
canvas.place({ uml_sequence: 'sequenceDiagram\nparticipant A as Alice\nparticipant B as Bob\nA->>B: Hello', at: [600, 200], element_id: 'seq' }); canvas.sequence_edit({ element_id: 'seq', add_message: { from: 'B', to: 'A', label: 'Hi', kind: 'reply' } }); return canvas.ids()
```

### `canvas.components`

Reusable masters, linked instances, parameters, ports, tokens, named styles and the shared library.

- Arguments: `align` (string), `at` (array), `conflict` (string), `corner_radius` (number), `dash` (string), `element_id` (string), `end` (string), `fill` (string), `fill_style` (string), `font` (string), `font_size` (number), `ids` (array), `kind` (string), `library` (object), `master` (string), `masters` (array), `name` (string), `new_name` (string), `old` (string), `op` (string, required), `opacity` (number), `parameters` (array), `params` (object), `port` (string), `preview` (boolean), `replace` (boolean), `stroke` (string), `stroke_width` (number), `style` (string), `target` (string), `template_id` (string), `text` (string), `text_color` (string), `value` (value)
- Works in: headless drawing runs; editor agent runs; live window runs (draw, diagram, tidy)
- Effect: edit

```js
return canvas.components({ op: 'list' })
```

### `canvas.finish`

Final check: colours asked for, size, off-page strokes, whether you looked, and the quality inspector's blocking findings (clipped text, meaningful overlaps, blank result).

- Arguments: `accept` (array), `summary` (string)
- Works in: headless drawing runs; editor agent runs; live window runs (every mode)
- Effect: edit

```js
canvas.shapes({ shapes: [{ id: 'title', kind: 'text', at: [40, 40], box: [300, 60], label: 'Title' }] }); return canvas.finish({ summary: 'Title added' })
```

### `canvas.generate_image`

Generate or edit a raster image with an image model (e.g.

- Arguments: `alt` (string), `aspect` (string), `at` (array), `box` (value), `group` (string), `images` (array), `model` (string), `place` (boolean), `prompt` (string, required), `resolution` (string)
- Works in: editor agent runs
- Effect: edit

```js
return canvas.generate_image({ prompt: 'a cat' })
```

_Not run by the test suite: Only the editor agent's run may generate an image, and a headless drawing refuses it. The test environment has no image model. The editor's scoped runner tests (`scoped_script.rs`) run it with a test picture._

### `canvas.set_mode`

Switch the working mode: draw for pen strokes and picture crop or redact, diagram for shapes and arrows, annotate for marks over pictures, tidy to clean up.

- Arguments: `mode` (string, required)
- Works in: editor agent runs
- Effect: read

```js
return canvas.set_mode({ mode: 'diagram' })
```

_Not run by the test suite: Only the editor agent's run and live runs may change the working mode, and a headless drawing refuses it. No test runs it yet: the scoped runner's tests cover its gates, not this function._

### `canvas.auto_layout`

Deterministic layout engines: flow, graph (LR dependency, cycles ok), tree/mindmap, radial, swimlane, erd, sequence, grid or masonry.

- Arguments: `at` (array), `columns` (integer), `direction` (string), `gap` (number), `h_gap` (number), `ids` (array), `kind` (string), `preview` (boolean), `region` (array), `root` (string), `route_connectors` (boolean), `scope` (string), `v_gap` (number), `width` (number)
- Works in: headless drawing runs; editor agent runs; live window runs (diagram, tidy)
- Effect: edit

```js
canvas.shapes({ shapes: [{ id: 'a', kind: 'rect', at: [0, 0], box: [120, 60] }, { id: 'b', kind: 'rect', at: [300, 200], box: [120, 60] }], arrows: [{ id: 'ab', from: 'a', to: 'b' }] }); return canvas.auto_layout({ preview: true, kind: 'graph' })
```

## canvas: shorthands

### `canvas.erase`

Deletes elements by id, by group, or every element inside a rectangle.

- Arguments: as the tool it names, or none
- Works in: drawing runs (headless, editor and live)
- Effect: edit

```js
canvas.erase({ ids: ['left'] }); return canvas.ids()
```

### `canvas.state`

The drawing's state, as canvas.get_state gives it (the summary unless asked).

- Arguments: as the tool it names, or none
- Works in: drawing runs (headless, editor and live)
- Effect: read

```js
return canvas.state().canvas.total
```

### `canvas.element`

One element by id, or null.

- Arguments: as the tool it names, or none
- Works in: drawing runs (headless, editor and live)
- Effect: read

```js
return canvas.element('left') !== null
```

### `canvas.ids`

Every element id.

- Arguments: as the tool it names, or none
- Works in: drawing runs (headless, editor and live)
- Effect: read

```js
return canvas.ids()
```

### `canvas.query`

Elements matching filters such as kind, group, text or region.

- Arguments: as the tool it names, or none
- Works in: drawing runs (headless, editor and live)
- Effect: read

```js
return canvas.query({ kind: 'rect', projection: 'ids' })
```

## canvas: checks, corrections and handoff

### `canvas.savepoint`

Marks the run's draft; returns an id for restore and diff. Lives only in this run.

- Arguments: a savepoint id from canvas.savepoint
- Works in: drawing runs (headless, editor and live)
- Effect: read

```js
const sp = canvas.savepoint(); canvas.revise({ move: [{ ids: ['left'], by: [10, 0] }] }); canvas.restore(sp); return canvas.diff(sp)
```

### `canvas.restore`

Puts the draft back to a savepoint of this run (later savepoints are dropped); the run goes on.

- Arguments: a savepoint id from canvas.savepoint
- Works in: drawing runs (headless, editor and live)
- Effect: edit

```js
const sp = canvas.savepoint(); canvas.erase({ ids: ['right'] }); canvas.restore(sp); return canvas.ids()
```

### `canvas.diff`

Element ids added, modified and deleted since a savepoint: { added, modified, deleted }.

- Arguments: a savepoint id from canvas.savepoint
- Works in: drawing runs (headless, editor and live)
- Effect: read

```js
const sp = canvas.savepoint(); canvas.shapes({ shapes: [{ id: 'extra', kind: 'rect', at: [40, 200], box: [120, 60] }] }); return canvas.diff(sp)
```

### `canvas.applyFixes`

Applies the fix each inspect finding carries; options.codes limits it. A failing fix does not stop the rest.

- Arguments: the findings of canvas.inspect, and options `{codes}`
- Works in: drawing runs (headless, editor and live)
- Effect: edit

```js
canvas.shapes({ shapes: [{ id: 'tiny', kind: 'rect', at: [40, 200], box: [160, 30], label: 'Quarterly results', font_size: 40 }] }); const r = canvas.inspect({ min_severity: 'blocking' }); return canvas.applyFixes(r.findings, { codes: ['text_clipped'] })
```

### `canvas.score`

One number for the drawing's findings (lower is better), with counts by code and severity.

- Arguments: options `{weights}`
- Works in: drawing runs (headless, editor and live)
- Effect: read

```js
return canvas.score({ weights: { blocking: 10, warning: 2 } }).score
```

### `canvas.expect`

Declarative checks: ids_exist, arrow, no_codes, inside, colours_used, label_contains. Returns { passed, checks }.

- Arguments: `checks`, a list of checks
- Works in: drawing runs (headless, editor and live)
- Effect: read

```js
return canvas.expect({ checks: [{ check: 'ids_exist', ids: ['left', 'right'] }] }).passed
```

### `canvas.spec.set`

Saves a checklist (the expect format) with the drawing. finish refuses until it passes; null clears it.

- Arguments: `checks`, a list of checks
- Works in: drawing runs (headless, editor and live)
- Effect: edit

```js
canvas.spec.set({ checks: [{ check: 'ids_exist', ids: ['left'] }] }); return canvas.spec.check().passed
```

### `canvas.spec.get`

The saved checklist, or null.

- Arguments: none
- Works in: drawing runs (headless, editor and live)
- Effect: read

```js
canvas.spec.set({ checks: [{ check: 'ids_exist', ids: ['left'] }] }); return canvas.spec.get()
```

### `canvas.spec.check`

Runs the saved checklist now: { passed, checks }.

- Arguments: none
- Works in: drawing runs (headless, editor and live)
- Effect: read

```js
canvas.spec.set({ checks: [{ check: 'ids_exist', ids: ['left'] }] }); return canvas.spec.check().passed
```

### `canvas.graph`

The diagram as nodes, edges, open and broken connectors, orphans, cycles and components.

- Arguments: none
- Works in: drawing runs (headless, editor and live)
- Effect: read

```js
const g = canvas.graph(); return { orphans: g.orphans, cycles: g.cycles }
```

### `canvas.texts`

Every label and text with its element id and box, for completeness and spelling checks.

- Arguments: none
- Works in: drawing runs (headless, editor and live)
- Effect: read

```js
return canvas.texts().map(t => t.text)
```

### `canvas.pixels`

Image statistics of a crop, without a picture: ink coverage and bounds, colours, blank areas, contrast.

- Arguments: `crop` (and optional `max_px`)
- Works in: drawing runs (headless, editor and live)
- Effect: read

```js
return canvas.pixels({ crop: 'drawing' }).coverage
```

_Run on a drawing draft by the test suite: It measures a rendered picture, so the suite runs it on a draft with the test host's picture._

### `canvas.handoff`

Return it from the program to end the run as needs_decision, with a question, findings, what was tried and crop pictures.

- Arguments: `question`, and optionally `crops`, `findings` and `tried`
- Works in: drawing runs (headless, editor and live)
- Effect: ends run

```js
return canvas.handoff({ question: 'Shrink the labels, or widen the page?', findings: [], tried: ['wrap at three lines'] })
```

### `canvas.validate`

Dry-runs one tool call's arguments on a copy of the draft: { ok, problems, warnings }. Changes nothing.

- Arguments: a tool name and its arguments
- Works in: drawing runs (headless, editor and live)
- Effect: read

```js
return canvas.validate('shapes', { shapes: [{ id: 'probe', kind: 'rect', at: [0, 0], box: [80, 40] }] }).ok
```

### `canvas.help`

help() lists the functions; help('name') gives a tool's arguments and an example.

- Arguments: an optional tool or function name
- Works in: drawing runs (headless, editor and live)
- Effect: read

```js
return canvas.help('shapes').name
```

### `canvas.documents`

Document import in a drawing run: { op: 'reference', plan, unit } answers a unit's reference picture and its objects; { op: 'import', plan, at?, columns?, on_frames? } adds the prepared plan as one edit. Plans come from crtalo.documents.prepare; import needs a whole-drawing run.

- Arguments: `op`: reference (`plan`, `unit`) or import (`plan`, optional `at`, `columns`, `on_frames`)
- Works in: drawing runs (headless, editor and live)
- Effect: edit

```js
return canvas.documents({ op: 'import', plan: '<plan id>', columns: 2 })
```

_Not run by the test suite: Its plan comes from crtalo.documents.prepare in a service started with --import-root and a source file. The production backend, preview import and reference/import paths are tested end to end with the Smart Import fixture bytes in headless/service_documents_tests.rs._

### `canvas.merge.begin`

Begins merging a drawing into this one: { from: { path } (a file in the import folder) or { drawing: id }, mode: auto, separate or compare, auto_apply?: bool (default true) }. Clean, blank-canvas, and unrelated merges auto-apply when auto_apply is true; conflicts stay pending until resolved and applied.

- Arguments: `from` ({path} or {drawing}), `mode` (auto, separate or compare) and `auto_apply` (default true)
- Works in: drawing runs (headless, editor and live)
- Effect: edit

```js
canvas.revise({ move: [{ ids: ['left'], by: [10, 0] }] }); return canvas.merge.begin({ from: { path: '<import file>' } })
```

### `canvas.merge.look`

A picture of one hunk: base, ours and theirs side by side, cropped to the hunk's box.

- Arguments: `hunk`, and for resolve `take` or `elements`
- Works in: drawing runs (headless, editor and live)
- Effect: read

```js
canvas.revise({ move: [{ ids: ['left'], by: [10, 0] }] }); canvas.merge.begin({ from: { path: '<import file>' } }); return canvas.merge.look({ hunk: 1 })
```

_Not run by the test suite: It renders a picture of three drawings through the service's renderer process, which the test binary cannot be. The merge it looks at is run by the other merge examples; its picture is checked by merge_calls_tests.rs where the renderer is available._

### `canvas.merge.resolve`

Chooses for one hunk: { hunk, take: ours, theirs or both }, or { hunk, elements } with elements inside the hunk's box.

- Arguments: `hunk`, and for resolve `take` or `elements`
- Works in: drawing runs (headless, editor and live)
- Effect: edit

```js
canvas.revise({ move: [{ ids: ['left'], by: [10, 0] }] }); canvas.merge.begin({ from: { path: '<import file>' } }); const pick = await crtalo.ask({ question: 'Keep ours or take theirs for hunk 1?', options: ['ours', 'theirs'] }); canvas.merge.resolve({ hunk: 1, take: pick.action === 'theirs' ? 'theirs' : 'ours' }); return pick
```

_Run by the test suite with a pause: The example waits for a choice, and the test suite resumes it with {action: 'keep'}._

### `canvas.merge.status`

The pending merge: its source, its unresolved hunks and the summary.

- Arguments: none
- Works in: drawing runs (headless, editor and live)
- Effect: read

```js
canvas.revise({ move: [{ ids: ['left'], by: [10, 0] }] }); canvas.merge.begin({ from: { path: '<import file>' } }); return canvas.merge.status()
```

### `canvas.merge.apply`

Commits the pending merge as one revision and records it in the drawing's lineage. Refused while hunks are open unless { unresolved: ours or theirs } is given.

- Arguments: optional `unresolved`: ours or theirs
- Works in: drawing runs (headless, editor and live)
- Effect: edit

```js
canvas.revise({ move: [{ ids: ['left'], by: [10, 0] }] }); canvas.merge.begin({ from: { path: '<import file>' } }); return canvas.merge.apply({ unresolved: 'ours' })
```

### `canvas.merge.abort`

Drops the pending merge. The drawing is left as it was before the merge began.

- Arguments: none
- Works in: drawing runs (headless, editor and live)
- Effect: edit

```js
canvas.revise({ move: [{ ids: ['left'], by: [10, 0] }] }); canvas.merge.begin({ from: { path: '<import file>' } }); return canvas.merge.abort()
```

## crtalo: services

### `crtalo.open`

Start a drawing, or continue one by id (size then resizes its page).

- Arguments: `accept_external` (boolean), `brief` (string), `external_digest` (string), `file` (string), `folder` (string), `id` (string), `live` (boolean), `mode` (string), `paper` (string), `revision` (integer), `scope` (value), `size` (array), `style` (string), `template` (string), `theme` (string), `title` (string), `wait` (boolean), `window` (string)
- Works in: service-level runs only: a drawing run refuses it
- Effect: outside

```js
return crtalo.open({ title: 'Fox', brief: 'an orange fox with brown socks', size: [800, 600] })
```

### `crtalo.list`

Earlier drawings, newest first, and live windows that allow drawing.

- Arguments: `folder` (string), `limit` (integer), `query` (string)
- Works in: service-level runs and drawing runs
- Effect: read

```js
return crtalo.list({ limit: 5 })
```

### `crtalo.import_copy`

Make a new drawing from a COPY of a .rune-canvas.json file in the operator's --import-root folder.

- Arguments: `path` (string, required)
- Works in: service-level runs only: a drawing run refuses it
- Effect: outside

```js
return crtalo.import_copy({ path: '<import file>' })
```

### `crtalo.create_drawing`

Simple diagrams.

- Arguments: `folder` (string), `plan` (object, required), `video` (object)
- Works in: service-level runs only: a drawing run refuses it
- Effect: outside

```js
return crtalo.create_drawing({ plan: { title: 'Box', elements: [{ id: 'box', kind: 'rect', x: 40, y: 40, w: 160, h: 90, label: 'Box' }] } })
```

### `crtalo.job`

Read job status and artifact URLs, optionally with the preview image.

- Arguments: `include_preview` (boolean), `job_id` (string, required)
- Works in: service-level runs and drawing runs
- Effect: read

```js
const made = crtalo.create_drawing({ plan: { title: 'Job', elements: [{ id: 'a', kind: 'rect', x: 40, y: 40, w: 160, h: 90, label: 'A' }] } }); return crtalo.job({ job_id: made.id })
```

### `crtalo.wait`

Wait until a drawing or export is ready (up to seconds, default 20), then get its status and preview.

- Arguments: `id` (string, required), `preview` (boolean), `seconds` (number)
- Works in: service-level runs and drawing runs
- Effect: read

```js
const d = crtalo.open({ title: 'Wait' }); return crtalo.wait({ id: d.id, seconds: 1 })
```

### `crtalo.export`

Export png, svg, pdf, mp4 or gif.

- Arguments: `camera` (string), `captions` (boolean), `chrome` (boolean), `crop` (string), `flow` (boolean), `format` (string, required), `height` (integer), `id` (string, required), `narration` (boolean), `pages` (string), `paper` (string), `rest` (string), `scale` (number), `scene_hold` (number), `scope` (string), `seconds` (number), `show_tip` (boolean), `speed` (number), `style` (string), `subtitles` (array), `theme` (string), `ui_script` (array), `voice` (string), `width` (integer)
- Works in: service-level runs only: a drawing run refuses it
- Effect: outside

```js
const d = crtalo.open({ title: 'Export', size: [800, 600] }); return crtalo.export({ id: d.id, format: 'png', width: 400 })
```

_Not run by the test suite: The picture is written by a child of the running binary (`--export`), and this test binary cannot be that child. tests/script_surface.rs runs the export end to end, through the script tool._

### `crtalo.voices`

The configured narration voice engine, its saved default_voice, its voice ids, and the remote host narration text goes to (null for local engines and loopback s….

- Arguments: none
- Works in: service-level runs and drawing runs
- Effect: read

```js
return crtalo.voices()
```

### `crtalo.narration_plan`

A drawing's narration timing plan: per narrated scene {id, label, chars, seconds (cached or estimated at 15 chars/s), cached, start}, resolved voice and default….

- Arguments: `id` (string, required), `voice` (string)
- Works in: service-level runs and drawing runs
- Effect: read

```js
return crtalo.narration_plan({ id: '<drawing>' })
```

### `crtalo.open_in_editor`

Open a drawing in the Crtalo app when the person asks to see or edit it.

- Arguments: `id` (string, required)
- Works in: service-level runs only: a drawing run refuses it
- Effect: outside

```js
const d = crtalo.open({ title: 'Editor' }); return crtalo.open_in_editor({ id: d.id })
```

_Not run by the test suite: It opens the drawing in the Crtalo app's window, and the test environment has no window to open._

### `crtalo.preview.apply`

Commit exactly the edit a preview returned, without running it again.

- Arguments: `commit_id` (string), `id` (string, required), `preview_token` (string, required), `token` (string)
- Works in: service-level runs only: a drawing run refuses it
- Effect: outside

```js
return crtalo.preview.apply({ id: '<drawing>', preview_token: '<preview_token>' })
```

### `crtalo.preview.discard`

Commit exactly the edit a preview returned, without running it again.

- Arguments: `commit_id` (string), `id` (string, required), `preview_token` (string, required), `token` (string)
- Works in: service-level runs only: a drawing run refuses it
- Effect: outside

```js
return crtalo.preview.discard({ id: '<drawing>', preview_token: '<preview_token>' })
```

### `crtalo.stamps`

List the saved stamps by name, size, kind (image, shape or drawing), detail and palette, to place with place {"stamp":"name"}.

- Arguments: none
- Works in: service-level runs and drawing runs
- Effect: read

```js
return crtalo.stamps()
```

### `crtalo.packs`

Installed shape packs: each pack's id, name, version, licence, whether it is enabled and its shape count, plus any broken user packs with the reason.

- Arguments: none
- Works in: service-level runs, headless drawing runs, and editor and live window runs
- Effect: read

```js
return crtalo.packs().packs.length
```

### `crtalo.stamp_add`

Save elements of a drawing as a reusable stamp, only when the person asks for one.

- Arguments: `ids` (array, required), `name` (string, required), `palette` (array)
- Works in: service-level runs only: a drawing run refuses it
- Effect: outside

```js
return crtalo.stamp_add({ id: '<drawing>', ids: ['left'], name: 'Box' })
```

### `crtalo.skill`

Reads one file of the Crtalo skill, or one markdown section of it, as text. Answers file, text, section (its title and level, or null), offset, end, file_bytes, total_bytes, paged and next_offset. A read returns at most 24 KiB: when next_offset is not null, call again with {file, offset: next_offset} (and the same section) until it is null.

- Arguments: `file` (string, required; a path from the skill such as `hand-drawing.md`), or the path as text alone; optional `section` (string: a heading's title or its slug, such as `brushes-and-hands`, read up to the next heading of the same or a higher level, outside code fences) and optional `offset` (integer, a previous `next_offset`, counted inside the section when one is named)
- Works in: service-level runs, headless drawing runs, and editor and live window runs
- Effect: read

```js
return crtalo.skill({file: 'hand-drawing.md', section: 'brushes-and-hands'})
```

### `crtalo.style`

The Markdown of one style: crtalo.style() for the default style the person chose (the built-in one unless they set another), or crtalo.style({slug}). Read it before drawing when the request names a style or the default look applies; the request wins where it differs.

- Arguments: a slug as text, or `{slug}` (string, optional); none gives the default style
- Works in: service-level runs, headless drawing runs, and editor and live window runs
- Effect: read

```js
return crtalo.style()
```

### `crtalo.styles.list`

The styles, default first and then the person's by name, each with its summary, whether it is compiled or stale, and whether it is the default; the answer also names the default's slug.

- Arguments: none
- Works in: service-level runs, headless drawing runs, and editor and live window runs
- Effect: read

```js
return crtalo.styles.list()
```

### `crtalo.styles.compile`

Compiles a person's style board into its style.md (the rules pass, and the AI pass when a service agent is set). Refuses default.

- Arguments: `{slug}` (string, required, as styles.list names it) and optional `ai` (boolean; false skips the AI pass)
- Works in: service-level runs only: a drawing run refuses it
- Effect: outside

```js
return crtalo.styles.compile({ slug: 'example', ai: false })
```

### `crtalo.styles.create`

Makes a style from the starter board, or from a copy of `from` ('default' or another style's slug), and opens its board as a drawing to draw on. Answers the drawing's id and revision, with the slug, the board path and the next step. Export the board as PNG and show it; compile after the person approves.

- Arguments: `{name}` (string, required) and optional `from` (string: `default` or another style's slug)
- Works in: service-level runs only: a drawing run refuses it
- Effect: outside

```js
return crtalo.styles.create({ name: 'Ink Sketch', from: 'default' })
```

### `crtalo.styles.open`

Opens an existing style's board as a drawing to edit, with the same answer as crtalo.styles.create. Refuses default: crtalo.styles.create({name, from: 'default'}) makes a copy.

- Arguments: `{slug}` (string, required); the built-in default cannot be opened
- Works in: service-level runs only: a drawing run refuses it
- Effect: outside

```js
return crtalo.styles.open({ slug: 'example' })
```

### `crtalo.styles.set_default`

Makes a style the default that Ask AI and agents read when no style is named, kept in the styles folder's settings.json. Answers {default, name}. Only when the person asks to make a style their default. Refuses unknown slugs, and 'default' puts the built-in style back.

- Arguments: `{slug}` (string, required)
- Works in: service-level runs only: a drawing run refuses it
- Effect: outside

```js
return crtalo.styles.set_default({ slug: 'example' })
```

### `crtalo.templates.list`

Lists saved templates sorted by name, each with slug, name, summary, and elements.

- Arguments: none
- Works in: service-level runs, headless drawing runs, and editor and live window runs
- Effect: read

```js
return crtalo.templates.list()
```

### `crtalo.templates.create`

Creates a user template (blank or copied from `from`) and opens its board as a drawing to draw on. Answers id, revision, slug, name, board, canvas, and next.

- Arguments: {name (string, required), from (string), summary (string)}
- Works in: service-level runs only: a drawing run refuses it
- Effect: outside

```js
return crtalo.templates.create({ name: 'Sprint Retrospective', summary: 'Columns and action items' })
```

### `crtalo.templates.open`

Opens an existing template's board as a drawing to edit, with the same answer as crtalo.templates.create.

- Arguments: {slug (string, required)}
- Works in: service-level runs only: a drawing run refuses it
- Effect: outside

```js
return crtalo.templates.open({ slug: 'example' })
```

### `crtalo.templates.delete`

Deletes a template folder. Refuses any template currently held by an active job or editor.

- Arguments: {slug (string, required)}
- Works in: service-level runs only: a drawing run refuses it
- Effect: outside

```js
const t = crtalo.templates.create({ name: 'To Delete' }); return crtalo.templates.delete({ slug: t.slug })
```

### `crtalo.documents.inspect`

Admits a file from the service's import folder for a drawing and starts its probe on a worker. Answers the ticket, its state and expiry; poll it with crtalo.documents.status.

- Arguments: `id` (a drawing id) and `path` (an absolute file in the service's import folder)
- Works in: service-level runs only: a drawing run refuses it
- Effect: outside

```js
return crtalo.documents.inspect({ id: '<drawing>', path: '<import file>' })
```

_Not run by the test suite: It admits a file from the service's --import-root, which this example run does not configure. Admission, probing and the production reader are tested with the Smart Import fixture bytes in headless/service_documents_tests.rs._

### `crtalo.documents.status`

A document import ticket's state; once probed, a page of its units (1-based ordinals, up to 100) with capabilities and issues; once ready, its plan id.

- Arguments: `ticket`, and optional `offset` and `limit` (1 to 100)
- Works in: service-level runs and drawing runs
- Effect: read

```js
const t = crtalo.documents.inspect({ id: '<drawing>', path: '<import file>' }); return crtalo.documents.status({ ticket: t.ticket, limit: 10 })
```

_Not run by the test suite: It reads a probe ticket from a service started with --import-root. The probe and ticket lifecycle are tested with the production backend in headless/service_documents_tests.rs._

### `crtalo.documents.prepare`

Freezes the conversion of the selected units (1-based source ordinals) of a probed import for canvas.documents. Runs on a worker; poll status until ready for the plan id.

- Arguments: `ticket`, `selection` (1-based unit ordinals) and optional `options` (`conversion`, `scenes`, `notes`)
- Works in: service-level runs only: a drawing run refuses it
- Effect: outside

```js
const t = crtalo.documents.inspect({ id: '<drawing>', path: '<import file>' }); return crtalo.documents.prepare({ ticket: t.ticket, selection: [1, 3], options: { conversion: 'editable', scenes: true } })
```

_Not run by the test suite: It converts a probed ticket from a service started with --import-root. Preparation with the production reader is tested with the Smart Import fixture bytes in headless/service_documents_tests.rs._

### `crtalo.documents.discard`

Releases a document import ticket and its plans. Idempotent; answers {discarded: true} even for an unknown ticket.

- Arguments: `ticket`
- Works in: service-level runs only: a drawing run refuses it
- Effect: outside

```js
return crtalo.documents.discard({ ticket: 'no-such-ticket' })
```

### `crtalo.workspace.begin`

An uncommitted, region-locked copy of part of a drawing: begin, commit, discard, list or status.

- Arguments: `accept` (array), `elements` (array), `id` (string), `lock` (boolean), `region` (value), `scene` (string), `ttl_minutes` (integer), `workspace` (string)
- Works in: service-level runs only: a drawing run refuses it
- Effect: outside

```js
const d = crtalo.open({ title: 'Workspace', size: [800, 600] }); return crtalo.workspace.begin({ id: d.id, region: [0, 0, 400, 300] })
```

### `crtalo.workspace.commit`

An uncommitted, region-locked copy of part of a drawing: begin, commit, discard, list or status.

- Arguments: `accept` (array), `elements` (array), `id` (string), `lock` (boolean), `region` (value), `scene` (string), `ttl_minutes` (integer), `workspace` (string)
- Works in: service-level runs only: a drawing run refuses it
- Effect: outside

```js
const d = crtalo.open({ title: 'Commit', size: [800, 600] }); const ws = crtalo.workspace.begin({ id: d.id, region: [0, 0, 400, 300] }); return crtalo.workspace.commit(ws.workspace)
```

### `crtalo.workspace.discard`

An uncommitted, region-locked copy of part of a drawing: begin, commit, discard, list or status.

- Arguments: `accept` (array), `elements` (array), `id` (string), `lock` (boolean), `region` (value), `scene` (string), `ttl_minutes` (integer), `workspace` (string)
- Works in: service-level runs only: a drawing run refuses it
- Effect: outside

```js
const d = crtalo.open({ title: 'Discard', size: [800, 600] }); const ws = crtalo.workspace.begin({ id: d.id, region: [0, 0, 400, 300] }); return crtalo.workspace.discard(ws.workspace)
```

### `crtalo.workspace.list`

An uncommitted, region-locked copy of part of a drawing: begin, commit, discard, list or status.

- Arguments: `accept` (array), `elements` (array), `id` (string), `lock` (boolean), `region` (value), `scene` (string), `ttl_minutes` (integer), `workspace` (string)
- Works in: service-level runs and drawing runs
- Effect: read

```js
const d = crtalo.open({ title: 'List', size: [800, 600] }); crtalo.workspace.begin({ id: d.id, region: [0, 0, 400, 300] }); return crtalo.workspace.list({ id: d.id })
```

### `crtalo.workspace.status`

An uncommitted, region-locked copy of part of a drawing: begin, commit, discard, list or status.

- Arguments: `accept` (array), `elements` (array), `id` (string), `lock` (boolean), `region` (value), `scene` (string), `ttl_minutes` (integer), `workspace` (string)
- Works in: service-level runs and drawing runs
- Effect: read

```js
const d = crtalo.open({ title: 'Status', size: [800, 600] }); const ws = crtalo.workspace.begin({ id: d.id, region: [0, 0, 400, 300] }); return crtalo.workspace.status(ws.workspace)
```

### `crtalo.jobs.script`

Starts a background script run of a drawing and answers {job, status}; the arguments go to script unchanged.

- Arguments: `{id}` (a drawing id, required) and `revision`, with `code` or `recipe` and the other script arguments; the job always runs in the background
- Works in: service-level runs only: a drawing run refuses it
- Effect: outside

```js
const d = crtalo.open({ title: 'Job', size: [800, 600] }); const job = crtalo.jobs.script({ id: d.id, revision: d.revision, code: "canvas.shapes({ shapes: [{ id: 'a', kind: 'rect', at: [40, 40], box: [120, 60] }] }); return canvas.ids()" }); return crtalo.wait({ id: job.job, seconds: 10 })
```

### `crtalo.jobs.cancel`

Stops a background script run, as script {cancel} does.

- Arguments: the job id as text, or `{job}` (string, required), as jobs.script or jobs.list answered it
- Works in: service-level runs only: a drawing run refuses it
- Effect: outside

```js
const d = crtalo.open({ title: 'Cancel', size: [800, 600] }); const job = crtalo.jobs.script({ id: d.id, revision: d.revision, max_seconds: 60, code: "for (let i = 0; i < 100000; i++) canvas.ids()" }); return crtalo.jobs.cancel(job.job)
```

### `crtalo.jobs.list`

The script jobs, newest first; {id} for one drawing.

- Arguments: optional `id` (a drawing id); none lists every drawing's jobs, newest first, at most 20
- Works in: service-level runs and drawing runs
- Effect: read

```js
const d = crtalo.open({ title: 'Jobs', size: [800, 600] }); return crtalo.jobs.list({ id: d.id })
```

### `crtalo.recipes.save`

Keeps a validated script recipe: its program, its parameters, and a test drawing it must pass.

- Arguments: `name` and `code` (strings, required), and optional `description` (string), `params` (schema), `test` (a drawing id) and `replace` (boolean)
- Works in: service-level runs only: a drawing run refuses it
- Effect: outside

```js
return crtalo.recipes.save({ name: 'Row of boxes', description: 'Boxes in a row', replace: true, params: { count: { type: 'integer', default: 2, min: 1, max: 5 } }, code: "for (let i = 0; i < params.count; i++) canvas.shapes({ shapes: [{ id: 'box' + i, kind: 'rect', at: [i * 100, 0], box: [80, 50] }] }); return params.count" })
```

### `crtalo.recipes.list`

The saved script recipes, by name.

- Arguments: none
- Works in: service-level runs and drawing runs
- Effect: read

```js
crtalo.recipes.save({ name: 'Row of boxes', params: {}, code: 'return 1', replace: true }); return crtalo.recipes.list()
```

### `crtalo.recipes.get`

One saved script recipe: its parameters and its program.

- Arguments: the recipe's name as text, or `{name}` (string, required)
- Works in: service-level runs and drawing runs
- Effect: read

```js
crtalo.recipes.save({ name: 'Row of boxes', params: {}, code: 'return 1', replace: true }); return crtalo.recipes.get('Row of boxes')
```

### `crtalo.recipes.delete`

Deletes one saved script recipe.

- Arguments: the recipe's name as text, or `{name}` (string, required)
- Works in: service-level runs only: a drawing run refuses it
- Effect: outside

```js
crtalo.recipes.save({ name: 'Row of boxes', params: {}, code: 'return 1', replace: true }); return crtalo.recipes.delete('Row of boxes')
```

### `crtalo.recipes.run`

Starts a saved script recipe as a background job on a drawing.

- Arguments: `{name}` (string, required) and `id` and `revision`, with optional `params` and the other script arguments; the run is a background job
- Works in: service-level runs only: a drawing run refuses it
- Effect: outside

```js
const d = crtalo.open({ title: 'Recipe', size: [800, 600] }); crtalo.recipes.save({ name: 'Row of boxes', replace: true, params: { count: { type: 'integer', default: 2, min: 1, max: 5 } }, code: "for (let i = 0; i < params.count; i++) canvas.shapes({ shapes: [{ id: 'box' + i, kind: 'rect', at: [i * 100, 0], box: [80, 50] }] }); return params.count" }); return crtalo.recipes.run({ id: d.id, revision: d.revision, name: 'Row of boxes', params: { count: 3 } })
```

### `crtalo.ask`

Pauses a drawing, workspace or background run until a model answers: the answer is what the await returns, and nothing is saved. The waiting answer carries the question and the crop pictures; continue it with script {resume: run, answer}, or drop it with script {cancel: run}.

- Arguments: `question` (string, required), `crops` (as canvas.handoff takes them), `findings`, `options`, `ttl_minutes` (1 to 1440; default 30)
- Works in: drawing, workspace and background runs on either engine; an editor or window run, a service-level run, a preview and a stale-revision run refuse it
- Effect: pauses the run; nothing saved

```js
canvas.shapes({ shapes: [{ id: 'maybe', kind: 'rect', at: [300, 40], box: [120, 80], label: 'Maybe' }] }); const answer = await crtalo.ask({ question: 'Keep the Maybe box?', options: ['keep', 'drop'] }); if (answer.action === 'drop') canvas.erase({ ids: ['maybe'] }); return answer
```

_Run by the test suite with a pause: The example waits, and the test suite resumes it with {action: 'keep'}._

### `crtalo.runs.list`

The paused runs still waiting, all of them or one drawing's with {id}.

- Arguments: `id` (a drawing id, or all drawings)
- Works in: service-level runs and drawing runs
- Effect: read

```js
return crtalo.runs.list({})
```

### `crtalo.share.create`

Creates (or, by default, reuses the one active) persistent Live Share link for a saved drawing and answers it once: the native crtalo:// link and, when browser access was asked for, the web URL. Default access is view_only; can_edit only when access:'can_edit' is given explicitly, and never changed on a reused link. web:true turns on the always-view-only browser link; tunnel:true additionally publishes it through the service's configured tunnel provider (explicit opt-in). Answers link_id, drawing_id, access, web status, expiry and participants, plus link and web_url (null until a tunnel is ready).

- Arguments: `id` (a drawing id, required) and optional `access` ('view_only' default, or 'can_edit'), `web` and `tunnel` (booleans; tunnel needs web), `lifetime` ('1d', '7d' or '30d'), `label`, `max_guests`, `reuse` (default true) and `wait_ms` (0 to 120000)
- Works in: service-level runs only: a drawing run refuses it
- Effect: outside

```js
const d = crtalo.open({ title: 'Share', size: [800, 600] }); return crtalo.share.create({ id: d.id, web: true, tunnel: true, wait_ms: 5000 })
```

### `crtalo.share.list`

The persistent Live Share links of one drawing (by its id): status, access, web state and who is connected. Never carries a link, a web URL or any secret.

- Arguments: `id` (a drawing id, required)
- Works in: service-level runs and drawing runs
- Effect: read

```js
const d = crtalo.open({ title: 'Share list', size: [800, 600] }); crtalo.share.create({ id: d.id }); return crtalo.share.list({ id: d.id })
```

### `crtalo.share.link`

Retrieves the links of one existing Live Share link of a drawing: the native crtalo:// link and the web URL when it is concrete (a ready tunnel's https origin, a configured origin, or the loopback listener). With wait_ms it polls until a requested tunnel reports ready, then answers the web URL; until then web_url is null and web_status says why.

- Arguments: `id` (a drawing id, required), optional `link` (a link id of that drawing) and `wait_ms` (0 to 120000)
- Works in: service-level runs only: a drawing run refuses it
- Effect: outside

```js
const d = crtalo.open({ title: 'Share link', size: [800, 600] }); const made = crtalo.share.create({ id: d.id, web: true, tunnel: true, wait_ms: 5000 }); return crtalo.share.link({ id: d.id, link: made.link_id, wait_ms: 5000 })
```

### `crtalo.share.pause`

Pauses one Live Share link of a drawing (by link id, or the drawing's one active link): guests are refused until share.resume. The native link and any browser access stay configured.

- Arguments: `id` (a drawing id, required) and optional `link` (a link id of that drawing)
- Works in: service-level runs only: a drawing run refuses it
- Effect: outside

```js
const d = crtalo.open({ title: 'Share pause', size: [800, 600] }); crtalo.share.create({ id: d.id }); return crtalo.share.pause({ id: d.id })
```

### `crtalo.share.resume`

Resumes a paused Live Share link of a drawing (by link id, or the drawing's one paused link).

- Arguments: `id` (a drawing id, required) and optional `link` (a link id of that drawing)
- Works in: service-level runs only: a drawing run refuses it
- Effect: outside

```js
const d = crtalo.open({ title: 'Share resume', size: [800, 600] }); crtalo.share.create({ id: d.id }); crtalo.share.pause({ id: d.id }); return crtalo.share.resume({ id: d.id })
```

### `crtalo.share.revoke`

Revokes one Live Share link of a drawing (by link id, or its only link), deleting its record: the native link and the browser URL stop working at once. Other links of other drawings are untouched.

- Arguments: `id` (a drawing id, required) and optional `link` (a link id of that drawing)
- Works in: service-level runs only: a drawing run refuses it
- Effect: outside

```js
const d = crtalo.open({ title: 'Share revoke', size: [800, 600] }); const made = crtalo.share.create({ id: d.id }); crtalo.share.revoke({ id: d.id, link: made.link_id }); return crtalo.share.list({ id: d.id })
```

### `crtalo.share.disable_web`

Turns browser access off for one Live Share link of a drawing (by link id, or its one web-enabled link): the web URL stops working and its secret is forgotten; the native link is unaffected.

- Arguments: `id` (a drawing id, required) and optional `link` (a link id of that drawing)
- Works in: service-level runs only: a drawing run refuses it
- Effect: outside

```js
const d = crtalo.open({ title: 'Share web off', size: [800, 600] }); crtalo.share.create({ id: d.id, web: true }); return crtalo.share.disable_web({ id: d.id })
```

### `crtalo.merge.analyze`

Says what a merge of two drawings would be (three-way, two-way, matched or unrelated) and how many changes apply and conflict; starts nothing.

- Arguments: `ours` and `theirs` (required), each a drawing id, or an absolute path to a `.rune-canvas.json` file in the import folder (paths need `--import-root`)
- Works in: service-level runs and drawing runs
- Effect: read

```js
return crtalo.merge.analyze({ ours: '<drawing>', theirs: '<drawing>' })
```

### `crtalo.help`

Lists the tool functions, toolkit functions and service functions, or with a name gives its arguments and an example. Works in drawing and service-level runs.

- Arguments: an optional tool or function name
- Works in: service-level runs, headless drawing runs, and editor and live window runs
- Effect: read

```js
return crtalo.help('progress').name
```

### `crtalo.progress`

Records a background job's latest progress: {note, look}; with look:true it saves a PNG snapshot of the current draft for crtalo.job and crtalo.wait. Non-background runs answer ok as a no-op.

- Arguments: `{note}` (string) and `look` (boolean); a no-op in a non-background run
- Works in: service-level runs, headless drawing runs, and editor and live window runs
- Effect: read

```js
return crtalo.progress({ note: 'halfway', look: false })
```

## layout: geometry

### `layout.row`

Slots for count boxes in a row, left to right.

- Arguments: one options object (see scripting.md)
- Works in: any run: pure geometry, no revision
- Effect: pure

```js
return layout.row({ count: 3, at: [40, 40], size: [120, 60], gap: 20 })
```

### `layout.column`

Slots for count boxes in a column, top to bottom.

- Arguments: one options object (see scripting.md)
- Works in: any run: pure geometry, no revision
- Effect: pure

```js
return layout.column({ count: 3, at: [40, 40], size: [120, 60], gap: 20 })
```

### `layout.grid`

Slots for count boxes in a grid, row by row.

- Arguments: one options object (see scripting.md)
- Works in: any run: pure geometry, no revision
- Effect: pure

```js
return layout.grid({ count: 6, cols: 3, at: [40, 40], size: [120, 60], gap: [20, 20] })
```

### `layout.center`

One slot centred in a rectangle.

- Arguments: one options object (see scripting.md)
- Works in: any run: pure geometry, no revision
- Effect: pure

```js
return layout.center({ box: [120, 60], in: [0, 0, 800, 600] })
```

### `layout.stack`

One slot per size, laid one after another.

- Arguments: one options object (see scripting.md)
- Works in: any run: pure geometry, no revision
- Effect: pure

```js
return layout.stack({ sizes: [[120, 60], [120, 80]], at: [40, 40], gap: 16 })
```

### `layout.wrap`

Slots packed into rows no wider than a width.

- Arguments: one options object (see scripting.md)
- Works in: any run: pure geometry, no revision
- Effect: pure

```js
return layout.wrap({ sizes: [[120, 60], [120, 60], [120, 60]], at: [0, 0], gap: 16, width: 300 })
```

### `layout.flow`

Positions for a flow of nodes and edges, left to right or top to bottom.

- Arguments: one options object (see scripting.md)
- Works in: any run: pure geometry, no revision
- Effect: pure

```js
return layout.flow({ nodes: ['a', 'b', 'c'], edges: [['a', 'b'], ['b', 'c']], at: [0, 0], gap: 40, direction: 'lr' })
```

### `layout.tree`

Positions for a tree from a root.

- Arguments: one options object (see scripting.md)
- Works in: any run: pure geometry, no revision
- Effect: pure

```js
return layout.tree({ nodes: ['root', 'a', 'b'], edges: [['root', 'a'], ['root', 'b']], root: 'root' })
```

### `layout.graph`

Positions for a layered graph of nodes and edges.

- Arguments: one options object (see scripting.md)
- Works in: any run: pure geometry, no revision
- Effect: pure

```js
return layout.graph({ nodes: ['a', 'b'], edges: [['a', 'b']] })
```

### `layout.radial`

Positions for nodes around a root.

- Arguments: one options object (see scripting.md)
- Works in: any run: pure geometry, no revision
- Effect: pure

```js
return layout.radial({ nodes: ['hub', 'a', 'b', 'c'], edges: [['hub', 'a'], ['hub', 'b'], ['hub', 'c']], root: 'hub' })
```

### `layout.fit`

One slot: a box scaled into a rectangle and centred.

- Arguments: one options object (see scripting.md)
- Works in: any run: pure geometry, no revision
- Effect: pure

```js
return layout.fit({ box: [200, 100], in: [0, 0, 400, 400], mode: 'contain' })
```

### `layout.distribute`

Slots spread first to last with equal gaps inside a rectangle.

- Arguments: one options object (see scripting.md)
- Works in: any run: pure geometry, no revision
- Effect: pure

```js
return layout.distribute({ sizes: [[100, 50], [100, 50], [100, 50]], in: [0, 0, 600, 50], gap: 10 })
```

### `layout.measureText`

The renderer's own width and height for a label.

- Arguments: one options object (see scripting.md)
- Works in: any run: pure geometry, no revision
- Effect: pure

```js
return layout.measureText({ text: 'Node a label', size: 14, width: 60 })
```

### `layout.avoidCollisions`

Rectangles pushed straight down past whatever they overlap.

- Arguments: one options object (see scripting.md)
- Works in: any run: pure geometry, no revision
- Effect: pure

```js
return layout.avoidCollisions({ rects: [{ at: [0, 0], box: [100, 50] }, { at: [20, 20], box: [100, 50] }], obstacles: [{ at: [0, 0], box: [100, 50] }], gap: 8 })
```

### `layout.routeOrthogonal`

An axis-aligned route between two points around obstacles.

- Arguments: one options object (see scripting.md)
- Works in: any run: pure geometry, no revision
- Effect: pure

```js
return layout.routeOrthogonal({ from: [0, 0], to: [300, 200], obstacles: [{ at: [100, 0], box: [80, 80] }], clearance: 10 })
```

