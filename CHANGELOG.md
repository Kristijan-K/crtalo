# Changelog

All notable changes to Crtalo are recorded here.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project uses [Semantic Versioning](https://semver.org/). Each release has its own section, newest first, with these headings where they apply: **Added**, **Changed**, **Deprecated**, **Removed**, **Fixed** and **Security**.

Every release section ends with **Upgrade notes**. Read them before you update. They list what the update changes outside the program itself: settings that are migrated, drawings that need this version, and anything you must do once, such as running `/reload` in OpenCode chats. A section with nothing to do says so.

Releases are annotated, signed git tags (`vX.Y.Z`) on `main`. The version in `Cargo.toml` matches the tag.

## [Unreleased]

### Highlights

- Smart grid routing for elbow connectors. Adjust grid spacing, clearance and corner radius, pin a segment and distinguish crossings with bridges or gaps. Existing drawings keep their routing until you enable Smart grid.

### Added

- **Shapes panel.** The Insert menu's **Shapes** item (`/` then `S`) and command palette open a searchable, virtualized pack browser with live search, pack chips, Recent/Favourites, category sections with the last-used pack expanded, 56 px path and icon thumbnails, click-to-insert and drag-to-drop, favourite stars and an icon Picture/Ink look toggle. A gear opens the pack manager (enable switches, version/licence/attribution, Install from file…, Remove user packs, SVG-pack help). **Change shape…** swaps a selected shape, icon, rect, ellipse or diamond in place keeping size, label, style, group, parent and rebinding ports; dynamic `shape.<pack>.<id>` palette actions insert stencils. UML system boundary and package insert as frames that adopt children, activity partition tiles insert lanes, and use-case connectors list Include/Extend first.
- **Browser viewer (local feasibility build).** The `crtalo` package now also builds for `wasm32` as a read-only viewer (`scripts/web-build.sh` → `target/web`, see `web/README.md`): the same document renderer as the desktop app, with fit/pan/pinch navigation and local files loaded by picker, drop or paste. No editing, sharing or network service; desktop builds are unchanged and need no wasm tools.
- **Diagram blocks in the editor.** Insert **Diagram (Mermaid/D2)** (`/` then `G`), or paste supported Mermaid and D2 sources: they default to one editable source block, with **Shapes** beside it in the paste chooser. Double-click or Ctrl+E edits the source with a debounced live preview and parse errors; the block bar sets direction, re-lays out or fits the box, converts between Mermaid and D2 source in one undo step (keeping dragged node positions; charts are refused), converts to loose shapes in one undo step, copies the source and lists warnings. Click a node inside a selected block to drag or arrow-nudge it (placed positions survive edits), Esc returns to the block, and the Layers list names the diagram (for example `Diagram · Mermaid flowchart`).
- **Editable Mermaid diagram blocks.** A `diagram` element keeps its source text and lays it out as ordinary shapes and labels when drawn: Mermaid flowchart, state, class, ER and sequence diagrams, plus pie and xychart as charts. Nodes expose marks arrows can bind to, dragged node positions survive re-layout, direction can be overridden, the block scales and centres to its box (text clamped at 9 px with an overflow badge), and source edits update the box height and refuse removing a bound node.
- **D2 diagram blocks.** Diagram blocks parse a D2 subset into the same layout and models as Mermaid: quoted labels, block strings and markdown notes, arrows and chains, containers by block or dot notation, root and container-scoped layout direction, D2 shapes, `sql_table` ERD tables with column constraints and column-bound edges, two-compartment `class` tables, root or block `sequence_diagram` models, styles (including bold text) and classes, with unsupported constructs reported as warnings and structural errors with line numbers.
- **Diagram text out.** Diagram blocks and loose shapes print back to Mermaid or D2 source: the command palette offers Copy as Mermaid, Copy as D2 and Make diagram block from selection (one undo step, keeping node positions in the block), and `canvas.diagram_source` returns `{text, warnings}` read-only for blocks and selections, on both script engines.
- **Diagram block script API and docs.** `canvas.place` accepts `diagram: {lang, text}` (and `mermaid` with `keep: true`) to place a Mermaid or D2 block, `canvas.diagram_edit` edits its text, language, direction, dragged node positions or converts it to loose shapes in one call, and `get_state`/`query` report each block's `diagram` language, node and edge counts and warnings, on both script engines; the skill and feature tour explain when to keep a block and the D2 subset.
- **Mermaid and D2 in and out for UML.** Mermaid `classDiagram` blocks and the paste chooser's **UML classes** row produce native `uml_class` elements with attributes/operations, `<<interface>>`/abstract kinds, `$` static and `*` abstract members, UML relationship connectors (hollow generalization/realization triangles, filled and hollow diamonds, multiplicities as start/end labels) and the existing graph layout; `sequenceDiagram` defaults to an editable block rendered by the native UML sequence renderer with **UML sequence** as an explicit native reading and **Shapes** for loose shapes; `stateDiagram` draws start/end/state/choice/fork/join with the bundled UML pack shapes and transitions with `relation: transition`; D2 `shape: class` expands to `uml_class`; and Copy as Mermaid/D2 and `canvas.diagram_source` round-trip `uml_class` classes and relations as `classDiagram` and `uml_sequence` as its own source.
- **UML script API and skill.** `canvas.shapes` places structured `uml_class` elements from a `uml` object (returning member ids in `ids` and resolving `{id, field}` arrows to member marks), `canvas.uml_edit` adds/removes members, renames, changes kind or replaces the editor text while refusing to remove a bound member, `canvas.place({uml_sequence})` places a native UML sequence from Mermaid source, and `canvas.sequence_edit` replaces its source or appends sync/reply/async/lost messages while refusing to remove a bound participant or message mark. All run on both script engines with runnable examples and service tests, and the new `skills/crtalo/uml.md` covers class, sequence, use case, state and activity diagrams with relationships and multiplicities.
- **UML relationships on connectors.** Arrows and lines gain ten relationship presets (association through transition) with hollow paper-filled generalization/realization triangles and aggregation diamonds, optional start/end labels drawn beside both ends and editable by double-click, a RELATIONSHIP style-panel row, and `relation`, `start_label` and `end_label` in `canvas.shapes` and `canvas.revise`.
- **Native UML class boxes.** Insert a `uml_class` element from the Insert menu's UML submenu (`/` then `Y`, then `C`). Its structured data holds a name, class/abstract/interface/enum/record kind, stereotypes, attributes, operations and enum literals; it expands through the source-element dispatcher for window rendering, SVG/PDF export, replay, inspect and search. Members auto-size the box height, clip long lines with an ellipsis, set abstract class names and abstract members in italic in the class's regular font, underline static members and keep stable ids that arrows and pins bind to (`mark`; `canvas.shapes` resolves `field` by member name). The class bar adds attributes/operations and switches the kind; double-click a member row to edit it inline, or double-click elsewhere/Ctrl+E to edit the whole class text with `#n` markers that keep ids and refuse removing a bound member. The inspector adds `label_clipped`, `uml_inheritance_cycle`, `uml_composition_two_owners`, `uml_unnamed_class` and `uml_relation_heads_mismatch` findings.
- **Native UML sequence diagrams.** Insert a `uml_sequence` element from the Insert menu's UML submenu (`/` then `Y`, then `S`). It saves Mermaid `sequenceDiagram` source text (`elements[].uml_sequence.text`), expanded by the source-element dispatcher into ordinary UML children for window rendering, SVG/PDF export, replay and inspect: participant and actor boxes with declaration-order columns sized to their labels, dashed lifelines with mirrored footer boxes on diagrams taller than 600, create/destroy rows, nested activation bars (6 px offsets), sync/reply/async/lost messages, self-message loops, folded-corner notes, autonumbered labels, and `alt`/`else`/`opt`/`loop`/`par`/`critical`/`break` fragment frames with pentagon operator tags, guards, `rect` highlights and participant `box` groups. The source modal (Ctrl+E or double-click) previews edits live after a debounce and refuses source that removes a bound mark; double-click a message label to edit only that line's label, or drag a message arrow up or down to reorder its source line while keeping the target row's fragment membership. The sequence bar adds **+ Participant**, **+ Message** (click two lifelines, then type the label) and toggles **Autonumber**. Participants are marks `p:<id>` and messages `m:<n>` for arrows, pins and callouts; replay draws participants first, then each message arrow and label top to bottom, with activation bars growing in step.
- **Picture blur and pixelate foundation.** Pictures save blurred and pixelated regions (position, kind and strength), computed on the CPU once and applied to their own pixels before redactions and crop in SVG and PDF exports.
- **Picture blur and pixelate editor tools and script API.** The image toolbar offers Blur and Pixelate with Light, Medium and Strong strengths, Alt+click removes a region, dragging shows a hatched preview, and Reset clears blur and pixelate regions; `canvas.picture` takes `blur`/`pixelate` and `strength` (light, medium, strong or 0.006–0.08). Blur and pixelate hide things from a casual look only, not a redaction.
- **Picture blur and pixelate on screen and in every export.** The window, PNG, MP4/GIF, `canvas.look`, SVG and PDF draw the same processed pixels; while a processed picture is not ready, hidden regions show opaque grey boxes, never the original pixels.
- **Animated connector flow in the editor and presentations.** Flowing connectors draw moving dots, dashes, comets or pulses in the editor, presentations and replays without changing a tile; the style panel gains a FLOW group (look, direction, speed presets and slider, colour), Settings → Drawing & input gains Animate connector flow, and the command palette can toggle animation or add flow to selected connectors. Still PNG/SVG/PDF/Copy as PNG exports and `canvas.look` never draw particles.
- **Connector flow foundation.** Connectors can save and validate animated flow settings (dots, dashes, comet or pulse, speed, spacing, direction, colour, size, scenes and delay), backed by a pure particle engine for the editor and replays.
- **Connector flow script API.** `canvas.shapes` arrows and `canvas.revise` styles accept `flow`, `canvas.query` and `get_state` filter `has_flow` and report `flow`, and `crtalo.export` takes `flow: false` for MP4/GIF while still exports never draw particles.
- **Connector flow in replays and videos.** Document replays start a connector's flow when its pen reveal finishes; scene replays and presentations start it on the scene's cue with its delay and scene gating, and finished holds keep animating until the video ends. Parallel video segments keep the same absolute flow animation, and MP4/GIF export honours `flow: false` (`--replay-flow off`) through the renderer child and its segments.
- **Connector flow documentation and skill.** The feature tour has an Animated flow section, and the Crtalo skill's architecture, presentation, export/replay and function references cover looks, style panel controls, script settings, scene cues and replay timing, and why still exports never draw particles.
- **Flows in this scene and still presentations.** A selected Scenes panel row opens **Flows in this scene…** to tick which flowing connectors run on that slide (`flow.scenes`, one undo step); **Animate connector flow** now also freezes live presentations as well as the editor, while live replays and video exports keep animating.
- **Scene narration data and editing.** Each scene can carry narration text (separate from private speaker notes) and the drawing can set narration voice, rate, lead-in and tail; editable in Presentation settings and via `canvas.scenes` (`set[].narration`, aliases `voiceover`/`voice_over`; `slides.narration`).
- **Narration voice engines.** Each voice engine is local by default: a local program or an OpenAI-compatible speech server, with presets, 48 kHz mono WAV normalization, a 1 GiB least-recently-used clip cache and caption cue splitting; remote speech servers are opt-in per host and refuse narration text until allowed.
- **Voice settings and narration preview.** Settings → Voice picks the voice engine and presets, edits the program/arguments or server URL/model/key variable, runs a spoken test and asks for explicit permission before contacting a non-loopback speech host; Presentation settings fills its voice picker asynchronously from the engine and previews narration in the background through ffplay when present, otherwise naming the cached WAV.
- **Narrated video export dialog and API.** Export offers narration Off/On with burned, track and `.srt`/`.vtt` subtitle toggles, an estimated or cached duration and a warning when narration text goes to a remote speech server; exports speak scenes with progress and refuse an unallowed host, and `crtalo.export` takes `narration`, `subtitles` and `voice`, reporting `narration`, `srt_path` and `vtt_path` with `speaking 2/5` progress. `crtalo.voices` lists the configured engine, voices and remote host, and `crtalo.narration_plan` reports per-scene characters, cached or estimated seconds and starts, on both script engines.
- **Narrated video timing, audio and captions.** Scene narration stretches Draw holds and Slides on-screen times (and `seconds` is a minimum, never cutting speech), the child renders the same plan from `--replay-narration` timing, the parent pads each normalized clip at its scene arrival plus lead-in into a 48 kHz mono track, muxes AAC audio and optional `mov_text` subtitles into MP4 (GIF skips audio), burns centred lower-third caption cues while keeping scene captions clear at the top left, and writes `.srt`/`.vtt` files beside the MP4; segmented renders keep the narration flag and flow settings.
- **Shape pack script API.** `canvas.shapes` accepts `kind: 'shape'` with a pack `stencil` or raw `parts` (and icon stencils with `look: 'picture' | 'ink'`), arrows bind named `port`s with `{id, port}`, `canvas.stencils` searches installed packs read-only, `crtalo.packs()` lists packs with licence, enabled state and shape counts, and `canvas.revise` sets `ports` or swaps a shape with `stencil` while keeping its label, style, group, parent and bound ports; the skill and shape-pack guide document the API, on both script engines.
- **Narrated video documentation and skill.** The feature tour, privacy page, command-line guide and presentations/export skill references cover scene narration, spoken-video timing, audio and captions, subtitle options, voice settings and host permission, the replay flags including `--replay-narration`, and the voice and narration-plan functions.
- **Shape pack format and registry.** `crtalo pack validate|install|remove|list|build` validates, installs, lists and builds local shape packs from SVG folders; search ranks shapes across bundled and user packs.
- **Vector shape elements and named ports.** A `shape` element saves pack or hand-made path parts in a unit box (outline, stroke, ink and fill paints, labels, aspect fit) and expands through the source-element dispatcher for render, export, replay and inspect; elements can carry named ports, arrows bind to port fractions that follow resizes, and connector ends snap to nearby ports with accent dots while dragging (Alt disables port snapping and binds to the edge).
- **Bundled shape packs.** Five MIT-licensed vector packs drawn for Crtalo ship compiled in: Flowchart (28 shapes), BPMN 2.0 (60 shapes including generated event/marker combinations, tasks, gateways and data), C4 model (people, systems, containers, components and boundaries with C4 colour tokens), Network (26 line icons) and Cloud (generic, 22 shapes), each with categories, search keywords, default sizes, labels, styles and ports; sources are in `assets/packs/src/*.py` with the generator in `assets/packs/src/generate.py`, and reviewed sheets live in `tests/golden/packs/`. See [Shape packs](docs/features/shape-packs.md).
- **Pack icons in Picture and Ink looks.** Icon-pack SVGs place either as a faithful **Picture** (the SVG is embedded in the drawing and its label is a grouped text element) or as a hand-drawn **Ink** shape (closed paths become outline and stroke parts in the drawing's current hand, stroke and width, internal glyphs keep their relative stroke weights, and the icon's dominant colour becomes a translucent marker wash so the glyphs stay readable on light and dark paper). **Change look** on the selected icon, from the right-click menu or the command palette, switches it in place as one undo step while keeping its size, label, ports, bindings and group. The SVG importer that Ink uses resolves local `<symbol>`/`<use>` references (nesting up to 8, cycles refused), applies simple `<style>` class selectors, uses the average of a gradient's stop colours as a flat fill, and ignores a root `clip-path` that is the full viewBox.
- **Bundled UML shape pack.** Original Crtalo artwork for use case, structure, state and activity notation (actor, use cases, boundaries, notes, packages, components, nodes, artifacts, interfaces, ports, initial/final/state shapes, choice, junction, fork/join, history, terminate, actions, decisions, object nodes, signals and events), each with named ports, label boxes and default relationship presets; connectors started on a state default to transition, an actor to association and a note to dependency.
- **Kubernetes shape pack and shared pictogram library.** Thirty original Crtalo pictograms for Kubernetes (cluster, control plane, node, namespace frame, pod, deployment, replica set, stateful set, daemon set, job, cron job, container, init container, sidecar, HPA, service, ingress, gateway, network policy, config map, secret, service account, role and role binding, persistent volume and claim, storage class, CRD, operator and Helm chart), drawn from each service's concept as unit-box path shapes on a soft blue `$k8s` badge. Sources are `assets/packs/src/kubernetes.toml` and the shared `assets/packs/src/pictograms.svgpaths` library with `generate_platform.py`; the reviewed sheet is `tests/golden/packs/kubernetes.png`.
- **AWS shape pack and generator frame emblems.** Forty-eight original Crtalo shapes for AWS: account, region, availability zone, VPC and subnet dashed boundary frames with corner emblems, plus 43 service pictograms on a warm sand `$aws` badge covering compute (EC2, Auto Scaling, Lambda), containers (ECS, EKS, Fargate), storage (S3, EBS, EFS), databases (RDS, Aurora, DynamoDB, ElastiCache, Redshift), integration (SQS, SNS, EventBridge, Kinesis, Step Functions), networking (API Gateway, CloudFront, Route 53, ELB, ALB, NLB, Internet/NAT/Transit gateways, Direct Connect, VPN), security (IAM, Cognito, KMS, Secrets Manager, WAF, Shield), governance (CloudWatch, CloudTrail) and analytics/AI (Bedrock, SageMaker, Glue, Athena, Lake Formation). Sources are `assets/packs/src/aws.toml` and the shared `assets/packs/src/pictograms.svgpaths` library with `generate_platform.py`; the reviewed sheet is `tests/golden/packs/aws.png`.
- **Azure shape pack.** Forty original Crtalo shapes for Azure: subscription, resource group, region, VNet and subnet dashed boundary frames with corner emblems, plus 35 distinct service pictograms on a soft cyan `$azure` badge covering compute (Virtual Machines, VM Scale Sets, Functions), containers (AKS, Container Apps, Container Instances), app services (App Service, Logic Apps), storage (Blob Storage, Files, Disks), databases (SQL Database, Cosmos DB, Cache for Redis, Synapse), integration (Service Bus, Event Grid, Event Hubs, API Management), networking (Front Door, CDN, DNS, Load Balancer, Application Gateway, VPN Gateway, ExpressRoute), security (Entra ID, Key Vault, Firewall, Sentinel), management (Monitor, Log Analytics) and analytics/AI (OpenAI, Machine Learning, Data Factory). Sources are `assets/packs/src/azure.toml` and the shared `assets/packs/src/pictograms.svgpaths` glyph library with `generate_platform.py`; the reviewed sheet is `tests/golden/packs/azure.png`.
- **GCP shape pack.** Forty original Crtalo shapes for GCP: organization, project, region, zone and VPC dashed boundary frames with corner emblems, plus 35 distinct service pictograms on a soft mint `$gcp` badge covering compute (Compute Engine, Managed Instance Groups, Cloud Functions, App Engine), containers (GKE, Cloud Run), storage (Cloud Storage, Persistent Disk, Filestore), databases (Cloud SQL, Spanner, Firestore, Bigtable, Memorystore), integration (Pub/Sub, Eventarc, Workflows), networking (API Gateway, Apigee, Cloud CDN, Cloud DNS, Cloud Load Balancing, Cloud NAT, Cloud VPN, Interconnect), security (IAM, Secret Manager, KMS, Cloud Armor), management (Cloud Monitoring, Cloud Logging) and analytics/AI (BigQuery, Dataflow, Dataproc, Vertex AI). Sources are `assets/packs/src/gcp.toml` and the shared `assets/packs/src/pictograms.svgpaths` glyph library with `generate_platform.py`; the reviewed sheet is `tests/golden/packs/gcp.png`.

### Changed

- **Source elements share one registry.** Timeline and chart rendering, export, replay, inspection, query, search and marking now route through a single source-element dispatcher, so forthcoming diagram blocks and UML kinds plug into the same paths without adding branches; existing drawings look unchanged.

### Fixed

- **Narrated video export answers and camera checks.** Headless `crtalo.export` refuses scene narration with a fixed camera before checking the voice engine, synthesizing a clip or contacting a speech server, and a narrated video that had to run longer than the requested `seconds` reports it in the finished job's `notes` (`Narration needs X s; the video is X s, not Y s.`), while the voice engine remains off by default.
- **Diagram source preview overlap.** Editing a block's source in the live preview drew it under a fresh preview id with references remapped, so the provisional layout no longer leaves the old node drawing behind while the source editor is open.
- **Dashed connectors in SVG.** Connector bodies honour their dash style instead of exporting solid.
- **Vector shape zoom caching.** Shape outlines expanded into freehand children keep their wrapper zoom and origin in the ink cache key, so a shape does not stay at the first frame's scale after zoom or layout changes.

## [0.16.2] - 2026-12-18

### Highlights

- **macOS DMG size fix.** Pass an explicit `-size` with 64 MiB headroom to `hdiutil create` so the `x86_64` DMG image never runs out of space while copying `Crtalo.app`.

### Before updating

- **No manual migration is required.**

### Fixed

- **macOS `x86_64` DMG packaging.** Added explicit `-size` calculation to `hdiutil create` in `.github/workflows/release.yml`.

### Upgrade notes

- **No drawing-format or settings migration is needed.** All `0.16.0` features and fixes are included.

## [0.16.1] - 2026-12-18

### Highlights

- **Release packaging fix.** Freed the Rust build directory before creating the macOS `x86_64` DMG so the release workflow completes without running out of runner disk space.

### Before updating

- **No manual migration is required.**

### Fixed

- **macOS `x86_64` DMG packaging.** Removed `target/` after copying `crtalo` into `Crtalo.app` in `.github/workflows/release.yml` so `hdiutil create` has enough free disk space.

### Upgrade notes

- **No drawing-format or settings migration is needed.** All `0.16.0` features and fixes are included.

## [0.16.0] - 2026-12-18

### Highlights

- **Spatial containment for Tidy, Auto-layout, and the Auto-layout panel.** Shapes containing standalone text, icons, pins, or decorative lines move as one compound unit; Tidy aligns inner items inside their box; large enclosing shapes and unparented `frame`s with sub-diagrams act as structural containers; and the root picker uses contained text labels as friendly root names.
- **Interactive `frame` adoption & snug text boxes.** Creating a `frame` around existing shapes adopts them, transforming a `frame` carries its contents, dragging shapes into or out of a `frame` updates membership, and newly typed text boxes fit snugly around their content.
- **Smart clipboard paste routing & async MIME.** Offered SVG MIME types beat raster preview bitmaps, single `data:image/...` HTML images paste as pictures, SVG XML prologs and `data:image/svg+xml` URIs are decoded, and Chart DSL and JSON tables paste natively.
- **Theme-aware paste & document import.** Pasted diagrams, tables, charts, and imported documents (`.pptx`, `.pdf`, `.xlsx`, `.drawio`, `.excalidraw`, `.odp`, `.vsdx`) adapt fills, strokes, and text colours to the active theme with a WCAG contrast engine.
- **Better `draw.io`, PDF, merge, and error-banner polish.** `draw.io` imports support `UserObject` wrappers, stencils, embedded images, and edge labels; PDF vector lowering and image caching are fixed; merge Edit mode works with bound connectors; and the error banner now has a close button.

### Before updating

- **No manual migration is required.** If you use OpenCode chats with Crtalo, run `/reload` after updating if you skipped `0.15.0`.

### Added

- **Spatial containment in Tidy, Auto-layout, and the Auto-layout panel.** Shapes containing standalone text, icons, pins, or decorative lines are treated as compound units that move together, while large enclosing shapes and unparented `frame`s containing multi-box sub-diagrams act as structural containers that lay out their children inside while preserving top header text above them.
- **Containment-aware root picker.** The Auto-layout panel and root picker use contained text labels as friendly root names (`A`, `B`, `C` instead of `Box #1`) and let you click inner text on the canvas to pick its enclosing box as root.
- **Interactive `frame` adoption.** Creating a `frame` around existing shapes adopts them, and dragging shapes into or out of a `frame` updates frame membership.
- **Smart clipboard MIME & format detection.** Async clipboard MIME reads prefer offered SVG over raster previews, handle WebP/JPEG MIME types and single `data:image/...` HTML `<img>` pastes, detect SVG XML prologs and `data:image/svg+xml` data URIs without early input truncation, and import Chart DSL (`chart ...`) and JSON tables (arrays of objects or `{columns, rows}`).
- **WCAG contrast engine & theme-aware defaults.** New contrast adaptation pass (`contrast`) and theme-aware render tokens (`Theme::on`) adjust pasted and imported fills, strokes, and text inks to stay legible on both light and dark themes.
- **Dismissible error banner.** The top error banner now includes a close button.

### Changed

- **Frame & containment transforms carry contents.** Moving, dragging, nudging, aligning, distributing, or rotating a `frame` or compound container carries its adopted or spatially contained contents with it.
- **Tidy aligns contained items.** **Tidy** aligns standalone text and inner items inside their enclosing box.
- **Snug text boxes.** Newly typed text boxes fit snugly around their content.
- **Theme-native paste & document import.** Paste importers (Mermaid, SVG, Excalidraw, tables, code cards) and Smart Import document readers (`.pptx`, `.pdf`, `.xlsx`, `.drawio`, `.excalidraw`, `.odp`, `.vsdx`) adapt colours to the active canvas theme and run the contrast pass on publish.

### Fixed

- **Visual text bounds and logical box counts.** Legacy overhanging text boxes still match their enclosing shape via visual text bounds, and the Auto-layout panel counts logical boxes without double-counting inner labels.
- **`draw.io` import fidelity.** Support `UserObject` wrappers, built-in stencils, embedded images, and edge labels when importing `.drawio` diagrams.
- **PDF vector lowering & image cache thrash.** Fixed image cache thrashing during rendering, improved PDF vector lowering, and prevented fallback explosions on complex PDFs.
- **Merge review & Edit mode.** Fixed Edit mode with bound connectors, clarified merge review UI labels, and added clean-merge status notices.
- **Command palette templates navigation.** Fixed template arrow navigation, click-to-paste, and row actions in Templates mode.

### Upgrade notes

- **No drawing-format or settings migration is needed.** Existing drawings, styles, and template boards open unchanged.
- **From `0.14.0`:** If you are updating directly from `0.14.0`, also review the `0.15.0` **Before updating** and **Upgrade notes** below (run `/reload` in OpenCode chats and migrate any `<project>/.crtalo/templates/` boards).

## [0.15.0] - 2026-12-18

### Highlights

- **Context-aware Auto-layout panel and canvas root picking.** The Auto-layout panel (`Alt+Shift+L`) now enables only engines that apply to the scope, adapts Direction, Options and Spacing to the resolved engine, highlights the active Root/Centre on the canvas with a friendly name badge (`Circle #1` instead of raw internal IDs), and lets you click any shape on the canvas to make it the root. Mind map now supports `Balanced (L+R)`, `Right only` (`lr`), and `Left only` (`rl`).

- **Several drawings in one window.** Open more with **+**, switch with pills, thumbnails, **Ctrl+Tab** or **Ctrl+1–9**, and close with **Ctrl+W**.
- **Styles and global template boards.** Styles guide the AI before it draws; templates are reusable full-canvas boards for starting or pasting drawings.
- **Smart Import for PowerPoint, PDF and Excel.** Convert slides, pages and worksheets into editable scenes, tables, charts and shapes, with a rendered review before one undoable import.
- **Clean merges apply straight away.** Blank-canvas, unrelated side-by-side and conflict-free merges land in one undo step; only conflicts open the review, which no longer blocks panning or zooming.
- **Permanent offline Help > What's new.** The bundled changelog shows the installed version and date, highlights, previous releases, unreleased notes and the full changelog, with tutorials one press away.
- **Upgrade actions are up front in update previews.** Cumulative release notes lift out every `Before updating` and `Upgrade notes` action, grouped by release, above the release notes.
- **Fixes for clipping, selection and Smart Import review previews.** Text wraps or truncates inside every panel and dialog, selection boxes drag where expected, and converted previews render with the real canvas renderer.

### Before updating

- **Run `/reload` in OpenCode chats** so agents see the new style, template and Smart Import functions and the updated skill text.
- **Migrate project-shared templates by hand.** Templates in `<project>/.crtalo/templates/` are no longer listed and are not moved or deleted; open each drawing and save its artwork into a new template board, or copy it into `<data dir>/templates/<slug>/` with its images embedded; details are in **Upgrade notes** below.
- **Keep your styles and templates.** An update never writes to `<data dir>/styles` or `<data dir>/templates`; legacy flat `<data dir>/templates/<slug>.rune-canvas.json` files still load.
- **Nothing is migrated for Smart Import.** Its MCP document functions need the service started with `--import-root <folder>`; AI redraw is optional and needs an agent configured in Settings.
- **Clean merges apply immediately**, so a conflict-free merge is already in the drawing as one undo step. Scripts that inspect a pending merge after `canvas.merge.begin` should pass `auto_apply: false` or check its `pending` field.

### Added

#### Drawings, files and onboarding

- **Several drawings in one window.** Open another with **+**, switch with the drawing pills or **Ctrl+Tab** (**Ctrl+Shift+Tab** goes back), or jump to the first nine with **Ctrl+1** through **Ctrl+9**. The **Open images** sidebar beside **File** lists every drawing with cached previews; only the active canvas renders, and each drawing keeps its own view and undo history.
- **Close a drawing with Ctrl+W.** A dot marks unsaved changes, and closing prompts **Save**, **Discard** or **Cancel**.
- **Onboarding follows the new workflow.** The welcome tour and **Open & save files** tutorial introduce switching drawings by number, pill, thumbnail and keyboard; **Guide me** highlights the live controls, and the README, feature guide, getting-started guide and keyboard reference document the workflow.
- **New tutorial cards.** **Make your own style** in AI & regions, and **Import a presentation or workbook** in Paste & import, with authored demos of a style board and slides and workbooks becoming drawing content.

#### Styles

- **Styles are written guides the AI reads before it draws:** line, brush, colour, light, diagram colours, words and composition. Crtalo ships **Default**, and you can make your own from a style board: a drawing with examples, numbered pin notes and sticky notes. **Save & compile** writes `style.md` with a rules pass and, when the service runs and an AI agent is configured, an AI pass. Styles are guidance only and are not saved on drawings. See [Styles](docs/features/styles.md).
- **Styles mode in the command palette** is the fourth mode after Templates: **New style…**, Enter to ask with a style, **Alt+E** to edit its board, **Alt+D** to duplicate it and **Alt+Delete** to delete a person's style.
- **Style picker in Ask AI.** The prompt lists Default and your styles, names the chosen style in the prompt, and the agent reads it before drawing.
- **Default style.** Pick the style Ask AI and agents read when no style is named with **Alt+S** in Styles mode, the palette's **Set default style**, or `crtalo.styles.set_default({slug})`. `crtalo.style()` with no argument reads it, and `crtalo.styles.list` names it. The choice is kept in the styles folder's `settings.json`; Default is built in until you choose another.
- **Styles over MCP and in scripts.** `crtalo.styles.list`, `crtalo.style` (also in drawing runs), `crtalo.styles.compile` and `crtalo.open({style})` (whose answer names the style and the call that reads it). `crtalo.styles.create({name, from})` makes a style and opens its board as a drawing; `crtalo.styles.open({slug})` reopens a person's board. A board's exports go to its `export` folder, and the crtalo skill's `styles.md` walks an agent through draw, export, approval and compile.

#### Templates

- **Template boards replace starter templates.** Reusable full-canvas templates are stored globally in `<data dir>/templates/<slug>/` (`CRTALO_TEMPLATE_DIR` overrides), matching Styles. Choose **New template…** in the command palette's **Templates** mode to create a clean template board tab with a bottom **Template board** bar and **Save template** (or **Ctrl+S**; no compile step). In Templates mode, **Enter** starts a fresh untitled drawing from the template, **Alt+I** pastes fresh copies into the active drawing at the pointer, **Alt+E** opens the template board to edit, **Alt+D** duplicates it, and **Alt+Delete** (twice) deletes it. See [Templates](docs/features/templates.md).
- **Templates over MCP and in scripts.** `crtalo.templates.list`, `create`, `open` and `delete` manage template boards; `crtalo.open({ template })` starts a new drawing from a template, and `canvas.place({ template })` pastes a template onto a canvas. The crtalo skill's `templates.md` covers the workflow.
- **Template edits and saves stay in sync.** Normal **Ctrl+S** on a template board updates `meta.json` and the palette list as well as **Save template** does.

#### Smart Import and paste

- **Open PowerPoint, PDF and Excel as editable content.** Use **File → Import document…**, paste a document file or drop one. Probe lists slides, pages or worksheets; select a range or individual units (hidden units stay opt-in), convert natively, review the result, then **Import** adds everything in one undoable edit.
- **What converts.** PPTX slides and PDF pages become explicit scenes with editable text, shapes, tables, charts and embedded images; PDF handles rotation, crop boxes and mixed sizes with preserved regions; XLSX becomes named sections with editable tables, headings, cached-data charts and pictures.
- **No Office install, macros, formula evaluation or network is used.** Limits: 64 MiB a source; images 32 MiB / 8,192 px / 48 MP and 256 MiB embedded; 10,000 elements; legacy, encrypted and macro files are refused. Optional local `pdftoppm` improves preserved PDF regions.
- **Optional per-unit AI redraw** runs in isolation with the configured agent and falls back to the automatic result. **Edit → Paste as…** (right-click menu and command palette) offers only the readings the clipboard really offers — Table, Picture, Text and Code — enabling each only when present and listing unavailable ones with the reason.
- **Pasting a copied table from Office or a web page** reads the table from its own HTML even when plain text and a picture travel with it, so it lands once as a table. One table of up to 2,000 cells is accepted; larger or multi-table selections are refused with the reason. Pasting prose longer than 20,000 characters says it was cut; structured text such as a table is not cut at that limit.
- **Paste routing classifies every form before reading any.** A picture, picture file or document is no longer replaced by this window's last copy; only a genuinely empty clipboard uses that copy. Pasting or dropping `.pptx`, `.pdf` or `.xlsx` opens Smart Import (or reports why it cannot import) instead of pasting a preview picture or unreadable code card; unsupported document extensions are refused with a diagnostic.
- **Secondary readers** cover `.drawio`, `.vsdx`, `.docx`, `.odp`, `.ods`, `.excalidraw`, `.html`/`.htm`, `.json`, `.ipynb` and Marp Markdown through the shared backend/MCP and pasted document extensions where recognized. MCP agents get `crtalo.documents.inspect/status/prepare/discard` and `canvas.documents` against the service's `--import-root`. See [Smart Import](docs/features/smart-import.md).

#### Merging

- **Clean merges auto-apply.** Blank-canvas, unrelated side-by-side and zero-conflict merges now apply immediately in one undo step with a status line (for example "Merged Ana's copy cleanly · 3 changes" or "Placed … beside drawing"); only merges that need decisions open the review. `canvas.merge.begin` auto-applies clean, blank and unrelated merges by default; pass `auto_apply: false` to keep a pending merge, and a pending merge that is clean is adopted when opened.
- **Non-blocking conflict review.** The canvas stays live for panning and zooming while choosing or reviewing; the Choosing panel offers **Manual merge**, **AI merge** on demand, **Place side-by-side** and **Cancel**. Review opens on the **Conflicts** filter when conflicts exist, with All, Conflicts, Theirs and Ours filters.
- **Clearer review previews.** Hovering **Ours**, **Theirs** or **Both** previews that choice on the canvas before clicking, unresolved conflicts show a translucent ghost of Theirs, and clean changes expand to inline Ours/Theirs previews with **Keep ours** / **Take theirs**. Metadata and library conflicts show readable Ours/Theirs rows. **AI merge** runs only when chosen (per box or **AI merge all conflicts**) and requires a configured agent.

#### Auto-layout

- **Context-aware Auto-layout panel and canvas root picking.** Unconnected shapes keep `Auto`, `Grid`, `Line` and `Radial` active while muting arrow/lane/table-only engines with the reason; `Graph` is merged into `Flow`; `Direction` appears only for engines that use it (including `Balanced (L+R)` / `Right only` / `Left only` for Mind map); `Radial` uses a single `Ring spacing` control; connector rerouting controls appear only when bound connectors exist; and rooted layouts highlight their active Root/Centre directly on the canvas with a friendly badge and click-to-pick interaction. Includes a new **Auto-layout diagrams** tutorial replay (`demo/auto-layout-tour.mp4`).

#### Help and onboarding

- **Permanent offline Help > What's new.** Help opens on **Shortcuts** and has a **What's new** tab backed by the bundled `CHANGELOG.md`; it makes no network request. It shows the installed version and release date with highlights derived from the release (or its `Highlights` section), previous releases to browse, an Unreleased section clearly marked **Unreleased · in development (not yet released)** with no date, and the full changelog in a readable scrolling view. The footer keeps **Tutorial library**, **Guided tour**, **AI & chat setup** and **Close** visible on both tabs.
- **Update previews surface upgrade actions.** Before installing an update, `Before updating` (or `Upgrade notes`) actions are lifted out of the notes into a prominent panel above the release notes, grouped by release and labelled with how many actions and skipped releases they cover. Long cumulative notes scroll separately, so restart, reload and migration steps are visible first. The post-update What's new page shows the same actions too.
- **What's new in the command palette.** **What's new** opens Help straight on the What's new tab.

#### Script loop, progress and inspection

- **Service-level effects are never hidden.** A service-level run answers `effects`: every outside-effect call (open, export, workspace begin, …) that succeeded with its returned value. If the program fails after one, the answer says `rolled_back: false` and a `say` tells the agent to reuse those results (drawing ids, paths) instead of repeating them.
- **`on_error: "pause"` waits on uncaught errors.** In drawing, workspace and background runs on both engines, an uncaught error turns into a waiting run (`status: "waiting"`, `kind: "error"`, `error`, `failed_call`, location, a picture) with nothing saved. `script {resume: run, answer: {retry: true}}` re-runs the failed statement, and `{skip: true}` continues past it with undefined; ttl, cancel and rebase rules match `crtalo.ask`.
- **Background job progress.** `crtalo.progress({note, look})` records `{step, note, at, revision, look}` on a background job and, with `look: true`, saves a PNG snapshot; `crtalo.wait` and `crtalo.job` return it as an image content item. Foreground runs answer ok as a no-op.
- **Paused background waits carry their pictures.** `crtalo.wait` (and the wait tool) on a job paused at `crtalo.ask` returns the question, options and crop pictures, like a direct waiting answer.
- **`crtalo.help()` works in service-level runs**, alongside `canvas.help()` in drawing runs.
- **New inspection checks.** `timeline_label_overlap`, `arrow_label_overlap`, `opposite_arrows`, `duplicate_arrows` and `callout_covers_label` report timeline label collisions, connector labels colliding with boxes, opposite arrows drawn on top of each other, and callout boxes/arrows over chart or timeline labels, in both `inspect` and `finish`.
- **Skill work loop.** `SKILL.md` and `scripting.md` add a work loop and worked example for tiny service-level opens, one stage per drawing run, reflecting with `crtalo.ask({crops})`, background progress, workspace pivots, `on_error: "pause"`, clean inspect before finish, and treating `crtalo.style()` as an object.

### Changed

- New, Open and recent drawings now leave the previous drawing open in the same window.
- **The crtalo skill's art rules moved into the built-in Default style.** Line sizes, brush choice, colour, light, diagram palette and spacing, type hierarchy and composition now live in the style. The skill files keep the tool mechanics. Agents read the style with `crtalo.style()`, the default style the person chose, or the style the person names, before they draw.
- **Templates moved to global template boards** in `<data dir>/templates/<slug>/` (`board.rune-canvas.json` and `meta.json`), matching Styles.

### Fixed

- **A background job's final save refused by a lease keeps its work.** A locked workspace can no longer begin while a background script job runs (it is refused naming the job, with wait/cancel steps); if a lease still refuses the job's save, the job's draft is kept in an unlocked workspace and its result names the workspace to commit or discard.
- **Writes during a background job get the right message on the TypeScript engine**, naming the job instead of a stale revision; a read-only run that fails answers `rolled_back: true`/`saved: false` instead of `kept: true`.
- **Cancelled jobs report `status: "cancelled"`**, keeping `kept`/`rolled_back` in the result.
- **Ask crops and error-pause pictures count as a look**, and workspace records keep the look counters across a pause so a resumed run gets no stale `no_look` warning.
- **ReferenceError hints and clear missing-folder errors.** A service-level program naming `tools`, `script` or `canvas` gets a hint to pass `id`/`revision` as tool arguments and use `canvas.*` only in a drawing run; `crtalo.open` with a missing folder says to create it first (`mkdir -p`) instead of a generic refusal.
- **Style board Save & compile follows the background AI pass.** After the initial rules response the bar shows `Compiled (rules) · AI pass running…`, then `Compiled (AI)` or the AI pass error; results for a board you switched away from are ignored. The bar discloses that Save & compile sends the board to the AI agent and adds **Rules only** for a local rules-only compile that sends nothing.
- **Command palette mode keys work while its search field has focus.** Find keeps Tab / Shift+Tab for its Find and Replace fields; from Commands, Shift+Tab reliably opens Styles and a second press Templates. The palette hints, shortcut reference, templates and styles docs match.
- **Text no longer clips or overflows across menus, dialogs and panels.** Wrapped notes, labels, errors and long paths or tokens fit inside their cards; single-line inputs scroll horizontally; long labels truncate with an ellipsis before a keycap is cut. This covers Files, Export, command palette, chart, table, timeline, stamp, presentation, live connections, doc import, quick start, recovery, setup, lease, inline text, AI, automation and Help surfaces.
- **Selection box moves and rotated freehand outlines.** Dragging inside a selected element's box moves the selection even where a freehand stroke has no ink under the pointer (clicking outside still clears the selection); selection handles hit-test the rotated box. A rotated freehand selection outline now matches its rotated handle box, while connector and bound-pin outlines keep their bounds.
- **Smart Import review preview renders with the real canvas renderer.** The converted result is drawn with the app's renderer (paper, theme, hand profile and staged images) inside a clipped, paper-filled viewport at the current zoom, and stays inside the review card when zoomed. When no independent original rendering is available, the full centre width goes to the converted preview with a compact **Original not rendered in this build** note rather than a blank pane.
- **Smart Import scene origins and labels.** PDF, XLSX and extension-unit scenes anchor at the top-left origin `(0, 0)` with the right extent, and unit names avoid repeating their base label (for example "Slide 3 · Slide 3"). Issue details and notes wrap inside their sidebars.

#### AI, skills and agent workflow

- **Function reference by called name.** `tools.md` is now `function-reference.md`, and its sections are headed by the names programs call (`canvas.draw`, `crtalo.open`, `crtalo.workspace.commit`) instead of internal tool names. Section lookup accepts each function named in a heading, including both `canvas.stamps` and `crtalo.stamps`. The old filename and MCP resource URI still resolve for existing skill readers.
- **Large skill files page.** `crtalo.skill` returns at most 24 KiB a call. An oversized file (`functions.md`, `function-reference.md`, `scripting.md`) comes in parts with `next_offset`; repeat with `{file, offset: next_offset}` until it is null. `{file, section}` returns one heading's section, paged the same way. The skill's `SKILL.md`, `scripting.md` and `functions.md` describe this.
- **Scoped reads and the style sheet.** The generated `functions.md` now documents the paging arguments, the scoped reads (`crtalo.skill`, `crtalo.style`, `crtalo.styles.list`, `crtalo.templates.list`) and the script function arguments accurately, and the default style is read as look data.
- **Ask AI refuses stale styles.** A style that has not been compiled, or whose source changed since its last compile, is refused with the reason instead of being sent to the agent; follow-up prompts keep the style the job started with.
- **Editor prompt and profile.** The editor agent's prompt is shorter and names the real path for scoped refusals; the schema says the editor may generate a picture when asked; headless discovery hints are updated to match.
- **Agent workflow docs** (`docs/agents.md`, `docs/features/scoped.md`, the crtalo skill's workflow references) are reconciled with the source.

### Removed

- Removed the 8 built-in starter templates (`flowchart`, `swimlanes`, `erd`, `kanban`, `roadmap`, `meeting`, `wireframe`, `storyboard`), **Save selection as template**, and project-shared templates (`.crtalo/templates/`).

### Upgrade notes

- **OpenCode chats: run `/reload`** so agents see the new style, template and Smart Import functions and the updated skill text.
- **Project-shared templates in `<project>/.crtalo/templates/` are no longer discovered.** They are left in place and not moved automatically. To migrate one, open its `.rune-canvas.json` as a drawing and copy its artwork into a template board created with **New template…** (which embeds pictures and resolves old links), or copy the file to `<data dir>/templates/<slug>/board.rune-canvas.json` with a `meta.json` naming it; the old sibling `<slug>.assets` folder is not read for folder boards, so embed images first. `<data dir>/templates/<slug>/` is the global template folder (`~/.local/share/crtalo/templates` on Linux).
- **Your styles live in `<data dir>/styles`** (`~/.local/share/crtalo/styles` on Linux). An update does not write to that folder, so they are kept.
- **Your templates live in `<data dir>/templates`** (`~/.local/share/crtalo/templates` on Linux). An update does not write to that folder, so they are preserved, and legacy flat `<slug>.rune-canvas.json` templates (with optional `<slug>.assets/` picture folders) still load. The `builtin` field has been removed from `crtalo.templates.list()`, and the 8 built-in starter ids are gone.
- **Smart Import adds no drawing-format or settings migration.** Its MCP document functions (`crtalo.documents.*`, `canvas.documents`) need the service started with `--import-root <folder>`; without it they return `import_disabled`. AI redraw is optional and needs an agent configured in Settings.
- **Merging needs no migration.** Drawings and lineage are unchanged; clean merges now apply as one undo step instead of leaving a pending review, and only conflicted merges open the review. The selection, clipping, import-preview and Help changes need no action.

## [0.14.0] - 2026-12-16

### Added

- **Persistent Live Share links.** A persistent link lets guests join a drawing whenever the Crtalo service runs, with no window open. `crtalo share create|list|link|pause|resume|renew|rotate|revoke|stop-all` manages them (through the running service when it is up, so live connections end at once). Links expire unless renewed (1, 7 or 30 days; 30 by default). The service keeps one endpoint for all active links and holds each linked drawing only while someone is connected. Window sharing (quick links) is unchanged. See `docs/cli.md` and `docs/next/persistent-share-links.md`.
- **Live Share: Share offers a choice of link.** Share now asks for a **Quick link** (this window, as before) or a **Persistent link…** (name, Can edit or View only, 1, 7 or 30 days, guest limit). **File → Live connections…** lists the quick session and every persistent link with its state, people, join log and expiry, and has Pause, Rotate, Revoke, Renew, **Stop all** and an **Allow persistent links** switch. A link expiring within three days shows **Renew** on the Share button. A guest whose persistent link is paused stays read-only and becomes editable when the link resumes. A window that opens a linked drawing joins the service's room as its owner, so the service is the one writer of the file; without the service it edits locally and hands over when the service starts.
- **Merging drawings: `crtalo merge OURS THEIRS...`.** Merges another drawing into one. When the two share lineage, changes to different parts of an element combine and only the same part asks for a choice. Unrelated drawings are placed beside ours as one framed group, and drawings that match by content merge two-way. `--take ours` or `--take theirs` resolves every conflict, `--separate` forces the placement, `--base FILE` gives the base, `--out FILE` writes the result and `--json` prints the summary. Exit codes: 0 merged, 1 conflicts left (nothing written), 2 error. The merge window and the `canvas.merge` script functions below use the same engine; see `docs/cli.md`.
- **Merge drawings in the window.** **File → Merge drawing…** (and "Merge drawing" in the Command Palette) merges another drawing into the open one: an analysis line, then a review on the canvas with added, changed and deleted marks, a numbered box per conflict (Ours, Theirs, Both, Edit, Compare), a Merge panel, and **Apply merge** as one undo step. **File → Compare with…** is the same review, read-only. Dropping a drawing on the canvas asks Open or Merge. `crtalo --file OURS --merge THEIRS` opens straight into the review. Save as and Save local copy record where the copy came from, and new drawings get their id on first save. The box bar has Ours, Theirs, Both, AI merge (an AI job whose result is the box's AI choice), Edit (the box's elements on the canvas) and Compare (the three versions drawn beside the box). See [Merge drawings](docs/features/merge.md).
- **Merging several drawings.** `crtalo merge OURS THEIRS...` merges each drawing in turn, and **File → Merge drawing…** takes several drawings (**Add to merge**, then **Merge**) and reviews them one after another, shown as "2 of 3". **Cancel** stops the rest. Exit 1 names the files not merged.
- **Merge functions in scripts.** `canvas.merge.begin`, `look`, `resolve`, `status`, `apply` and `abort` merge another drawing (a file in the import folder, or a drawing by id) into the one a run edits, on both script engines. A pending merge is kept with the drawing across runs; `apply` commits it as one revision and records it in lineage. `crtalo.merge.analyze({ours, theirs})` reports what a merge would be without starting one. The worked section is in the crtalo skill's scripting guide.
- **Lineage data in drawings.** `meta.lineage` (drawing id, fork record, base state, merge history) is part of the file format and is read and kept. Older files and older builds are unaffected. Copies made by Save as, Save local copy and `crtalo.import_copy` record a fork with an embedded base snapshot, and a drawing gets its id on first save, so copies made from 0.14.0 on can merge back three-way.
- **Merging inside live sessions.** A merge review in a Live Share room holds its area for everyone: the others see a dashed frame "Merging <their title>", their edits inside it are refused until the merge is applied or cancelled, and Apply sends the result as one change. A merge cannot start in a view-only or ended window, and it waits behind a running AI job or frame ("Waiting for …"). See [Live Share](docs/features/live-share.md#merging-into-a-shared-drawing).
- **Live connections: Merge a copy….** Each link row opens its drawing and then asks which copy to merge into it.
- **Reconnect review.** A guest whose connection returns after the room changed an element its unconfirmed edits also change gets the merge review "Your changes while reconnecting" instead of resending blindly. Edits that do not overlap are still sent again.
- **Service port for sandboxes: `CRTALO_SERVICE_PORT`.** The port of the Crtalo service for `crtalo share`, `crtalo mcp`, `crtalo selftest` and the Share window. It comes after `--port` and before the installed service's port; an invalid value is refused with a message. See `docs/cli.md`.

### Changed

- **Save local copy records the room's state.** A copy saved from a live window is a fork whose base is the room's last confirmed drawing, not the window's unconfirmed edits, so merging it back is three-way.
- **Merge records name their source.** Each merge in a drawing's history records the other drawing's id (`from`, absent when it had none) and its title (`label`). A three-way merge drops the drawing's embedded base (`base_doc`), so a copy that has been merged back records a fresh base the next time it is copied.
- **`crtalo.import_copy` makes a fork.** The copy records the file it was read from (`how: import-copy`) with that file's content as its base, so it can merge back three-way. The copy keeps no path to the original.
- **Live Share: a guest's window is read-only once its session ends.** When the host stops sharing or removes the guest, the window keeps its last synced drawing and refuses edits until a local copy is saved ("Session ended · Save a local copy to keep editing"). **Save local copy…** writes a separate file; while the session is live Crtalo asks whether to open that copy or stay in the session.
- **`--snap`, `--tree`, `--video` and `--script` honour `--join`.** A headless run with a Live Share link (quick or persistent) waits up to 30 s for the room to connect or refuse before its events run; a refusal or a timeout is the picture's error.
- **`canvas.merge.look` captions each panel**: **Before** (or **No shared history** when nothing is shared), **Ours**, **Theirs**, drawn into the picture.
- **Panning, zooming and dragging a large drawing costs less per frame.** The tiles and the spatial cache are keyed by the committed document (the store's identity plus revision), so a selection change, a resize or a zoom settle reuses the snapshot instead of re-fingerprinting every point of a 10k-element drawing, and a pan settle mounts only the tiles entering the window. Under measured navigation pressure a zoom stretches the cached tiles a little further and rests a little longer before its crisp rebuild, while light scenes keep the established ratios; a pan drafts on the coarse overview tiles only on the established static triggers (zoomed in on a big drawing, or a window covering very many crisp tiles), so panning a dense low-zoom view stays crisp. Tiles past the leading edge are prepared ahead, empty tiles are remembered, and move, resize, rotate, connector-endpoint and new-shape drags freeze the tiles on their drag-start document and redraw only the affected elements, so no frame rebuilds the background. Prepared ink shapes are a bounded LRU cache with a budgeted idle pre-warm, and the layers panel rows and the minimap bounds are reused across unchanged commits. Once a gesture settles the rendered result is the same as before. See the interaction section in docs/features/perf.md.
- **Live Share presence rides the camera.** A peer's cursor and selection now follow your own pan, zoom and rigid drags on the live camera transform (constant screen size, no view commit per cursor move), so your gestures are no longer paused by remote presence; a remote AI job's claim frame still blocks live motion as before. Presence sending is throttled with the latest sample held and sent trailing, duplicates are dropped at the host instead of broadcast, moving the pointer out of the window clears your cursor, and a guest's missing pictures are retried with a bounded backoff instead of a filesystem scan on every poll and a refetch on every frame. No protocol change: older builds still join a quick link.

### Fixed

- **Persistent links written while the service runs come online.** A link created or resumed while the window or `crtalo share` could not reach the service (they then write the record directly) stayed unreachable until the service restarted. The service now reads the records again every 15 seconds.
- **Merge drawing… refuses the open drawing.** Choosing the drawing you are merging into is refused with a message, and the dialog is headed MERGE or COMPARE instead of OPEN.
- **Live Share: a guest no longer misses "Host stopped sharing" on a busy computer.** The host stopped reading from a guest as soon as it sent the notice, so the guest's next cursor or heartbeat write failed and, half the time, it took that for a lost connection and kept retrying an editable session. The host now keeps the connection read until the guest has the notice (Stop sharing waits for it in the background, up to 6 s; a quit still waits at most 2 s), and a guest whose write fails reads any notice already queued before it reconnects.
- **Merge hashes are stable across save and load.** An element that is read back from a file drops the retired plan default fill, so an unchanged element used to hash differently in memory and on disk and merged back as a change or conflict. Lineage now hashes elements in their loaded form, so a copy saved and merged back with no edits applies nothing.
- **A reference to a deleted table, component or style is a conflict.** When the other side deleted a table a chart reads, the merge asks instead of keeping a link to nothing; taking that side keeps the chart with the table's last rows, as deleting a table does. A component or named style that one side removed while the other side's elements still use it is a library conflict, kept by default; taking the removal detaches those elements, keeping their look.
- **Share popover in a persistent room lists people only.** The service's own room peer is no longer a participant, and "Live · N" and PARTICIPANTS count people. The owner's row reads "<name> — Owner · You" and never offers Kick. Quick rooms are unchanged.
- **The Crtalo service stops gracefully for persistent links, and a resent edit lands once.** Stopping the service (SIGTERM included) saves each room, releases its drawing lease and closes the endpoint without ending the session, so guests keep retrying their link instead of being dropped. An edit resent after a reconnect is answered with its existing commit and applied once, not twice.
- **Merge: "deleted by them" sits above the ghost's top-left corner**, outside the box, so it never covers content. Other change tags are unchanged.

### Security

- **A persistent link is a long-lived credential.** Anyone with the link can join while it is active — as an editor unless the link is View only — until it expires or is paused, revoked or rotated. Records are kept owner-only in `share/links/` under the Crtalo data folder, and a record that is a symlink or readable by other users is ignored and reported. Links are created only by a person, in the window or with `crtalo share`: no script function creates, resumes, rotates or widens a link. While any link is active the service keeps its outbound connection to n0's relay servers and publishes its endpoint record through n0's DNS service, as for a quick link; see [Privacy and security](docs/privacy.md).

### Upgrade notes

- **Update every computer in a Live Share room to 0.14.0, and restart Crtalo there.** A persistent link (ticket version 2) needs Crtalo 0.14.0 on the guest's computer; older builds refuse it. The quick-link protocol is unchanged, so a 0.13.x guest can still join a quick link, but merging inside a room, the reconnect review and the fixes above need 0.14.0 on both sides. Restart Crtalo after updating and share the drawing again.
- **Restart the Crtalo service after updating.** Only the 0.14.0 service serves persistent links, and a service left running keeps serving the old build until it is restarted (it starts again at sign-in). No port has to be opened: the service connects out to n0's relay and DNS services, as quick links do.
- **Persistent links are new; nothing is carried over.** No link exists until you create one (Share → Persistent link…, or `crtalo share create`), and links expire unless renewed (1, 7 or 30 days) — there is no never-expiring link. `settings.json` gains `persistent_links`, allowed by default; a settings file from 0.13.x loads with it on and nothing else changes. Turn links off with **Allow persistent links** in File → Live connections. Quick links from 0.13.x keep working for the session that made them.
- **Drawings need no conversion, but copies now carry lineage.** `meta.lineage` is optional and older files open as before. From 0.14.0, a drawing gets its id on first save, and a copy (Save as, Save local copy, `crtalo.import_copy`) embeds a snapshot of the state it was copied from, so copies can be larger than before and can merge back three-way. A file with no drawing id still merges as an unrelated or matched drawing, and a copy of such a file cannot merge back three-way into it. An older build ignores the lineage fields, but if it saves a drawing that carries them it drops them — keep computers that exchange copies for merging on 0.14.0.
- **Panning may look softer mid-gesture on very large drawings, and nothing else changes.** On the static pan-draft triggers a pan shows the coarse overview tiles until it settles, then rebuilds crisp; under pressure a zoom may stretch cached tiles a little longer. Dense low-zoom panning stays crisp. No setting to change.
- **A guest window is read-only once its session ends** (see Changed): save a local copy to keep editing. Nothing is migrated.
- Nothing else to do: no settings or drawings need converting beyond the above, and the MCP tool list is still `script` alone, so chats do not need a reload to reach the new merge functions.

## [0.13.1] - 2026-12-15

### Added

- **Live Share in the guided tour and the tutorial library.** The tour has a "Share live" step that points at the **Share** button, and the library (F1) has a "Share a drawing live" card in a new **Share & collaborate** category: how to host, send the link, join under **Open → External**, and choose **Can edit** or **View only**.

### Fixed

- **Live Share: a guest's edits reach the host while cursors move.** The host and the guest each read the other's messages in a loop that also sent messages, and every send could cut a half-read message short. A large edit, such as a long pen stroke over a relayed link, was cut whenever a cursor moved, the link reset, and the host never got the edit while the guest still showed it. Each connection now reads on a task of its own. After a reconnect the guest sends again every edit the host has not confirmed, and a connection that ends late no longer removes the guest's newer connection on the host.

### Upgrade notes

- Live Share: update every computer in a room to 0.13.1. A guest on 0.13.0 still joins a 0.13.1 host (the protocol is unchanged), but its edits can still be lost on the way, because the reading fix is on both sides. Restart Crtalo after updating and share the drawing again.
- Nothing else to do: no settings or drawings change.

## [0.13.0] - 2026-12-15

### Added

- **Live Share: host a drawing and let others join it directly, with a link.** **File → Share live…**, the **Share** button, or "Share drawing live" in the Command Palette starts a room in your open window and copies a `crtalo://join/…` link. Guests paste it under **Open → External** (or start Crtalo with `--join`) and see the drawing with each other's cursors and selections. The drawing file stays on the host's disk. In the Share popover the host chooses **Can edit** or **View only** for everyone, sees who is connected and whether each link is **Direct P2P** or **Relayed (E2EE)**, can **Kick** a participant, and stops sharing when done. An AI job run in the room takes a claim on its area for everyone and shows its live preview. Live Share works in open windows only, not in the headless service. See [Live Share](docs/features/live-share.md).
- **Stylus pressure and tilt change pen strokes.** A verified tablet pen's pressure varies the width of pen and highlighter strokes while it draws and after they commit, and tilt widens a Pencil stroke. A firmer press makes a Pencil stroke darker, in the canvas, in SVG, PNG, PDF and in replays. Settings → Drawing & input has a **Pen pressure** switch (on by default, `pen_pressure` in `settings.json`); off keeps the tool's uniform width. A press on the toolbar, a panel, a modal or a Select tool stays with the pointer, as before.
- **Stroke smoothing On or Off.** Freehand pen strokes are path-smoothed by default, as before. The **Stroke smoothing** switch in Settings → Drawing & input and in the Pen brush flyout sets the default for new strokes (`stroke_smoothing`). The style panel's SMOOTHING row changes the selected freehand strokes in one undo step. Off keeps the recorded points and sharp corners; a stroke drawn with smoothing on is saved without a new field, and one drawn with it off says `"smooth": false`.
- **Hold to shape: a shortcut, Shift and Alt, and a live preview.** `Alt+Shift+G` and the Command Palette's "Toggle hold to shape" switch the setting, which the Pen brush flyout also shows. While a stroke is held still for 420 ms, a dimmed ghost of the recognised line, rectangle or ellipse shows before release. Holding **Shift** at release converts a recognised shape at once, even when the setting is off. Holding **Alt** at release keeps the stroke freehand.
- **Command Palette: "Toggle pen pressure" and "Toggle stroke smoothing".**
- **Workspaces: an uncommitted slice of a drawing, built over many scripts and committed once.** `crtalo.workspace.begin({id, region | scene | elements | region: "whole", ttl_minutes, lock})` opens a copy of part of a headless drawing and answers its id, `base_revision`, `region` and `expires_at`. A `script {id, workspace, code}` call edits that copy (no `revision` needed); the drawing file does not change until `crtalo.workspace.commit(ws)`, which applies every change as one revision, rebased over what others changed meanwhile, and refuses (naming what failed, and leaving the workspace open) when the drawing changed what the workspace changed or something inside its area, or when the saved checklist fails (`accept: ["spec_failed"]` keeps a failing one on purpose). `crtalo.workspace.discard`, `list` and `status` complete the set. A locked workspace holds its area as a lease: an overlapping begin is refused at once, naming the holder; a direct drawing edit into the area is refused, naming the workspace; a shared definition (master, token, named style) needs the whole drawing. Leases show under `get_state` as `other_claims`, and in an open window (see the next entry). A workspace has its own library, memory and script session, which end with it; its TTL (default 30 minutes, at most 24 hours) renews on every call, and at most eight may be open per drawing. `script {id, workspace, code, background: true}` runs a job that holds only its workspace, polled with `crtalo.workspace.status`, stopped by `script {cancel: ws}` or `crtalo.jobs.cancel(ws)`, and listed by `crtalo.jobs.list` until the workspace ends. A saved recipe runs on a workspace with `script {id, workspace, recipe, params}` or `crtalo.recipes.run({id, workspace, ...})`. Workspaces live in a folder beside the drawing, so a service restart keeps them. A drawing open in a plain window can begin one, and its runs work while the window is open; its commit waits until the window closes, because the window owns the file. A drawing open for live chats still cannot begin one. The guide's "Workspaces" section has the workflow as JavaScript; its blocks are replayed by a test.
- **Scripts reach the service through `crtalo.<name>` functions.** `crtalo.open`, `crtalo.list`, `crtalo.import_copy`, `crtalo.create_drawing`, `crtalo.job`, `crtalo.wait`, `crtalo.export`, `crtalo.open_in_editor`, `crtalo.preview.apply`, `crtalo.preview.discard`, `crtalo.stamps`, `crtalo.stamp_add` and `crtalo.skill` take the arguments of the tool they name and answer its value. A script with no drawing `id` is a service-level run: it has `crtalo` and `layout` only, no drawing transaction and no revision, and its answer is the program's value, logs and engine_info. A drawing run refuses the functions with an outside effect (open, export, import, create, open in the app, preview apply or discard, stamp, workspace begin, commit or discard, background job start or cancel, recipe save, delete or run) with the reason, because a rollback could not undo them; the read-only ones work in both kinds of run.
- **`canvas.finish`, `canvas.set_mode` and `canvas.generate_image` are script functions.** `finish` checks a drawing and is the last call of an editor or live run; `set_mode` and `generate_image` are the editor agent's, as its direct tools were.
- **Scripts can check and correct their own drawing.** Inside one `script` run, `canvas.savepoint()` and `canvas.restore(sp)` try a layout and undo it, `canvas.diff(sp)` says what changed since, and `canvas.applyFixes(findings, {codes})` applies the fix each inspect finding carries. `canvas.score({weights})` reduces the findings to one number (lower is better), so a bounded loop can tell it is improving. `canvas.expect({checks})` runs declarative checks (ids exist, a bound arrow, no finding with given codes, inside a region, colours used, a label containing words). `canvas.spec.set` saves a checklist with the drawing, and `finish` refuses while it fails, naming `spec_failed` (it can be accepted by name). `canvas.graph()`, `canvas.texts()` and `canvas.pixels({crop})` read the structure, the labels and a render's statistics without returning a picture. `canvas.validate(tool, args)` dry-runs one call and changes nothing (`finish` and `generate_image` have no dry run); `canvas.help()` lists the functions, the `crtalo.*` services included, and `canvas.help(name)` gives a function's arguments and an example. A program that returns `canvas.handoff({question, crops, findings, tried})` ends its run as `needs_decision`, with the crops as pictures. The functions work on headless drawings and in editor and live runs, where a fix outside the run's claim is skipped. The guide's "Check, correct and hand off" section gives the examples; the tests run them.
- **Script runs have their own time limits, and can run in the background.** A `script` call takes `timeout_ms` (1 to 120,000 milliseconds, default 20,000; anything else is refused by name), with service-level runs too, and the answer's `engine_info.timeout_ms` reports the limit the run had. Editor and live runs keep 20 seconds and may only shorten it. `script` with `background: true` (headless drawings, not with `preview`) starts the run as a job and answers at once with `status: "running"` and `job` (the drawing's id); a service-level script polls it with `crtalo.wait`, and `max_seconds` sets its limit (1 to 300, default 120). Its checklist, its handoff and its finish gate behave as in an interactive run. While it runs, a program on the drawing reads the last saved revision (`read_only` and `busy_job` in its answer); every write it makes is refused, naming the job. `script {cancel: job}` stops it and follows `on_error`. A service restart fails a running job and saves nothing from it.
- **Stamps say what they are and keep their colours.** A stamp is one image, one shape (its label included) or a drawing of anything else, and the Save-as-stamp dialog and the stamps panel show that kind with a detail line such as "Shape · Rect". The colours a stamp paints are kept as a named palette ("Colour 1", "Colour 2"…, heaviest first, near-identical colours merged, at most 12). A new headless tool, `stamp_add`, saves elements of a drawing as a stamp through the same save as the dialog, with an optional `palette` that renames colours and gives them default colours; the drawing itself does not change. `stamps` lists each stamp's kind, detail and palette.
- **SVG pictures can be recoloured and turned into shapes.** An SVG picture's inspector has a Colours section with one swatch for each colour in the file. Pick a swatch, then a palette colour or a hex value, and the picture is drawn in it on the canvas and in PNG, SVG, PDF, MP4 and GIF exports; the file is not changed, and Reset colours restores its own colours. Convert to shapes replaces the picture with its shapes in the same box, grouped, as one undo step. The swaps are stored on the picture as `colors`, shown by `get_state` in full detail; recolouring over MCP comes later.
- **Stamp colours can be changed per placed copy.** A stamp keeps its colours as a named palette, and SVG pictures in it contribute the colours they are drawn in, so a recoloured SVG keeps its colours as the stamp's defaults. The inspector's Stamp colours section recolours the selected copy's entries, as one undo step, and Reset to stamp defaults restores them (it says so when the stamp is gone). The stamps panel's Edit button renames a stamp's colours and changes their defaults for new copies; placed copies keep theirs. Over MCP, `place` takes `colors` with a `stamp`, and `revise` takes `recolor` with `ids` and `colors`; both recolour by entry name and leave the stamp file alone.
- **SVG pictures stay sharp when zoomed.** An SVG is rasterized at a size chosen from its on-screen size (256 to 4096 pixels, in powers of two), not at one fixed 1024-pixel size, so a zoomed-in picture no longer looks soft.
- **Workspace leases are visible and honoured in an open window.** A window that has a drawing open reads the drawing's workspace leases about every two seconds and treats each one as a claim, the same kind an AI job takes. It frames the leased area with the workspace's short name and how long the lease has left, refuses the person's edits there, and refuses an AI job's or a chat's result that would change it, naming the workspace. The AI panel lists each lease with a **Release** button. Releasing it frees the area and marks the lease released: the workspace's next call and its commit are refused with the reason, and it can still be discarded. `crtalo.workspace.status` shows `released` and `holds`. A new `crtalo.workspace.begin` on a drawing open in a plain window is allowed, and its commit waits until the window closes. `crtalo.open_in_editor` answers with a warning that names the drawing's active leases. Limits: a window reads the leases in the service's default data folder, so a service started with `--data-dir` is not seen from a window; a window sees a new lease up to about two seconds after it begins; a lease does not stop an AI job that started before it, but that job's result is refused at commit; and a window never revokes a lease, only the person's Release does. A run paused inside a workspace that the person released cannot resume: the resume is refused with code `workspace_released` (recorded as `last_refusal` in `crtalo.runs.list`), and the run can still be cancelled. A drawing run's implicit workspace is never a lease: no window shows it, and it blocks no edit.
- **Script recipes, and background jobs from a script.** A validated JavaScript program can be kept at user level with a small parameter schema. `crtalo.recipes.save({name, code, params, description, test, replace})` checks that the program parses and compiles on the engine a run would use, without running it; with `test` it also runs the program as a preview on a drawing, which must succeed and changes nothing. A name that is taken needs `replace`, and a recipe the Automation panel made is never replaced by a script. `crtalo.recipes.list`, `get` and `delete` manage them, in the Automation panel's recipes folder, where the panel lists them too. `script {id, revision, recipe, params}` (or `workspace` in place of `revision`) runs one as a normal drawing run, with its parameters as the global `params`: defaults fill in, and an unknown or mistyped value is refused by name before anything runs. `crtalo.recipes.run` starts one as a background job from a service-level run, on a drawing or, with `workspace`, on a workspace copy. From a service-level run, `crtalo.jobs.script` starts a background script run of a drawing (or of a workspace, with `workspace` in place of `revision`), passing every argument on to `script`; `crtalo.jobs.cancel` stops it and `crtalo.jobs.list` lists the drawings' jobs and the workspaces' runs. `crtalo.wait` polls a drawing's job; a workspace's run is polled with `crtalo.workspace.status`. The TypeScript engine gains a parse-only `check` message, which runs nothing.
- **A script can pause to ask the model, and continue from the answer.** `await crtalo.ask({question, crops, findings, options, ttl_minutes})` in a drawing run, a workspace run or a background run stops the program on that line. The answer is `{status: "waiting", run, ...}` with the crop pictures, and nothing is saved. `script {resume: run, answer}` continues the same program with its variables, helpers and position intact; the answer is what the `await` returns, and a loop over answers can pause many times in one run. `script {cancel: run}` drops a waiting run and its draft, and `crtalo.runs.list({id?})` lists the waiting runs. A waiting drawing run keeps its draft in an implicit workspace that nothing else sees, so the drawing file does not change until the run ends; a workspace run keeps its draft in the workspace, whose commit refuses while the run waits. The run is saved as a normal run's end is, rebased on the drawing as it is then; a conflict, a failing checklist or a changed drawing script state refuses the save and leaves the run waiting. A waiting run lasts `ttl_minutes` (default 30, at most 1440) from its last pause, at most 8 wait on one drawing, and each is saved to bytes beside the drawing, so a service restart keeps them. The time limit is summed across resumes (waiting is free), and `engine_info` reports `active_ms` and `resumes`. Both script engines pause: the Rust fallback saves a paused run with psychoscript's suspend, and a run resumes on the engine that paused it (another engine refuses it by name). `scripting.md`'s "Pause and ask" section has the MCP flow, and `examples/paused-run.json` the example; `crtalo.runs.list({id?})` lists the waiting runs.
- **A generated sheet of every script function.** `skills/crtalo/functions.md` lists each `canvas.*`, `crtalo.*` and `layout.*` function with its signature, where it works, its effect and a runnable JavaScript example. It is generated from the registry (`CRTALO_REGEN_DOCS=1 cargo test --locked functions_md` rewrites it). A parity test fails when a registry operation has no script binding, no section or no passing example, and runs every example through the script tool on both engines. Operations the test environment cannot run (the editor's image generation and mode switch, opening the app window, and exporting through the renderer child) name their reason in the sheet and in the test.
- **A resumed run merges onto the drawing's newer state.** A resumed drawing run's final save no longer refuses a drawing whose script state moved meanwhile: a library, memory or checklist part the run did not change keeps the drawing's value, memory merges key by key, and a part both changed differently is refused by name (`library_conflict`, `memory_conflict`, `checklist_conflict`). When another run saved the session while the run waited, the drawing keeps its newer session, the run's declarations are not saved, and the answer carries `session_kept_newer`.
- **A refused final save or resume is recorded and shown.** A final save refused for a conflict, a changed script state or a failing checklist leaves the run waiting, and now records `last_refusal` (`{code, message, at}`) on it. So does a resume refused because the person released the run's workspace lease (`workspace_released`). The refusal answer carries the code, the run and how to proceed (cancel and run again; or resume with `accept: ["spec_failed"]`). `crtalo.runs.list` shows the engine, the question, the times, `resumes`, `active_ms` and `last_refusal` of each waiting run.
- **The start-up sweep drops runs another build wrote.** A waiting run whose saved state an update of the engine wrote is removed when the service starts, and the service log says which run it removed. Before, that was found only when someone tried to resume it.
- **Reads answer while a background script run holds the drawing.** A `script` program on a drawing whose background run is running now runs read-only against the last saved revision (`read_only` and `busy_job` in its answer): its reads answer, every write it makes is refused naming the job, and nothing it runs is saved. A preview or a new background run is refused, naming the job. The job's own save is unchanged.

### Changed
- **Tablet pen strokes and erases are driven by the stylus event stream.** A pen's tip and eraser end now take their pressure, tilt and timing from each XInput2 event, not from Rune's emulated pointer drag, so a stroke no longer starts twice and a stroke that begins on the pointer is taken over when the pen's own event arrives. The window wakes as soon as a pen event arrives.
- **Pencil strokes have a slightly wider range, and a stroke with no taper no longer pinches at its ends.** Pencil's width range is `0.42` to `1.15` (was `0.50` to `1.05`). A tapered end is only drawn when its taper is above zero, so a clean hand's stroke keeps its full width at both ends.
- **The pause tests and the functions parity test run on both engines.** The paused-run example replays on both engines (its `engines_note` is gone), and the Rust engine's refusal of `crtalo.ask` is replaced by a pause and resume test. A preview that another run made stale only through the session now applies, and the test that pinned its refusal on TypeScript says so.
- **Reads and sidecar-only runs keep the drawing revision.** Every drawing read is now a `script` call, and a run used to move the revision whenever it saved its sidecars, so one agent's read made another agent's edit stale. Only a change to the drawing itself (an element, scene, page, component, token, named style or asset) moves it. A run that changes only its library, memory, TypeScript session or checklist saves them at the same revision, through a sidecar generation (`script-generation`, the commit point of the script journal), and an interrupted save settles to one checkpoint on the next open. Workspace commits, paused runs and background jobs follow the same rule: a checklist-only workspace commit keeps the revision, and a background job refuses to save if its sidecars moved while it ran. A preview depends on the library, memory and checklist and on the sidecar generation, not on the TypeScript session bytes, which every run re-saves: a run in between that changed only the session no longer makes a preview stale. Applying keeps the drawing's newer session and says so (`session_kept_newer`).
- **The skill and the guide teach programs, not tool calls.** Every skill reference, `src/canvas_api/guide.md` and the feature docs show `script` programs (`canvas.<tool>(args)`, `crtalo.<name>(args)`) instead of direct calls. `scripting.md` drops the advice to use direct tools for single edits, since every change is a program now. `function-reference.md` describes each argument for the function that takes it, and `tool_reference` is removed; `canvas.help()` replaces it in scripts.
- **The shipped skill examples are script-only.** Every call of the 21 examples is a `script` call (drawing edits in `canvas.<tool>` programs, lifecycle in `crtalo.*` service-level runs), and seven new examples show workspaces (`workspace-commit`, `two-workspaces`), savepoint search, a bounded auto-repair loop, a checklist-gated finish, a handoff with its follow-up call, and a background loop job. Each runs on both script engines in the bench, and the cargo tests replay them through the service on both engines. The bench's reference pictures of the converted examples are unchanged.
- **`script` is the only tool the Crtalo server lists.** Every drawing action is a JavaScript function inside it, and every other Crtalo tool name is refused by name, including names a client holds from an older cached list. The in-app editor agent and the live chats list only `script` too. The direct tool surface and its profiles are removed: `CRTALO_MCP_PROFILE` (`full` and `compact`) is gone and ignored, and `tool_reference` is gone with them; its job is in JavaScript (`canvas.help()`).
- **Scripting is on by default.** An explicit off value in `CRTALO_SCRIPT` (`0`, `false`, `off` or `no`) turns it off. Then `script` still lists, and every call fails with that reason: nothing falls back to direct tools.
- **A stale revision reads instead of failing.** A program that names a revision other than the drawing's current one runs read-only: its reads answer from the current drawing, every change it makes is refused, and nothing it does is saved. The answer says `read_only: true` and names the current revision. A missing revision is still refused.
- **`revise` takes `recolor` for stamp colours.** The `recolor` key was an alias of `style` and is now the stamp-colour key (`{ids, colors}`); a `style` change of colour still uses `color`, `fill` and `text_color` as before. A call that used `recolor` as an alias of `style` must use `style` instead.
- **Updates are checked again while the window stays open.** The launch check still runs once per launch, and an open window now also checks every six hours. The re-check is quiet: a newer version only shows the top-bar pill and never opens the Updates dialog over a drawing. Nothing is checked while an update runs, a check is already running, a dialog is open, or the launch check is switched off.
- **Windows builds record their version in rollback folders.** A launcher without an `install.json` manifest is now asked for its version with `--version` on Windows and macOS too, so a kept build is named `versions\0.12.0-e094d0c` instead of `versions\unknown-20261213`. The probe runs with no console window.

### Fixed

- **Translucent strokes paint as one seamless shape.** A wide translucent stroke, such as Pencil at 42% opacity or a grained stroke, showed light and dark horizontal hairlines across it where its bands met. Its outline is now painted as one seamless triangulation, so a translucent colour covers the whole stroke at one strength. Opaque ink is unchanged.
- **A script's time limit counts its host calls.** The scripting guide said slow calls such as `inspect` or `look` were not counted against the 20-second limit. Measured on both engines, they are: the guide now says so.
- **Convert to shapes says why it failed.** An SVG picture that cannot be imported, or has no shapes to make, now shows the reason in the error line; before, nothing happened.
- **Frames stack in the order you arrange them.** A frame was always painted under pictures (stamps and background images) and shapes, so Bring to front could not lift a frame over a background image. Frames now stack like other objects, and still paint before the elements inside them. Colour inside a frame paints with that frame, and colour outside stays under objects as before.
- **The six-hourly update re-check never opens the Updates dialog over a drawing, and a clock set back no longer makes it retry every poll.** A re-check that finds a newer version only shows the top-bar pill; only the launch check may open the dialog. A re-check that started less than six hours ago is not due again, even when the last check is in the future.
- **In-app updates on Windows no longer fail with "Could not flush ...crtalo.new.exe: Access is denied".** The flush after copying a program opened the file read-only, which Windows refuses; it now opens the file for writing and retries briefly, as the file swaps already do. Installs, updates and rollbacks on Windows are affected.
- **New drawings get the monitor's size on Windows, macOS and the headless service.** The default was only read from X11, so Windows and macOS always used 1200×800, and a headless service with no display did too. The open window now records its monitor's size in physical pixels in `display.json` in the state folder, and every process reads that record before it asks the platform. On Linux the primary monitor is preferred over the whole X root window, which spans every monitor. `crtalo doctor` shows the size and where it came from, for example `Default canvas: 2560x1440 (recorded display)`.
- **Menu shortcuts stay inside their menus.** The Insert, More tools and brush menus grow with the Interface size setting like their text, and are wide enough for their longest row, so "Components & library" and its Ctrl+Alt+Shift+L keycap no longer run past the card, at 100% or at 125–200%. Long labels truncate with an ellipsis before a keycap is ever cut.
- **SVG colours keep their transparency and cover every CSS colour name.** An SVG's `#rgba`, `#rrggbbaa`, `rgb()`/`rgba()` with alpha, and `hsl()`/`hsla()` colours were ignored by the colour list and the recolour, so a semi-transparent colour could not be swapped. Each is now listed as its opaque colour, and a swap keeps the file's alpha (`#ff000080` swapped to green is `#00ff0080`, and `rgba(255,0,0,.5)` becomes `rgba(0, 255, 0, 0.5)`). Named colours are the full CSS list of 148 (`rebeccapurple`, `papayawhip`, `lightgoldenrodyellow` and the rest were missing), and a name is matched only as a whole word, so `#red` or `url(#tan)` is never a colour.
- **Update errors wrap inside the Updates dialog.** The failure and check messages show a short sentence, with the raw error (long Windows paths included) in a bordered box that scrolls and wraps anywhere, so nothing runs past the dialog.
- **The picture toolbar stays clear of the inspector.** The Crop, Redact and Spotlight bar above a selected picture covered the style panel when the picture sat near the left edge, hiding its Colours and Convert to shapes. It now stays between the open side panels, as the selection bar does.
- **Stamp colour names fit their swatches.** In the Colours and Stamp colours sections each name sits under its swatch in a fixed-width cell and is cut with an ellipsis when long, with the full name as its tooltip. Entries wrap onto new lines instead of crowding each other or running past the panel.
- **Edit stamp colours shows each colour beside its hex field.** The swatch follows the colour as it is typed, and stays empty and outlined while the text is not a colour.

- **Placeholders for optional `script` fields are read as absent.** A call that fills every optional field with an empty value (`apply_preview: ""`, `id: ""` with `revision: 0`, `library: ""`, `clear: []`, `params: {}`, `preview: false`, `reset: false` and the like) was refused, or routed as a drawing run, although it meant nothing by them. Each such field is now absent, on every route, so the call runs as it would without them. A real value is still refused by name: a non-empty `apply_preview` with `code` and a real unknown drawing still fail. An `id` that names no drawing now answers with how to open one (`crtalo.open`) or find the existing ones (`crtalo.list()`). One change to a real value: `library: ""` no longer clears the drawing's helper library; use `clear: ["library"]`.

- **A restored session keeps the time limit of the run that restores it.** psychoscript restored a saved session under the limit it was saved with, so a drawing whose session was first made under the 20-second default ignored a shorter `timeout_ms` on every later run. The engine now writes the run's limit into the saved state before it restores it, and a resumed run gets the limit it started with.
- **Templates with components can be shared.** Saving a selection, or the whole drawing, as a project template kept its component instances, named-style references and connector ports. The file then listed as blocked and could not be copied to My templates, and the refusal wrongly asked for an update. Project templates are now self-contained, as stamps are: those links are stripped from the saved copies, and their resolved look, geometry, groups and connections stay. A template file that still carries such links is refused with the reason, which now says to save the artwork again from a drawing in this version.

### Security

- **Live Share makes outbound connections, and a join link is a credential.** Sharing or joining a drawing connects two computers over QUIC, encrypted with TLS 1.3 to each peer's endpoint key, so the relay servers see only ciphertext. When a direct path cannot be made, traffic is relayed through n0's public relay servers (`*.relay.n0.iroh.link`), and endpoints publish and look up their address records through n0's DNS service (`iroh.link`). A `crtalo://join/…` link holds the room's secret and the host's network address: anyone with it can join while the room is open, so send it only to people you want in the drawing. A room set to **View only** refuses both edits to the drawing and picture uploads from guests, so a guest with the link can only read. Each picture a guest does upload in a room that allows it is checked against its content hash and size.

### Upgrade notes

- Clients that cache `tools/list` must fetch it again: the list is now `script` alone. A cached direct call (for example `draw` or `canvas_open`) is refused with the JavaScript form to use instead.
- Scripting is on unless `CRTALO_SCRIPT` is set to an off value. A machine that set `CRTALO_SCRIPT` to nothing relied on the old opt-in; it now gets scripting. Set `CRTALO_SCRIPT=0` to keep it off.
- `CRTALO_MCP_PROFILE` has no effect: the direct surface and its `full` and `compact` profiles are removed, and the server lists `script` alone whatever that variable is set to. Scripts reach every operation as `canvas.<tool>(args)` (drawing tools) and `crtalo.<fn>(args)` (service actions); a bench or test that needs the old direct names sends them as `script` programs. The `capabilities.mcp` block no longer has `compact_requested` or `full_fingerprint`, and the `reference` answer of `canvas.help` drops `profile` and `full_fingerprint` and renames `script_listed` to `script_enabled`.
- Rollback folders: nothing is migrated. Existing folders named `unknown-…` stay as they are, and new builds are named by version, on Windows and macOS too.
- Stamps saved before this version still open: they list as drawings with no palette. A stamp saved now records its kind and palette in its file, and older builds ignore that record. A "My template" saved now also carries colour tags on its elements, which older builds do not understand: they refuse to copy such a template into a project until Crtalo is updated there.
- Frames now stack with pictures and shapes. A frame with a solid fill that sits above other objects in the stack covers them, where it used to sit behind. Send it to back, or give it a transparent fill, to keep the old look. Frames with the default transparent fill look the same.
- `display.json` appears in the state folder once a window has opened; it is safe to delete, and the next window writes it again. Untouched new drawings use the recorded size at once; drawings already saved keep their content.
- Paused runs are kept beside each drawing (`paused/`, with the implicit workspaces of drawing runs). Nothing to migrate. A paused run that another build wrote (the script engine was updated since it paused) is swept when the service starts, and the service log names it: run the script again.
- Read-only runs no longer move the drawing's revision, and neither does a run that changes only its library, memory, session or checklist. A revision now moves only when the drawing itself changes. A client that used the revision to notice another agent's read or sidecar save will see it stay put; compare the drawing's content, or re-read, instead.
- Script recipes are kept in the recipes folder as recipe files with `program: true` and a `code` field. A build from before this version cannot read such a file (its recipe format rejects unknown fields), so it skips the file and reports it, never runs it, and keeps its other recipes. Nothing else changes; no recipe file is rewritten.
- Live Share needs this version on both sides. Builds before 0.13.0 have no Live Share and cannot join a room, and a host refuses a guest whose Live Share protocol version differs, with a "Protocol version mismatch" message.
- Live Share needs outbound connections only: no port has to be opened on either side. A network that blocks direct traffic between the two computers falls back to the relay servers, and one that blocks those too cannot connect. Drawing files are unchanged.
- Project templates saved by earlier releases that contain component instances, named styles or connector ports are listed greyed. Save the same artwork again from a drawing in this version, under the same name, and confirm the replace. My templates and stamps are unaffected.

## [0.12.0] - 2026-12-13

### Added

- **Interface size setting.** Settings > Appearance offers 100%, 125%, 150% and 200% for the window chrome (panels, toolbar, dialogs, labels), for dense displays at 100% OS scaling. Canvas content keeps world units. Saves at once and persists across launches.

### Upgrade notes

- None: the setting defaults to 100%, so the interface looks exactly as before until changed.

## [0.11.0] - 2026-12-13

### Changed

- **New drawings default to the monitor size.** `canvas_open` without `size`, the editor's page-crop export and the inspector's page target all use the primary monitor's size when a display is reachable, falling back to 1200×800 otherwise. `CRTALO_CANVAS_SIZE` (`WIDTHxHEIGHT`) pins the default explicitly.

### Fixed

- **No stray console windows for background children on Windows.** Ask AI's CLIs, renderers and other background children spawn with `CREATE_NO_WINDOW`, so running them no longer flashes a console window.

### Upgrade notes

- None: existing drawings keep their saved canvas; only new defaults change.

## [0.10.0] - 2026-12-13

This is the agent-efficiency and trust release: a more reliable in-app agent, one registry behind every MCP tool list with a compact profile, a trustworthy inspector with scoped Ask-AI-to-fix, plus pen/stylus correctness, self-contained stamps and safer component libraries. Nothing in a drawing, recipe, template or script file runs on its own; every execution still starts from an explicit action by you or by an agent you invoked.

### Added

- **Unified MCP tool registry and capability discovery.** A typed table (`src/canvas_api/registry.rs`) drives the tool lists, dispatch, mode permissions, headless revision requirements and script bindings. Schema builders remain the authority for argument shapes. `get_state` reports the effective tool list and its fingerprint, scripting availability, engine and limits.
- **Compact MCP profile.** With `CRTALO_MCP_PROFILE=compact`, the headless server advertises 16 tools — `canvas_open`, `import_copy`, `get_state`, `look`, `stamps`, `inspect`, `finish`, `export`, `wait`, `list`, `open_in_editor`, `apply_preview`, `create_drawing`, `get_drawing`, `script` and `tool_reference` — the read tools and every session/job tool directly, plus discovery; other drawing tools stay available to agents. It falls back to the full profile otherwise.
- **Quality checks available inside agent runs.** `canvas.inspect` runs the same read-only quality checks as the direct `inspect` tool, on the current draft. Findings remain suggestions; edits still require normal drawing calls and obey scope and locks. Host tool calls are bounded by the 2,000-call count and per-tool limits, not by one end-to-end clock: a long call is not cut off by the 20-second program budget.
- **A trustworthy inspector.** Findings now name what they are measured against — the drawing itself, an explicit page crop, or the scenes — instead of an assumed 1200×800 page. Connector labels are measured at their midpoint along the resolved path, slide backdrops no longer count as crossings, deterministic fixes are previewed and verified on a clone before they can be confirmed as one undo step, and the aggregate off-canvas bulk move is no longer offered.
- **Quickstart and steadier dialogs.** When a recovery offer and the blank-canvas card are both eligible, the offer sits inside the card; the card shows the last three drawings with thumbnails and no templates (templates stay in the command palette). Opening a small drawing no longer magnifies it past 100%, Settings gains a compact category selector and theme chooser, and the setup frame keeps a stable size while its model picker opens.
- **Ask AI to fix, scoped to one finding.** Every inspector row gains **Ask AI to fix** beside **Apply fix…**. It revalidates the finding, then starts an AI job confined to the finding's editable elements and their disclosed dependents (carried children and bound connectors) inside a frozen local area — never the whole drawing — and revalidates again when a queued job starts and at commit. Aggregate, multi-scene or drawing-sized scopes are refused with a reason instead. When the job ends the panel reinspects and reports the finding resolved, still present, no change, or failed; your selection, region and unsent prompt are left alone.
- **Per-ask model picker.** The MODEL chip in Ask AI (**Ctrl+K**) now opens an inline searchable picker that changes the model for this ask only, instead of opening Settings. Opening the panel resets the ask model to the saved default; follow-ups keep the original ask's model. An empty request model keeps the saved Settings default.
- **Window-scoped stylus backend (Linux/X11).** Replaces the global raw-root reader with a backend scoped to Crtalo's own window: verifies enabled pen/stylus/eraser devices by identity (never order), selects motion/button/enter/leave on the Crtalo window only, and queues one event per source event with window-local position, timestamp, pressure/tilt, tool, contact and mods. Auto-enables only when a device verifies under an X11 window (`CRTALO_PRESSURE=0` opts out); mouse/touch routing unchanged. XWayland eraser devices are verified by eraser name.
- **Component libraries travel with patches and previews.** `canvas.components` is available on both engines. Headless `components` joins the `preview: true` allowlist, and preview/apply replies carry a `library_changes` summary (masters, tokens, named styles added/modified/deleted) so metadata-only edits are visible beside the empty element diff.

### Changed

- **Ask AI completes multi-part edits in fewer steps.** The in-app agent now applies a whole stage per step instead of one tool call per edit, with the same scope, claim and lock checks per edit. Behaviour, refusals and error messages are unchanged.
- **Stamps are self-contained copies.** Saving a stamp strips component master links, named-style references and named connector ports, keeping resolved styles, geometry, groups, parents, bindings and fractional anchors. Placing a stamp strips the same links from legacy stamps' copies, so a copy never follows a master, style or port in the drawing it lands in and no definitions are copied over. Source drawing and stamp file are never mutated.
- **Safer component libraries.** Unsafe library `Replace` is refused, pending overrides are preserved, and any library-changing patch requires whole-drawing scope (refused on every tool call and at final commit alike). Unrelated element edits still rebase past library moves; legacy element-only patches apply as before.
- **`element_id` is the element target everywhere.** `components` and `fill` read their element as canonical `id` with an `element_id` alias in all profiles. Both engines hand arguments untouched to shared normalization, which strips the top-level drawing id/revision, keeps `element_id` standing, and refuses `id`+`element_id` conflicts; nested ids in `shapes`/`fill` items are untouched.
- **Pen gestures.** A tap commits as a one-point freehand stroke (one undo step; cancelled drags commit nothing). Points filter by screen distance at current zoom instead of one world unit, so tiny marks drawn zoomed-in keep their points. Hold-to-shape is opt-in and off by default (see Fixed).
- **Window opens maximized.** Requests maximized startup on the monitor the window appears on (scale/taskbar/which-monitor handled by the window system). The 1200×800 spec stays as the restore size.

### Removed

- **Saving your own canvas as a tutorial demo.** The tutorial library's demo preview lost its
  record/reset controls: every preview is now the built-in demonstration authored for that
  tutorial, played with Pause, Replay, the timer and the progress bar as before. Recordings
  saved by earlier builds under the app-data `tutorial-demos` folder are no longer read and can
  be deleted; nothing else referenced them.

### Fixed

- **Tutorial demos that did not show their feature.** The reusable-components tutorial now has
  its own demo (a master and its instances) instead of the generic fallback drawing; the
  headless-export and annotate demos show the real commands, the AI-setup demo shows the
  OpenCode server and model fields instead of an API key, and the AI-privacy, frames and
  named-versions demos no longer state the wrong behaviour. Three catalogued demo videos that
  showed something else (a general tour for *First five minutes*, a finished-fish replay for
  *Ask AI about a region*, and a region tidy for *Drawing tools for chats*) are no longer
  linked to those tutorials.
- **Pen taps and tiny marks are no longer lost.** A tap now commits as a one-point freehand stroke (one undo step, cancelled drags still commit nothing), pen points are filtered by screen distance at the current zoom instead of one world unit, so a tiny mark drawn zoomed in keeps its points.
- **Hold-to-shape is opt-in and off by default.** Pausing at the end of a pen stroke no longer turns it into a shape unless **Hold to shape** is turned on under Settings → Drawing & input (persisted as `hold_to_shape`, separate from smart snap). When on, release converts a recognised line, rectangle or ellipse and returns to the Pen tool. A partially erased freehand stroke now keeps each fragment's recorded pressure, times and tilts aligned with its points.
- **Component instance targets.** `element_id` identifies a component instance consistently in headless, editor and live runs; both engines expose the same registered tools.
- **MCP schema drift.** The registry audit added supported fields for `fill`, `revise.replace`, `letter`, `draw`, `shapes` and `create_drawing`. `canvas_open` with `wait:false` and no `live:true` is now accepted as a no-op.
- **Stylus XI2 correctness.** Fixes the button mask bit, pre-event contact, version query, and generation-guarded poll reader; docs are honest that per-point pressure/tilt attachment stays with the gesture layer until upstream carries it. The eraser-down state follows the verified eraser device.
- **Inspector repair reliability.** Adds wakeup on press, scope-free revalidation and truncation checks, Tidy mode handling, duplicate-ID guard, and no queued-masking of failures; partial-erase split IDs detach and bound-line geometry resolves.
- **Capabilities honesty.** Fingerprint and tool names now hash and name the actually advertised list (compact-aware), with a stable full-list fingerprint beside it; editor/live gates use the scoped runner, and a headless gateway forwarding `get_state` to a live window requires both gates to agree.

### Upgrade notes

- Restart Crtalo windows to use the new panel and quickstart behaviour. Nothing changes in existing drawings, settings or files, and there is nothing to migrate.
- Ask AI behaviour is unchanged apart from fewer, larger steps with the same scope and lock checks. Nothing to configure.
- Nothing to do for pen input: a settings file written before `hold_to_shape` existed means off, so held strokes stay freehand until the opt-in is turned on.
- Restart the headless service and reload agent chats (`/reload` in OpenCode): the tool-list fingerprint now tracks the actually advertised list, so switching compact/full changes `capabilities.mcp.fingerprint` (compare it with the cached `tools/list`; `capabilities.mcp.full_fingerprint` stays stable across the selection). For agents: name component and fill targets with `element_id`; `id`+`element_id` conflicts are refused, not guessed. Nothing in a drawing changes.
- Library edits now need whole-drawing scope: scoped runs that only name elements will have master/token/style changes refused. Stamps stay detached by design — placing an old stamp will not pull in its old master/style/port.
- Maximized is startup-only; restore size stays 1200×800. Set `CRTALO_PRESSURE=0` to opt out of the X11 stylus backend entirely.

## [0.9.0] - 2026-12-12

This is the drawing-quality and automation release: a deterministic quality inspector, automatic layout and connector routing, reusable components, first-class PsychoScript in the editor and dry-run previews for agents. Nothing in a drawing, recipe, template or script file runs on its own; every execution still starts from an explicit action by you or by an agent you invoked.

**Correction:** The original 0.9.0 notes announced the tool registry, capability discovery, compact profile and schema-audit fixes prematurely. They were not included in the 0.9.0 release; see 0.10.0 above.

### Added

- **Drawing quality inspector.** The new `inspect` tool (and the editor panel, **Alt+I**, with **Alt+J**/**Alt+K** to step through findings) reports clipped or awkwardly wrapped text, overlapping or hidden shapes and labels, connectors crossing or passing through boxes, uneven spacing, low contrast, off-page content, broken bindings and oversized export detail — each with the elements, position and a suggested fix. `finish` now revalidates through the same engine (see Fixed).
- **Automatic layout.** `auto_layout` (headless, editor, live and `canvas.auto_layout` in scripts) and the editor Layout panel arrange a selection, region or whole drawing with eleven deterministic engines — auto-infer, flow, graph, tree, mind map, radial, swimlane, ERD, sequence, grid and masonry — preview before applying, and reroute bound connectors orthogonally around boxes. Apply is one undo step; elements stay editable.
- **Command palette, Find and quick starts.** **Ctrl+Shift+P** searches every editor action (including horizontal swimlanes, table-to-chart, “export current scene”, “find overlapping elements” via the inspector, theme settings and running saved scripts and recipes), showing shortcuts and why a disabled action cannot run. **Ctrl+F** is find & replace across labels, cards, tables, charts, timelines and notes, in the whole drawing, selection, visible area or a marked region; replace-all is one undo step and never touches locked or AI-claimed elements. A blank canvas offers Draw, Diagram, Annotate, Presentation, Paste, Ask AI, Templates and recent drawings, with a dismiss that is remembered.
- **Templates, including project-shared ones.** Built-in starters and your own templates live in the palette’s Templates mode. A project can share editable templates as ordinary drawing files in `<project>/.crtalo/templates/`; saving a selection (or the whole drawing) there, copying between My templates and the project, and replacing an existing name all follow explicit two-press rules — nothing is overwritten silently, symlinked or oversized template files are refused rather than followed, and a template this build cannot carry is refused whole instead of being stripped.
- **Presentation settings panel and speaker notes.** Presentation controls moved out of File into one panel (File menu and Scenes panel) with a live miniature and inline motion preview, timing, transitions, presenter-bar choice, intros and slide-time controls. Scenes show real rendered thumbnails, author and a notes button. Each slide can carry private speaker notes (never painted, exported or replayed); press **N** during a presentation to show them on the presenting screen.
- **Smart snapping and spacing guides.** Dragging a selection, a resize handle or a new shape snaps to neighbours’ edges and centres and shows equal-spacing guides; **Alt+Shift+N** or the Settings switch turns it off (Ctrl/Cmd and other existing modifiers keep their meanings).
- **Boolean shape operations.** Union, Intersect, Subtract and XOR combine two or more closed shapes into editable results with holes and separate pieces preserved (**Alt+Shift+U/I/S/O**, selection bar or context menu; the first selected shape is the subject). Agents can use the same operations as a `revise` step (`boolean: [{op, ids}]`).
- **Reusable components, tokens and named styles.** Turn a selection into a master and insert linked instances whose parameters (label, colours, visibility, width/height), overrides and named connection ports update from the master; detach, reset or adopt an instance back into its master. Named colour/text tokens (`$name`) and named styles re-resolve every user in one undo step. The **Components & library** panel (Insert menu) manages masters, ports, tokens and styles and imports/exports a shared library file with a validated preview; the MCP `components` tool offers the same operations (`create`, `insert`, `update`, `set_param`, `bind_port`, `define_token`, `define_style`, `import_library`, …) to agents. Instances are ordinary editable elements, so rendering, export, scenes and undo need no special cases.
- **Automation panel and recipes.** The editor’s **Scripts** button (**Ctrl+Alt+A**) brings PsychoScript into the window: a script editor with Run and Run-selection, a console, in-memory session variables, and a preview-on-canvas flow — Apply commits the exact previewed patch once as one undo step, Discard rolls it back whole. Scopes (auto, selection, region, whole) use the same claims and locks as Ask AI. A gallery of eleven parameterized built-in recipes (three-tier and event-driven architecture, Salesforce integration, deployment, title/comparison/process slides, metrics and CSV-to-dashboard, table-to-linked-chart, timeline-from-events) plus your own saved recipes inserts finished pieces without an agent; selecting a table prefills the linked-chart recipe. Free scripts still need `CRTALO_SCRIPT=1` in the editor process; recipes do not.
- **Script queries, layout helpers and editor scripting.** `canvas.query({kind, text, label_prefix, scene, style, region, bound_to, …})` (and matching `get_state` paging) finds every match in a large drawing without the old silent 120 KB cut-off, and `canvas.element` fetches one element directly. New pure helpers — `layout.stack`, `wrap`, `flow`, `tree`, `graph`, `radial`, `fit`, `distribute`, `measureText` (measured by the renderer itself), `avoidCollisions` and `routeOrthogonal` — join `row`/`column`/`grid`/`center` in both engines. Scoped scripts also run for the in-app agent and for live-window chats (the headless service delegates to the window); scoped runs refuse file paths, generation and export, default to rollback, and keep their library/memory/session in memory only. Script answers are now **API v2**: they carry `engine_info` (engine and API version, duration, queue time, calls, sizes, budgets) and failures keep their warnings (`when: "current"` or `"historical"`), and `clear: ["memory", "library", "declarations"]` clears saved pieces only with the run’s checkpoint. TypeScript runs on a bounded worker pool (default 4; `CRTALO_SCRIPT_WORKERS`, `CRTALO_SCRIPT_HEAP_MB`, `CRTALO_SCRIPT_MAX_RSS_MB` tune it) with bounded retained previews and per-drawing parallelism instead of one global lock.
- **Dry-run previews for agents.** Editing tools and `script` accept `preview: true`: nothing is saved, and the reply carries the changed element ids (`added`/`modified`/`deleted`), warnings, before/after pictures and a one-shot `preview_token` (also `commit_id`). `apply_preview` commits exactly that previewed result — a script is never re-run — while the token stays valid (15 minutes, at most four per drawing, exactly one use, only while the drawing revision, file bytes and script sidecars still match). Headless previews are refused on drawings open in a window; the editor Automation panel above is the in-window equivalent.
- **Richer `look`.** One call can now return up to eight crops, a labelled contact sheet of up to twelve scenes, before/after comparisons, highlighted changed elements and automatic crops of problem areas, at an exact pixel size (`size`) or up to 4096 px on the long side (`max_px`, `max_bytes`) — so text can be judged at export resolution instead of at deck scale.
- **Examples, guides and a local benchmark.** The skill now ships 21 executable examples — including large auto-layout, a five-slide deck, linked-chart and CSV dashboards, timeline milestones, restyling and checkpoint recovery through scripts, screenshot pins/callouts, inspector repair, large-document bulk editing and a persistent component library — each replayed against an isolated service with assertions and a reference render. Eight new design guides (composition, typography, layout, presentations, automation, quality review, live editing, performance) join the operating references, and `bench/run.py` can validate examples and fixtures, measure performance at 100–5000 elements and compare quality runs locally. No model is ever called implicitly.

### Changed

- **Fit, zoom-to-selection and search/inspector jumps fit the unobstructed canvas** — the part of the window not covered by the AI panel, layers, inspector, layout panel, minimap and other floating panels — instead of the whole window. Presentation keeps its own full-window camera.
- **Settings is sectioned** (Appearance, Drawing & input, AI & models, Agent connections, Files & recovery, Updates, Advanced & scripting) with jump chips that scroll a section into view; the scripting section reports whether this process has scripting on and how to enable it for the headless service. Existing settings carry over; new keys take the defaults described under Added.
- **Reopening a headless drawing with `size`, `paper` or `mode` is now a checked metadata change**: it requires the drawing’s current revision, commits as one new revision and invalidates the stale cached preview. A script run that changes only its sidecars (library, memory or session) likewise moves the revision by one. Stale-revision edits are refused instead of landing on a changed drawing.
- **Large drawings cost less per tool call**: read-only calls no longer clone the document, batch operations resolve ids and groups through indexes instead of rescans, and validation is incremental for proven-safe changes (falling back to a full check whenever the proof does not cover a change). Behaviour, refusals and error messages are unchanged.
- The headless service serializes work **per drawing** (plus the existing cross-process file lock): a busy drawing no longer blocks reads of unrelated drawings, and `list` reports it as `busy` instead of waiting.

### Fixed

- **Bulk edits no longer silently miss elements.** On a 600-element drawing the old full listing stopped at 577 elements (the 120 KB response cap) while reporting success; filtered, paginated queries and `canvas.query` now reach every match, pages say where the rest starts, and the shipped bulk-edit example proves none is left behind.
- **`finish` no longer reports success for a broken drawing.** It revalidates the final document: an empty drawing or an unaccepted blocking finding (clipped text, off-page content, broken bindings, hidden shapes, …) finishes `false` until fixed or named in `finish {accept: […warning codes…]}`.
- **Page and paper changes advance the drawing revision** (previously a 1200×800 → 600×400 resize stayed at revision 0, so an edit based on the old revision was accepted and landed off-page).
- **One script no longer blocks unrelated drawings**: the global canvas lock is gone from script execution (per-drawing locks, file leases and a bounded TypeScript worker pool remain).
- **MCP schemas and state.** `revise.replace` lists `at` and `box`, and `get_state` returns the drawing-wide slide preferences (`slides`). The additional schema corrections originally listed here are in Unreleased.
- **Fit at small window sizes** (the reproduced 920×640 case with Ask AI open) no longer centres content behind a panel.
- **Script failures keep their warnings**: a kept partial run reports them as current, a rolled-back run as historical instead of dropping them, and caught tool errors are listed separately from the failure that ended the run.
- **Examples and docs now agree with the runtime**: creation examples pass their project `folder`, the scripting guide teaches batching (one `canvas.shapes` call for many shapes) and the query-based bulk edit, the retired `brush` option is no longer recommended, and the privacy, limitations, agents and files docs describe the current tools, storage and sidecars.
- **Boolean winding, multi-operand XOR, and duplicate detection**: fixed ray-casting winding for slanted/curved edges and 3+ operand `Xor` early-exit in boolean shape operations, and ensured incremental draft validation rejects verbatim duplicate elements.

### Upgrade notes

- **Restart Crtalo windows and the headless service, and reload agent chats** (`/reload` in OpenCode, restart other agent chats) so they pick up the new tools, skills and guides.
- **Script API v2.** Clients that pin the script API version must accept `2`: answers add `engine_info` and `clear`, and failures add tagged `warnings`. Existing programs keep working; `reset: true` still means “clear declarations” and `library: ""` still clears the library.
- **Two revision rules are stricter.** (1) `canvas_open` with `size`, `paper` or `mode` on an existing drawing now requires its current revision and spends a new one — re-read the revision after such a call rather than reusing the old one. (2) A script run that changes only its saved library, memory or TS session also spends a revision. Edits based on a now-stale revision are refused; that is the protection working, not data loss.
- **`finish` is stricter.** Drawings that used to finish with clipped text, off-page content or no content at all now finish `false`. Fix the blocking findings, or finish deliberately with `accept` naming the warning codes you are keeping (for example `off_canvas` for a background that bleeds off the page).
- **Drawings using new features carry a required feature tag, and older builds refuse to edit them** (viewing and export still work there, autosave stays off): reusable components add `components`, and speaker notes (a note, or “show notes” on) add `scene-speaker-notes`, alongside the existing `scene-slides` and `scene-slide-intros` tags. Update every machine that edits a drawing before sharing it there. Plain drawings are unchanged, and a shared template that uses a feature the receiving build does not understand is refused whole rather than stripped.
- **Scripting stays opt-in, and state does not travel with the file.** Headless and editor free scripts still need `CRTALO_SCRIPT=1` (the optional `CRTALO_SCRIPT_WORKERS`, `CRTALO_SCRIPT_HEAP_MB` and `CRTALO_SCRIPT_MAX_RSS_MB` bounds default to 4 workers, 128 MiB heap and a 512 MiB worker RSS cap). Automation-panel recipes need neither flag. Saved script libraries, memories and TS sessions live in the service’s sidecars beside the job — and an editor panel session lives in memory only — so copy the drawing file alone and none of that script state comes with it. Nothing stored in a drawing, recipe or template is executed on open.
- **MCP previews are short-lived and headless-only.** A `preview_token` applies exactly once, within 15 minutes (at most four are kept per drawing), and only if neither the drawing nor its script sidecars changed since the preview; otherwise apply is refused as stale and a fresh preview is needed. Previews refuse on drawings open in a window — use the Automation panel’s preview there instead.
- **Smart snap is on by default.** Turn it off with **Alt+Shift+N** or Settings → Drawing & input; the choice persists in `settings.json` (`"smart_snap": false`), and settings files written before this release default to on. Nothing else in your settings moves.
- Nothing to do for existing drawings, stamps or My templates. Project-shared templates are new plain files under `<project>/.crtalo/templates/`; create that folder by saving a first shared template from the palette.

## [0.8.0] - 2026-12-12

### Added

- Slide intros are optional and off by default. When enabled, each visited slide animates after its transition, using its saved duration and speed; the intro can show or hide the pencil. The `scenes.slides` settings `intro`, `intro_duration`, `intro_speed` and `intro_pencil` control these behaviors and can be configured through the `scenes` MCP tool or PsychoScript's `canvas.scenes`. Toolbar visibility is a separate existing `controls` setting; the presenter bar can be cycled through Full, Pages and Hidden with **H**.
- Replay keeps drawing with the pencil hidden and adds 8× and 10× speed presets. The selected pencil setting carries through to the exported replay.
- The updater shows the full changelog notes, including upgrade notes, for every skipped release. If a changelog is unavailable, it explicitly warns that only the target release's notes are shown.

### Changed

- Clarified experimental script sessions, effort guidance and recovery after errors, with a multi-call example; corrected the documented Rust toolchain version.

### Fixed

- Pressing **R** for manual replay now preserves and restores the editor viewport.

### Upgrade notes

- Presentation drawings with non-default intro settings gain a required feature tag. Older Crtalo versions cannot edit those drawings.
- Reload agent chats to pick up the new MCP schemas and skill.
- Cumulative upgrade notes cannot change the updater UI in versions before 0.8.0; those versions continue to show their existing notes behavior.

## [0.7.0] - 2026-12-11

### Added

- Experimental `script` tool, behind `CRTALO_SCRIPT=1` (psychoscript, a confined JavaScript interpreter). One call runs a program against a drawing: `canvas.<tool>(args)` calls drawing tools, `layout.row`, `column`, `grid` and `center` return slots, and `canvas.state`, `element` and `ids` read the drawing. Edits are saved together; an uncaught program error keeps a consistent checkpoint by default or rolls back when requested. The agent guide is `scripting.md`.
- The scripting guide defines minimal, standard and polished effort presets with stop rules and script/look budgets; standard is the default. These are guidance, not server parameters.

### Changed

- `shapes` takes `align` (`left`, `center`, `right`) per shape. A `text` box grows downwards to fit its label, so a label taller than its box no longer vanishes, and a label that still does not fit warns `text_clipped` with the height it needs. A frame made by `shapes` has no "Frame" tag unless it is given a `label`.
- `canvas_open` with `id` and `size` resizes the page of an existing drawing (from its top left; nothing moves and the revision stays) and answers `resized: true`. It used to ignore the size.
- Still pictures (`look`, PNG and PDF export) keep a target up to 8:1 instead of padding it to 3:1, and a PNG of a wide drawing without a size gets up to 4096 pixels so its short side is about 540. A row of slides is no longer a thin strip in mostly empty paper.
- The `scenes` schema says `order` starts at 1.
- `revise` move, scale and rotate carry the colour areas (`fill`) of the outlines they change, and `replace` reshapes a colour area that filled exactly the replaced closed outline; one filled from several strokes gets a `stale_fill` warning. Colour used to stay behind.
- A change that would make several names both an element id and a group name names them all in one refusal.
- `export` accepts `scope: "scenes"` with `pages: "scenes"` (the slide deck), and the refusal for other scopes says what to send.
- `script` keeps what ran before an uncaught error by default (drawing, memory and the session's declarations) and says where it stopped, so an agent fixes that line and runs the rest; `on_error: "rollback"` keeps the old all-or-nothing behaviour. `canvas.erase({ids})` or `canvas.erase({in: [x, y, w, h]})` deletes by id, group or rectangle. The guide now asks agents to build large chunks, look, and correct with small edits.
- `script` runs on a TypeScript engine (psychoscript for JavaScript, a child process run by Bun 1.4+ or Node 24+), with one session per drawing: top-level declarations persist from one `script` call to the next, and the session is saved with the drawing. `reset: true` starts a fresh one. A rolled-back run leaves the session as it was. Without a JavaScript runtime, or with `CRTALO_SCRIPT_ENGINE=rust`, the Rust engine runs as before. The answer says which `engine` ran.
- `script` takes `library`: helper code kept with the drawing and run when a session is built (each time on Rust), and programs get `memory` (get, set, delete, all), JSON kept with the drawing. Both are saved on success or a kept checkpoint.
- Script saves recover interrupted sidecar writes by drawing revision; engine failures without a complete checkpoint roll back, blocked pipe writes are watched, and switching to the Rust engine invalidates a stale TypeScript session.
- `text_clipped` is not reported for arrow and line labels, which have no box to size.
- `fill` with `fills` takes `color`, `style`, `angle`, `size`, `opacity` and `hand` beside the list as every item's default.
- A `draw`, `fill` or `shapes` answer past 60 new elements lists the rest in `more_ids`.
- `wait` shows the exported PNG once there is one, instead of the last look.
- `finish` takes `accept`, warning codes kept on purpose (such as `off_canvas` for a background that bleeds off the page), so a drawing can finish with them.
- `export` with only `width` or only `height` works out the other side from the target's shape.
- `look` answers `scale_reduced` when the picture cannot reach the scale asked for.
- `canvas_open` with `id` and `paper` changes the paper of an existing drawing.
- `script`: every `canvas.<tool>` answer has a `warnings` list, empty when there are none, so `r.warnings.map` never throws.
- `script`: results carry up to six pictures, repeated warnings collapse to the latest with `repeated`, a no-look warning answered by a later look is dropped, and an id deleted earlier in a program is free again.
- `fill` stacks colour areas by size: a larger area lies under a smaller one, so a window filled inside a building lies on top of it, and a background filled last goes behind the colour it contains instead of covering it. A colour area never covers a pen stroke drawn before it, and a solid colour that hides colour areas or pen strokes gets a `covers_ink` warning. Ink lines still show over all colour.

### Upgrade notes

- Nothing to do. The `script` tool stays off until the headless service runs with `CRTALO_SCRIPT=1`.

## [0.6.0] - 2026-12-11

### Added

- The in-app AI panel can run Claude Code, Codex, Antigravity (`agy`) or Gemini CLI as well as OpenCode. Choose the agent with the **Agent** button in **AI & chat setup**; the agents found on your PATH are marked. The panel still runs one agent with no switching per prompt.
- The model field works for every agent: for OpenCode it is `provider/model`, for the others it is that agent's own model name, and an empty field uses the agent's default. Claude Code offers `sonnet`, `opus` and `haiku`.
- Each agent's run reaches Crtalo's canvas tools through its own endpoint, `/mcp/run/<id>` on the local service, with the same bearer token.
- `crtalo mcp` is a stdio bridge to the background service, so agents that start a command rather than read a URL can draw too: Claude Code, Codex, Antigravity and Gemini CLI. It reads the token file itself, so no token goes into an agent's configuration or command line.
- `crtalo connect --agent <slug>|all [--dry-run]` registers the bridge with each agent by running that agent's own add command. `--dry-run` only prints the commands.
- Settings > Agent connections lists the agents on this computer, each with its command and a **Connect** button. Pressing it runs that command.
- `crtalo doctor` reports, for each agent on this computer, whether the Crtalo MCP server is registered.
- `release/skill.md` ships with every release as `skill.md`, with the version filled in. Give a coding agent the line `Install Crtalo via https://crtalo.app/skill.md and draw me a sleeping fox`: it installs Crtalo, starts the drawing service, connects itself and checks that drawing works.
- `https://crtalo.app/install.sh` and `https://crtalo.app/install.ps1` are short URLs for the installers. They redirect to the release's installer.
- `CRTALO_VERSION` names the version to install: `CRTALO_VERSION=0.6.0 sh` for `install.sh`, or `$env:CRTALO_VERSION` for `install.ps1`. `--version` and `-Version` still win. When the GitHub API is unavailable, the installers find the latest release from its redirect.
- `crtalo selftest [--json] [--port N]` draws a small diagram through the running service and prints the PNG path and the time. Exit code 0 means the service works. A failure names the one step to take next, and the token is never printed.

### Changed

- Settings show **Agent: <name> · <model or default>**. The OpenCode server line appears only when OpenCode is the agent.
- The Crtalo skill is written once, to the data folder, and linked into the skills folder of every coding agent on the machine that is set up: OpenCode, Claude Code, Codex, Antigravity and Gemini CLI. Windows copies it instead of linking. An update changes every agent at once.
- A `crtalo` folder or link that is yours, in an agent's skills folder, is left alone and reported as shadowed. Uninstall removes only the links to Crtalo's copy and Crtalo's own copies.
- `crtalo doctor` checks the skill once per agent it finds: linked to this build, stale, missing, or shadowed by your own folder.
- A chat that draws in a window is labelled by the agent that sent it, such as "Claude Code chat", instead of always "OpenCode chat". A client Crtalo does not recognise is "Agent chat".
- Settings > OpenCode connection is now Settings > Agent connections, and its switch reads "Let agent chats draw in this window". It is still off by default.

### Upgrade notes

- Existing settings have no agent set, so the AI panel keeps running OpenCode with the same server and model.
- Claude Code, Codex and Antigravity were checked end to end with `crtalo --smoke-ai`. Gemini CLI is not verified against its program in this release.
- The OpenCode skill moves to one shared copy, which is linked into each agent's skills folder. The older copy in `~/.config/opencode/skills/crtalo` is replaced by a link on the next install or update.
- Run `/reload` in OpenCode chats, or restart agent chats, so they pick up the updated Crtalo skill.
- OpenCode keeps its current entry. Other agents connect when you choose: from Settings > Agent connections, or with `crtalo connect`.

## [0.5.1] - 2026-12-10

### Fixed

- Crtalo checks for updates when it first opens after an install, update or rollback, even if an older build checked earlier that day. A check that fails no longer waits a day to try again.
- A stable install no longer offers a new version before its release is published with a package for your system. It used to fall back to the release tag and offer to build it from source.

### Upgrade notes

- Nothing to do.

## [0.5.0] - 2026-12-10

### Changed

- Every drawing is a single file. Images are always embedded (base64) in the `.rune-canvas.json`, which is written as document version 3. No `name.assets/` folder is made for drawings any more.
- Drawings made through MCP (`canvas_open`, `create_drawing`) are single files too, so copying just the `.rune-canvas.json`, for example into a project folder, keeps its images. Existing MCP jobs become single files on their next edit.
- Older drawings with a `name.assets/` folder (version 2) still open with their images. The next save writes them as a self-contained single file and leaves the old folder untouched.

### Removed

- **File > Single file**, the **Single file** box in Save As and the per-drawing setting behind them. Every drawing now works as a single file.
- The "Single-file drawings" tutorial.

### Upgrade notes

- Older Crtalo builds refuse version 3 files, so update every machine that opens these drawings before you share them.
- An old `name.assets/` folder is not deleted or moved. Once you have checked the saved single file, you can delete the folder yourself.
- Run `/reload` in OpenCode chats so they pick up the updated Crtalo skill.

## [0.4.0] - 2026-12-10

### Added

- Project folders for MCP drawings. `canvas_open` (a new drawing) and `create_drawing` take `folder`, the chat's working directory. The drawing is saved in `<folder>/.crtalo/drawings/`, its images in `<name>.assets/`, and every export in `.crtalo/drawings/export/`. The service's own records (revisions, baselines, previews) stay in its private job folder.
- `canvas_open` takes `file` with `folder` to open a drawing already in a project's `.crtalo/drawings`, for example after cloning a repository.
- `list` takes `folder` to list that project's drawings, including files that no one has opened yet.

### Changed

- **File > Embed images in file** is now **File > Single file**, the same name as the box in Save As. Both set one per-drawing setting: while it is on (✓), every save, version and recovery copy keeps the images inside the drawing file. Resting the pointer on it explains what it does and that older builds can't open these files. Turning it on or off is still one undo step.
- A drawing made through MCP without `folder` stays in Crtalo's private job folder, and the answer warns that the agent should pass `folder`.
- Exports of a project drawing are named `<name>-<label>-<nnn>.<ext>` in the project's export folder, and their answers give `relative_path`.
- `place` may read images from the drawing's own `.crtalo/drawings` folder, so an export can be placed and annotated.
- The **More tools** (…) and brush menus look like the Insert menu: body-size names, icons in a fixed column, shortcuts as keycaps, and a wider More tools menu.

### Removed

- **File > Save as single file…** and its shortcut Ctrl+Alt+Shift+S. Tick **Single file** in Save As (Ctrl+Shift+S) instead; the box starts as the drawing's own setting. Ctrl+Alt+Shift+S now does nothing, and Ctrl+Alt+S still saves a named version.
- The Ctrl+Shift+I shortcut for embedding images. **File > Single file** has no shortcut.

### Upgrade notes

- Run `/reload` in OpenCode chats so they see the new `folder` and `file` arguments.
- Existing MCP drawings stay in the job folder; nothing is moved. Drawings keep their Single file setting; only the menu item's name and two shortcuts changed.

## [0.3.0] - 2026-12-10

### Added

- One-line installers: `install.sh` for Linux x86_64 and macOS arm64/x86_64, and `install.ps1` for Windows x64. Each downloads the GitHub Release asset, verifies it against `SHA256SUMS.txt`, and installs it for the current user. Both scripts are attached to every release, so `releases/latest/download/install.sh` and `.../install.ps1` always resolve.
- The drawing saves which presenter bar a presentation starts with (Full, Pages or Hidden), set from **File > Presenter bar** and the MCP `scenes` tool's `slides.controls`.
- While presenting, **H** (or the bar's ▾ button) cycles the presenter bar through three modes: Full, Pages (only the slide navigation) and Hidden (no bar, with a hint that H shows it). The change is for that presentation only: nothing is saved and there is no undo step.
- Crtalo checks for a newer release once a day when it opens. When one exists, the Updates dialog opens with its release notes, **Install** and **Cancel**, and **Skip this version**. If you are busy (another dialog open, or presenting), a small **Update X available** pill waits in the top bar instead. Turn the check off with **Settings > Check for updates when Crtalo opens**.
- After an update installs, the dialog shows **What's new** with the release notes, then **Restart now** or **Later**.

### Changed

- **Settings > Check for updates** checks at once and shows the result in one dialog: Checking, Up to date, the new version with its release notes, then one progress bar while it installs. Help no longer has its own **Check for updates…** button, and the dialog's separate **Check now** step is gone.
- AI has one entry: Ctrl+K, the **AI** button, or **Ask AI** on the region or selection bar. One agent with every headless MCP editing tool and the crtalo skill picks draw, diagram, annotate or tidy itself. Scope limits it: nothing selected is the whole canvas, a selection is its bounds plus a margin, and a marked region is that region. The **Beautify** button, its Ctrl+Enter and Shift+C shortcuts, the Draw/Annotate/Diagram/Tidy tabs and the canned clean-up prompt are removed. Deterministic **Tidy** (no AI) stays as a button on the region bar, which now also appears for a selection as **Tidy · Ask AI**. The guided tour and tutorials describe the new entry.
- README is now a short landing page: what Crtalo is, install, AI and agent setup, and links. The reference material moved to `docs/`, indexed by `docs/README.md`, with new guides for installing, AI and agents, and building from source.
- While presenting (F5), the laser pointer is always on: dragging draws a laser trail and a click goes to the next slide. Q no longer toggles a laser, and the presenter bar's Laser button is gone. A presentation never changes the editor's tool, so the tool you had selected before F5 is still selected after Esc. Outside presentation, Q and the toolbar's Laser tool work as before.

### Fixed

- Release notes in the update dialog were only GitHub's "Full Changelog" link. Releases now publish this version's CHANGELOG.md section, and the updater reads CHANGELOG.md when a release's notes are empty or generated, listing every version you skip over.

### Upgrade notes

- Nothing to do outside the app. Crtalo now reads the GitHub release list once a day when it opens (it never installs without you); turn that off in Settings if you prefer manual checks.
- Run `/reload` in open OpenCode chats after updating, so they see the `scenes` tool's new `slides.controls` option.

## [0.2.1] - 2026-12-09

### Added

- `generate_image` AI tool and removed the 15-minute cap on AI runs.
- Prebuilt GitHub Release updates in **Check for updates…** and `crtalo update`: `stable` installs (including Windows setup wizard, macOS `.dmg`, and Linux tarball installs without a source checkout) now download and SHA-256 verify published release archives directly instead of requiring a local Rust build.
- MIT `LICENSE` and `.github/CODEOWNERS`.

### Changed

- Scaled UI elements for smaller screens, prevented panel overlaps, and auto-closed the AI panel on submit.
- Added in-place table cell editing, file previews in the Open dialog, and selection cleanup.

### Upgrade notes

- Nothing to do outside the app. Use **Help → Check for updates…** (or `crtalo update`) to upgrade.

## [0.2.0] - 2026-12-09

### Added

- PDF with one page per scene. `export` takes `pages: "scenes"` for a PDF (`--pdf-pages scenes` on the command line), and the Export dialog offers **Pages: One page / Per scene** for a PDF of a drawing with scenes. Each page is what presentation mode shows for its scene: the scene's rectangle with the same margin, everything inside it drawn, and the page keeps the scene's proportions. Pages follow scene order, each is bookmarked by its scene's label (or "Scene n"), and the fonts are shared across pages. The export says how many elements no page draws. Up to 30 scenes; PDF only, for the whole drawing, not with the app window.
- Install, update, rollback, doctor and uninstall commands. `crtalo install` puts a managed copy of the program in a fixed place and keeps the previous build for rollback. `crtalo update` builds and installs a signed release tag, `crtalo rollback` goes back to the previous build, `crtalo doctor` checks the installation, and `crtalo uninstall` removes the program and integration files and keeps your data unless you ask otherwise.
- `bin/install` for Linux and macOS, and `bin\install.ps1` for Windows. Both build a release version and hand over to `crtalo install`.
- `crtalo service install`, `uninstall`, `start`, `stop`, `restart` and `status`, for a background service that starts at login: a systemd user unit on Linux, a LaunchAgent on macOS and a logon task on Windows.
- `crtalo migrate`, with `--status`, `--dry-run` and `--json`. Settings files carry a data version, and an upgrade takes a snapshot of your settings and recovery copies before it changes anything. Older builds do not write a file that a newer build has upgraded.
- `crtalo --version` (and `-V`), which prints the version, the commit and the platform.
- macOS and Windows support in the code. It type-checks on Linux; building and running it on real machines is still to be confirmed.
- Feature tags on drawings. A drawing that uses a feature an older build does not know opens read-only in that build, with a note that says what to update. Viewing and export still work, and autosave is off.
- A Crtalo app icon: SVG and PNG for Linux, with an `.icns` for the macOS app bundle and an `.ico` for the Windows program.
- The Help menu's **Check for updates** entry. It checks only when you ask.
- Slideshow video: `export` with `style: "slides"` (MP4 or GIF with scenes) shows the finished drawing and glides between scenes, each on screen for its slide time, with nothing drawn. `scene_hold` is then the seconds on screen (0.5 to 120), and `seconds` sets the total by scaling every slide. The command line takes `--replay-style slides`.
- Slides in the editor. The replay bar has a **Draw / Slides** chip (shown for a replay that follows scenes): Slides hides the speed presets, the Hold stepper becomes **Slide time**, and switching keeps the scene you are in. The Export dialog has **Style: Draw / Slides** under Camera for MP4 and GIF. In Slides, **Own times** (each scene's own slide time) or **Length** sets the length, a **Slide time** field overrides every scene, and the duration preview is the slides' length. Pen tip is not offered, since nothing is drawn. The Scenes panel has **Show for** on each scene and **Slide time** for the drawing (`meta.slides.show_for`); **Auto** gives back the default, five seconds.
- Scene slide times: a scene can set `show_for` (seconds on screen as a slide, 0.5 to 120, default 5 through the drawing's `meta.slides.show_for`). The `scenes` tool sets it per scene, and `slides: {show_for, auto_advance, loop}` sets the drawing's slide settings, which are saved with the drawing.
- Presentation auto-advance. File > Present > Auto-advance (saved with the drawing, one undo step) moves the show on after each slide's time. The presenter bar has a play/pause button, a slide-time stepper, a Loop toggle and a thin progress line, and P pauses or resumes the clock. The clock holds during a replay (R) and for 2 seconds after the last laser point. Without Loop the show stops on the last slide with "End · Esc to exit".

### Changed

- Shapes are drawn exactly by default: a new rectangle, ellipse or diamond starts in the Clean hand, and the MCP `shapes` tool gives its boxes and arrows Clean outlines in every mode. The pen still writes in the Sketch hand; the HAND row still offers Clean, Careful, Sketch, Loose and Mine, a hand picked for shapes is remembered for the next one, and a `hand` argument on `shapes` still makes a hand-drawn diagram.
- The data, config, state and cache folders are unified in one module, `src/paths.rs`, which every part of the app uses. On Windows and macOS they follow the usual system folders. On Linux the paths do not change, so an existing installation keeps its files where they are.
- The install script is now a thin wrapper: the install logic lives in the program, so Linux, macOS and Windows share one implementation and its tests.
- The launcher entry, the icon and the OpenCode skill are written from the installed program, not from the checkout, so they stay valid after the checkout moves or is cleaned.
- The Insert menu shows the keyboard key beside every action that has one (Backtick, U, I). Image, Code card and UI components are no longer repeated in the toolbar's More menu, so each action has one home.
- The **AI** button has moved out of the top-right corner and joined **Beautify** in one AI cluster in the bottom-right corner, beside **?**. The top-right pill is now Settings (⚙) alone, so AI and app preferences are no longer side by side. The button still counts the working jobs (`AI · 2`) and now lights up while they run. Ctrl+K and Ctrl+Enter are unchanged.
- The File menu's recent drawings are named by their titles, not their file names, so drawings saved as `drawing.rune-canvas.json` no longer all read "drawing". Each row also shows a small preview and how long ago it was opened, and the menu is wider. The Open dialog's preview cards use the same names.
- Keyboard shortcuts for every remaining Insert item (both direct shortcuts and `/` quick-insert chords), toolbar tools (`B` Stamps, `X` Scene, `1`/`2`/`3` brushes, `[`/`]` stroke width), File menu (`Alt+F` and per-row shortcuts), canvas arrangement (Flip, Lock, Hide, Align, Distribute, Match size, Zoom), and app panels (`Ctrl+,` Settings, `Shift+L` Layers, `Ctrl+Shift+E` Export, `Ctrl+R` Replay, `Ctrl+H` History, `F1` Tutorials).
- `canvas_open` with an `id` and a `mode` switches the saved drawing to that mode and reports it as `mode`. The mode is saved with the drawing, and the revision does not change. Without `mode` the saved mode stands, as before.
- An element id and a group name cannot be the same word. A change that would make one (a group named after an element, or an element named after a group, in either order) is refused with a message that says so. A clash a drawing already has is left alone.
- A paced MP4 or GIF (a length worked out from `speed`, or a slideshow's slides) that runs past 60 seconds says so in the export answer's `notes`, and that `seconds` gives a fixed length.
- Export file names come from one rule for every format, with the crop and the scope (`export-drawing-scenes-001.mp4`). A test pins it for video as well as stills.
- A PDF with one page per scene is much smaller. A picture that several pages draw is stored once instead of once per page, and each page leaves out what does not reach it, so no page carries the whole drawing in its content. A three-scene drawing with one photo went from 4.6 MB to 1.5 MB, and the pages look the same. Single-page PDFs are byte-for-byte unchanged, except one that draws the same picture twice, which now stores it once.

### Fixed

- The Laser pointer's drag panned the canvas, as if the hand tool were held: the drawing slid under the pointer instead of a trail being left. A laser drag now records only its fading trail, and the trail redraws with the pointer and fades away by itself instead of freezing until the next event. The viewport, the document and undo are untouched.
- Scene crops: `look` with a scene id, and `export` with a scene crop or scope, framed the wrong place for any scene that is not at the top-left corner of the drawing. Each now frames exactly its scene, `[x, y, w, h]`.
- `place` with `chart` as a JSON object sent as a string (the form some MCP clients use) is read as that object, not as source text. `chart_edit` takes the same object as its whole `source`.
- The replay bar runs past the window below about 1100 px. Below 1240 px, where the one-row bar no longer fits beside the bottom-left view controls, it takes the window's width (up to 900 px), sits above the view controls and the status, and sets its controls in two rows over the track. Wide windows keep the one-row layout.
- The Scenes panel's stepper rows were out of line where a row had an extra **Auto** button. Every row's − / value / + now sits in the same columns, with Auto in a fixed slot on the right.
- The presenter HUD spilled Loop, Replay, Laser and Exit out of its panel when a scene had a long label. The HUD is now at most 720 px and fits a window down to 800 px; the counter takes the room the controls leave and truncates, and below 680 px it shows only "n / m".
- Renderers and other child processes start after Crtalo is updated while it is running. On Linux they run `/proc/self/exe`, which is the build that is running, instead of a path that reads `(deleted)` once the file is replaced.
- `place` with one number as `box` makes a code card and a chart that wide. Before, both came out square. Code keeps its natural height and a chart its default shape.
- A scene caption no longer repeats the number when the label already starts with it: `1. Hand-drawn` under scene 1 is shown alone.
- Auto-made ids no longer take a name that a group already holds. After `callouts` on a chart, a `pins` call on the same chart was refused with "would be both an element id and a group name"; the callout's group now keeps its name and the pins get their own ids. Generated `grp_` group names skip element ids the same way.
- Scene slide settings no longer make the next MCP call report a drawing conflict. Setting a scene's `show_for` or the slides settings made every later call on that drawing fail with "the document and revision record disagree", and recovery could not repair it. The revision record now carries the same feature tags as the file. Drawings already in that state load again.
- The replay bar overlapped the view controls at the bottom left, and with the Draw and Slides chip its last buttons ran past its edge. It is wider for a replay that follows scenes and starts clear of the view controls.
- Changing dash, font, text alignment, text colour, opacity, fill angle, roughness, or markdown card contents now invalidates cached render tiles immediately instead of showing stale styling, and changing a text element's font, font size, or label expands its box so large text no longer disappears.

### Upgrade notes

- A drawing that already uses one word for an element and a group still opens and can be edited. Only a change that makes a new clash is refused.
- Drawings without slide settings are saved byte-for-byte as before. A drawing that sets `show_for` or `meta.slides` is marked with the `scene-slides` feature tag, so an older build opens it read-only rather than dropping those fields.
- Run `bin/install` once from your checkout to move to the managed install. After that, use `crtalo update` (or Help > Check for updates in the app).
- If you already run the headless service from a hand-written systemd unit, `crtalo service install` adopts it: it writes the managed unit in its place and keeps the same port and token file. A unit you have customised is left alone, and the command tells you so.
- The folder `~/.local/share/crtalo/previous` (written by the older install script, about 340 MB) is no longer used. It can be deleted. Crtalo never deletes it for you.
- OpenCode chats: run `/reload` after the update, so chats see the current tool list. Chats that were already open keep their old tools until you do.
- The recent list (`recent.json`) keeps each drawing's title. Lists from before this change still load; their titles are filled in the first time the File menu or the Open dialog opens. Nothing to do.
- Restart any open Crtalo windows, and restart the service with `crtalo service restart`, to run the new version.
