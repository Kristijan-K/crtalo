# Components: reusable masters, linked instances, styles and tokens

Status: core model, persistence, editor commands and the Components &
library panel are implemented in src/components.rs, src/app/components.rs
and src/view/components_panel.rs (choose a master to insert, edit
parameters, manage tokens, styles and the shared library), with the
panel's usage contract and exact command/key names in
docs/features/project.md. `canvas.components` in scripts (headless, editor and live) drives
the same callable Rust API below (see docs/features/projectapi.md). Instances are ordinary canvas
elements cloned from master templates, so rendering, hit-testing,
export, replay, scenes and undo need no component awareness.

A master lives in one drawing: it is stored in that drawing's
`components` list and is never synchronised automatically to another
drawing. Exchanging masters between drawings is a manual library
export/import (see Libraries below), after which each drawing has its
own independent copy. A stamp is different again: placing a stamp
always puts down an independent snapshot (see Updating semantics), never
a linked instance.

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

- Editing an instance element by hand changes only that instance; it
  never changes the master or any sibling instance. The next update of
  that instance (and a token or named-style propagation that re-derives
  it) first snapshots each pending element difference from a fresh
  derivation as its override, then re-derives, so pending local edits
  are not lost by an update or a shared token/style change (fields an
  explicit parameter drives are exempt unless an override already
  exists, so parameter and token changes still flow). Master structural
  changes (parts added or removed, ports moved) always apply; a part
  removed from the master has no template left to override against, so
  it is removed on update.
- Moving a whole instance (all its elements together, as group movement does)
  is kept by re-deriving the origin from the root element position.
- The one way instance edits reach the master is an explicit adopt:
  adopting an instance into its master (adopt_to_master) writes the
  instance concrete look back as templates, bumps the master revision,
  updates label parameter defaults that tracked the old template label,
  then updates every instance of that master. Setting a parameter, and
  editing an element, are per-instance only.
- Reset is the deliberate exception to preserving local edits: it
  returns an instance to master defaults and clears its overrides and
  explicit parameters.
- Placing a normal stamp is a snapshot copy, not an instance: the
  placed elements keep their visible look, their group and connections
  between themselves, but carry no master or named-style link — including
  a stamp saved from a component instance (older component-origin
  stamps included). Later master, token or style edits therefore do not
  change a placed stamp; edit the stamp's own elements, or insert a
  component instance instead when a link is wanted.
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
  Rename (Keep both) gives fresh ids and suffixed names and rewrites
  token and style references inside the imported items to the landed
  names. Skip (Keep existing) leaves the existing definition in place.
  Replace is only for a compatible same-id master: it swaps that
  definition and updates its instances safely. A same-name,
  different-id master under Replace is refused (nothing changes);
  choose Rename or Skip for that clash instead. Importing is a manual
  snapshot exchange: the imported masters live only in this drawing
  from then on, with no automatic synchronisation to the drawing they
  came from.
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
| Make reusable component | CreateComponent | Selection (plus descendants and group mates) becomes a master and is replaced in place by a linked instance. The panel path can name it first (blank gets an automatic Component N name). |
| Insert component | InsertComponent | Places an instance of the newest master at the pointer. The panel's per-master Insert buttons place a chosen master instead (see project.md). |
| Update component from master | UpdateComponents | Re-derives the selected instances from their masters, keeping manual edits as overrides. |
| Update all components | UpdateAllComponents | Same for every instance in the drawing. |
| Update master from instance | AdoptComponent | The explicit adopt: writes the selected instance back into its master; all instances of that master follow. No other instance edit changes a master. |
| Reset component | ResetComponent | Selected instances go back to master defaults, overrides and explicit parameters cleared. |
| Detach component | DetachComponent | Selected instances become ordinary elements. |
| Components & library | ComponentLibrary | Toggles the picker/parameters/tokens/styles/library panel. |

Keyboard shortcuts (Ctrl+Alt+Shift+letter as the editor receives them;
Cmd replaces Ctrl on macOS):

- Ctrl+Alt+Shift+L: Components & library panel (ComponentLibrary)
- Ctrl+Alt+Shift+M: Make reusable component (CreateComponent)
- Ctrl+Alt+Shift+U: Update component from master (UpdateComponents)
- Ctrl+Alt+Shift+A: Update all components (UpdateAllComponents)
- Ctrl+Alt+Shift+D: Detach component (DetachComponent)

Insert component, Update master from instance and Reset component have
no direct shortcut; they are menu and panel actions. Panel operations
(choosing a master to insert, naming on creation, parameter editing via
AppState::set_selected_component_param(name, value), token and style
managers, library import/export dialogs) all call the same core API
above — insert_component(master_id), create_component_from_selection
and set_selected_component_param — rather than a second model.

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

## Script access

`canvas.components({op, ...})` wraps the same pure API (one op per
call; see docs/features/projectapi.md for the full contract and
skills/crtalo/function-reference.md for every argument). Mutating ops accept
`preview: true` on a headless drawing, so the exact result can be
inspected and then applied with `crtalo.preview.apply`; the function
(both the TypeScript and Rust engines) calls the same ops
with the same scope rules. For example (each line is one call inside a program):

    components {op: "create", name: "Button", ids: ["bg", "txt"]}
    components {op: "insert", master: "Button", at: [400, 300],
                params: {"label": "Delete"}}
    components {op: "update", ids: ["bg3"]}
    components {op: "set_param", element_id: "bg3", name: "label", value: "Save"}
    components {op: "detach", ids: ["bg3"]}
    components {op: "bind_port", element_id: "arr", end: "end", target: "bg3", port: "right"}

One limit to plan around: the library JSON (`export_library` /
`import_library` ops) carries master definitions and picture asset names,
not the picture bytes themselves. Moving a picture-bearing master to
another drawing needs the editor's file library export/import, which
carries the pictures in the sibling `.assets` folder (see Libraries).

## Limitations

- Instances are concrete cloned elements: the layers list shows each part, and
  grouped movement relies on the existing group behaviour.
- Editing a master means editing an instance and adopting it (or calling the
  API); there is no separate master-editing canvas mode.
- A manually edited part whose template is removed from the master is removed
  on update (see Updating semantics).
- Masters live in one drawing only. There is no automatic cross-drawing
  synchronisation: export a library snapshot and import it elsewhere, and
  the two copies diverge independently from then on.
- Stamps are snapshots, not instances: a placed stamp keeps no master or
  style link, so shared-definition edits never reach it.
- Tokens carry colours and text; numeric style fields in named styles are
  literal numbers, and width or height parameters are literal numbers.
- Image-bearing masters need their pictures: editor library files carry
  them in the sibling `.assets` folder (see Libraries), while MCP library
  JSON carries only the asset names, not the bytes. Copy-pasting an
  instance into a drawing without its master leaves it concrete and
  dangling until the master is imported (placing a stamp, by contrast,
  drops the link and keeps the snapshot).
