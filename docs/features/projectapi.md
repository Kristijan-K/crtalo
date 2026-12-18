# Components and boolean operations over MCP (projectapi)

Status: the components core (src/components.rs, src/app/components.rs), the
boolean engine (src/boolean_ops.rs, src/app/boolean.rs), the editor
Components & library panel, and the script surface are in place: one
`canvas.components` function for masters, instances, parameters, ports, tokens, named
styles and the shared project library, and boolean shape operations as a
revise step. The panel and scripts all drive the same core
API documented in docs/features/components.md (panel contract in
docs/features/project.md; boolean in docs/features/boolean.md).

## The components function

One op per call. A failing op changes nothing and spends no revision; read ops
(list, get, export_library) never spend one. Every mutating op clones the
document, runs one pure core operation, and accepts the clone through the
draft, so scope, locks, region and validation are re-checked over the finished
patch, including anything a propagation reaches. Headless calls take the
drawing as id and the element as element_id; editor/live calls use id for the
element. On a headless drawing, mutating ops also accept `preview: true`:
nothing is saved, the answer carries the added/modified/deleted ids and
before/after pictures with a `preview_token`, and `crtalo.preview.apply` commits
that exact result (see skills/crtalo/function-reference.md). Masters live in this one
drawing; the library ops below are a manual snapshot exchange with no
automatic cross-drawing synchronisation.

    components {op: "list"}
    components {op: "get", element_id: "<instance element>"}
    components {op: "get", master: "Button"}
    components {op: "create", name: "Button", ids: ["bg", "cap"],
                parameters: [{name: "label", default: "Save"}]}
    components {op: "create", name: "Chip", ids: ["bg", "cap"], replace: true}
    components {op: "insert", master: "Button", at: [400, 300],
                params: {"label": "Delete"}}
    components {op: "update", ids: ["<any element of the instance>"]}
    components {op: "update"}                     // every instance
    components {op: "set_param", element_id: "<root>", name: "label", value: "Cancel"}
    components {op: "reset", element_id: "<root>"}
    components {op: "detach", ids: ["<root>"]}
    components {op: "adopt", element_id: "<root>"}
    components {op: "rename_master", master: "Button", name: "Save button"}
    components {op: "delete_master", master: "Button"}
    components {op: "add_port", master: "Button", name: "ok", template_id: "bg", at: [1, 0.5]}
    components {op: "move_port", master: "Button", name: "right", at: [1, 0.25]}
    components {op: "bind_port", element_id: "arr", end: "end", target: "<root>", port: "right"}
    components {op: "define_token", name: "brand", kind: "color", value: "#1971c2"}
    components {op: "set_token", name: "brand", value: "#1864ab"}
    components {op: "define_style", name: "Brand box", fill: "$brand", stroke: "#000000"}
    components {op: "apply_style", ids: ["bg"], style: "Brand box"}
    components {op: "propagate"}
    components {op: "export_library", masters: ["Button"]}   // answers {library}
    components {op: "import_library", library: { ... }, conflict: "rename"}

Details:

- Parameters (create): each {name, kind?, default?, template_id?, property?}.
  Kinds text/number/bool/color, inferred from property when omitted.
  Properties: label, stroke, fill, text_color, visible, width, height. No
  template_id targets the master root; width/height scale the whole instance.
  At most 64. Values everywhere are JSON: text, number or boolean.
- create keeps the sources; replace: true also replaces them in place with a
  linked instance (connectors and parents rebound). Locked sources are refused
  either way.
- insert answers ids, group and root_id. Updating re-derives the instance and
  may refresh element ids: re-read them with list/get. Editing an instance
  changes only that instance — pending manual edits are captured as
  per-element overrides on the next update or token/style propagation,
  so they are not lost; get lists them per element. Only adopt writes an
  instance back into its master (and then updates every instance).
  Fields driven by a parameter or token still flow unless an override
  covers them; reset is the deliberate way to discard overrides and
  explicit parameters. Placing a stamp (`canvas.place({stamp})`) is not an
  insert: it is an independent snapshot with no master/style link, even
  when the stamp was saved from a component instance.
- Ports: a master starts with right/left/top/bottom/centre on its root.
  bind_port stores the port name plus the fraction anchor; moving or renaming
  a port follows every bound connector; removing it (or detaching) keeps the
  fraction anchor unnamed.
- Tokens and styles: set_token and update_style re-resolve every referencing
  element in the same call (overrides win) and answer re_resolved. propagate
  re-resolves without a change. Style colours may be literals or $token
  references; absent style fields stay unset on define and unchanged on update.
- Library: export_library answers data-only JSON ({library}); import_library
  takes that value (or its text) back, conflict rename/replace/skip — the
  same policies as the editor panel's Keep both / Replace / Keep existing.
  For masters, replace only swaps a compatible same-id definition (its
  instances update safely, keeping their overrides); a same-name,
  different-id master under replace is refused unchanged — retry with
  rename (Keep both) or skip (Keep existing). The JSON carries picture
  asset names but not the picture bytes: moving a picture-bearing master
  between drawings needs the editor file library
  (export_library_file / import_library_file), which carries the pictures
  in the sibling `.assets` folder. No filesystem path is accepted, read or
  written by this MCP tool. Either way the exchange is a one-off snapshot:
  imported masters live in the receiving drawing only.
- Scope and locks: named elements must be in the request scope; the accept
  check then covers the whole patch, so a propagation reaching an out-of-scope
  or locked element refuses the call atomically — it never silently
  broadens the selection, region or claim to make the call fit. In a
  live/editor request, instance-local ops (insert, set_param, reset,
  detach, update of named instances) may change instances inside the
  claim, while shared-definition ops (create/rename/delete a master,
  adopt, port definitions, token and style definitions and changes,
  library import, update of every instance) need a whole-drawing claim;
  in a narrowed scope they are refused rather than widening it. Headless
  drawings have no window claim, so the full function applies subject to the
  same scope/lock accept check. A drawing written by a newer
  build (unknown feature tags) refuses edits but still answers list, get and
  export_library.
- Answers: as for draw (receipt fields) plus the op fields: master_id, master,
  root_id, ids, group, updated, elements, detached, re_resolved, report,
  library. list answers masters (templates, ports, parameters), tokens,
  named_styles and instances (group, root_id, master, explicit params).

## Boolean operations in revise

    revise {boolean: [{op: "union", ids: ["a", "b"]},
                      {op: "subtract", ids: ["c", "d"]}]}

Ops: union, intersect, subtract, xor (case-insensitive). Operand order is the
given order; the first operand is the subject (style and label source; for
subtract, what the rest cut away from). At least two operands per step, at most
20 steps per call. Results are editable closed freehand elements, one per
connected piece, and can be boolean operands again in later calls. Connectors
and pins bound to an operand are rebound by the core; nothing is left is a
valid outcome (results: []).

Refusals are atomic per call: locked, hidden, pin or non-shape operands, fewer
than two shapes, an unknown op, an operand outside the request scope, or a
result past the shared 64-ring fill budget (see docs/features/boolean.md).
The answer adds boolean: [{op, results, removed, area}].

Boolean is a revise step, not a separate tool, so it composes with the other
revise operations in one revision and needs no new tool slot. A separate
boolean tool, if ever wanted, should wrap the same
crate::boolean_ops::apply the step calls.

## Script engines and live/editor scope

- canvas.components({...}) is available in both script engines — the
  TypeScript engine and the Rust engine expose the same op with the same
  arguments, scope and lock checks. Boolean needs no
  binding work in either engine: it is reachable as canvas.revise.
- Live/editor commits carry the document-level library fields
  (components, tokens, named_styles) as well as elements, so a
  master-only change (create without replace, token/style definitions,
  library import, port definitions) reaches the window document like any
  element-changing op — subject to the scope rule above: shared-definition
  ops need a whole-drawing claim in a live/editor request, and a narrowed
  request is refused rather than silently widened. The headless service
  saves whole documents and persists all of it (covered by service-level
  tests, including reopen).
- Direct preview: mutating components ops accept `preview: true` on a
  headless drawing (see the tool intro above) and apply with
  `crtalo.preview.apply`. A scoped script run in a window stays preview-refused
  for window drawings, as for every other tool there; its result still
  lands as the single undo step at finish.

## Limitations

- One op per components call (no batching); compose several calls.
- Instance element ids are not promised stable across update/set_param/
  reset/adopt: they are re-derived. root_id in an answer is always current at
  answer time; list/get are the way to re-find an instance.
- Overrides are read with get and written only through manual edits plus
  update (there is no set_override op): edit the element (revise), then update
  the instance. reset clears overrides.
- Image-bearing masters in a JSON library keep their asset names; the pictures
  themselves are not embedded by this tool. Use the editor file library
  (JSON plus the sibling `.assets` folder) to move the bytes between
  drawings; the JSON alone moves definitions only.
- Masters live in one drawing. Library export/import is a manual snapshot,
  not a synchronisation link, and a stamp placement is a snapshot too —
  neither follows later edits in the source drawing.
- Boolean results are clean polygons (curves flattened at 0.1 world units);
  only the subject label survives, on the first piece.
