# Components and boolean operations over MCP (projectapi)

Status: the components core (src/components.rs, src/app/components.rs) and the
boolean engine (src/boolean_ops.rs, src/app/boolean.rs) merged here, plus the
MCP surface: one components tool for masters, instances, parameters, ports,
tokens, named styles and the shared project library, and boolean shape
operations as a revise step. Editor UI (pickers, dialogs, layers grouping) is a
separate pass; it drives the same core API documented in
docs/features/components.md and docs/features/boolean.md.

## The components tool

One op per call. A failing op changes nothing and spends no revision; read ops
(list, get, export_library) never spend one. Every mutating op clones the
document, runs one pure core operation, and accepts the clone through the
draft, so scope, locks, region and validation are re-checked over the finished
patch, including anything a propagation reaches. Headless calls take the
drawing as id and the element as element_id; editor/live calls use id for the
element.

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
  may refresh element ids: re-read them with list/get. Manual edits are kept
  as overrides on the next update; get lists them per element. Fields driven
  by a parameter or token still flow unless an override covers them.
- Ports: a master starts with right/left/top/bottom/centre on its root.
  bind_port stores the port name plus the fraction anchor; moving or renaming
  a port follows every bound connector; removing it (or detaching) keeps the
  fraction anchor unnamed.
- Tokens and styles: set_token and update_style re-resolve every referencing
  element in the same call (overrides win) and answer re_resolved. propagate
  re-resolves without a change. Style colours may be literals or $token
  references; absent style fields stay unset on define and unchanged on update.
- Library: export_library answers data-only JSON ({library}); import_library
  takes that value (or its text) back, conflict rename/replace/skip. No
  filesystem path is accepted, read or written by this tool. The file-based
  core API (export_library_file / import_library_file, with sibling asset
  folders) stays a Rust/editor surface, not an MCP one.
- Scope and locks: named elements must be in the request scope; the accept
  check then covers the whole patch, so a propagation reaching an out-of-scope
  or locked element refuses the call atomically. A drawing written by a newer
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

## Script and registry hooks (for the follow-up pass)

- canvas.components({...}) is bound in the Rust script engine's tool list
  (canvas_api/script.rs TOOLS). The TypeScript engine's bundle
  (script-engine/dist/engine.mjs) has no components method yet: that bundle is
  regenerated by the registry pass (no TS bundle was regenerated here), so on
  the TS engine canvas.components is unavailable until then. Boolean needs no
  binding work in either engine: it is reachable as canvas.revise.
  The component-library example therefore forces the Rust engine.
- The tool is registered in the minimal places only: canvas_api/mod.rs (call
  dispatch, EDITOR_TOOLS, mode lists), canvas_api/schema.rs (tool definition),
  canvas_api/headless/dispatch.rs (service routing + the revision-required
  list), skills/crtalo/tools.md (the documented contract above).
- Known integration gap for the registry pass: live/editor commits travel as
  element patches (scene::Patch carries elements only), so in those profiles
  master-only changes (create without replace, token/style definitions,
  library import, port definitions) do not yet reach the window document,
  while every element-changing op does. The headless service saves whole
  documents and persists all of it (covered by service-level tests, including
  reopen). Extending Patch with the document-level library fields (components,
  tokens, named_styles as optional whole replacements) and applying them in
  apply_patch closes the gap; that struct is shared by many literal
  constructors, which is why it is left to the registry pass rather than done
  here.

## Limitations

- One op per components call (no batching); compose several calls.
- Instance element ids are not promised stable across update/set_param/
  reset/adopt: they are re-derived. root_id in an answer is always current at
  answer time; list/get are the way to re-find an instance.
- Overrides are read with get and written only through manual edits plus
  update (there is no set_override op): edit the element (revise), then update
  the instance. reset clears overrides.
- Image-bearing masters in a JSON library keep their asset names; the pictures
  themselves are not embedded by this tool. Paste/import paths that carry
  assets (editor file API) remain responsible for the bytes.
- Boolean results are clean polygons (curves flattened at 0.1 world units);
  only the subject label survives, on the first piece.
