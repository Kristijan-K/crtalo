# Animated flow on connectors

Low-level design, 2026-12-19, `main` at `dc8c3ec`. Index and handoff contract: [five-features.md](five-features.md).

## 1. What and why

Moving dots or dashes along arrows show which way requests, data or money flow, and in what order.
draw.io has it ("Flow animation"); Crtalo can do better because it already has a timeline:
flows can **start when a scene starts**, appear in **replays and MP4/GIF**, and export as an
**animated SVG** that plays in a README.

Decisions:

1. Flow is a **style property of a connector** (`Style.flow`), so copy/paste style carries it and
   `canvas.revise` sets it like `dash`.
2. Particle positions are a **pure function of (connector path, flow settings, seconds)**. The editor,
   presentation, replay and video all sample the same function; nothing is stored per frame.
3. The editor **never re-rasterizes tiles to animate**. The static connector stays in its tile; the
   moving particles are an overlay drawn each frame, like the laser trail.
4. Still exports (PNG, PDF, static SVG) draw **no particles** by default; an export option can draw
   them frozen at t = 0. Animated SVG is opt-in.
5. Respect people: a Settings switch **Animate connector flow** (default on), and the editor stops
   animating while the window is idle for 60 s, during drags, pans and zooms.

## 2. Data model (`src/scene.rs`)

```rust
/// Particles moving along a connector. Absent means no flow.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Flow {
    #[serde(default, skip_serializing_if = "FlowLook::is_default")]
    pub look: FlowLook,                 // dots (default) | dashes | comet | pulse
    /// World units per second along the path. 5..=1000, default 90.
    #[serde(default = "flow_speed")]
    pub speed: f32,
    /// World units between particles. 8..=2000, default 36. `pulse` ignores it (one particle).
    #[serde(default = "flow_spacing")]
    pub spacing: f32,
    #[serde(default, skip_serializing_if = "FlowDirection::is_default")]
    pub direction: FlowDirection,       // forward (start→end, default) | reverse | both
    /// Particle colour; absent = the connector's stroke. `#rrggbb` or `$token`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// Particle size as a multiple of the stroke width. 1..=6, default 2.2.
    #[serde(default = "flow_size")]
    pub size: f32,
    /// Scene ids during which the flow runs in presentations and scene replays. Empty = always.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scenes: Vec<String>,
    /// Seconds after its scene starts (or after the connector is drawn in a replay) before the
    /// flow starts. 0..=60, default 0. Lets a slide show A→B, then B→C.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub delay: f32,
}
names!(FlowLook { Dots = "dots", Dashes = "dashes", Comet = "comet", Pulse = "pulse" });
names!(FlowDirection { Forward = "forward", Reverse = "reverse", Both = "both" });
```

`Style` gains `#[serde(default, skip_serializing_if = "Option::is_none")] pub flow: Option<Flow>`.

- **Validation** (`validate_element`): `flow` only on `line`/`arrow`; finite numbers inside the
  ranges; `color` valid (`valid_color` or a `$token`); `scenes.len() <= 64`, each id ≤ 128 chars.
  `validate_binding`-style check: each scene id exists **or** is dropped on save with a warning
  (scenes get deleted; a dangling id must not make the document invalid). Put the cleanup in the
  same place that removes deleted ids from bindings.
- **Feature tag** `CONNECTOR_FLOW_FEATURE = "connector-flow"`, added when any element has
  `style.flow`. `tests/fixtures/drawing-fields.txt`: `style.flow` and each subfield.
- **Compile-enforced edits** (exhaustive destructures of `Style`): `Style::default`
  (`scene.rs:772`), `render/mod.rs` `fingerprint` (`:1426-1488`), `spatial.rs` `hash_element`
  (`:133-229`), `geometry.rs` `ink_key` (`:1626-1668`), plus `Style {` literals in
  `boolean_ops.rs:944`, `compat_tests.rs:32`, components tests. In `fingerprint` and `ink_key`
  hash `flow` (changing it must redraw); the hash must **not** include time.
- `merge/references.rs` `TEXT_PATHS` (`:167-221`): add `style.flow.look`, `.direction`, `.color`,
  `.scenes[]`, and the fixture at `:225-257`.
- Named styles (`components.rs:365`): out of scope; `NamedStyle` does not carry `route` either.

## 3. The flow engine (`src/flow.rs`, new, pure)

```rust
pub struct FlowPath { pub points: Vec<Point>, pub cumulative: Vec<f32>, pub length: f32 }
impl FlowPath { pub fn new(shaft: &[Point]) -> Self; pub fn at(&self, s: f32) -> (Point, f32 /*angle*/) }

pub struct Particle { pub at: Point, pub angle: f32, pub radius: f32, pub alpha: f32, pub dash: Option<(Point, Point)> }

/// The particles of one connector at `seconds` of flow time (time since this flow started).
/// Deterministic; never allocates more than MAX_PARTICLES.
pub fn particles(path: &FlowPath, flow: &Flow, stroke_width: f32, seconds: f32) -> Vec<Particle>;

/// When a connector's flow is running at document time `t`, and its local flow time.
pub fn flow_time(flow: &Flow, clock: &FlowClock, t: f32) -> Option<f32>;
pub enum FlowClock<'a> { Always, Scenes { starts: &'a [(String /*scene id*/, f32 /*start*/, f32 /*end*/)] }, DrawnAt(f32) }
```

- **Path**: the visible shaft from `geometry::connector_shaft(path, kinds, trims)` (`geometry.rs:836`)
  on `arrow_points_with` (`:368`), so particles stop at the arrowhead instead of running into it.
  `FlowPath::at` is binary search on `cumulative` (`along` at `:802` is linear and returns no
  angle; keep it, add this).
- **Phase**: `phase = (seconds * speed).rem_euclid(spacing)`; particle k at
  `s = phase + k * spacing` for `s < length`. Reverse uses `length - s`; both = two streams offset by
  half a spacing. `MAX_PARTICLES = 400` per connector (raise spacing when exceeded).
- **Looks**: `dots` = filled circle radius `size * stroke_width / 2`; `comet` = a head dot plus 4
  trailing dots at `spacing*0.06` steps with alpha 0.8 → 0.15; `dashes` = segment of length
  `spacing * 0.45` along the path (drawn as a short polyline, so it bends round elbow corners);
  `pulse` = one dot per traversal, `period = length / speed`, plus a 0.4 s pause at the end.
- **Fade**: a particle within `spacing / 2` of either end fades with `alpha = d / (spacing / 2)`, so
  particles never pop.
- Using **absolute seconds** makes segmented video renders (`--replay-from`, `segments.rs`) join
  without a jump.

Unit tests: `particles_are_spaced_evenly_along_an_elbow_path`,
`particles_never_pass_the_arrowhead`, `reverse_mirrors_forward`,
`phase_is_continuous_across_a_segment_boundary` (t = 9.9999 vs 10.0),
`the_particle_count_is_capped`, `a_zero_length_path_has_no_particles`,
`flow_time_waits_for_its_scene_and_delay`.

## 4. Editor (tiled view)

- **Static shaft**: unchanged, drawn into tiles.
- **Overlay**: new `fn flow_overlay(s) -> El` in `src/view/canvas.rs`, mounted in `canvas-overlays`
  next to `laser` (`:1343`, mounted at `:284`). One uncached `canvas(Shape)` with all particles of
  all visible flowing connectors batched into as few fills as possible (one path per colour).
  World→screen with the camera transform the overlay layer already uses
  (`live_offset(s.camera.pan_delta())`, `:250-253`) plus the current zoom.
- **Cache**: `AppState.flow_cache: FlowCache { revision: u64, items: Vec<(String /*id*/, FlowPath, Flow, f32 /*stroke width*/, [f32;4] /*bounds*/)> }`,
  rebuilt only when the document revision changes. Each frame: cull by bounds against the
  viewport, then `flow::particles` for the survivors. Cap 300 flowing connectors per frame (warn
  once in the status line "Too many animated connectors; showing 300").
- **Clock**: `AppState.flow_clock_start: Instant`; editor flow time is `now - start` for every
  connector (`FlowClock::Always`, ignore `scenes`/`delay` in the editor, so people see it working).
- **Wake**: in `app::poll` (`src/app/mod.rs:1361`), when the flow cache has any item in view and
  `settings.animate_flow` is on and the window is not idle: `tx.wake_after(33ms)` (30 fps) and
  report the overlay as changed. Add the overlay to `live_overlays_clear()` (`mod.rs:1091`) the way
  `laser_trail` is (`:1098`) **or** hide the overlay during live pan/zoom; choose hide (cheaper, no
  flicker risk), and resume when the camera settles.
- **Idle**: no input for 60 s pauses the animation (frozen at the current phase, still drawn).
  Any input resumes.
- **Selection**: while a flowing connector is being dragged, the active-dependents layer
  (`tiles.rs:1706`) redraws it; the overlay skips ids in the active set and the active layer draws
  their particles using the same function, so particles follow the drag.

## 5. Presentation

Slides render through the full `render::document` (`canvas.rs:235`), not tiles.

- Add `flow: Option<FlowFrame>` to the render options that `render::document` takes (the struct the
  presentation path passes; find it at `render/mod.rs:492`), where
  `FlowFrame { seconds: f32, clock: FlowClock }`. When `Some`, `render::document` appends
  particles after each flowing connector in paint order (so a box drawn over the arrow still hides
  them).
- `FlowClock::Scenes` uses the presentation's slide start instants: a flow with `scenes` runs only
  while one of its scenes is the current slide, with local time from that slide's start plus
  `delay`. Without `scenes` it always runs.
- `presentation_busy` (`src/app/present.rs:1147`) returns true while the current slide shows any
  running flow; `tick_presentation` (`:699`) wakes at 33 ms in that case.

## 6. Replay, MP4 and GIF

- `ReplayPlan::moment` (`src/replay.rs:1460`) and `scene_frame::frame` (`src/scene_frame.rs:25`)
  produce a `Document` at time t. Particles are not document content, so thread a `FlowFrame`
  through `app::replay_frame` (`src/app/mod.rs:1325`) to the renderer alongside the frame document.
- **Clock in replays**: a connector's flow starts when its replay reveal finishes
  (`FlowClock::DrawnAt(t_drawn)`; the connector reveal is at `replay.rs:852-880`, record the end
  time per connector id in the plan: `ReplayPlan.drawn_at: HashMap<String, f32>`). In a scene
  replay (`ScenePlan`), `scenes` and `delay` work as in presentations using `scene_starts()`
  (`scene_plan.rs:239`).
- Finished-document frames (after `duration`) keep animating until the video ends (the overview
  hold shows a living diagram).
- Video needs nothing else: `--video` frames are rendered at fixed virtual time steps; GIF is
  converted from the MP4 (`render.rs:426`).
- Export flag `flow: bool` (default **true** for MP4/GIF when any connector has flow) so a person can
  turn it off; passed to the child as `--replay-flow off` and kept by `segments::shared_arguments`.

## 7. Still and animated exports

- `ExportRequest` (`src/canvas_api/mod.rs:329`) gains `flow: FlowExport { Off, Still, Animate }`;
  default `Off` for PNG/PDF/SVG. `Still` draws particles at t = 0 (PNG through the window path with
  `FlowFrame{seconds:0}`, SVG/PDF as `<circle>`/`<path>` elements). `Animate` is SVG-only (refused
  for others with a clear message).
- **Animated SVG** (`src/export/mod.rs`, after `connector` at `:544`): for each flowing connector
  emit the shaft path once in `<defs>` with an id, and per particle a `<circle r=.. fill=..>` with
  `<animateMotion dur="{length/speed}s" repeatCount="indefinite" begin="-{k*spacing/speed}s"
  keyPoints/keyTimes for reverse><mpath href="#flow-{id}"/></animateMotion>`. Comet = 5 circles;
  dashes = a `<path>` overlay with `stroke-dasharray` and an `<animate attributeName="stroke-dashoffset">`.
  `scenes`/`delay` are ignored in SVG (always running). SMIL plays inside `<img>` in browsers and on
  GitHub, which is the point.
- **PDF must ignore it**: PDF is made from the SVG text (`export/files.rs:130`); build PDF with
  `flow` forced to `Off`/`Still`, never `Animate`, and add a test that `pdf.rs` never sees
  `<animateMotion>`.
- **Fix in passing**: `export::connector` (`:563`) calls `stroke_path` without a dash, so dashed
  connectors export solid today. Use `stroke_path_dashed` with `dash_array` (`:240`). Separate
  commit, own test `a_dashed_connector_exports_dashed_in_svg`.

## 8. Editor UI

- Style panel "More" for connectors (`src/view/style_panel.rs:1155-1263`): new group **FLOW** after
  ROUTE: an `icon_choice_row` (`:302`) **Off · Dots · Dashes · Comet · Pulse**; when on, a
  **Direction** row (→ ← ↔), a **Speed** row of three chips **Slow (40) · Normal (90) · Fast (200)**
  plus the `slider` (`:338`) under More, and **Colour** using the existing colour row pattern.
  Keys `style-flow-<look>`, `style-flow-dir-<d>`, `style-flow-speed-<preset>`.
- Commands in `src/app/style.rs` next to `set_dash` (`:279`): `set_flow_look`, `set_flow_direction`,
  `set_flow_speed`, `set_flow_color`, all through `fn apply(on_style, on_defaults)` (`:105`) so the
  defaults for new connectors follow, as dash does. `Defaults` (`command.rs:75`) gains `flow`.
- Scenes: in the Scenes panel, a selected scene row offers **Flows in this scene…** which lists
  connectors and toggles membership (writes `flow.scenes`). Small; can ship after the rest.
- Settings → Drawing & input: **Animate connector flow** (`ai::Settings.animate_flow: bool`,
  default true, `#[serde(default = "yes")]`).
- Command palette: "Toggle connector flow animation" (setting), "Add flow to selected connectors".

## 9. Script API

- `canvas.shapes` arrows (`src/canvas_api/shapes.rs` `ARROW` `:50-60`, parse `:449-510`): new key
  `flow`: `true` (defaults), `false`, or an object `{look, speed, spacing, direction, color, size,
  scenes, delay}`. Unknown keys refused with the list.
- `canvas.revise` `style` (`revise.rs:437-528`): `flow` with the same forms; refused on
  non-connectors (`:481-486`).
- `canvas.query`/`get_state` (`query.rs:87`, `:175`, `:326`, `:543`): report `flow` and allow
  filtering `has_flow`.
- `crtalo.export`: `flow: 'off' | 'still' | 'animate'` (parse in `export_orch.rs:180-204`).
- Schemas in `schema.rs` (`:442-453` shapes arrows, `:210-225` revise style; extend
  `revise_style_exposes_the_editor_style_fields` at `:1666`).
- `functions_doc.rs` example: a three-box pipeline with `flow:{look:'comet', scenes:['s2']}` and an
  export with `flow:'animate'`.
- Skill: `skills/crtalo/architecture.md` (when to use flow: request paths, data pipelines; keep it to
  the arrows that matter), `presentations.md` (sequencing flows by scene), `export-and-replay.md`.

## 10. Performance budget

- Editor: ≤ 1.5 ms per frame for 300 flowing connectors × 20 particles on the reference machine
  (measure with `crtalo-pan-bench.sh` style timing; add a bench case in `bench/`).
- Zero tile invalidations caused by flow: test `flow_never_changes_a_tile_key_over_time` (render
  the same document at t = 0 and t = 1.3 in the tiled path; slice keys equal).

## 11. Not in this change

- Flow along freehand strokes; flow on lanes.
- Per-particle labels (e.g. "JSON"), particle icons.
- Flow in `NamedStyle`.

## 12. Work packages

| Id | Title | Owns | Depends | Size |
|---|---|---|---|---|
| **CF1** | Data model + flow engine | `src/scene.rs` (Flow, Style.flow, validation, tag), `src/flow.rs` (new), compile-enforced hash/literal edits, `drawing-fields.txt`, `merge/references.rs` paths | – | medium |
| **CF2** | Editor overlay + presentation + style panel + setting | `src/view/canvas.rs` (overlay), `src/app/mod.rs` (poll, flow cache), `src/app/present.rs`, `src/render/mod.rs` (FlowFrame in `document`), `src/view/style_panel.rs`, `src/app/style.rs`, `src/app/command.rs` (Defaults), `src/ai.rs` (setting), `src/view/modal.rs` (settings row), `src/app/action_registry.rs` | CF1 | hard |
| **CF3** | Replay, MP4/GIF | `src/replay.rs` (drawn_at), `src/scene_frame.rs`, `src/app/mod.rs` (`replay_frame` only), `src/app/headless.rs` (`--replay-flow`), `src/canvas_api/segments.rs`, `tests/headless_render.rs` (flow frames differ over time; segments continuous) | CF1, and CF2's `FlowFrame` in `render::document` | medium |
| **CF4** | SVG/PDF export + script API + dash export fix | `src/export/mod.rs`, `src/export/files.rs`, `src/canvas_api/{shapes,revise,query,schema,functions_doc}.rs`, `src/canvas_api/headless/export_orch.rs`, `src/canvas_api/mod.rs` (ExportRequest) | CF1 | medium |
| **CF5** | Docs + skill | `docs/features.md` (new "Animated flow" section), `skills/crtalo/{architecture,presentations,export-and-replay,function-reference}.md`, `CHANGELOG.md` | CF2–CF4 | mechanical |

CF2 lands before CF3 (CF3 uses `FlowFrame`). CF4 runs in parallel with CF2.
Acceptance: a three-box pipeline with comet flow on two arrows, the second in scene 2 with
`delay: 0.5`, animates in the editor, starts on cue in the presentation and the MP4, exports as an
SVG that animates in Firefox and Chromium, and a PDF that does not contain `animateMotion`.
