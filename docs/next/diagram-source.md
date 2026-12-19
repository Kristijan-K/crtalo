# Diagram blocks that stay text: Mermaid and D2

Low-level design, 2026-12-19, `main` at `dc8c3ec`. Index and handoff contract: [five-features.md](five-features.md).

## 1. What and why

Pasting Mermaid today gives **loose shapes** (`src/import/mermaid/`, built by `import::build::build`)
or a **picture** (`src/export/mermaid.rs`, `--render-mermaid`). Either way the text is gone as a
working source: changing an edge means editing shapes, and the diagram drifts from the Markdown
file it came from.

A **diagram block** is one element whose saved data is the source text (Mermaid or D2). It is laid
out and expanded into ordinary shapes when drawn, exactly like `timeline` and `chart`
(see `docs/next/charts.md` §1 for why that pattern). Edit the text and it re-lays out; resize and it
scales; hand styles, themes, export and replay work because the children are ordinary elements.

D2 is new: there is no D2 support anywhere (`docs/next/design.md:162` only). D2 is parsed natively
(a Rust subset parser) into the same graph model the Mermaid parsers already produce, so there is
one layout and one renderer.

## 2. The foundation: one source-element dispatcher (DS1)

Today every place that understands timeline/chart has two hand-written branches (the research list
is in §2.3). A third and fourth kind (`diagram`, `uml_sequence`) would double that. DS1 adds
`src/source_element.rs` and moves those call sites behind it, **behaviour-preserving**.

### 2.1 API

```rust
/// Context some kinds need (a chart linked to a table reads the table).
pub struct Ctx<'a> { pub document: Option<&'a Document>, pub dark: bool }

pub trait SourceKind: Sync {
    fn kind(&self) -> &'static str;                         // "timeline", "chart", "diagram", ...
    fn source<'e>(&self, e: &'e Element) -> Option<&'e str>;
    fn set_source(&self, e: &mut Element, text: String) -> Result<Vec<String> /*warnings*/, SourceError>;
    /// Children to draw at `reveal` (None = finished). Ordinary elements in world coordinates.
    fn expand(&self, e: &Element, ctx: &Ctx, reveal: Option<f32>) -> Result<Vec<Element>, SourceError>;
    /// Children shown when the source does not parse: an error card with the line number.
    fn error_parts(&self, e: &Element, err: &SourceError) -> Vec<Element>;
    /// Sub-targets arrows and callouts can bind to (`Anchor::Mark(id)`).
    fn mark_ids(&self, e: &Element, ctx: &Ctx) -> Vec<String> { vec![] }
    fn mark_point(&self, e: &Element, ctx: &Ctx, id: &str) -> Option<Point> { None }
    fn nearest_mark(&self, e: &Element, ctx: &Ctx, at: Point, within: f32) -> Option<String> { None }
    /// Text that search, `get_state` and inspect should see.
    fn searchable(&self, e: &Element) -> Vec<String>;
    /// Replay: children in pen order plus each child's share of the element's draw time.
    fn replay_parts(&self, e: &Element, ctx: &Ctx) -> Vec<(Element, f32)>;
    /// Extra reach beyond the box (chart axis labels), for culling and export bounds.
    fn reach(&self, e: &Element) -> [f32; 4] { [e.x, e.y, e.w, e.h] }
    fn max_chars(&self) -> usize;
}
pub struct SourceError { pub line: Option<u32>, pub message: String }

pub fn of(e: &Element) -> Option<&'static dyn SourceKind>;   // by e.kind
pub fn is_source(kind: &str) -> bool;
pub const KINDS: &[&dyn SourceKind] = &[&timeline::KIND, &chart::KIND /*, &diagram::KIND, &uml::SEQUENCE */];
```

`timeline` and `chart` get thin `impl SourceKind` adapters over their existing functions
(`timeline::expand`, `timeline::error_parts` `timeline.rs:2039`, `timeline::mark_point` `:2571`,
`chart::expand_linked`, `chart::draw::error_card` `chart/draw.rs:162`, `chart::mark_point`
`chart/mod.rs:1367`, `chart::shown_mark_point` `:1426`). Linked-chart specifics stay inside the
chart adapter, reading `ctx.document`.

### 2.2 Element data

The source kinds keep their own payload fields (`timeline`, `chart`, and new `diagram`). A shared
`Option<SourceBox>` field was considered and rejected: it would change the format of existing
drawings.

### 2.3 Call sites DS1 routes through the dispatcher

Change each from "if timeline … else if chart …" to `source_element::of(e)`:

| Area | Sites |
|---|---|
| Render | `render/mod.rs:397` `expanded`, `:413` `expanded_key`, `:1164-1165` dispatch, `:1224` `timeline_parts`, `:1241` `chart_parts`, `:521` cull bounds, `:788` `can_batch_vector`, `:1406` `element_version`; `render/tiles.rs:1478` `needs_index` |
| Export | `export/mod.rs:914-925` `element_svg`, `:960` `reaches` |
| Replay | `replay.rs:506` `plan` (`:546`, `:551`), `:563` `chart_parts`, `:422` `timeline_parts` (timeline keeps its clock replay inside its adapter), `:1460` `moment`, `:1681` `solid_reveals` |
| Geometry | `geometry.rs:374` `lost_mark`, `:400` `shown`, `:525/549` `anchor_point` (`Anchor::Mark`), `:1366` `painted` |
| Inspect | `canvas_api/inspect.rs:48` `BOX_KINDS`, `:821` `build_labels`, `:1653` `expanded_labels` |
| Query | `canvas_api/query.rs:555` `searchable`, `:671` `trimmed` |
| Layout | `canvas_api/auto_layout.rs:1690` `is_layout_box` |
| Marks | `canvas_api/marks.rs:22/40/54` (`check`, `point`, `list`) |
| Editor | `app/selection.rs:629` (no flip), `app/gesture.rs:3512` `anchor_at` (`nearest_mark`), `app/annotate.rs:498/526`, `app/edit.rs:9/25` `source_of`/`has_source`, `:405-433` parse-and-keep-open in `finish_text`, `app/layoutui.rs:327`, `view/layers.rs:17` |
| Search | `app/drawing_search.rs` `fields_of` (`:205`), `field_mut` (`:247`): one `TextField::Source(kind)` |
| Plumbing | `doc_import/redraw/packet.rs:150`, `doc_import/extensions/build.rs:189`, `boolean_ops.rs:445` (clear all source payloads) |

Chart-only behaviour (linked tables: `render/mod.rs:544`, `tiles.rs:1767`, `merge/references.rs:108`,
`merge/engine.rs:1434`, `app/clipboard.rs:209`, `canvas_api/draft.rs:637`) stays chart-specific.

**DS1 acceptance**: zero behaviour change. All existing tests pass unchanged; golden renders
identical (`cargo test --locked --test golden_render -- --ignored`); a new test
`every_source_kind_is_routed` builds one element of each registered kind and asserts render,
export, replay, inspect, query and search each see its children/text. Adding a kind afterwards is:
one `impl SourceKind`, one line in `KINDS`, the `scene::KINDS` entry, validation, a feature tag.

## 3. The `diagram` kind

### 3.1 Data (`src/scene.rs`)

```rust
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct DiagramData {
    pub lang: DiagramLang,                 // mermaid | d2
    pub text: String,
    /// Positions a person dragged, by node id, as fractions of the block's box. Survive re-layout;
    /// a node that disappears from the source loses its entry on the next save.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub placed: BTreeMap<String, [f32; 2]>,
    /// Layout direction override; absent = the source's own (`flowchart LR`, `direction: right`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direction: Option<Direction>,      // down | right | up | left
    #[serde(skip)]
    pub reveal: Option<f32>,
}
names!(DiagramLang { Mermaid = "mermaid", D2 = "d2" });
```

- `Element.diagram: Option<DiagramData>`; `"diagram"` in `scene::KINDS`; `valid_content`:
  `"diagram" => e.diagram.is_some()`, `text.len() <= diagram::MAX_CHARS` (200_000),
  `placed.len() <= 2000`, fractions finite in -1..=2 (a node may be dragged slightly outside).
- Feature tag `DIAGRAM_SOURCE_FEATURE = "diagram-source"`; `drawing-fields.txt`;
  `merge/references.rs` `TEXT_PATHS`: `diagram.text`, `diagram.lang`.
- `Element::new("diagram")` (`scene.rs:831`): 640×420, seeded with `diagram::EXAMPLE`
  (a five-node Mermaid flowchart).
- Merge: `diagram` is one opaque key (`merge/engine.rs:788`); a conflict on the same block shows
  Ours/Theirs as for charts. A line-based three-way text merge of `text` is a later improvement.

### 3.2 Pipeline (`src/diagram/`, new)

```text
text ──parse──▶ Model ──layout──▶ Placed ──expand──▶ Vec<Element>
```

```rust
pub enum Model { Graph(import::graph::Graph), Sequence(import::mermaid::sequence::Sequence), Chart(String /*chart source*/) }
pub fn parse(lang: DiagramLang, text: &str) -> Result<(Model, Vec<String>), SourceError>;
pub fn layout(model: &Model, direction: Option<Direction>) -> Placed;      // natural size + positions
pub fn expand(e: &Element, ctx: &Ctx, reveal: Option<f32>) -> Result<Vec<Element>, SourceError>;
```

- **Mermaid**: reuse the parsers as they are: `flowchart::parse`, `state::parse`, `class::parse`,
  `er::parse` → `Graph`; `sequence::parse` → `Sequence`; `pie`/`xychart` → the chart source from
  `import::chart::from_mermaid` (`src/import/chart.rs:143`), expanded through `chart::expand`.
  Kinds in `mermaid::OTHERS` (`mod.rs:38`) give a `SourceError` "gantt is not supported as a
  block; paste it as a picture" (the error card shows it).
- **Layout**: `import::layout::layout` (`src/import/layout.rs:85`, layered/Sugiyama, deterministic),
  as `build::build` already calls it (`build.rs:401`). Factor the "graph → positioned nodes and
  edge routes" part of `build::build` (`build.rs:329`) into `build::place(&Graph) -> Placed` and
  `build::elements(&Graph, &Placed, hand) -> Vec<Element>`, so loose import and the block share it
  (loose import = `elements(place(g))`, unchanged output: guard with the existing import tests).
- **Fit**: the layout's natural size `N` is scaled uniformly by `k = min(w/N.w, h/N.h)` and centred
  in the element box. Text sizes scale with `k` but never below 9 px world; when `k` would need
  smaller text, the block draws at the minimum and clips with a "…" badge in the corner and the
  bar offers **Fit box to diagram**. When the source changes, the box keeps its top-left and its
  width and takes the new natural aspect (height = `w * N.h / N.w`), so editing never squashes it.
- **Placed nodes**: for node ids in `placed`, override the layout position (fraction of the box →
  local coordinates), then re-route only the edges touching moved nodes with
  `import::route` (`src/import/route.rs`).
- **Child ids** are deterministic: `"{block id}/n/{node id}"`, `"{block id}/e/{index}"`. Children
  are never in the document; ids exist so `look`, inspect findings and replay can name them.
- **Marks**: `mark_ids` = node ids; `mark_point(id)` = the node's centre (or the nearest boundary
  point toward the other end, via `geometry::edge` on the child). External arrows bind to a node
  inside a block with `{"id": block, "mark": "Auth"}`. A source edit that removes a bound node id
  is refused with the arrow ids (the `timeline::attached_to` pattern, `timeline.rs:2640`).
- **Colours**: run children through the paste theme adaptation (`src/import/colour.rs`) with
  `ctx.dark`, so blocks follow the paper like pasted diagrams do. Source styles (`style`,
  `classDef`, D2 `style.fill`) map onto fill/stroke/text colour when the parsers report them.
- **Hand**: the block's `hand` applies to every child (sketchy Mermaid for free).

### 3.3 D2 subset parser (`src/diagram/d2.rs`, DS3)

Grammar subset (line-based with `{}` blocks; comments `#`; quoted strings; `|md … |` and `|`…`|`
block strings become plain text labels):

| D2 | Result |
|---|---|
| `a`, `a: Label`, `"a b": Label` | node |
| `a -> b`, `a <- b`, `a <-> b`, `a -- b`, chains `a -> b -> c`, `a -> b: label` | edges (arrowheads by operator) |
| `a.b` and `a: { b; c -> d }` | containers (become clusters in `Graph`) |
| `direction: right/down/left/up` (root or container) | layout direction |
| `x.shape: rectangle/square/circle/oval/diamond/hexagon/cylinder/queue/page/document/parallelogram/cloud/person/package/step/callout/stored_data/text` | `graph::Shape` (extend the enum where missing; unknown → rectangle with a warning) |
| `x.shape: sql_table` with `col: type {constraint: primary_key}` | ERD table node with fields (as `er::parse` produces) |
| `x.shape: class` with fields/methods | UML class node (requires U2; until then a two-compartment table) |
| `x.shape: sequence_diagram` | `Model::Sequence` (subset: actors, messages, spans ignored with a warning) |
| `style.fill`, `style.stroke`, `style.stroke-dash`, `style.stroke-width`, `style.font-color`, `style.bold`, `style.opacity` | node/edge style |
| `x.label`, `x.tooltip` (ignored), `x.link` (ignored, warning), `x.icon` (ignored; with shape packs, `icon` resolving a pack id is a later step), `x.near` (ignored), `vars`, `classes` (applied), `layers/scenarios/steps` (ignored, warning: "use scenes") | as noted |

Errors carry a line number. Unsupported constructs are **warnings**, not errors: the block draws
what it understood and the bar shows "3 warnings". Corpus tests in `src/diagram/d2_tests.rs`: 25
small D2 files from the D2 docs' examples (write our own equivalents; do not copy their text into
the repo if the licence (MPL-2.0 docs) is unclear: author fresh examples covering the same features).

## 4. Editor (DS4)

- **Insert**: `/` menu item **Diagram (Mermaid/D2)** with letter `g` (free in
  `diagram_menu_key`, `keys.rs:42-87`), inserting `Element::new("diagram")`.
- **Paste**: in `src/app/paste.rs` `alternatives()` (`:77`), for Mermaid or D2 text add the row
  **Diagram block** (new `Format::DiagramBlock(lang)`, `format_name` `import/mod.rs:308`,
  `row_of` `:110`, `is_diagram` `:164`). **Default**: Diagram block for D2 (new behaviour), and for
  Mermaid kinds the block supports. *Open decision for the owner:* making the block the Mermaid
  default changes today's paste result; the recommendation is yes (it is a superset: **Convert to
  shapes** gives the old result), with the chooser offering **Shapes** right after it.
  D2 detection goes into `import/detect.rs` `detect` (`:386`): `->`/`<->` edges between bare
  identifiers plus D2-only keys (`shape:`, `direction:`, `style.`) with confidence 0.9; a ```` ```d2 ````
  fence 0.97.
- **Edit source**: double-click / Ctrl+E open the existing text modal through `begin_source_edit`
  (`app/edit.rs:83`). Fix the gap the research found: the inline editor shows parse errors only for
  code/table/erd/timeline (`view/inline_text.rs:312-325`); make the condition
  `source_element::is_source(kind) || code || table || erd` so chart and diagram errors show too.
  While the modal is open, the block previews the edited text live (debounced 250 ms) when it
  parses; otherwise it keeps the last good drawing and the modal shows the error line.
- **Diagram bar** (`src/view/diagram_panel.rs`, new, mounted like `chart_panel` at
  `view/mod.rs:579-588`): language badge (`Mermaid`/`D2`), **Direction** (↓ →), **Re-layout**
  (clears `placed`), **Fit box**, **Convert to shapes** (replace the block with
  `build::elements(...)` output, grouped, one undo step: today's import result), **Copy source**,
  **Convert to D2 / Mermaid** (DS5), warnings count with a popover.
- **Moving a node inside a block**: with the block selected, a second click on a node selects the
  node *inside* the block (a dashed child highlight); dragging it writes `placed[node] = fraction`
  (one undo step). Esc returns to the block. Keyboard arrows nudge the selected inner node.
- **Layers** row label "Diagram · Mermaid flowchart" (`view/layers.rs:17`).

## 5. Text out (DS5)

- **Block → other language**: `diagram::print(model, lang)`: `print_mermaid(&Graph)` (start from
  the existing serializer `src/import/to_mermaid.rs` `convert`, which serializes loose elements) and
  `print_d2(&Graph)` (new). Converting a block keeps `placed` (ids are kept).
- **Loose shapes → text**: Command palette **Copy as Mermaid** / **Copy as D2** on a selection
  (`to_mermaid::convert` exists for Mermaid; add `to_d2::convert` with the same node/edge
  extraction), and **Make diagram block from selection** (replace the selection with a block of the
  printed text; positions go into `placed` so it looks the same).
- **Script**: `canvas.diagram_source({ids | id, lang})` returns `{text, warnings}` without changing
  anything (read-only, keeps the revision).

## 6. Script API

- `canvas.place({diagram: {lang, text}, at, box, id})` (`src/canvas_api/place.rs:132`; next to
  `CHART_KEY` `:31`). Also accept `{mermaid: text, keep: true}` as a shorthand (today `mermaid`
  imports loose shapes; `keep: true` makes a block).
- `canvas.diagram_edit({id, text?, lang?, direction?, relayout?, place?: {node: [x, y]}, convert?: 'shapes'})`:
  registry entry modelled on `chart_edit` (`registry.rs:439-448`), schema like `chart_edit_tool`
  (`schema.rs:523`), example in `functions_doc.rs`, TypeScript fallback list
  `script-engine/src/protocol.ts:12`. Refusals: parse error (with line), removing a bound node.
- `canvas.diagram_source` (above).
- `get_state`/`query` report `diagram: {lang, nodes, edges, warnings}` (`query.rs:625` pattern).
- Arrows: `{"id": block, "mark": "node id"}` works through the shared marks API.
- Skill: `skills/crtalo/diagrams.md` and `architecture.md`: when to keep a block (diagram owned by
  text, e.g. mirrored in a README) vs loose shapes (heavily art-directed); D2 subset table.

## 7. Replay and export

- Replay (`replay_parts`): clusters, then nodes in layout order (rank by rank), then edges, each
  child drawn with its normal replay; sequence diagrams draw participants, then messages top to
  bottom. Mermaid charts reuse chart replay.
- SVG/PDF/PNG need nothing beyond DS1 routing.

## 8. Not in this change

- Mermaid kinds beyond flowchart/state/class/ER/sequence/pie/xychart (gantt, mindmap, C4, journey,
  timeline → our timeline kind is a possible later mapping).
- D2 layers/scenarios/steps → scenes (later: a natural fit for the presentation features).
- Watching a source file on disk (a "linked to `docs/arch.md` block N" option, as code cards link
  to files); recorded as the next step after this.
- PlantUML.

## 9. Work packages

| Id | Title | Owns | Depends | Size |
|---|---|---|---|---|
| **DS1** | Source-element dispatcher; route timeline/chart through it | `src/source_element.rs` (new), adapters in `src/timeline.rs`, `src/chart/mod.rs`, every call site in §2.3 | – | hard (wide but mechanical; one owner, nothing else in flight on `render/mod.rs` and `replay.rs` while it runs) |
| **DS2** | `diagram` kind with Mermaid: data, parse/layout/expand, marks, `build` split | `src/diagram/` (new, minus `d2.rs`), `src/scene.rs` (DiagramData, kind, tag), `src/import/build.rs` (split into `place` + `elements`), `drawing-fields.txt` | DS1 | hard |
| **DS3** | D2 subset parser + corpus tests + `graph::Shape` additions | `src/diagram/d2.rs`, `d2_tests.rs`, `src/import/graph.rs` (Shape variants only), `src/import/build.rs` (new shape outlines only) | DS2 | medium |
| **DS4** | Editor: insert, paste row + detection, live source modal, diagram bar, inner-node drag, Convert to shapes | `src/app/paste.rs`, `src/import/detect.rs`, `src/import/mod.rs` (Format), `src/view/diagram_panel.rs` (new), `src/app/diagram.rs` (new), `src/view/mod.rs` (mount), `src/view/inline_text.rs`, `src/view/toolbar.rs` + `src/app/keys.rs` (`/ g`) | DS2 (DS3 for D2 rows) | hard |
| **DS5** | Text out: printers, Copy as Mermaid/D2, block from selection, `canvas.diagram_source` | `src/diagram/print.rs` (new), `src/import/to_d2.rs` (new), `src/import/to_mermaid.rs`, `src/app/action_registry.rs` (commands) | DS2, DS3 | medium |
| **DS6** | Script API (`place`, `diagram_edit`), skill, docs | `src/canvas_api/{place,diagram_edit (new),schema,registry,functions_doc,query}.rs`, `script-engine/src/protocol.ts`, `skills/crtalo/{diagrams,architecture,function-reference,functions}.md`, `docs/features.md` (Paste anything + new section), `CHANGELOG.md` | DS2 (DS4/DS5 for wording) | medium |

Acceptance: a pasted Mermaid flowchart becomes one block; editing its text adds a node and the block
re-lays out with dragged nodes kept; an external arrow bound to a node inside the block follows
it; a D2 file with containers, `sql_table` and styles renders; **Convert to shapes** reproduces
today's import output exactly; **Copy as D2** of the block re-pastes to the same picture.
