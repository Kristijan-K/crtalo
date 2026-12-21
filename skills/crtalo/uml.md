# UML diagrams

Use this reference for UML class, sequence, use case, state and activity diagrams in Crtalo. Choose the notation by what the diagram says:

| Diagram | In Crtalo | Read this when |
|---|---|---|
| Class | `uml_class` elements + arrows with UML `relation` | Types, interfaces, enums, inheritance, composition, aggregation, multiplicities |
| Sequence | `uml_sequence` element (Mermaid `sequenceDiagram` source) | Interactions over time: calls, replies, activations, combined fragments |
| Use case | UML shape pack: `uml/actor`, `uml/use-case`, `uml/system-boundary`, `uml/collaboration` | Who uses the system and what they can do; include/extend |
| State | UML shape pack: initial, state, choice, junction, fork/join, history, terminate, final | State machines and transitions |
| Activity | UML shape pack + ordinary `lane`s | Workflows, decisions, parallel work, signals and events |

For a plain flowchart, boxes-and-arrows sketch or ERD, use `diagrams.md` and `architecture.md`. For a Mermaid or D2 diagram that should stay owned by its source text, paste it or use `canvas.place({diagram: ...})`: Mermaid pastes default to an editable **Diagram block**; `uml_class` and `uml_sequence` are native UML elements with structured data or sequence source, not diagram blocks.

## Relationships on connectors

Every arrow and line can carry a UML relationship meaning with `relation`. The preset writes the dash and heads; later hand edits keep the meaning unless you pass `relation: 'none'`.

| `relation` | Dash | Start (at `from`) | End (at `to`) | Default label |
|---|---|---|---|---|
| `association` | solid | none | none | |
| `directed` | solid | none | `arrow` | |
| `generalization` | solid | none | `triangle_open` (hollow) | |
| `realization` | dashed | none | `triangle_open` (hollow) | |
| `dependency` | dashed | none | `arrow` | |
| `aggregation` | solid | `diamond_open` (hollow) | none | |
| `composition` | solid | `diamond` (filled) | none | |
| `include` | dashed | none | `arrow` | `«include»` |
| `extend` | dashed | none | `arrow` | `«extend»` |
| `transition` | solid | none | `arrow` | |

Give multiplicities or role names with `start_label` and `end_label` (up to 200 characters each); they draw beside the `from` and `to` ends. Hollow heads are also available directly as `head`/`tail`: `triangle_open` and `diamond_open`. A relationship says what the connector means for lint and Mermaid export; explicit `head`, `tail` or `dash` in the same call override the preset.

The bundled **UML** shape pack carries default relations for connectors started on its shapes in the editor: a state starts `transition`, an actor starts `association`, a note starts `dependency`. From a program, pass the `relation` explicitly on each arrow.

## Class diagrams: `uml_class`

A `uml_class` element is a structured box with named compartments: stereotypes and name, attributes, operations and (for enums) literals. Members carry stable ids (`m_` plus 8 hex characters), so arrows and pins bound to a member stay on that row when the class is reordered or renamed. The box height follows its content; width is yours, and long member text clips with `…` (the inspector reports `label_clipped`).

Create classes in `canvas.shapes` with `kind: 'uml_class'` and a `uml` object:

```js
const made = canvas.shapes({
  shapes: [
    {
      id: 'Order', kind: 'uml_class', at: [80, 100],
      uml: {
        name: 'Order', kind: 'class', stereotypes: ['entity'],
        attributes: ['- id: OrderId', '- lines: List<Line> {static}'],
        operations: ['+ place(): void', '+ cancel(): void {abstract}'],
      },
    },
    { id: 'Repository', kind: 'uml_class', at: [420, 80], box: [240, 120],
      uml: { name: 'Repository<T>', kind: 'interface', operations: ['+ find(id: Id): T'] } },
  ],
  arrows: [
    { id: 'repo_order', from: 'Repository', to: 'Order', relation: 'dependency' },
    { id: 'owns', from: 'Order', to: { id: 'Repository', field: 'find' }, relation: 'aggregation', start_label: '1', end_label: '0..*' },
  ],
});
return made.ids; // e.g. { "Order.id": "m_…", "Order.place": "m_…", "Repository.find": "m_…" }
```

- `uml` fields: `name` (may carry generics), `kind` (`class`, `abstract`, `interface`, `enum`, `record`), `stereotypes` (shown as `«...»` above the name; a non-class kind also adds its own `«interface»` etc. unless written), `attributes`, `operations`, `literals` (enum literals) and `hide_empty` (default `true`; `false` keeps empty compartments). Members are strings such as `'- id: OrderId'` or `'+ find(id: Id): T'`; add `{static}` (underlined) or `{abstract}` (italic) at the end. Limits: 500 members per class and 500 characters per member, stereotype or name.
- The `shapes` answer's `ids` map gives every generated member id keyed `<class id>.<member name>` (duplicate names fall back to `<class id>.<member id>`). Arrow ends can use `{ id: 'Order', mark: 'm_…' }` or `{ id: 'Order', field: 'place' }`; `field` resolves a member by name or id and binds to its row mark.
- Class names and abstract members are set in italic; static members are underlined. Abstract kinds use the element's regular font.

Edit a class in place with `canvas.uml_edit`:

| Field | What it does |
|---|---|
| `add_attribute` / `add_operation` | Add one member (a string such as `'- total: Money'` or `'+ cancel(): void {abstract}'`) or a list of them. New members get fresh stable ids. |
| `remove` | Member id or name, or a list of them. Removing a member an arrow or pin binds to is refused with that arrow or pin id; detach it first. |
| `rename` | New class name. |
| `kind` | `class`, `abstract`, `interface`, `enum` or `record`. |
| `text` | Replace the whole class in the editor's text format (`#1`, `#2`, … markers keep existing member ids; unmarked lines create new members). Give `text` alone, not with other edits. |

Class editor text format:

```text
«entity» Order
kind abstract
--
#1 - id: OrderId
#2 - lines: List<Line> {static}
+ total: Money
--
#3 + place(): void {abstract}
```

`kind ...` and `hide_empty false` sit in the header; `--` separates attributes from operations (and a third `--` separates enum literals). Existing members keep their `#number` in flat order (attributes, then operations, then literals). The tool answer includes `ids` (`<class>.<member>` → member id) and `uml` (name, kind, members).

```js
canvas.uml_edit({ element_id: 'Order', add_attribute: '- total: Money', rename: 'SalesOrder' });
canvas.uml_edit({ element_id: 'Order', remove: ['cancel'] });
```

Deleting a member from the app's inline editor or whole-class editor has the same refusal for bound marks. In the app, Insert ▾ ▸ UML ▸ Class (`/`, `Y`, `C`, or `Shift+U`, `C`) inserts one, the class bar adds attributes/operations and changes kind, double-clicking a member row edits that row, and double-clicking the header (or Ctrl+E) edits the whole class.

## Sequence diagrams: `uml_sequence`

A `uml_sequence` element keeps Mermaid `sequenceDiagram` source (`elements[].uml_sequence.text`) and draws it as native UML: participant boxes, dashed lifelines, activation bars, arrows, notes and fragment frames. Place one with `canvas.place({ uml_sequence: ... })`:

```js
canvas.place({
  uml_sequence: 'sequenceDiagram\nparticipant A as Alice\nparticipant B as Bob\nA->>B: Hello\nalt ok\nB-->>A: Hi\nelse failed\nB--xA: Error\nend',
  at: [80, 120], box: 640, element_id: 'login_flow',
});
```

Supported notation:

- `participant A as Alice`, `actor U`, participant `box ... end` groups, `create participant`, `destroy`.
- Messages: `->>` sync, `-->>` reply (dashed), `-)` async, `-x` lost, `->`/`-->` open lines; `+`/`-` activation shorthands and `activate`/`deactivate`; self-messages (`A->>A: think`).
- Combined fragments: `alt`/`else`, `opt`, `loop`, `par`/`and`, `critical`, `break`, `rect` highlight, with `[guard]` labels; the frame operator draws as a pentagon tag.
- `Note left of A:`, `Note right of A:` and `Note over A,B:`; `autonumber`; optional `mirrorActors: false` config directive to turn off mirrored footer boxes on tall diagrams.

Unsupported lines are reported as warnings. Limits: 100,000 characters, 100 participants, 2,000 messages. The box takes the layout's natural size on source edits; resizing scales uniformly (letterboxed inside the box). `box: [w, h]` sets the box exactly; one number sets the width and keeps the natural aspect.

Participants are marks `p:<id>` and messages are marks `m:<n>` (1-based in message order), so arrows, callouts and pins bind to them:

```js
canvas.shapes({ arrows: [{ id: 'note_to_reply', from: 'note', to: { id: 'login_flow', mark: 'm:2' } }] });
```

Edit the sequence in place with `canvas.sequence_edit`:

| Field | What it does |
|---|---|
| `text` | Replace the whole source (a parse error names its reason; removing a participant or message an arrow or pin is bound to is refused with its id). |
| `add_message` | Append one message line: `{ from, to, label, kind }`. `from`/`to` are participant ids; `kind` is `sync` (default `->>`), `reply` (`-->>`), `async` (`-)`) or `lost` (`-x`). Unknown participants are declared automatically by Mermaid syntax. |

```js
const edited = canvas.sequence_edit({
  element_id: 'login_flow',
  add_message: { from: 'B', to: 'A', label: 'Hi', kind: 'reply' },
});
return edited.sequence; // { source, participants, messages, marks, warnings }
```

Give either `text` or `add_message`, not both. The answer includes `sequence` with the new `source`, participant ids, message count, marks and parse warnings. In the app, Insert ▾ ▸ UML ▸ Sequence (`/`, `Y`, `S`, or `Shift+U`, `S`) inserts one, double-click or Ctrl+E edits the source with a live preview, double-clicking a message label edits just that line, dragging a message arrow reorders its source line, and the sequence bar adds participants/messages or toggles `autonumber`. Replay draws participants and frames first, then each message arrow and label top to bottom, with activation bars growing in step.

## Use case, state and activity diagrams with the UML pack

The bundled **UML** pack has 30 original vector shapes with named ports and default relations; search with `canvas.stencils({ pack: 'uml' })` and place with `kind: 'shape', stencil: 'uml/...'`:

| Category | Shapes |
|---|---|
| `use-case` | `uml/actor`, `uml/use-case`, `uml/system-boundary`, `uml/collaboration` |
| `structure` | `uml/note`, `uml/package`, `uml/component`, `uml/node`, `uml/artifact`, `uml/interface-lollipop`, `uml/required-interface`, `uml/port` |
| `state` | `uml/initial`, `uml/final`, `uml/state`, `uml/choice`, `uml/junction`, `uml/fork-join`, `uml/shallow-history`, `uml/deep-history`, `uml/terminate` |
| `activity` | `uml/action`, `uml/decision`, `uml/activity-fork-join`, `uml/object-node`, `uml/send-signal`, `uml/accept-event`, `uml/time-event`, `uml/activity-final`, `uml/flow-final` |

For a **use case** diagram, put actors outside or beside a `system-boundary`, use cases inside it, and connect with `association`; between use cases use `include` (dashed arrow, `«include»`) or `extend` (`«extend»`):

```js
canvas.shapes({
  shapes: [
    { id: 'shop', kind: 'shape', stencil: 'uml/system-boundary', at: [300, 80], box: [520, 360], label: 'Bookstore' },
    { id: 'customer', kind: 'shape', stencil: 'uml/actor', at: [80, 180], box: [70, 130], label: 'Customer' },
    { id: 'buy', kind: 'shape', stencil: 'uml/use-case', at: [360, 160], box: [180, 70], label: 'Buy book', parent: 'shop' },
    { id: 'pay', kind: 'shape', stencil: 'uml/use-case', at: [360, 300], box: [180, 70], label: 'Pay', parent: 'shop' },
  ],
  arrows: [
    { id: 'does', from: 'customer', to: 'buy', relation: 'association' },
    { id: 'includes', from: 'buy', to: 'pay', relation: 'include' },
  ],
});
```

For a **state** diagram, start at `uml/initial`, use `uml/state` boxes (a label may use `Entry / do / exit` lines), `uml/choice` for branches, `uml/fork-join` for parallel states, and end at `uml/final` (or `uml/terminate`); transitions use `relation: 'transition'` with an optional `label` such as `guard [ok] / send()`:

```js
canvas.shapes({
  shapes: [
    { id: 'start', kind: 'shape', stencil: 'uml/initial', at: [100, 200], box: [30, 30] },
    { id: 'open', kind: 'shape', stencil: 'uml/state', at: [240, 160], box: [220, 96], label: 'Open\nentry / load cart' },
    { id: 'choice', kind: 'shape', stencil: 'uml/choice', at: [560, 190], box: [50, 50] },
    { id: 'paid', kind: 'shape', stencil: 'uml/final', at: [760, 200], box: [34, 34] },
  ],
  arrows: [
    { id: 'begin', from: 'start', to: 'open', relation: 'transition' },
    { id: 'check', from: 'open', to: 'choice', relation: 'transition', label: 'checkout' },
    { id: 'pay', from: 'choice', to: 'paid', relation: 'transition', label: '[valid]' },
  ],
});
```

For an **activity** diagram, use `lane`s as partitions, `uml/action` for steps, `uml/decision` for decisions/merges, `uml/activity-fork-join` for parallel branches, `uml/object-node`, `uml/send-signal` / `uml/accept-event` for messages, and `uml/activity-final` or `uml/flow-final` to end; connect with `relation: 'transition'`:

```js
canvas.shapes({
  shapes: [
    { id: 'lane_shop', kind: 'lane', orientation: 'vertical', at: [60, 100], box: [360, 420], label: 'Shop' },
    { id: 'order', kind: 'shape', stencil: 'uml/action', at: [120, 180], box: [200, 70], label: 'Take order', parent: 'lane_shop' },
    { id: 'check', kind: 'shape', stencil: 'uml/decision', at: [150, 320], box: [140, 80], label: 'In stock?', parent: 'lane_shop' },
    { id: 'end', kind: 'shape', stencil: 'uml/activity-final', at: [185, 470], box: [70, 40], parent: 'lane_shop' },
  ],
  arrows: [
    { id: 'step1', from: 'order', to: 'check', relation: 'transition' },
    { id: 'step2', from: 'check', to: 'end', relation: 'transition', label: '[yes]' },
  ],
});
```

Generic structure shapes (`note`, `package`, `component`, `node`, `artifact`, interface lollipops, required interface, port) work in any UML diagram. A note connects with `relation: 'dependency'`. Ports on pack shapes accept named arrow ends `{ id: 'box', port: 'e' }`.

## Checks before you finish

Run `canvas.inspect` and fix findings before `canvas.finish`:

- `label_clipped`: a UML class label or member is clipped with `…`; widen the class box (the finding's fix does this) or shorten the text.
- `uml_unnamed_class`: a class has no name; set one in `uml` or `canvas.uml_edit` `rename`.
- `uml_inheritance_cycle`: generalization arrows form a cycle; break the cycle.
- `uml_composition_two_owners`: one class is the part in two composition relationships; keep one whole or change one to aggregation/association.
- `uml_relation_heads_mismatch`: a connector's `relation` preset no longer matches its heads (for example a `generalization` whose head was changed to `arrow`); restore the heads or set `relation` to what the line now means.
- `broken_binding`: an arrow or pin points at a missing/hidden class member or sequence mark; rebind it to an existing `field`/`mark`, or delete it.

Look at the result with `canvas.look` (crop the class or sequence box) and confirm the labels, multiplicities, arrowheads and layout read correctly. For sequence diagrams, `canvas.look` shows the full frame; replay/MP4 draws messages top to bottom. See `quality-review.md` for the full inspector loop.
