# Element Effects, Richer Connector Flows & Presentation Click Highlight

Low-level design, 2026-12-23, `main` at `fe6944b6`. Builds directly on [connector-flow.md](connector-flow.md).

---

## 1. What and why

Connector flow (`Style.flow`) proved the architecture: pure time-driven vector overlays that work identically in the editor, presentations, replays, and MP4/GIF videos without re-rasterizing tiles or polluting still exports.

This design extends that foundation in three cohesive directions:

1. **Richer connector flows** — variable-width traveling ribbons (`surge`), true curve-hugging tapered beams (`beam`), directional chevrons (`chevrons`), draw-and-erase tracers (`tracer`), luminous halos (`glow`), plus optional start-to-end colour gradients (`end_color`) and rhythmic width pulsing (`width_pulse`).
2. **Attachable effects for any element (`Style.effect`)** — outline orbits, sonar ripples, breathing halos, diagonal sheen sweeps, continuous self-drawing paths (e.g. a hand-drawn spiral endlessly tracing itself), chasing vortex windows, hand-drawn "living ink" boil, subtle motion (`breathe`, `float`), and text highlighter wipes. Supports scene gating, delays, and deterministic **arrival triggers** (a node reacts when an incoming connector pulse arrives).
3. **Interactive click-to-pulse / click-to-glow during presentations** — clicking any content element while presenting fires an immediate pulse ripple or toggles a sustained spotlight glow (without advancing the slide), while clicking empty canvas still advances slides. Ephemeral presentation state only; never mutates the document.

### Architectural invariants

1. **Pure & deterministic**: Every effect frame is a pure function of `(element geometry, style, document bindings, seconds, clock)`. Editor, presentation, replay, and segmented MP4/GIF renders (`--replay-from`, `segments.rs`) always agree with zero seam jumps.
2. **Zero tile re-rasterization for overlay effects (Tier A)**: Static elements stay in cached `TileSource` textures; overlay effects (`orbit`, `ripple`, `glow`, `sheen`, `vortex`, `highlight`, plus all connector flows and presentation click highlights) batch into the uncached overlay layer (`src/view/canvas.rs`).
3. **Targeted tile exclusion for live-transform effects (Tier B)**: Effects that replace or transform the element itself (`trace`, `boil`, `breathe`, `float`) exclude *only* those animated element IDs from static tiles (reusing the `active_move_excludes` path in `src/render/tiles.rs`) and draw them on the live overlay, leaving the rest of the canvas cached.
4. **Motion-only**: Still exports (PNG, SVG, PDF, Copy as PNG, `canvas.look`) pass `flow: None` and render the clean static drawing with no particles, rings, or mid-trace clipping.
5. **Respect people & frame budgets**: Respects `settings.animate_flow` (relabeled "Animate flows & effects" in UI; keep serde field name `animate_flow` for compatibility), pauses after 60 s idle in the editor, hides overlay during live pan/zoom, and enforces hard per-frame caps.

---

## 2. Data model (`src/scene.rs`)

### 2.1 Extended connector `Flow`

Extend `FlowLook` and add two backward-compatible optional fields to `Flow` (`src/scene.rs:1255-1309`):

```rust
names!(FlowLook {
    Dots = "dots",
    Dashes = "dashes",
    Comet = "comet",
    Pulse = "pulse",
    Surge = "surge",       // Variable-width traveling ribbon (thin -> wide crest -> thin)
    Beam = "beam",         // True curve-following tapered polygon needle
    Chevrons = "chevrons", // Directional '>' chevrons aligned to tangent angle
    Tracer = "tracer",     // Draw-and-erase lit segment ("snake") gliding start -> end
    Glow = "glow",         // Multi-layer translucent halo pulse
});
```

New fields on `Flow`:

```rust
    /// Optional end colour for a start->end gradient along the shaft. `#rrggbb` or `$token`.
    /// Absent keeps a uniform `color` (or stroke colour).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_color: Option<String>,
    /// Sinusoidal thickness modulation amplitude (0.0..=1.0, default 0.0).
    /// At 1.0, width breathes between 0.5x and 1.5x along the travel cycle.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub width_pulse: f32,
```

Validation additions in `valid_flow` (`src/scene.rs:2151`):
- `flow.end_color.as_deref().is_none_or(valid_flow_color)`
- `flow.width_pulse.is_finite() && (0.0..=1.0).contains(&flow.width_pulse)`

### 2.2 Generic element `Effect`

Add `EffectKind`, `EffectTrigger`, and `Effect` in `src/scene.rs` right below `Flow`:

```rust
names!(EffectKind {
    // Tier A — pure overlay (zero tile invalidation)
    Orbit = "orbit",         // Comet/dash orbiting the element's closed outline
    Ripple = "ripple",       // Concentric contour rings expanding outward and fading
    Glow = "glow",           // Breathing multi-layer halo around contour or freehand strokes
    Sheen = "sheen",         // Diagonal specular light band sweeping across bounds
    Vortex = "vortex",       // Chasing lit window sliding endlessly along open/closed paths
    Highlight = "highlight", // Translucent marker bar wiping across the element
    // Tier B — live element (tile-excluded while animating)
    Trace = "trace",         // Continuous self-draw loop (0->100%, hold, fade/erase, repeat)
    Boil = "boil",           // Classic hand-drawn living-ink wiggle (3 jitter seeds @ 6 fps)
    Breathe = "breathe",     // Rhythmic subtle scale pulse (1.0 -> 1.0 + 0.04*intensity)
    Float = "float",         // Gentle vertical sinusoidal hover (±4*intensity world units)
});

names!(EffectTrigger {
    Always = "always",   // Runs continuously (gated by `scenes` + `delay` in slides/replays)
    Enter = "enter",     // One-shot animation when scene starts (or after drawn in replay)
    Arrival = "arrival", // One-shot burst whenever a bound incoming flow pulse arrives
    Click = "click",     // Fires on click in presentation mode (never advances slide)
});

/// Visual animation effect attached to any element. Absent means no effect.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Effect {
    #[serde(default, skip_serializing_if = "EffectKind::is_default")]
    pub kind: EffectKind,              // default: Glow
    #[serde(default, skip_serializing_if = "EffectTrigger::is_default")]
    pub trigger: EffectTrigger,        // default: Always
    /// Cycles per second (or path speed multiplier for Orbit/Trace/Vortex). 0.1..=5.0, default 1.0.
    #[serde(default = "effect_speed", skip_serializing_if = "is_one")]
    pub speed: f32,
    /// Visual strength (halo width, ripple reach, float amplitude, scale). 0.1..=2.0, default 1.0.
    #[serde(default = "effect_intensity", skip_serializing_if = "is_one")]
    pub intensity: f32,
    /// Effect colour; absent = element's stroke (or accent for Highlight). `#rrggbb` or `$token`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// Optional secondary colour (used by Orbit/Vortex/Glow gradients). `#rrggbb` or `$token`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_color: Option<String>,
    /// Scene ids during which this effect runs in presentations and scene replays. Empty = always.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scenes: Vec<String>,
    /// Seconds after scene start (or element reveal in replay) before starting. 0..=60, default 0.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub delay: f32,
}
```

`EffectKind::is_tier_b(&self) -> bool` returns `true` for `Trace | Boil | Breathe | Float` and `false` for Tier A.

`Style` (`src/scene.rs:1312`) gains:

```rust
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effect: Option<Effect>,
```

Validation (`valid_effect` called from `validate_element`):
- Allowed on **any** element kind except `"scene"` (a scene frame is a camera boundary, not visual art).
- `speed` finite in `0.1..=5.0`; `intensity` finite in `0.1..=2.0`; `delay` finite in `0.0..=60.0`.
- `color` and `end_color` satisfy `valid_flow_color` (rename helper to `valid_effect_color`).
- `scenes.len() <= 64`, each scene id non-empty and `<= 128` chars.
- Mirror dangling scene cleanup in `has_dangling_flow_scenes` / `drop_dangling_flow_scenes` (generalize or add sibling `effect.scenes` retention wherever `flow.scenes` is pruned on scene deletion at `src/scene.rs:2625`).

### 2.3 Presentation click highlight setting (`SlideSettings`)

Add to `SlideSettings` (`src/scene.rs:376-424`):

```rust
names!(ClickHighlight {
    Pulse = "pulse",     // Default: clicking an element fires a 0.9 s ripple + glow + pop
    Glow = "glow",       // Clicking toggles a sustained glow on one element at a time
    PinGlow = "pin_glow",// Clicking toggles sustained glow on any number of elements
    Off = "off",         // Plain click always advances (Shift+Click still pulses)
});
```

```rust
    /// What clicking a content element does during a presentation. Absent means `Pulse`.
    #[serde(default, skip_serializing_if = "ClickHighlight::is_default")]
    pub click_highlight: ClickHighlight,
```

### 2.4 Required schema, hash, and fixture touchpoints

- `tests/fixtures/drawing-fields.txt`: add `elements[].style.flow.end_color`, `elements[].style.flow.width_pulse`, `elements[].style.effect` and all subfields, and `meta.slides.click_highlight`.
- `src/merge/references.rs` (`TEXT_PATHS` around `:180`): add `style.flow.end_color`, `style.effect.kind`, `style.effect.trigger`, `style.effect.color`, `style.effect.end_color`, `style.effect.scenes[]`, `meta.slides.click_highlight`.
- Exhaustive `Style` destructures/literals to update:
  - `src/scene.rs` (`Style::default`, unit tests)
  - `src/spatial.rs:218` (`hash_element` — hash `effect`, never time)
  - `src/render/mod.rs` (`element_fingerprint`, `element_version` — hash `effect`, never time)
  - `src/geometry.rs:2579` (`ink_key` — hash `effect`, never time)
  - `src/shape.rs:184` (clear `style.effect = None` on expanded synthetic child strokes so the effect renders once on the parent shape, not per child part)
  - `src/boolean_ops.rs:945`, `src/compat_tests.rs`, `src/timeline/styles.rs:54,61`.

---

## 3. Extended Connector Flow Engine (`src/flow.rs`)

### 3.1 Rich primitives

Replace `Particle { at, angle, radius, alpha, dash }` with a richer, allocation-bounded output enum `FlowPrimitive` (keeping `particles()` or renaming to `primitives()` with a compatibility shim for existing tests):

```rust
pub const MAX_FLOW_PRIMITIVES: usize = 400;
pub const MAX_FLOW_VERTICES: usize = 4_096;

#[derive(Clone, Debug, PartialEq)]
pub enum FlowPrimitive {
    /// Filled disc in world coordinates.
    Circle { at: Point, radius: f32, alpha: f32, t_color: f32 },
    /// Round-capped polyline following the curve (world coords).
    Polyline { points: Vec<Point>, width: f32, alpha: f32, t_color: f32 },
    /// Filled closed polygon (used for tapered beams & variable-width surges).
    Polygon { points: Vec<Point>, alpha: f32, t_color: f32 },
}
```

`t_color: f32` in `0.0..=1.0` represents normalized position `coord / path.length` along the shaft. When `flow.end_color` is `Some`, the renderer linearly interpolates RGB between `start_color` and `end_color` using `t_color` (and multiplies alpha by `alpha`).

### 3.2 Width pulse helper

For every primitive produced at shaft coordinate `coord` and local time `seconds`:

```rust
fn width_scale(flow: &Flow, coord: f32, seconds: f32) -> f32 {
    if flow.width_pulse <= 0.0 {
        return 1.0;
    }
    let phase = seconds * std::f32::consts::TAU * 1.5 - coord * 0.03;
    1.0 + 0.5 * flow.width_pulse.clamp(0.0, 1.0) * phase.sin()
}
```

### 3.3 Geometry for each new `FlowLook`

Let `base_r = (flow.size * stroke_width * 0.5) * width_scale(...)`, and helper `FlowPath::sample_polyline(s0, s1, step) -> Vec<Point>` sample points strictly along `path` (including intermediate vertices so elbow corners stay crisp).

1. **`Dashes` (upgrade)**: Sample a `Polyline` along `[coord, coord + sign * dash_len]` instead of a straight 2-point chord, so dashes hug curves and 90° elbow corners.
2. **`Surge` (variable-width traveling ribbon)**:
   - Each wave spans `wave_len = (spacing * 0.85).min(path.length)` centered at `coord`.
   - Sample `N = 12` points across `[coord - wave_len/2, coord + wave_len/2]` clamped to `[0, path.length]`.
   - For sample `i` with normalized wave offset `u ∈ [0, 1]`, local half-width is:
     `w(u) = stroke_width * 0.25 + (base_r - stroke_width * 0.25).max(0.0) * (u * PI).sin().powi(2)`.
   - Offset left/right by the local normal `[-angle.sin(), angle.cos()] * w(u)` to build one closed `Polygon` ribbon (24 vertices). Smoothly tapers from hairline to swollen crest and back to hairline.
3. **`Beam` (curve-following tapered needle)**:
   - Tail length `tail_len = (spacing * 0.65).min(path.length)`.
   - Sample `N = 10` points from `coord` (head, `u = 1`) back to `coord - sign * tail_len` (tail, `u = 0`).
   - Half-width tapers smoothly: `w(u) = base_r * u.powf(1.35)` (rounded cap at head via 3 semicircle points).
   - Emit 2–3 overlapping translucent sub-segments (`u ∈ [0, 0.4]` alpha 0.25, `[0.35, 0.75]` alpha 0.6, `[0.7, 1.0]` alpha 1.0) or 1 solid tapered polygon + 1 soft outer halo polygon.
4. **`Chevrons` (`>>>`)**:
   - At each particle `(at, angle)`, orient along travel direction (`angle` if forward, `angle + PI` if reverse).
   - Emit a 3-point `Polyline` `[back_left, tip, back_right]` with arm length `base_r * 1.4`, wing angle `±145°`, stroke width `(stroke_width * 0.9).max(1.5)`.
5. **`Tracer` (draw-and-erase snake)**:
   - Ignores `spacing` for count (one snake per direction stream, like `Pulse`).
   - Cycle: travel duration `period = path.length / speed`, hold/pause `0.35 s`.
   - Snake length `seg = (path.length * 0.35).clamp(24.0, 220.0)`.
   - Head advances `h = (local / period) * (path.length + seg)`; tail is `t = h - seg`.
   - Visible interval is `[t.max(0.0), h.min(path.length)]`. Emit a `Polyline` along that interval (width `base_r * 1.3`, plus a bright core `Polyline` at `base_r * 0.75` and alpha `1.0` for crispness).
6. **`Glow` (luminous pulse)**:
   - Same single-traversal timing as `Pulse` (or periodic when `direction == Both`), emitting 3 concentric `Circle`s at `(at, angle)`:
     - Outer halo: `radius = base_r * 2.4`, `alpha = 0.16 * edge_fade`
     - Mid halo: `radius = base_r * 1.55`, `alpha = 0.35 * edge_fade`
     - Core: `radius = base_r * 0.95`, `alpha = 0.95 * edge_fade`

### 3.4 Arrival times (for `EffectTrigger::Arrival`)

Add a pure helper in `src/flow.rs`:

```rust
/// Seconds since the most recent particle/pulse reached the destination end of `path`,
/// or `None` if the flow has not reached the end yet at local flow time `seconds`.
pub fn since_last_arrival(path_len: f32, flow: &Flow, seconds: f32) -> Option<f32>
```

- For single-traversal looks (`Pulse`, `Tracer`, `Glow`): `period = path_len / speed`, `cycle = period + pause`, first arrival at `t0 = period`. If `seconds < t0`, return `None`; else `Some((seconds - t0).rem_euclid(cycle))`.
- For continuous looks (`Dots`, `Dashes`, `Comet`, `Surge`, `Beam`, `Chevrons`): first arrival at `t0 = path_len / speed`, cadence `cadence = spacing / speed`. If `seconds < t0`, return `None`; else `Some((seconds - t0).rem_euclid(cadence))`.
- Direction handling: `Forward` delivers to `end_binding`, `Reverse` delivers to `start_binding`, `Both` delivers to both ends.

### 3.5 Unit tests (`src/flow.rs`)

- `surge_ribbon_peaks_at_center_and_tapers_at_ends`
- `beam_follows_an_elbow_corner_without_cutting_across`
- `chevrons_flip_orientation_on_reverse`
- `tracer_draws_from_start_and_erases_from_tail`
- `glow_emits_three_concentric_layers`
- `width_pulse_modulates_radius_within_bounds`
- `since_last_arrival_matches_pulse_period_and_is_continuous`
- `vertex_budget_is_never_exceeded`

---

## 4. Element Effects Engine (`src/effects.rs`, new, pure)

### 4.1 Path & contour extraction

Create a pure module `src/effects.rs` with `EffectPath`:

```rust
#[derive(Clone, Debug)]
pub struct EffectGeometry {
    /// Closed outer contour in world coords (used by Orbit, Ripple, Glow, Sheen, Highlight).
    /// Extracted via `geometry::outline(e, 1.5)` (closed by appending first point).
    pub outline: FlowPath,
    /// Ordered open/closed strokes in world coords (used by Trace, Vortex, Glow on freehand/lines).
    /// For freehand/line/arrow: `geometry::paths(index, e)`.
    /// For shapes/rects/ellipses/etc.: `vec![outline.points]`.
    pub strokes: Vec<FlowPath>,
    /// Cumulative length across all `strokes`.
    pub total_stroke_len: f32,
    /// Axis-aligned world bounds `[min_x, min_y, max_x, max_y]`.
    pub bounds: [f32; 4],
    /// Rotation-aware element centre.
    pub centre: Point,
}
```

Note on freehand spirals: `geometry::paths(index, e)` already returns the exact SVG/point polyline of a freehand element in draw order, so a hand-drawn spiral immediately gets an exact arc-length parameterized `FlowPath` with zero extra geometry code.

### 4.2 Clock & trigger resolution

```rust
pub enum EffectClock<'a> {
    /// Editor: `Always`/`Enter` animate from window clock; `Arrival` reads bound connectors;
    /// `Click` plays a subtle preview loop only while the element is selected so authors can tune it.
    Editor { selected: &'a HashSet<String> },
    /// Presentation & scene replays.
    Scenes {
        starts: &'a [(String, f32, f32)],
        /// Element id -> presentation seconds when last clicked (for `EffectTrigger::Click`).
        clicked_at: &'a HashMap<String, f32>,
    },
    /// Document replay: starts after the element finishes drawing (`drawn_at`).
    Replay { drawn_at: &'a HashMap<String, f32> },
}
```

`effect_time_for(element, effect, incoming_arrivals, clock, t) -> Option<EffectSample>`:
- Returns `EffectSample { local_seconds: f32, one_shot_progress: Option<f32> }`.
- `Always`: loops indefinitely from `local_seconds`.
- `Enter`: plays one cycle of length `1.0 / effect.speed` (`one_shot_progress = Some((local / dur).clamp(0.0, 1.0))`); returns `None` once `local > dur` (except `Trace`, which settles fully drawn).
- `Arrival`: takes the minimum `since_last_arrival` across all active incoming bound connectors; fires a one-shot burst of duration `(0.85 / effect.speed).clamp(0.25, 2.5)` seconds.
- `Click`: in `Scenes`, fires from `t - clicked_at[id]` (one-shot burst for `Ripple`/`Highlight`/`Sheen`, or toggled sustained loop for `Glow`/`Orbit`/`Vortex`/`Trace`/`Boil`/`Breathe`/`Float`).

### 4.3 Tier A overlay primitives (`effects::overlay_primitives`)

Returns `Vec<FlowPrimitive>` (reusing `FlowShapes` batching in `src/render/mod.rs`!) plus an optional `clip_polygon: Option<Vec<Point>>` for `Sheen`.

1. **`Orbit`**:
   - Parameterizes `geom.outline` as a closed loop (`rem_euclid(outline.length)`).
   - Moves 1 (or 2 opposite when `intensity > 1.3`) tapered `Beam` comets around the perimeter at `speed * 0.45 * outline.length` units/s, with a subtle base rim glow (`alpha = 0.14`).
2. **`Ripple` (Sonar Ping)**:
   - Period `T = 1.6 / speed`. Emits 2 staggered rings (`phase`, `(phase + 0.5) % 1.0`).
   - For each ring at progress `u ∈ [0, 1]`, ease-out expansion `e = 1.0 - (1.0 - u).powi(2)`.
   - Offset every vertex `p` of `geom.outline` outward along the normalized miter/radial vector by `offset = e * 22.0 * intensity` world units.
   - Stroke width `(3.0 - 1.5 * e).max(1.0)`, `alpha = (1.0 - u).powf(1.5) * 0.75`.
3. **`Glow` (Breathing Halo)**:
   - Breath factor `b = 0.5 + 0.5 * (seconds * speed * TAU * 0.55).sin()` (or peak-and-fade `sin(u * PI)` for one-shot).
   - Emits 3 stacked `Polyline`s along `geom.outline` (or `geom.strokes` for freehand/connectors):
     - Outer: `width = stroke_width + (14.0 + 8.0 * b) * intensity`, `alpha = 0.10 + 0.08 * b`
     - Mid: `width = stroke_width + (7.0 + 4.0 * b) * intensity`, `alpha = 0.22 + 0.14 * b`
     - Inner: `width = stroke_width + (2.5 + 1.5 * b) * intensity`, `alpha = 0.45 + 0.20 * b`
4. **`Sheen` (Specular Sweep)**:
   - Period `T = 2.6 / speed`; active sweep occupies the first `0.45` of the cycle, resting silently for `0.55`.
   - Diagonal band tilted `25°`, width `0.22 * box_w * intensity`, sweeping across `geom.bounds` from left-outside to right-outside.
   - Intersect band quad with `geom.outline` (simple Sutherland–Hodgman clip against the convex/rounded outline polygon, falling back to `geom.bounds` rect for non-convex shapes) and emit a `Polygon` at `alpha = 0.22 * intensity.min(1.5)`.
5. **`Vortex` (Chasing Window — ideal for spirals & freehand)**:
   - Window length `win = (geom.total_stroke_len * 0.28).clamp(24.0, 260.0)`.
   - Head advances continuously modulo `geom.total_stroke_len` at `speed * 140.0` world units/s (wrapping seamlessly from end back to start so a spiral pulses endlessly).
   - Splits the window into 4 overlapping `Polyline` sub-segments fading from `alpha = 0.15` at the tail to `alpha = 0.95` at the head, width `stroke_width * (1.2 + 0.8 * intensity)`.
6. **`Highlight` (Marker Wipe)**:
   - Sweeps a translucent marker bar (height `0.78 * box_h`, rounded ends) from `x0` to `x0 + w * ease_out(u)` across `geom.bounds` (rotated by `e.rotation`), default colour translucent yellow (`#ffd43b`, `alpha = 0.32`) unless `effect.color` is set.
   - For `Always`: wipes in (`0..0.35`), holds (`0.35..0.75`), fades out (`0.75..1.0`). For `Enter`/`Click`: wipes in and holds.

### 4.4 Tier B live-element transforms (`effects::live_element`)

For elements whose `EffectKind::is_tier_b()` is true, `src/render/mod.rs` (and the live overlay in `src/view/canvas.rs`) transforms/substitutes the element before calling `render::element(...)`:

1. **`Trace` (Continuous Self-Draw Loop — spirals, freehand, shapes)**:
   - Cycle phases (period `T = (geom.total_stroke_len / (160.0 * speed)).clamp(0.8, 6.0)`):
     - `0.00..0.65`: draw progress `p = ease_in_out(phase / 0.65)` — clip `geom.strokes` to prefix arc length `p * total_stroke_len` and render via `Shape` stroke with the element's ink colour, stroke width, and round caps (plus an optional glowing tip dot at the leading point `at(p * total_stroke_len)`!).
     - `0.65..0.85`: hold fully drawn (`p = 1.0`, `opacity = 1.0`).
     - `0.85..1.00`: smooth fade-out (`opacity = 1.0 - (phase - 0.85) / 0.15`) before restarting cleanly at `0.00`. (For `EffectTrigger::Enter`: stays at `p = 1.0` after `0.65`.)
   - **Why Tier B?** The static tile must *not* draw the full finished spiral underneath while it is tracing itself, so the element ID is placed in `live_effect_excludes` whenever `Trace` is actively animating.
2. **`Boil` (Living Ink)**:
   - Quantize time to discrete hand-drawn frames: `frame_idx = (seconds * 6.0 * speed).floor() as u64 % 3`.
   - Clone element transiently with `e.seed = e.seed.wrapping_add(frame_idx.wrapping_mul(0x9E37_79B9))` and ensure `e.style.roughness = e.style.roughness.max(0.8 * intensity)` before passing to `render::element`. Because only 3 deterministic seeds exist, `rune::memo` even caches all 3 frames!
3. **`Breathe`**:
   - `scale = 1.0 + 0.04 * intensity * (0.5 - 0.5 * (seconds * speed * TAU * 0.6).cos())`.
   - Render the element scaled around `geom.centre` (adjusting `local` viewport transform / bounding box in `render::element`).
4. **`Float`**:
   - `dy = -(4.0 * intensity) * (seconds * speed * TAU * 0.45).sin()`.
   - Render the element translated by `(0.0, dy * zoom)` in screen space.

### 4.5 Unit tests (`src/effects.rs`)

- `orbit_wraps_smoothly_around_rounded_rect_and_ellipse`
- `ripple_expands_outward_and_fades_to_zero`
- `trace_prefix_length_is_monotonic_on_multi_stroke_spiral`
- `boil_cycles_exactly_three_deterministic_seeds`
- `arrival_trigger_fires_after_incoming_pulse_reaches_target`
- `sheen_clips_cleanly_inside_element_bounds`

---

## 5. Interactive Presentation Click-to-Pulse & Click-to-Glow

### 5.1 State on `Presenting` (`src/app/present.rs`)

Add ephemeral highlight state to `Presenting` (`src/app/present.rs:277`):

```rust
#[derive(Clone, Debug)]
pub struct PresentationHighlight {
    pub element_id: String,
    pub mode: HighlightStyle, // Pulse { started_at: Instant } | Glow { started_at: Instant }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HighlightStyle {
    /// 0.9 s one-shot: expanding Ripple + Glow flash + 1.035x ease-out pop.
    Pulse,
    /// Sustained breathing Glow halo until toggled off or slide changes.
    Glow,
}
```

Fields added to `Presenting`:
- `pub click_highlight: ClickHighlight` — initialized from `document.meta.slides.click_highlight` when starting the presentation; mutable live via `C` or the HUD without dirtying the document.
- `pub highlights: Vec<PresentationHighlight>` — active ephemeral click pulses and pinned glows. Cleared automatically on slide change (`present_go`).
- `pub clicked_effects: HashMap<String, f32>` — presentation seconds when an element with `EffectTrigger::Click` was last clicked (also cleared on slide change).
- `pub highlight_at: Option<Instant>` — last click highlight time; holds auto-advance timer for `HIGHLIGHT_RESUME = 2.5 s` (exact same mechanism as `laser_at` / `LASER_RESUME`).

### 5.2 Click hit-testing & precedence (`present_drag`, `src/app/present.rs:1591`)

On `Phase::Up` when `was_click && !on_hud`, compute `world = [(here[0] - v.pan_x) / v.zoom, (here[1] - v.pan_y) / v.zoom]`.

Use a new helper `AppState::present_element_at(&self, world: [f32; 2]) -> Option<&Element>`:
- Calls `geometry::hit_where(&self.store.document, world[0], world[1], |e| !e.hidden && e.kind != "scene" && e.kind != "frame" && slide_contains(e))`.
- **Critical compatibility guarantee**: excluding `"scene"` and `"frame"` guarantees clicking background frames in existing tests (`a_click_advances_and_a_drag_does_not`, `a_click_while_presenting_advances_and_draws_no_laser`) still advances the slide as expected!

Exact click precedence:

1. **Linked element** (`self.linked_element_at(world)`):
   - Trigger `self.trigger_element_link(&id, tx)` (unchanged) AND push a `HighlightStyle::Pulse` on `id` for tactile feedback. Return `true` (never advances).
2. **Element with `style.effect` having `trigger == EffectTrigger::Click`**:
   - Record `clicked_effects.insert(id, pres_seconds)` (or toggle off if already glowing/looping) and set `highlight_at = Some(now)`. Return `true` (never advances).
3. **Any content element when `presenting.click_highlight != ClickHighlight::Off` OR `Shift` modifier is held**:
   - Let `effective_mode = if shift_held && click_highlight == Off { ClickHighlight::Pulse } else { click_highlight }`.
   - `ClickHighlight::Pulse`: push/restart `PresentationHighlight { element_id, mode: Pulse }` (duration `0.9 s`).
   - `ClickHighlight::Glow`: if `element_id` already has a `Glow`, remove it; otherwise replace any existing `Glow` with `element_id` (single-focus spotlight) AND add a quick entry `Pulse` flash.
   - `ClickHighlight::PinGlow`: toggle `Glow` on `element_id` without removing other pinned glows (multi-focus comparison).
   - **Bonus reactive cascade**: if the clicked element has outgoing connectors with `Flow` whose `scenes` allow this slide, optionally emit a one-shot `Pulse` along those outgoing connectors (`presenting.triggered_flows: HashMap<String, f32>`) so clicking a service node visually fires its downstream arrows!
   - Update `highlight_at = Some(now)`. Return `true` (does **not** advance the slide).
4. **Empty canvas (or scene/frame background)**:
   - If any `Glow` highlights are currently pinned AND `click_highlight` is `Glow`/`PinGlow`, clicking empty space still advances (`present_next()`, which clears highlights); to clear glows without advancing, press `Shift+C` or click the active element again.
   - Calls `self.present_next()`.

### 5.3 Rendering presentation click highlights

- Pass `highlights: &'a [PresentationHighlightRender]` inside `FlowFrame` (only populated while presenting; always empty in editor, replay, and exports).
- In `render::document` (`src/render/mod.rs:890-952`):
  - For a `Pulse` highlight (`age = (now - started_at) / 0.9`, pruned once `age >= 1.0`):
    - Draw 1 expanding contour `Ripple` ring + 1 brief `Glow` halo in the element's stroke colour (or theme accent if stroke matches paper), and apply a subtle `1.0 + 0.035 * sin(age * PI)` pop scale.
  - For a `Glow` highlight:
    - Draw the breathing 3-layer `Glow` halo in paint order right around the element, continuously driven by `(now - started_at)`.
- **Waking**: `presentation_busy(now)` (`src/app/present.rs:1542`) returns `true` whenever `!p.highlights.is_empty()` or any `clicked_effects` burst is active, waking at 33 ms (30 fps). Expired `Pulse` entries (`age >= 1.0`) are pruned on each tick so the presentation goes idle cleanly once a pulse finishes.

### 5.4 Keyboard & Presenter HUD controls

- **Keyboard** (`present_key`, `src/app/present.rs:1560`):
  - `c` / `C` (without Shift): cycles `presenting.click_highlight` (`Pulse → Glow → PinGlow → Off`) and briefly surfaces a subtle status toast in the HUD (`"Click: Pulse"`, `"Click: Glow"`, `"Click: Pin glow"`, `"Click: Advance"`).
  - `Shift+C`: clears all active pinned glows without leaving the current slide.
  - `Esc` remains Exit presentation (unchanged).
- **Presenter HUD** (`src/view/present.rs:175-254`):
  - Add a compact HUD button `"Click: Pulse"` / `"Click: Glow"` / `"Click: Pin"` / `"Click: Off"` (key `present-click-highlight`) next to `Replay`, highlighted when active, clicking cycles mode.
- **Presentation Settings panel** (`src/view/presentation_settings.rs`):
  - Add a **Click on element** segmented row (`Pulse · Glow · Pin glow · Off`) bound to `meta.slides.click_highlight`.

### 5.5 Unit tests (`src/app/present.rs`)

- `clicking_a_content_element_pulses_it_without_advancing`
- `clicking_empty_canvas_or_frame_still_advances` (verifies existing tests remain untouched)
- `glow_mode_toggles_single_focus_and_pin_glow_keeps_multiple`
- `shift_click_pulses_even_when_click_highlight_is_off`
- `advancing_a_slide_clears_ephemeral_highlights_and_never_dirties_document`
- `active_pulse_keeps_presentation_busy_until_it_finishes`
- `click_highlight_holds_auto_advance_clock_like_laser`

---

## 6. Editor Rendering, Caching & Performance

### 6.1 Unified `FlowFrame` & `EffectCache`

Extend `FlowFrame` (`src/render/mod.rs:34`):

```rust
#[derive(Clone, Copy, Debug)]
pub struct FlowFrame<'a> {
    pub seconds: f32,
    pub clock: crate::flow::FlowClock<'a>,
    pub effect_clock: crate::effects::EffectClock<'a>,
    pub highlights: &'a [PresentationHighlightSample],
    pub triggered_flows: Option<&'a HashMap<String, f32>>,
}
```

In `src/app/mod.rs` alongside `FlowCache` (`:246-298`):
- Add `EffectCache { revision: u64, overlay_items: Vec<EffectCacheItem>, live_items: Vec<EffectCacheItem>, incoming_map: HashMap<String, Vec<IncomingFlowRef>> }`, rebuilt only when `store.revision()` changes.
- Caps:
  - `FLOW_FRAME_CAP = 300` (existing)
  - `EFFECT_OVERLAY_CAP = 300` (Tier A overlay elements per frame)
  - `EFFECT_LIVE_CAP = 64` (Tier B live-excluded elements per frame; beyond 64, remaining Tier B elements stay in static tiles and status warns once `"Too many live effects; animating 64"`).

### 6.2 Editor tiled view (`src/view/canvas.rs` & `src/render/tiles.rs`)

- **Tier A**: Painted inside the same single uncached overlay `canvas(shape)` as `flow_overlay` (`src/view/canvas.rs:1769`), hidden during live pan/zoom, zero tile invalidations.
- **Tier B**: When `settings.animate_flow` is on and the window is not idle (`< 60 s`) and not mid-pan/zoom, add visible Tier B element IDs (up to `EFFECT_LIVE_CAP`) to the tile exclusion set alongside `active_move_excludes` and render them in a `live_effects_layer` directly above tiles (or in paint-order groups if needed; for MVP, rendering Tier B live elements in document paint order on the active overlay matches how dragged elements already render).
- **Performance budget**:
  - ≤ 2.0 ms/frame for 150 flowing connectors (`Surge`/`Beam`) + 100 Tier-A element effects (`Orbit`/`Ripple`/`Glow`) on the reference machine.
  - Zero tile invalidations for Tier A: test `tier_a_effects_never_change_tile_keys_over_time`.

---

## 7. Replay, MP4, GIF & Still Outputs

- **`src/replay.rs`**: Extend `ReplayPlan.drawn_at: HashMap<String, f32>` (currently populated for connectors) to record the reveal finish time for **every** element ID.
- **`src/scene_frame.rs`**: Thread `EffectClock::Scenes { starts, clicked_at: &EMPTY }` alongside `FlowClock::Scenes` into `RenderContext.flow`.
- **`src/app/mod.rs` (`replay_frame`)**: Build `EffectClock::Replay { drawn_at: &plan.drawn_at }` for document replays so `Trace`, `Glow`, `Orbit`, `Ripple`, `Boil`, `Enter`, and `Arrival` all animate cleanly in live replays and MP4/GIF exports.
- **`--replay-flow off`**: Disables both connector flows and element effects in headless video renders (keep CLI flag name `--replay-flow` for compatibility; optionally accept alias `--replay-effects`).
- **Still outputs**: PNG, SVG, PDF, Copy as PNG, and `canvas.look` pass `RenderContext.flow = None`. Test `still_exports_ignore_element_effects_and_new_flow_looks`.

---

## 8. Editor UI

### 8.1 Updated FLOW section (`src/view/style_panel.rs:851-1080`)

- Expand `flow_look_row` to a 2-row 5-column icon grid:
  - Row 1: **Off · Dots · Dashes · Comet · Pulse**
  - Row 2: **Surge · Beam · Chevrons · Tracer · Glow**
- Under **Colour**, add an optional **End colour** swatch row (`same` + swatches + custom hex, key `style-flow-end-color`) for start→end gradients.
- Add a compact **Width pulse** slider (`0%–100%`, key `style-flow-width-pulse`) under Size.

### 8.2 New EFFECT section (`src/view/style_panel.rs`)

Shown under **More** for any non-scene selection (and tool defaults when creating shapes/freehand):
- **EFFECT** 2-row icon choice grid:
  - Row 1: **Off · Glow · Orbit · Ripple · Sheen · Highlight**
  - Row 2: **Trace · Vortex · Boil · Breathe · Float**
  - Keys: `style-effect-<kind>` (`style-effect-off`, `style-effect-glow`, etc.).
- When an effect is on:
  - **Trigger** chips: **Always · On scene · On arrival · On click** (`style-effect-trigger-<t>`).
  - **Speed** slider (`0.1×–5.0×`, chips `Slow 0.5×`, `Normal 1×`, `Fast 2×`).
  - **Intensity** slider (`0.1×–2.0×`).
  - **Colour** row (`auto` + palette + hex) and optional **End colour** for `Orbit`/`Vortex`/`Glow`.
- Commands in `src/app/style.rs` (through `apply` for single-step undo):
  `set_flow_end_color`, `set_flow_width_pulse`, `set_effect_kind`, `set_effect_trigger`, `set_effect_speed`, `set_effect_intensity`, `set_effect_color`, `set_effect_end_color`, `clear_effect`.
- Scenes panel (`src/view/modal.rs` / `src/app/scene_edit.rs`): rename **"Flows in this scene…"** to **"Flows & effects in this scene…"** and list both flowing connectors and elements with `style.effect`.
- Command palette (`src/app/action_registry.rs`):
  - `"Toggle flow & effect animation"` (toggles `settings.animate_flow`)
  - `"Add glow effect to selection"`, `"Add self-draw trace to selection"`, `"Clear effects from selection"`.

---

## 9. Script / MCP API (`src/canvas_api/*`)

- **Connector `flow`** (`shapes.rs`, `revise.rs`, `schema.rs`):
  - `look` accepts the 5 new names (`surge`, `beam`, `chevrons`, `tracer`, `glow`).
  - New optional keys: `end_color` (`#rrggbb`, `$token`, `auto`/empty clears), `width_pulse` (`0..=1`).
- **Element `effect`** (`shapes.rs`, `draw.rs` strokes, `revise.rs` `style`, `schema.rs`):
  - Accepted on shapes, freehand, text, cards, images, arrows: `effect: true` (default `glow`), `false` (remove), or `{ kind, trigger, speed, intensity, color, end_color, scenes, delay }`.
  - Refused on `scene` elements with clear error message.
- **Query & state** (`query.rs`):
  - `get_state` / `query` full detail reports `style.effect` (and updated `style.flow`).
  - New filters: `has_effect: true | false`, `effect_kind: "<kind>"`.
- **Slide settings**: expose `click_highlight` (`pulse | glow | pin_glow | off`) wherever `SlideSettings` is read/written.
- **Schema parity**: extend `revise_style_exposes_the_editor_style_fields` (`src/canvas_api/schema.rs:1948`) to include `effect`.

---

## 10. Not in this change

- Per-particle text labels or custom SVG sprite particles along connectors.
- Physics simulations (spring chains, particle collisions, gravity).
- Sound effects on click/arrival.
- Storing `flow` or `effect` inside `NamedStyle` (follow-up if requested).
- Exporting animated SVG/CSS keyframes (still exports stay clean static vectors).

---

## 11. Work packages

| Id | Title | Owns | Depends | Size |
|---|---|---|---|---|
| **EF1** | Data model & validation | `src/scene.rs` (extended `FlowLook`/`Flow`, `Effect`, `Style.effect`, `SlideSettings.click_highlight`, validation, scene-deletion cleanup), exhaustive `Style` hash/literal edits (`spatial.rs`, `render/mod.rs`, `geometry.rs`, `shape.rs`, `boolean_ops.rs`, `compat_tests.rs`, `timeline/styles.rs`), `tests/fixtures/drawing-fields.txt`, `src/merge/references.rs` | – | medium |
| **EF2** | Rich connector flow engine | `src/flow.rs` (`FlowPrimitive`, `Surge`, `Beam`, `Chevrons`, `Tracer`, `Glow`, curved `Dashes`, `end_color` lerp, `width_pulse`, `since_last_arrival`, vertex cap, unit tests), `FlowShapes` upgrade in `src/render/mod.rs` | EF1 | medium |
| **EF3** | Element effects engine | `src/effects.rs` (new: `EffectGeometry`, `EffectClock`, Tier-A overlay generators, Tier-B live helpers, `Arrival` resolution, unit tests) | EF1, EF2 (`since_last_arrival`, `FlowPrimitive`) | hard |
| **EF4** | Presentation click-to-pulse & click-to-glow | `src/app/present.rs` (`Presenting` highlights, `present_element_at`, `present_drag` precedence, `C` / `Shift+C`, `presentation_busy`, auto-advance hold, tests), `src/view/present.rs` (HUD button), `src/view/presentation_settings.rs` (Click on element row), `render::document` highlight pass | EF1, EF3 (`Ripple`/`Glow` overlay primitives) | medium |
| **EF5** | Editor overlay, Tier-B live layer & Style panel | `src/app/mod.rs` (`EffectCache`, caps, poll), `src/view/canvas.rs` (Tier-A batching + Tier-B live overlay), `src/render/tiles.rs` (`live_effect_excludes`), `src/view/style_panel.rs` (expanded FLOW + new EFFECT section), `src/app/style.rs`, `src/app/command.rs`, `src/app/action_registry.rs`, `src/view/modal.rs`, `src/app/scene_edit.rs` | EF2, EF3 | hard |
| **EF6** | Replay & MP4/GIF integration | `src/replay.rs` (`drawn_at` for all elements), `src/scene_frame.rs`, `src/app/mod.rs` (`replay_frame`), `src/app/headless.rs`, `tests/headless_render.rs` (effect motion + still-export invariance tests) | EF3, EF5 | medium |
| **EF7** | Script / MCP API & docs | `src/canvas_api/{shapes,draw,revise,query,schema,functions_doc}.rs`, `docs/features.md`, `skills/crtalo/{architecture,presentations,export-and-replay,function-reference}.md`, `CHANGELOG.md` | EF1–EF6 | medium |

### Suggested execution order & handoff milestones

1. **Milestone 1 (Core Flows & Effects)**: Land **EF1 → EF2 → EF3**. Pure Rust + unit tests; fast iteration with zero UI churn.
2. **Milestone 2 (Interactive Presentations + Editor)**: Run **EF4** (presentation click-to-pulse/glow) and **EF5** (editor overlay + UI) in parallel once EF3 lands.
3. **Milestone 3 (Video & API Polish)**: Land **EF6** and **EF7** in parallel.

### End-to-end acceptance criteria

1. A diagram with a `surge` gradient arrow (`#339af0` → `#51cf66`) feeding into a rounded pill with `effect: { kind: "ripple", trigger: "arrival" }` pulses the pill every time a surge wave arrives—identically in the editor, presentation, replay, and MP4 export.
2. A hand-drawn freehand spiral with `effect: { kind: "trace" }` continuously traces itself smoothly without re-rasterizing unrelated tiles, while PNG/SVG/PDF exports render the complete finished spiral.
3. During a presentation (`F5`), clicking any shape or arrow pulses or glows it (per `click_highlight` / `C` key) without advancing the slide or dirtying the document, clicking empty space advances the slide, and advancing clears ephemeral highlights.
