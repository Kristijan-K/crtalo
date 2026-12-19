# Native UML: class, sequence, use case, state and activity diagrams

Low-level design, 2026-12-19, `main` at `dc8c3ec`. Index and handoff contract: [five-features.md](five-features.md).

## 1. What and why

Mermaid class and sequence diagrams import today as generic boxes, tables and arrows
(`src/import/mermaid/class.rs`, `sequence.rs` → `build::build` / `sequence::draw`). There is no UML
notation: no compartments, no hollow inheritance triangles, no aggregation diamonds, no
multiplicities at connector ends, no activation bars or combined fragments. draw.io, Visio and
Lucid all have it, and diagrams made by agents (the main Crtalo audience) are often UML.

"Native" means: proper notation, structured editing, arrows that bind to a class member or a
message, and Mermaid/D2 in and out. Five diagram types, delivered as four building blocks:

| Diagram | Built from |
|---|---|
| Class | **`uml_class` element** (structured, like the ERD table) + **UML relationships** on ordinary connectors |
| Sequence | **`uml_sequence` source element** (text-backed, like `timeline`) with UML rendering |
| Use case | **UML shape pack** (actor, use case, system boundary) + relationships (include/extend) |
| State | UML shape pack (initial, final, state, choice, fork/join, history) + transitions |
| Activity | UML shape pack (action, decision/merge, fork/join, object, signals) + existing **lanes** |

## 2. UML relationships on connectors (U1)

### 2.1 New arrowheads (`src/scene.rs:192`, `names!(Arrowhead …)`)

Add `TriangleOpen = "triangle_open"` (hollow triangle: generalization/realization) and
`DiamondOpen = "diamond_open"` (hollow diamond: aggregation). `Triangle` and `Diamond` stay filled
(`geometry.rs:917-927`: they produce `fills`).

- `geometry::head_sized` (`:900`): hollow variants return the same outline as **strokes** (closed
  polyline) plus a **fill in the paper colour** (so the shaft does not show through), and the
  same `trim` as the filled ones. Add `Head.paper_fills: Vec<Vec<Point>>` for that, drawn before
  `strokes` with the theme paper colour by the window renderer (`render/shapes.rs`
  `connector_into` `:635`), SVG (`export/mod.rs:544` `connector`) and replay (`replay.rs:852-880`,
  which already handles hollow-head trims via `connector_shaft`).
- Unknown arrowhead values make older builds fail to parse the file: feature tag
  `UML_FEATURE = "uml"` covers it (any element using a UML head, `connector` extras, or a `uml_*`
  kind).

### 2.2 Connector extras (`src/scene.rs`)

```rust
/// Text at a connector's ends and its semantic relationship. Absent on ordinary connectors.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct ConnectorExtras {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relation: Option<Relation>,
    /// Multiplicity / role near the start and end, e.g. "1", "0..*", "+items".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_label: Option<String>,
}
names!(Relation {
    Association = "association", Directed = "directed", Generalization = "generalization",
    Realization = "realization", Dependency = "dependency", Aggregation = "aggregation",
    Composition = "composition", Include = "include", Extend = "extend", Transition = "transition",
});
```

`Element.connector: Option<ConnectorExtras>` (only on `line`/`arrow`; validated; ≤ 200 chars per
label). Compile-enforced: `fingerprint` (`render/mod.rs:1426`), `hash_element` (`spatial.rs:133`),
`ink_key` (`geometry.rs:1626`). `merge/references.rs` `TEXT_PATHS`: `connector.start_label`,
`connector.end_label`, `connector.relation`.

- **Presets** (`src/uml/relation.rs`, new): `fn preset(r: Relation) -> (Dash, Option<Arrowhead> /*tail*/, Option<Arrowhead> /*head*/, Option<&str> /*label*/)`:

  | Relation | dash | tail (at `from`) | head (at `to`) | label |
  |---|---|---|---|---|
  | association | solid | none | none | |
  | directed | solid | none | arrow | |
  | generalization | solid | none | triangle_open | |
  | realization | dashed | none | triangle_open | |
  | dependency | dashed | none | arrow | |
  | aggregation | solid | diamond_open | none | |
  | composition | solid | diamond | none | |
  | include | dashed | none | arrow | «include» |
  | extend | dashed | none | arrow | «extend» |
  | transition | solid | none | arrow | (event [guard] / action) |

  Choosing a relation writes the style **and** `relation`; changing the style by hand later keeps
  `relation` (it is the meaning, used by Mermaid export and lint), unless the person picks
  **None**.
- **End labels drawn**: `geometry::end_label_points(path, trims) -> [(Point, Align); 2]`: 14 px
  along the shaft from each end, offset 10 px to the left of travel (to the right if that side
  overlaps the target box). Drawn as typeset text at 0.85× the connector font size in the window
  (`render/shapes.rs` `connector`, `:698`), SVG (`export/mod.rs` `connector_label` `:576`) and
  replay (written after the shaft). Hit-testing: a click on an end label selects the connector and
  double-click edits that label (`app/gesture.rs` double-click, next to the label editor).

### 2.3 Editor and API

- Style panel "More" for connectors (`view/style_panel.rs:1155-1263`): a **RELATIONSHIP** row before
  DASH: a compact picker (icons) for the ten relations + None; and two text fields **Start text** /
  **End text** (`style-end-start`, `style-end-end`). Heads rows gain the two hollow heads.
  Commands in `app/style.rs` beside `set_arrow_start` (`:279-293`).
- `canvas.shapes` arrows (`shapes.rs` `ARROW` `:50-60`): `relation`, `start_label`, `end_label`;
  `head`/`tail` accept the new heads. `canvas.revise` style (`revise.rs:437-528`): same.
  Schemas (`schema.rs:442-453`, `:210-225`).
- Mermaid ER cardinality heads already exist (`0..1` etc.); nothing changes for ERD.

Tests: `hollow_heads_are_outlined_and_hide_the_shaft`, `relation_presets_set_dash_and_heads`,
`end_labels_sit_beside_each_end_and_avoid_the_target`, `an_older_build_refuses_uml_heads_readonly`
(feature tag), SVG export of each head (`export` tests), service-level `shapes` with `relation`.

## 3. The `uml_class` element (U2)

A class box with compartments, built **as a source kind** (`source_element::SourceKind`, DS1) even
though its data is structured: that gives render, export, replay, inspect, search and marks with no
new hooks.

### 3.1 Data

```rust
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct UmlClassData {
    pub name: String,                                  // may carry generics: "Repository<T>"
    #[serde(default, skip_serializing_if = "ClassKind::is_default")]
    pub kind: ClassKind,                               // class | abstract | interface | enum | record
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stereotypes: Vec<String>,                      // shown «...» above the name
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attributes: Vec<Member>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub operations: Vec<Member>,
    /// Enum literals (kind = enum).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub literals: Vec<Member>,
    /// Hide empty compartments (UML allows it). Default true.
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub hide_empty: bool,
}
pub struct Member {
    pub id: String,                                    // stable: "m_" + 8 chars; arrows bind to it
    pub text: String,                                  // "+ find(id: Id): T"
    #[serde(default, skip_serializing_if = "is_false")] pub is_static: bool,    // underlined
    #[serde(default, skip_serializing_if = "is_false")] pub is_abstract: bool,  // italic
}
```

`Element.uml_class: Option<UmlClassData>`; kind `"uml_class"`; validation (≤ 500 members, ≤ 500
chars each, unique ids); `Element::new("uml_class")` 220×auto with a sample.

### 3.2 Expand (`src/uml/class.rs`)

- Layout: name compartment (stereotypes line, name bold; italic when abstract; `«interface»` etc.
  derived from `kind`), divider, attributes (one row each), divider, operations; enum literals
  compartment for enums. Row height from `layout.measureText` metrics (`render/text.rs`), padding
  8. **Auto height**: the element's `h` follows the content (set on every edit, like tables); width
  is the person's, text wraps never (long members are clipped with "…" and the inspector reports
  `label_clipped`).
- Children: one `rect` (the box, the element's style and hand), `line`s for dividers, `text`s for
  rows. Static members underlined, abstract italic (add `underline` support to text only if not
  present: check `render/text.rs`; fall back to a thin line child).
- **Marks**: each member id; `mark_point` = row's left or right edge midpoint, whichever faces the
  other end (`nearest_mark` for the editor). Arrows bind with `{"id": cls, "mark": "m_ab12cd34"}`;
  `{"id": cls, "field": "find"}` is accepted by `canvas.shapes` and resolved by member name, as
  ERD `field` is resolved to a row (`canvas_api/shapes.rs:395-428`).
- Deleting a member that an arrow binds to is refused (as ERD does) with the arrow ids.

### 3.3 Editing

- **Text editor** (double-click / Ctrl+E), same modal as ERD (`app/edit.rs`), format:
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
  `#n` are edit-session markers mapping back to member ids, exactly like the ERD editor
  (`docs/features.md`, ERD paragraph; `architecture::update_erd` `src/architecture.rs:92` for the
  remapping logic to copy). New lines without `#` are new members.
- **Inline**: with the class selected, a small bar: **+ Attribute**, **+ Operation**, kind picker.
  Double-click a single row edits just that row inline (`view/inline_text.rs`).
- Insert: `/` menu **UML ▸** submenu entry **Class** (letter after `/`: `y` for UML, then
  `c` class, `s` sequence; `y` is free in `diagram_menu_key`).

### 3.4 Lint (inspector, `canvas_api/inspect.rs`)

New advisory findings: `uml_inheritance_cycle` (generalization edges form a cycle),
`uml_composition_two_owners` (a class is composed by two wholes), `uml_unnamed_class`,
`uml_relation_heads_mismatch` (relation says generalization but the heads were changed to
something else). Each with ids and a suggested fix. Documented in `docs/features/quality.md`.

## 4. The `uml_sequence` element (U3)

Sequence diagrams are ordered lists; text is their natural source. The element is a **source kind**
whose text format is **Mermaid `sequenceDiagram` syntax** (people and agents already know it), with
the parser `import::mermaid::sequence::parse` (`sequence.rs`) extended where needed.

### 4.1 Data

`Element.uml_sequence: Option<SequenceData { text: String, #[serde(skip)] reveal: Option<f32> }>`,
kind `"uml_sequence"`, `MAX_CHARS` 100_000, ≤ 100 participants, ≤ 2000 messages.

### 4.2 Supported notation

participants and actors (`participant A as Alice`, `actor U`), boxes (`box … end`), messages
`->>` sync, `-->>` reply (dashed), `-)` async (open head), `-x` lost, `create participant`,
`destroy`, activations (`activate`/`deactivate`, `+`/`-` shorthands) drawn as **activation bars**
(nested bars offset 6 px), combined fragments `alt/else`, `opt`, `loop`, `par/and`, `critical`,
`break`, `rect` (highlight) drawn as **UML fragment frames** with the pentagon operator tag and
`[guard]` text, notes (`Note left of/right of/over A,B`), `autonumber`, self-messages (loop back
arrow). Unsupported lines are warnings.

### 4.3 Layout and expand (`src/uml/sequence.rs`)

- Columns: participant boxes in declaration order, width = text width + 24, gap ≥ 40 and ≥ the
  longest message label between neighbours + 24.
- Rows: each message advances y by 36 (+ label lines); fragments add header/footer rows; notes take
  their measured height. Lifelines are dashed lines from the header to the last row; footer
  participant boxes are repeated at the bottom when the diagram is taller than 600 (`mirror`
  option `mirrorActors` from Mermaid config).
- Children: rects (participants, activation bars, notes with folded corner path), lines (lifelines,
  dashed), arrows (messages, with the right head; replies dashed), frames (fragments) and texts.
  Hand and theme apply.
- **Marks**: participants by id (`"p:Alice"`), messages by 1-based index (`"m:7"`), so callouts and
  pins can point at "message 7". The element's natural size drives its box (auto size, like
  tables; resizing scales uniformly).
- **Replay**: participants, then messages top to bottom (each arrow drawn, then its label), so a
  replay reads like the interaction happening. Activation bars grow with their messages.

### 4.4 Editing

- Source modal (Ctrl+E / double-click) with live preview (as diagram blocks, DS4).
- **Sequence bar**: **+ Participant**, **+ Message** (picks from/to from two clicks on lifelines,
  then asks for the label: appends a line to the text), **Autonumber** toggle.
- Dragging a message arrow up or down **reorders** it (moves its line in the text, keeping
  fragment membership by the target row). Double-click a message label edits that line's label
  only.
- Diagram blocks (DS2) with a Mermaid `sequenceDiagram` use **this** renderer once U3 lands
  (`diagram::Model::Sequence` switches from `sequence::draw` to `uml::sequence::expand`).

## 5. The UML shape pack (U4)

Use case, state and activity notation are shapes plus relationships. They ship as the bundled pack
`uml` in the shape-pack format ([shape-packs.md](shape-packs.md), path shapes with ports). Each
shape is a unit-box path `d` with named ports `n e s w c` unless noted:

| Category | Shapes |
|---|---|
| Use case | actor (stick figure, label below, ports on the body), use case (ellipse, label inside), system boundary (frame-like rectangle with top-left title; created as a **frame** so it adopts children), collaboration (dashed ellipse) |
| Structure | note (folded corner; connects with a dashed line), package (tab folder; frame-like), component (rect with the component icon), node (3D box), artifact (dog-ear document), interface lollipop, required-interface socket, port (small square) |
| State | initial (filled circle 20), final (bullseye 22), state (rounded rect with optional divider for `entry/ do/ exit/`), choice (small diamond), junction (small filled circle), fork/join (filled bar 6×80, ports along its length `p1..p5`), shallow history (circled H), deep history (circled H*), terminate (X) |
| Activity | action (rounded rect), decision/merge (diamond), fork/join (bar), object node (rect), send signal (pentagon pointing right), accept event (concave pentagon), time event (hourglass), activity final (bullseye), flow final (circled X), partition = existing **lanes** (insert offers them in the UML category) |

The pack's shapes carry `relation` defaults for connectors drawn from them (a connector started on
a state defaults to `transition`; on an actor to `association`; between use cases the relation
picker offers include/extend first). This is a `default_relation` field in the pack shape.

## 6. Mermaid and D2 mapping (U5)

- **Mermaid `classDiagram` import** (`import/mermaid/class.rs` → today tables): produce
  `uml_class` elements (members with visibility, `<<interface>>` → kind, `$` static, `*` abstract)
  and connectors with `relation` from Mermaid arrows (`<|--` generalization, `..|>` realization,
  `*--` composition, `o--` aggregation, `-->` directed, `..>` dependency, `--` association) and
  cardinality strings as `start_label`/`end_label`. Laid out with the existing graph layout.
- **Mermaid `sequenceDiagram` paste** → one `uml_sequence` element (source kept) as the default
  row, **Shapes** (today's result) as the alternative.
- **Mermaid `stateDiagram`** (`state.rs`): `[*]` start/end become the pack's initial/final shapes,
  states become pack states, transitions get `relation: transition`. Requires U4.
- **D2** (`diagram/d2.rs`, DS3): `shape: class` → `uml_class` inside diagram blocks.
- **Out**: `to_mermaid::convert` (`src/import/to_mermaid.rs:24`) learns `uml_class` + relations →
  `classDiagram`, `uml_sequence` → its own text; `to_d2` (DS5) learns `uml_class` → `shape: class`.
- Diagram blocks (DS2) whose Mermaid is a class diagram expand to `uml_class` children.

## 7. Script API

- `canvas.shapes` shape items: `kind: 'uml_class'` with `uml: {name, kind, stereotypes,
  attributes: ['- id: OrderId', ...], operations: [...]}` (member ids are generated and returned in
  the answer's `ids` map: `{"Order.place": "m_…"}`).
- `canvas.uml_edit({id, add_attribute?, add_operation?, remove?, rename?, kind?, text?})` for class
  edits; `canvas.place({uml_sequence: text})` and `canvas.diagram_edit`-style
  `canvas.sequence_edit({id, text?, add_message?: {from, to, label, kind}})`.
- Arrows: `relation`, `start_label`, `end_label`; `to: {id, field: 'place'}` on a class.
- Registry + both engines + examples + service-level tests (handoff rule 5).
- Skill: new `skills/crtalo/uml.md` (when to use which diagram, notation rules, examples for each
  type), linked from `SKILL.md` dispatch and `architecture.md`; registered in
  `src/canvas_api/skill.rs` `FILES`.

## 8. Not in this change

- Component, deployment, object, timing, interaction-overview and communication diagrams (the pack
  covers the shapes for component/deployment; no special behaviour).
- Code generation or reverse engineering from source code (an agent can do it through the API).
- UML/XMI import or export.

## 9. Work packages

| Id | Title | Owns | Depends | Size |
|---|---|---|---|---|
| **U1** | Relationships: hollow heads, `ConnectorExtras`, end labels, presets, style-panel row, API | `src/scene.rs` (Arrowhead, ConnectorExtras, tag), `src/geometry.rs` (heads, end label points), `src/render/shapes.rs` (connector), `src/export/mod.rs` (connector), `src/replay.rs` (connector reveal), `src/uml/relation.rs` (new), `src/view/style_panel.rs`, `src/app/style.rs`, `src/canvas_api/{shapes,revise,schema}.rs` | – (do not run at the same time as CF1: both edit `Style`/hash destructures) | hard |
| **U2** | `uml_class` element: data, expand, marks, editor format, bar, insert, lint | `src/uml/class.rs` (new), `src/uml/mod.rs`, `src/scene.rs` (data, kind), `src/app/edit.rs` (format), `src/app/uml.rs` + `src/view/uml_panel.rs` (new), `src/view/toolbar.rs` + `src/app/keys.rs` (`/ y`), `src/canvas_api/inspect.rs` (lint) | DS1, U1 | hard |
| **U3** | `uml_sequence` element: parser extensions, layout, expand, replay, bar, reorder | `src/uml/sequence.rs` (new), `src/import/mermaid/sequence.rs` (parser only), `src/scene.rs` (data, kind), `src/app/uml.rs` (sequence part), `src/view/uml_panel.rs` (sequence bar) | DS1 (U1 for reply/async heads) | hard |
| **U4** | UML shape pack content + default relations | `assets/packs/uml/` (pack JSON), pack tests | SP1, SP2, U1 | medium |
| **U5** | Mermaid/D2 in and out for UML | `src/import/mermaid/{class,state}.rs`, `src/app/paste.rs` (sequence row), `src/import/to_mermaid.rs`, `src/import/to_d2.rs` (UML part), `src/diagram/mod.rs` (class → uml_class, sequence → U3 renderer) | U2, U3 (U4 for state), DS2/DS5 for the block parts | medium |
| **U6** | Script API + skill + docs | `src/canvas_api/{shapes,uml_edit (new),sequence_edit (new),place,schema,registry,functions_doc}.rs`, `script-engine/src/protocol.ts`, `skills/crtalo/uml.md` (new) + `SKILL.md`, `src/canvas_api/skill.rs` (FILES), `docs/features.md`, `docs/features/quality.md`, `CHANGELOG.md` | U2, U3 | medium |

Acceptance: a pasted Mermaid class diagram becomes UML classes with hollow-triangle inheritance,
diamonds and multiplicities; an arrow bound to `Order.place()` stays on that row when members are
reordered; a pasted Mermaid sequence with `alt`, `loop`, activations and replies renders as UML
with fragment frames and replays top to bottom; a use-case and a state diagram can be built from
the UML pack with relations defaulting correctly; Copy as Mermaid round-trips both.
