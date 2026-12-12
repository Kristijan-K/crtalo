# Components: reusable masters, linked instances, styles and tokens

Status: core model, persistence and editor commands implemented in
src/components.rs and src/app/components.rs; the user-facing picker panel
(choose a master to insert, edit parameters, manage tokens, styles and the
shared library) is in src/view/components_panel.rs, with its usage contract
and exact command/key names in docs/features/project.md. MCP access drives
the same callable Rust API below. Instances are ordinary
canvas elements cloned from master templates, so rendering, hit-testing,
export, replay, scenes and undo need no component awareness.

## Concepts

- A **master** (ComponentMaster) is a named set of template elements stored on
  the document under `components`, not on the canvas. Template elements are in
  local coordinates (origin at their bounds top-left) and keep stable template
  ids. The largest source element becomes the root template.
- An **instance** is the concrete elements cloned from a master on the canvas.
  They share one existing group value and each carries a ComponentLink
  (Element.component): master id, template id, a root flag on the root clone,
  the explicit parameters (root only), and per-element overrides.
- **Overrides** record how an instance element deliberately differs from its
  template: position delta, absolute size, label, stroke, fill, text colour,
  stroke width, opacity, font size (0 in an override means unset), rotation,
  hidden. The empty string label override means no label; the empty string
  text colour override means the theme colour.
- **Parameters** (ParamDef on the master; values on the instance root) drive:
  label (text), stroke, fill, text_color (colours, may be a dollar token
  reference), visible (bool; drives hidden on the targeted template), and
  width or height (numbers; scale the whole instance, uniform when only one is
  given). A parameter with no template_id targets the master root. Kind must
  match property. Only explicit values are stored on instances; master defaults
  fill the rest at derivation time.
- **Connection points (ports)** (ConnectionPort on the master) name a fractional
  place on one template element. Creating a master adds right, left, top,
  bottom and centre on the root. A connector bound to a port stores the port
  name in Bindings.start_port or end_port plus the fraction as an ordinary
  Anchor::At, so older geometry paths and rendering keep working.
- **Design tokens** (DesignToken) are named colour or text values. Colour and
  text values starting with a dollar sign reference a token; token values may
  alias other tokens (chains resolve, loops are rejected at validation).
- **Named styles** (NamedStyle, stored by stable id; Element.style_ref) carry
  optional style fields whose colours may be literals or dollar token
  references. Elements store the resolved concrete style, so files that never
  resolve a token still render. Changing a token or named style re-resolves
  every referencing element in the same undo step, except fields covered by a
  component override.

## Updating semantics

- Editing an instance element by hand does nothing special immediately. The
  next update of that instance snapshots each element difference from a fresh
  derivation as its override (fields an explicit parameter drives are exempt
  unless an override already exists, so parameter and token changes flow),
  then re-derives. Master structural changes (parts added or removed, ports
  moved) always apply; a removed part that was manually edited is removed.
- Moving a whole instance (all its elements together, as group movement does)
  is kept by re-deriving the origin from the root element position.
- Adopting an instance into its master (adopt_to_master) writes the instance
  concrete look back as templates, bumps the master revision, updates label
  parameter defaults that tracked the old template label, then updates every
  instance of that master.
- Detaching keeps the concrete elements and drops links; connectors bound by
  port keep their fraction anchor without a port name. Deleting a master
  detaches its instances the same way (content is never deleted).
- Duplicating or copy-pasting instances: fresh ids come from the existing
  remap machinery and the copy gets a fresh group, so the copy is an
  independent instance of the same master. Pasting into a drawing without the
  master leaves concrete elements whose link dangles; they render normally and
  update operations skip them until the master is imported.

## Rust API (src/components.rs, pure functions on &mut Document)

Component lifecycle:

- create_master(doc, name, element_ids, parameters) -> master_id.
  Scene, frame and lane elements are skipped. Source elements stay.
- create_master_and_replace(doc, name, element_ids, parameters)
  -> (master_id, root_id): also replaces the selection in place with an
  instance and re-binds parents and connectors that pointed at the selection.
- instantiate_elements(doc, master_id, centre, params) -> Vec<Element>
- instantiate(doc, master_id, centre, params) -> Vec<String> (new element ids)
- update_instance(doc, element_id) / update_all(doc, Option<master_id>) -> count
- set_param(doc, element_id, name, value: ParamValue)
- reset_instance(doc, element_id) -> count (defaults, overrides cleared)
- detach_instance(doc, element_id) -> count; detach_element(doc, element_id)
- adopt_to_master(doc, element_id) -> master_id
- rename_master(doc, id, name); delete_master(doc, id) -> detached count
- instances(doc, Option<master_id>) -> Vec<InstanceInfo{group, root_id,
  master_id, params}>; locate_instance(doc, element_id) -> Option<InstanceInfo>;
  instance_elements(doc, group)

Ports:

- add_port(doc, master_id, name, template_id, at)
- rename_port / move_port / remove_port (connectors follow or keep their place)
- bind_port(doc, connector_id, End::Start or End::End, target_id, Some(port))
  (None binds to the nearest edge, clearing any port)

Tokens and named styles:

- define_token(doc, name, TokenKind::Color or Text, value)
- set_token(doc, name, value) -> usize elements re-resolved (also updates
  instances when an instance parameter references the token)
- rename_token (rewrites style fields and aliases); delete_token (refuses
  while a style references it)
- define_named_style(doc, name, &Style) -> style_id
  (NamedStyle::from_style builds the full-field definition)
- update_named_style(doc, id, &NamedStyle) -> usize re-resolved
- apply_named_style(doc, element_ids, style_id); clear_style_ref;
  remove_named_style (elements keep their resolved look)
- propagate_styles(doc) -> usize changed; resolve_token, resolve_color,
  resolve_text helpers

Libraries:

- export_library(doc, master_ids) -> String (empty list = all masters, plus
  referenced tokens and styles only)
- export_library_full(doc, master_ids) -> String (same masters, plus every
  token and named style, referenced or not: the project's whole kit)
- export_library_file_full(...) is export_library_file for the full form
- import_library(doc, json, ImportConflict::Rename, Replace or Skip)
  -> ImportReport{masters_added, masters_skipped, tokens_added,
  tokens_skipped, styles_added, styles_skipped}. Atomic on error.
  Rename gives fresh ids and suffixed names and rewrites token and style
  references inside the imported items to the landed names. Replace swaps the
  definition with the same id or name.
- export_library_file(doc, master_ids, file, asset_source: Option<&Path>)
  writes the JSON and copies pictures the masters use into a sibling
  file.assets folder. import_library_file(doc, file, asset_target,
  conflict) checks those pictures exist in the sibling folder or the target
  and copies them over. Library files are capped at 16 MiB and never execute.

Validation: Document::validate calls validate_components, which enforces caps
(512 masters, 2000 templates per master, 512 tokens, 512 styles, 64 ports,
64 parameters), unique ids and case-insensitive names, existing root and port
templates, port fractions in range, parameter kind and property agreement, one
driver per (property, template), resolvable token aliases, and valid override
values. Dangling master and style references on canvas elements are allowed
(copy and paste robustness, see above).

## Editor operations (src/app/components.rs)

Exact user-facing actions, also in the selection context menu and routed
through AppState::run with these Command variants (AppState::can gates them):

| Menu label | Command | Effect |
|---|---|---|
| Make reusable component | CreateComponent | Selection (plus descendants and group mates) becomes a master and is replaced in place by a linked instance. Named automatically (Component N) until the naming pass lands. |
| Insert component | InsertComponent | Places an instance of the newest master at the pointer. |
| Update component from master | UpdateComponents | Re-derives the selected instances from their masters, keeping manual edits as overrides. |
| Update all components | UpdateAllComponents | Same for every instance in the drawing. |
| Update master from instance | AdoptComponent | Writes the selected instance back into its master; all instances of that master follow. |
| Reset component | ResetComponent | Selected instances go back to master defaults, overrides cleared. |
| Detach component | DetachComponent | Selected instances become ordinary elements. |

Keyboard shortcuts (Ctrl+Alt+Shift+letter as the editor receives them):

- Ctrl+Alt+Shift+M: Make reusable component (CreateComponent)
- Ctrl+Alt+Shift+U: Update component from master (UpdateComponents)
- Ctrl+Alt+Shift+A: Update all components (UpdateAllComponents)
- Ctrl+Alt+Shift+D: Detach component (DetachComponent)

InsertComponent currently inserts the newest master. Choosing a different
master, naming on creation, parameter editing (the callable core is
AppState::set_selected_component_param(name, value)), library import and
export dialogs, token and style manager UI, and layers-list grouping are the
follow-up UI pass; they should call insert_component(master_id),
create_component_from_selection, set_selected_component_param and the core API
above rather than adding a second model.

## Persistence and compatibility

- New document fields (all serde-defaulted and omitted while empty, so plain
  drawings serialise byte-identically to before): Document.components,
  Document.tokens, Document.named_styles; Element.component, Element.style_ref;
  Bindings.start_port, Bindings.end_port.
- Feature gate: any use adds the required tag "components"
  (scene::COMPONENTS_FEATURE, in KNOWN_FEATURES). The save path records it in
  requires, so older builds open component drawings read-only instead of
  silently dropping masters on save. Viewing and exporting still work here.
- Undo, redo, patch rebasing, claims and the persistence worker all operate on
  whole documents, so component operations are single undo steps with no
  special casing. Library import is atomic (works on a clone, validates, then
  swaps).
- No scripts in user files are executed by any of this; library files are
  data-only JSON with size and asset-name checks.

## MCP example (for the follow-up access pass)

The editor commands above are the exposed actions. The future MCP tool should
wrap the same pure API, for example:

    components {op: "create", name: "Button", ids: ["bg", "txt"]}
    components {op: "insert", master: "Button", at: [400, 300],
                params: {"label": "Delete"}}
    components {op: "update", ids: ["bg3"]}
    components {op: "set_param", id: "bg3", name: "label", value: "Save"}
    components {op: "detach", ids: ["bg3"]}
    components {op: "bind_port", id: "arr", end: "end", target: "bg3", port: "right"}

Until that pass lands, MCP and script callers can use the Rust API contract
above through the editor commands.

## Limitations

- Instances are concrete cloned elements: the layers list shows each part, and
  grouped movement relies on the existing group behaviour.
- Editing a master means editing an instance and adopting it (or calling the
  API); there is no separate master-editing canvas mode yet.
- A manually edited part whose template is removed from the master is removed
  on update (see Updating semantics).
- Tokens carry colours and text; numeric style fields in named styles are
  literal numbers, and width or height parameters are literal numbers.
- Image-bearing masters need their pictures: library files carry them in the
  sibling assets folder (see Libraries). Copy-pasting an instance into a
  drawing without its master leaves it concrete and dangling until imported.
