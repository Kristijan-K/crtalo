# Shape packs: stencils, icons, ports and a searchable Shapes panel

Low-level design, 2026-12-19, `main` at `dc8c3ec`. Index and handoff contract: [five-features.md](five-features.md).

## 1. What and why

The biggest reason people stay on draw.io, Lucid and Visio is the shape library: flowchart, BPMN,
UML, C4, network, cloud vendors. Crtalo has rect/ellipse/diamond, lanes, database, ERD, UI pieces,
per-drawing components and personal stamps, but no library, no search, and connectors that cannot
snap to named points in the editor (ports exist only on component instances and only through the
API: `components::bind_port` `components.rs:2436`; `app/gesture.rs` has no port code).

This adds:

1. **A pack format** (`*.crtalo-pack.json`) holding **path shapes** (vector outlines in a unit box,
   drawn by the ink engine, so every hand style applies) and **icons** (SVG), each with keywords,
   category, default size and **named ports**.
2. A new element kind **`shape`** for path shapes, and **named ports on any element**, with
   **port snapping in the editor**.
3. **Icons in two looks**: *Picture* (faithful SVG) or *Ink* (converted to a hand-drawn outline with
   a marker wash of its main colour). Hand-drawn AWS-style icons are something no other tool does.
4. **A Shapes panel** with search across all packs, categories, recents and favourites;
   **Change shape…** to swap a shape keeping its label, size and connections; palette entries.
5. **Every bundled pack is drawn by Crtalo** (MIT, our own artwork): Flowchart, BPMN, C4, Network,
   Cloud (generic), UML, and **our own Kubernetes, AWS, Azure and GCP packs**: the same concepts and
   service names, drawn in Crtalo's line-icon style, never copied or traced from vendor artwork
   (see §7.1). People who want the official vendor icons can still build a pack locally from the
   vendor's own download with `crtalo pack build`. Nothing is downloaded by Crtalo.

Drawings never depend on a pack being installed: every placed shape carries its own outline,
ports and (for icons) its embedded SVG. The pack reference is only for search, "Change shape…" and
updates.

## 2. Pack format (`src/packs/format.rs`)

One JSON file. SVG text is inline, so a pack is a single portable file (no zip, no sidecar).

```json
{
  "format": "crtalo-pack/1",
  "id": "bpmn",                       // [a-z0-9-]{1,40}, unique
  "name": "BPMN 2.0",
  "version": "1.0.0",
  "license": { "name": "MIT", "url": "https://…", "attribution": "Crtalo authors" },
  "description": "Events, activities, gateways, data and flows.",
  "categories": [ { "id": "events", "name": "Events" } ],
  "shapes": [
    {
      "id": "gateway-exclusive",
      "name": "Exclusive gateway",
      "category": "gateways",
      "keywords": ["xor", "decision", "choice"],
      "type": "path",                 // "path" | "icon" | "component"
      "size": [50, 50],
      "keep_aspect": true,
      "parts": [
        { "d": "M0.5 0 L1 0.5 L0.5 1 L0 0.5 Z", "paint": "outline" },
        { "d": "M0.32 0.32 L0.68 0.68 M0.68 0.32 L0.32 0.68", "paint": "stroke", "width": 1.6 }
      ],
      "label": { "at": "below" },     // inside | below | above | right | none; "box": [x,y,w,h] fractions for inside
      "ports": [ { "name": "n", "at": [0.5, 0] }, { "name": "e", "at": [1, 0.5] },
                 { "name": "s", "at": [0.5, 1] }, { "name": "w", "at": [0, 0.5] } ],
      "style": { "fill": "paper", "stroke": "ink", "stroke_width": 2 },
      "default_relation": null        // UML pack only (see uml.md §5)
    },
    { "id": "ec2", "name": "EC2", "type": "icon", "size": [64, 64], "svg": "<svg …>…</svg>",
      "label": { "at": "below" }, "ports": "box" }
  ],
  "components": null                  // optional: an inline "crtalo-components" library (components.rs:454)
}
```

- `parts[].paint`: `outline` (filled with the element fill, stroked with its stroke: exactly one
  outline part, the first, used for hit-testing and where connectors meet), `stroke` (stroked
  only), `ink` (filled with the stroke colour, e.g. a BPMN end-event's thick ring or a filled
  marker), `fill` (filled with the fill colour, no stroke). Optional `dash` (`dashed|dotted`),
  `width` (multiplier of stroke width), `fill_rule` (`nonzero|evenodd`).
- `d` uses only `M L H V C Q Z` (absolute or relative) in unit coordinates 0..1 (slight overshoot
  -0.1..1.1 allowed). Arcs `A` are converted by the build tool, not the loader.
- `ports`: list, or `"box"` = `n e s w` at edge midpoints, or `"none"`.
- `style` colours: `#rrggbb`, `paper`, `ink`, `auto`, or `$token` (resolved against the drawing's
  tokens if present, else the pack's `tokens` map, e.g. C4 blues).
- **Limits**: file ≤ 32 MiB, ≤ 5000 shapes, ≤ 64 parts and 200,000 path chars per shape, SVG ≤ 512 KiB
  each and passing `assets::sniff` / `svg_size` (`assets.rs:423`, `:462`: no external refs, no
  scripts), ≤ 64 ports, names ≤ 80 chars.
- Validation in `packs::validate(&Pack) -> Result<Vec<String> /*warnings*/, PackError>` is strict:
  a pack that fails is listed as broken with the reason, never partially loaded.

## 3. Pack registry (`src/packs/mod.rs`, SP1)

```rust
pub struct Registry { packs: Vec<LoadedPack>, index: SearchIndex }
pub struct LoadedPack { pub meta: PackMeta, pub source: PackSource /*Bundled | User(PathBuf)*/, pub enabled: bool, pub shapes: Vec<PackShape> }
impl Registry {
    pub fn load() -> Registry;                                  // bundled + <data>/packs/*/pack.json
    pub fn search(&self, query: &str, filter: &Filter, limit: usize) -> Vec<(&LoadedPack, &PackShape, i32)>;
    pub fn shape(&self, pack: &str, id: &str) -> Option<(&LoadedPack, &PackShape)>;
    pub fn install(&mut self, file: &Path) -> Result<PackMeta, PackError>;    // copies to <data>/packs/<id>/
    pub fn remove(&mut self, id: &str) -> Result<(), PackError>;              // user packs only
    pub fn set_enabled(&mut self, id: &str, on: bool);                        // ai::Settings.packs_disabled
}
```

- **Bundled packs** compiled in with `include_str!("../../assets/packs/<id>.crtalo-pack.json")`
  (list in `packs::BUNDLED`), parsed lazily on first use (first Shapes panel open or first
  `canvas.stencils` call) and validated in a unit test so a broken bundled pack fails `cargo test`.
- **User packs**: `<data>/packs/<id>/pack.json` (`paths::data_dir()` `paths.rs:312`, honours `CRTALO_HOME`), read with
  the same no-follow, regular-file checks as libraries (`components::plain_file_bytes`
  `components.rs:3456`). A user pack with a bundled id is refused ("rename the pack id").
- **Search**: factor the text-matching core out of the palette scorer `action_registry::score` (`action_registry.rs:2151`, which takes an `Action`) into `fn score_text(query, fields: &[(&str, i32)]) -> Option<i32>` and use it for both; weights: name
  100, keywords 40, category 20, pack name 10; plus favourites +50, recents +30.
  `SearchIndex` is built once per load (lowercased tokens).
- **Settings** (`ai::Settings`): `packs_disabled: Vec<String>`, `shape_favourites: Vec<String>`
  (`"pack/id"`), `shape_recents: Vec<String>` (max 24), `icon_look: IconLook` (Picture | Ink).
- **CLI** (`src/main.rs` subcommands next to `crtalo recipes`):
  - `crtalo pack validate FILE` → warnings/errors, exit code.
  - `crtalo pack install FILE` / `crtalo pack remove ID` / `crtalo pack list`.
  - `crtalo pack build --svg-dir DIR --id ID --name NAME [--license NAME --license-url URL
    --attribution TEXT] [--categories-from dirs|prefix] [--keywords-from filename] -o OUT` builds an
    icon pack from a folder of SVGs: category = sub-folder (or filename prefix), name and keywords
    from the file name (`Arch_Amazon-EC2_64.svg` → "Amazon EC2", ["amazon","ec2"]), size from the
    viewBox scaled to 64 on the long side, ports `box`. Every SVG must pass `assets::sniff`; failures
    are listed and skipped. **The tool never downloads anything.**
- **Privacy**: no network. `docs/privacy.md` gains one line saying packs are local files and
  `pack build` reads only the folder given.

Tests: `bundled_packs_validate`, `a_pack_with_an_external_svg_reference_is_refused`,
`install_copies_and_remove_deletes_only_user_packs`, `search_ranks_name_over_keywords`,
`disabled_packs_are_not_searched`, `pack_build_names_and_categories_from_paths` (fixture folder of
three tiny SVGs written by the test).

## 4. Document model (SP2)

### 4.1 The `shape` kind

```rust
/// A vector shape from a pack (or made by hand): parts in a unit box, drawn in the element's box.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct ShapeData {
    pub parts: Vec<ShapePart>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub keep_aspect: bool,
    #[serde(default, skip_serializing_if = "LabelAt::is_default")]
    pub label_at: LabelAt,                       // inside (default) | below | above | right | none
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label_box: Option<[f32; 4]>,             // fractions, for `inside`
}
pub struct ShapePart {
    pub d: String,
    #[serde(default, skip_serializing_if = "Paint::is_default")] pub paint: Paint,      // outline | stroke | ink | fill
    #[serde(default, skip_serializing_if = "Option::is_none")] pub dash: Option<Dash>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub width: Option<f32>,
    #[serde(default, skip_serializing_if = "FillRule::is_default")] pub fill_rule: FillRule,
}
```

`Element.shape: Option<ShapeData>`; `"shape"` in `scene::KINDS`; `valid_content`:
`"shape" => e.shape.is_some()`, limits as in §2, exactly one `outline` part (or zero, then the box
is the outline).

### 4.2 Pack reference and ports on any element

```rust
/// Where a shape or icon came from. Informational: drawing never needs the pack.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct StencilRef { pub pack: String, pub id: String, pub version: String }

/// A named point connectors can attach to, as fractions of the element's box.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Port { pub name: String, pub at: [f32; 2] }
```

`Element.stencil: Option<StencilRef>` and `Element.ports: Vec<Port>` (`skip_serializing_if` empty),
allowed on `shape`, `image`, `rect`, `ellipse`, `diamond`, `database`, `sticky`, `frame`, UML kinds.
Any element can carry ports, so a person can add ports to a plain rectangle later (out of scope for
UI now, but the model allows it and the API exposes it).

- **Binding**: `Bindings.start_port`/`end_port` already exist (`scene.rs:809-811`). New
  `src/ports.rs`:
  `fn ports_of(doc, e) -> Vec<(String, [f32; 2])>` = `e.ports` if non-empty, else the component
  master's ports when `e.component` is set (wrapping `components` lookup), else empty.
  `fn bind(doc, connector, end, target, name) -> Result<()>` stores the name **and** an
  `Anchor::At(fraction)` (as `bind_port` does), so geometry (`geometry::anchor_point` `:525`) needs
  no change. `components::bind_port` becomes a thin caller of `ports::bind`.
  `fn refresh(doc)` re-syncs anchors when an element's ports change (generalizes
  `components::refresh_port_anchors` `:1739`).
- `drawing-fields.txt` lines (`baseline`); `merge/references.rs` `TEXT_PATHS`:
  `shape.parts[].d`, `stencil.pack`, `stencil.id`, `stencil.version`, `ports[].name`.
- Compile-enforced: `Element` destructures in `render/mod.rs:1426`, `spatial.rs:133`,
  `geometry.rs:1626` (hash `shape`, `ports`; `stencil` does not change drawing, but hash it anyway
  for simplicity).

### 4.3 Drawing, hit-testing and connectors

- **Expand** (`src/shape.rs`): implemented as a `source_element::SourceKind` (DS1), so render,
  export, replay and inspect come for free. `expand` scales each part's `d` into the box (uniform
  and centred when `keep_aspect`), producing `freehand` children with `d`, `closed`, the element's
  `hand`/`brush`, and colours by `paint` (the `architecture::database_paths` precedent,
  `src/architecture.rs:729`: parametric `d` drawn through `shapes::freehand`, so ink hands apply).
  Label: an ordinary text child placed per `label_at` (below: 6 px under the box, centred, its own
  measured height; `inside`: in `label_box`).
- **Geometry** (`src/geometry.rs`): add `"shape"` arms to `outline` (`:117`: flattened outline part
  via `svg_path` `:235`, cached per `element_version`), `edge` (`:622`: intersection of the ray
  towards the other end with the flattened outline; reuse the polygon code used for diamonds),
  `contains` (`:1817`: point-in-polygon on the outline with the part's fill rule; a stroke-only
  outline hits within 6 px of the line). `bindable_near` (`:1866`) already accepts non-path kinds.
  `ink::outline::Shape::Polygon` (`ink/outline.rs:8`) is used for hand outlines of polygonal parts.
- **Boolean ops** (`boolean_ops.rs:111/123`): `shape` takes part using its outline (union of a BPMN
  task and a circle should work); the result is a `freehand` as today.
- **Tidy/auto-layout**: `shape` is a layout box (`auto_layout.rs:1690`).

### 4.4 Icons

- **Picture look**: an `image` element (asset = the SVG, embedded as usual through
  `Assets::add_bytes` `assets.rs:681`), with `stencil` and `ports` set, label as a separate
  `text` element grouped with it (pictures have no label rendering of their own; group id
  `"icon-<uuid>"`). Recolour works through the existing SVG colour swaps (`ImageData.colors`).
- **Ink look**: convert at insert time with the SVG importer into one `shape` element:
  every closed path becomes an `outline` or `stroke` part (largest closed area = outline, the rest
  `stroke`), all in the stroke colour; the element fill becomes a **marker wash** of the icon's
  dominant colour (`svg_colors::colors` `svg_colors.rs:518`, most frequent non-grey), with
  `fill_style: marker`. Then `hand` = the drawing's current hand. A per-insert toggle and the
  `icon_look` setting choose the look; **Change look** on a placed icon switches (keeping size,
  label, ports, bindings).
- **SVG importer gaps** (`src/import/svg.rs`) that icon sets hit, fixed in SP3:
  - `<symbol>` + `<use href="#id">` (and `xlink:href`): resolve local references with transforms,
    depth ≤ 8, cycles refused.
  - Gradients and `url(#…)` paint: instead of skipping (`:249-253`, `:456-461`), use the
    **average of the gradient's stop colours** as a flat fill, with one warning per file.
  - `<style>` sheets with simple class selectors (`.cls-1 { fill: … }`): apply class rules (no
    combinators), since vendor icons use them heavily. Others still skipped with a warning.
  - `clip-path` on the root icon frame: ignore when it is the full viewBox.
  Each with a test fixture SVG written in the test.

## 5. Editor (SP4)

### 5.1 Shapes panel

- **Open**: `/` then `s` (free in `diagram_menu_key`, `keys.rs:42-87`), the Insert menu item
  **Shapes…** at the top (`view/toolbar.rs::diagram_menu` `:1107`), and the palette command
  **Shapes…**. Left-side popover like Components (`view/components_panel.rs:90`), state
  `ShapesPanelState` in `src/app/shapes_panel.rs` (new), view `src/view/shapes_panel.rs` (new).
- **Layout**: a search field (focused on open; typing filters live; Esc clears, then closes), a
  row of pack chips (All · Flowchart · BPMN · …; long-press or right-click = only this pack), then
  results: when the query is empty, sections **Recent**, **Favourites**, then each pack's
  categories collapsed except the last used; when searching, one flat ranked grid.
- **Grid**: 56 px tiles, name on hover (tooltip) and below when the panel is wide. **Virtualized**:
  only visible rows build elements (AWS packs have ~800 icons). Thumbnails: path shapes draw as a
  `canvas(Shape)` vector at tile size inside `rune::memo(("shape-thumb", pack, id, version, theme))`;
  icons rasterize through the assets cache at 64 px (`svg_pixels` path, `assets.rs:63-67`).
- **Insert**: click inserts at the view centre (cascade +36 px like
  `insert_component_at_view_centre`, `app/components.rs:488`), **drag** from a tile onto the
  canvas inserts at the drop point (new; uses the same drag gesture the stamps/Components panels
  would need; implement as `Gesture::ShapeDrop { pack, id, at }`). Inserted shapes use the current
  style defaults for stroke/hand unless the pack sets `style`. One undo step. Updates recents.
- **Star** on a tile toggles favourite. **Pack manager** (gear in the panel header): list of
  packs with version, licence and attribution (shown verbatim), enable switch, **Install from
  file…** (desktop file chooser, `.crtalo-pack.json`), **Remove** for user packs, and a "Make a
  pack from SVG icons" help link to `docs/features/shape-packs.md`.
- **Change shape…**: right-click on a `shape`, `image` icon, rect, ellipse or diamond →
  opens the panel in *replace* mode (header "Replace with…"); choosing keeps position, size (or
  aspect-fit when the new one keeps aspect), label, style overrides, group/parent and bindings:
  each bound end with a port name is re-bound to the same-named port on the new shape, else to
  the nearest new port, else to the edge. One undo step.

### 5.2 Port snapping (all elements with ports)

- While dragging a connector end (new arrow, or moving an end): elements under or near the
  pointer (within 40 screen px) that have ports show **port dots** (5 px, accent ring); the end
  snaps to a port within 12 screen px, writing `start_port`/`end_port` through `ports::bind`.
  **Alt** held disables port snapping (plain edge binding as today). Hook: `app/gesture.rs`
  `anchor_at` (`:3512`) gains a port lookup before the edge fallback; overlay dots drawn in
  `view/canvas.rs` overlays.
- Hovering a selected element with ports shows its port dots faintly so people discover them.
- Component instances get this too (they have ports via their master).

## 6. Script API (SP5)

- `canvas.shapes` items: `kind: 'shape'` with `stencil: 'bpmn/gateway-exclusive'` (size/style
  from the pack unless given), or with raw `parts` for a one-off path shape. Icons:
  `stencil: 'aws/ec2', look: 'picture' | 'ink'` → image or shape. Unknown stencil → refusal with
  the five best `canvas.stencils` matches.
- Arrows: `from: {id, port: 'e'}` / `to: {id, port: 'n'}` (`canvas_api/args.rs:752-771` binding
  parser; validates the port exists via `ports::ports_of`).
- `canvas.stencils({query?, pack?, category?, limit? (default 20, max 100)})` → `[{stencil,
  name, pack, category, type, size, ports, keywords}]`. Read-only (keeps the revision).
- `crtalo.packs()` (service-level) → packs with id, name, version, licence, enabled, shape count.
- `canvas.revise` `{ids, ports: [...]}` sets ports on any allowed element; `{ids, stencil}`
  replaces the shape like **Change shape…**.
- Registry entries, schemas, examples, service-level tests (handoff rule 5); TypeScript fallback
  list (`script-engine/src/protocol.ts:12`).
- Skill: `skills/crtalo/architecture.md` and `diagrams.md`: look up stencils first
  (`canvas.stencils({query:'queue'})`), bind arrows to ports for tidy routing, prefer the Ink look
  for hand-drawn styles and Picture for user-built official icon packs; never invent vendor icons
  with freehand strokes when a pack has them.

## 7. Bundled packs (SP6, content)

All authored for Crtalo under MIT in `assets/packs/`. Each shape is a unit-box path with ports;
sizes in world units. Draw them carefully: they are what people see first.

| Pack | Shapes (minimum) |
|---|---|
| `flowchart` | process, alternate process, decision, terminator, data (parallelogram), document, multi-document, predefined process, internal storage, manual input, manual operation, preparation (hexagon), delay, display, stored data, database, direct data (drum), card, punched tape, off-page connector, on-page connector, merge, extract, sort, collate, summing junction, or, comment/annotation |
| `bpmn` | events: start, intermediate catch/throw, end; markers: message, timer, error, escalation, signal, conditional, link, compensation, terminate (start/intermediate/end combinations generated by the build script, ~40 shapes); task + task types (user, service, script, manual, send, receive, business rule) as `stroke` icon parts; sub-process (collapsed `+` marker), call activity (thick border), transaction (double border); gateways: exclusive, parallel, inclusive, event-based, complex; data object, data input/output, data store; group (dashed rounded rect); text annotation; pools/lanes use the existing **lane** element (category entry inserts a horizontal lane set) |
| `c4` | person, external person, software system, external system, container, container database (cylinder), container queue, component, boundary (dashed frame), with C4 colours as pack tokens (`$c4-person` …) and label boxes laid out for "Name / [Technology] / Description" |
| `network` | server, rack, desktop, laptop, phone, tablet, printer, router, switch, firewall, load balancer, wireless AP, cloud, internet globe, database, storage, users, user, lock, key, mail, API, browser window, terminal, container, VM (all line icons as path shapes, so they ink nicely) |
| `cloud` | generic, vendor-neutral: compute, function, container service, Kubernetes cluster, queue, topic/stream, object bucket, block storage, CDN, DNS, API gateway, cache, SQL DB, NoSQL DB, data warehouse, identity, secrets, monitoring, logs, VPC/network boundary, region/zone boundaries (dashed frames) |
| `uml` | defined in [uml.md](uml.md) §5 (package U4) |

### 7.1 Our own platform packs: `kubernetes`, `aws`, `azure`, `gcp` (SP7)

Drawn by us, as **path shapes** (so they ink and take every hand style), in one consistent
Crtalo style: a rounded-square or circle badge outline, a simple pictogram of the service's idea
inside (stroke parts), and an optional platform accent colour as a pack token (`$k8s`, `$aws`,
`$azure`, `$gcp`) used only for the badge fill. Labels carry the real service names (that is how
people search: "EC2", "Lambda", "Pod"), as plain words.

Rules for the artwork (put them at the top of each pack's source file and in the PR description):

- Draw each pictogram from the **concept** (a cube for compute, a bucket for object storage, a
  generic `f(x)` glyph for functions). Never open a vendor SVG while drawing, never trace, never
  reuse their geometry, colour schemes or logos (no AWS smile, no Azure "A", no GCP logo, no
  Kubernetes seven-spoke wheel: use our own generic "cluster" glyph).
- Platform accents are a single flat colour per pack, chosen by us; they suggest the platform
  without copying its palette system.
- One pictogram may serve several services where the concept is the same (e.g. "managed SQL" for
  RDS, Azure SQL, Cloud SQL), with different names and keywords per pack.

Minimum contents:

| Pack | Shapes |
|---|---|
| `kubernetes` | cluster, control plane, node, namespace (dashed frame), pod, deployment, replica set, stateful set, daemon set, job, cron job, service, ingress, gateway, config map, secret, persistent volume, persistent volume claim, storage class, HPA, network policy, service account, role / role binding, CRD, operator, helm chart (generic package glyph), container, init container, sidecar |
| `aws` | account / region / AZ / VPC / subnet (dashed frames), EC2, Auto Scaling, Lambda, ECS, EKS, Fargate, S3, EBS, EFS, RDS, Aurora, DynamoDB, ElastiCache, Redshift, SQS, SNS, EventBridge, Kinesis, Step Functions, API Gateway, CloudFront, Route 53, ELB/ALB/NLB, IAM, Cognito, KMS, Secrets Manager, CloudWatch, CloudTrail, WAF, Shield, Bedrock, SageMaker, Glue, Athena, Lake Formation, Internet gateway, NAT gateway, Transit gateway, Direct Connect, VPN |
| `azure` | subscription / resource group / region / VNet / subnet frames, Virtual Machines, VM Scale Sets, App Service, Functions, AKS, Container Apps, Container Instances, Blob Storage, Files, Disks, SQL Database, Cosmos DB, Cache for Redis, Synapse, Service Bus, Event Grid, Event Hubs, Logic Apps, API Management, Front Door, CDN, DNS, Load Balancer, Application Gateway, Entra ID, Key Vault, Monitor, Log Analytics, Sentinel, Firewall, OpenAI, Machine Learning, Data Factory, VPN Gateway, ExpressRoute |
| `gcp` | organization / project / region / zone / VPC frames, Compute Engine, Managed Instance Groups, Cloud Run, Cloud Functions, GKE, App Engine, Cloud Storage, Persistent Disk, Filestore, Cloud SQL, Spanner, Firestore, Bigtable, Memorystore, BigQuery, Pub/Sub, Eventarc, Workflows, Dataflow, Dataproc, API Gateway, Apigee, Cloud CDN, Cloud DNS, Cloud Load Balancing, IAM, Secret Manager, KMS, Cloud Monitoring, Cloud Logging, Cloud Armor, Vertex AI, Cloud NAT, Cloud VPN, Interconnect |

Each pack ships with a keyword table mapping the service name to concept words (EC2 → vm, server,
compute, instance) so a search for "queue" finds SQS, Service Bus and Pub/Sub. The packs are large;
build them from a small source format in `assets/packs/src/<pack>.toml` (one entry per service:
name, keywords, pictogram id) plus a shared `pictograms.svgpaths` library of our drawn glyphs, with
the generator script producing the `.crtalo-pack.json`.

`docs/features/shape-packs.md` also explains, per vendor, how a person can build a pack from the
official icon download with `crtalo pack build` if they prefer those, and reminds them to follow
the vendor's terms; Crtalo does not ship or fetch them.

Pack tests: every bundled shape validates, renders a non-blank thumbnail at each hand
(`golden`-style snapshot per pack: one sheet PNG per pack, reviewed by a person, committed under
`tests/golden/packs/`), has ports unless `none`, and its label box lies inside its outline.

## 8. Not in this change

- Downloading packs or a pack index (would need a new privacy entry and signing).
- Editing a pack in the app (packs are built from files; the Components library remains the in-app
  way to make reusable parts).
- D2 `icon:` resolution to pack ids (diagram blocks, later).
- Port editing UI for plain shapes (API only).

## 9. Work packages

| Id | Title | Owns | Depends | Size |
|---|---|---|---|---|
| **SP1** | Pack format, validation, registry, search, install/remove, CLI (`validate/install/remove/list/build`), settings fields | `src/packs/` (new: `mod.rs`, `format.rs`, `build.rs`, `tests.rs`), `src/main.rs` (subcommand arm), `src/ai.rs` (settings fields), `assets/packs/README.md`, one tiny `assets/packs/test.crtalo-pack.json` | – | medium |
| **SP2** | `shape` kind, `StencilRef`, ports on any element, `ports.rs`, geometry arms, expand via DS1, port snapping in the editor | `src/shape.rs` (new), `src/ports.rs` (new), `src/scene.rs` (data, kind, validation), `src/geometry.rs` (outline/edge/contains arms), `src/components.rs` (`bind_port` → `ports::bind`, refresh), `src/app/gesture.rs` (`anchor_at` ports), `src/view/canvas.rs` (port dots), `src/boolean_ops.rs` (shape outline), `src/canvas_api/auto_layout.rs` (`is_layout_box`), hash/literal edits, `drawing-fields.txt` | DS1, SP1 (for test fixtures only) | hard |
| **SP3** | Icons: SVG importer gaps, Picture and Ink looks, Change look | `src/import/svg.rs`, `src/icons.rs` (new: insert + ink conversion), `src/app/annotate.rs` (Change look command only) | SP2 | hard |
| **SP4** | Shapes panel, drag-to-insert, recents/favourites, pack manager, Change shape…, palette and `/ s` | `src/app/shapes_panel.rs` (new), `src/view/shapes_panel.rs` (new), `src/view/toolbar.rs` (Insert item), `src/app/keys.rs` (`/ s`), `src/app/action_registry.rs` (commands, dynamic `shape.<pack>.<id>` entries in `all_actions` `:1493`), `src/app/gesture.rs` (`Gesture::ShapeDrop` only), `src/view/mod.rs` (mount), context menu entry | SP2 (SP3 for icon tiles) | hard |
| **SP5** | Script API: `shapes` stencil items, port bindings, `canvas.stencils`, `crtalo.packs`, `revise` ports/stencil | `src/canvas_api/{shapes,args,revise,schema,registry,functions_doc}.rs`, new `src/canvas_api/stencils.rs`, `script-engine/src/protocol.ts`, service-level tests | SP2 (SP3 for `look`) | medium |
| **SP6** | Bundled packs content + golden sheets + docs + skill | `assets/packs/{flowchart,bpmn,c4,network,cloud}.crtalo-pack.json`, a generator script `assets/packs/src/*.py` (BPMN event/marker combinations), `tests/golden/packs/`, `docs/features/shape-packs.md` (new), `docs/features.md`, `docs/privacy.md` (one line), `skills/crtalo/{architecture,diagrams,function-reference,functions}.md`, `CHANGELOG.md` | SP1, SP2 (SP4/SP5 for docs wording) | medium, needs a careful eye: review the sheets visually |
| **SP7** | Our own `kubernetes`, `aws`, `azure`, `gcp` packs: pictogram library, source tables, generator, golden sheets | `assets/packs/src/{pictograms.svgpaths,kubernetes,aws,azure,gcp}.toml`, the generator, `assets/packs/{kubernetes,aws,azure,gcp}.crtalo-pack.json`, `tests/golden/packs/` (these sheets) | SP6 (generator, style) | medium per pack; one pack per agent run, Kubernetes first; a person reviews each sheet |

SP1 starts now in parallel with DS1. Acceptance: typing "gateway" in the Shapes panel finds BPMN
gateways; a dragged-in gateway is drawn in the current hand; an arrow dropped near its east point
snaps to port `e` and stays on it when the gateway is resized; **Change shape…** to a parallel
gateway keeps the arrow; searching "queue" finds our SQS, Service Bus and Pub/Sub shapes and they
draw in the current hand; an icon pack built locally with `crtalo pack build` from a folder of SVGs
installs and its icons insert in both looks; `canvas.stencils({query:'database'})` returns matches
from several packs.
