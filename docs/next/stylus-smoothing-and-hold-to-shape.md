# Stylus pressure, stroke smoothing, and hold-to-shape

Status: **built** on `feat/stylus-hold-shape`, 2026-12-15 (based on Crtalo 0.12.0, commit
`613893a`; the branch starts at `e1ff5da`). Sections 1 to 3 are implemented as written, with
the deviations and open items in [Status as built](#status-as-built) at the end. Real-tablet
checks are still open.
Captures the confirmed design decisions for wiring stylus pressure into strokes,
making freehand stroke smoothing independently toggleable, and adding key/modifier
controls and live preview to hold-to-shape.

## Goals and boundaries

- **Stylus pressure & tilt:** consume coherent XInput2 [`StylusEvent`](../../src/tablet.rs)
  streams directly in the gesture layer so pressing harder visibly varies stroke width
  (live while drawing and after commit) and darkens Pencil strokes without reintroducing
  translucent banding.
- **Stroke smoothing ("rounded look"):** give freehand strokes an independent **Stroke
  smoothing** On/Off control (default `On`), decoupled from `Hand` and stored per element
  as `smooth: Option<bool>` so existing drawings never change.
- **Hold-to-shape controls & preview:** keep the persisted **Hold to shape** setting
  (default `Off`), add a Command Palette command, keyboard toggle (`Alt+Shift+G`),
  per-stroke modifiers (`Shift` to snap immediately, `Alt` to suppress when on), a
  stylus-reachable toggle, and the before-release ghost preview.

Not in this change:
- Native Wayland `zwp_tablet_v2` support inside Rune (continues riding the XWayland
  bridge in `src/linux_backend.rs`).
- Configurable pressure response curves (soft/firm curve editor) or per-vertex varying
  opacity inside a single translucent stroke.
- Shape recognition beyond `line`, `rect`, and `ellipse` (e.g. triangles, arrows).
- Changing how programmatic/AI strokes (`natural: false`) or geometric shapes render.

---

## 1. Stylus pressure and tilt

### Current behaviour

- `src/tablet.rs` attaches to the X11/XWayland window, verifies physical slave/floating
  pen and eraser devices, and pushes coherent `StylusEvent` records (physical window
  `x`/`y`, `time_ms`, `pressure`, `tilt`, `tool`, `contact`, `mods`) into a bounded
  queue (`QUEUE_CAPACITY = 2048`), readable via `tablet::take_events()`.
- The ink engine (`src/ink/motion.rs`, `src/ink/brush.rs`) and document schema
  (`src/scene.rs`) already support per-point `pressure` and `tilt`, including aligned
  slicing on partial erase (`run_to_element` in `src/app/gesture.rs`).
- The middle link is missing:
  - `app::poll` (`src/app/mod.rs`) never calls `tablet::take_events()`.
  - `tablet::read_window` sleeps `10 ms` between `poll_for_event` checks and never wakes
    Rune's event loop.
  - `Pen::element` (`src/app/gesture.rs`) calls transitional shims `tablet::pressure_for`
    and `tablet::tilt_for`, which return empty vectors by design.
  - `gesture_preview` (`src/view/canvas.rs`) passes `pressure: &[]`, `tilt: &[]`, so
    live strokes never show pressure until commit.
  - `Calibration` (`src/app/hand.rs`) records empty pressure even though
    `ink::profile::calibrate` already measures pressure when present.

### Design

#### 1.1 Event-driven XI2 wakeup and draining

- Give `src/tablet.rs` an optional `SharedWake` (installed from `app::setup` alongside
  the existing waker). Whenever `read_window` pushes a `StylusEvent`, wake the UI thread
  immediately.
- Replace the fixed `10 ms` `thread::sleep` in `read_window` with a `poll(2)` wait on
  the X11 connection fd (`timeout = 50 ms` so `STOP`/generation retirement remains
  prompt without busy-waiting). Drain all pending X11 events in a tight inner loop
  before returning to `poll(2)`.
- Call `self.drain_stylus_events(tx)` at two points on the UI thread:
  1. In `app::poll` (`src/app/mod.rs`).
  2. At the top of `AppState::drag_with` (`src/app/gesture.rs`), so queued XI2 events
     take ownership *before* Rune's emulated pointer `Drag` is handled.

#### 1.2 Coordinate mapping and chrome hit-testing

- Convert `StylusEvent` physical window pixels `(x, y)` to logical window points by
  dividing by `self.display_scale.get().max(0.01)` (matching Rune's `Drag` space), then
  to world coordinates via `screen_to_world`.
- A stylus `Press { button: 1 }` is claimed by the stylus canvas path **only** when:
  1. `modal == Modal::None` (or `Modal::Calibrate`, routed to calibration),
     `popover.is_none()`, `!presenting()`, and `!space_held`;
  2. the logical point is outside every measured chrome rect in `self.chrome` (toolbar,
     style panel, layers, AI panel, minimap, popovers, etc.); and
  3. `ev.tool == ToolKind::Eraser` **or** `self.tool.is_pen()` **or**
     `self.tool == Tool::Eraser`.
- Presses on UI chrome, modals, Select handles, or non-pen tools (Select, Rect, Line,
  Hand, etc.) are **not** claimed by the stylus path; Rune's standard pointer/widget
  routing handles them as usual.
- Non-button-1 presses (barrel buttons) are ignored by the stroke state machine for now.

#### 1.3 Dual-stream arbitration (no duplicate strokes, no dropped starts)

Because XWayland emits both XI2 slave events and emulated master-pointer `Drag` events
for the same physical pen contact:

- Tag `Pen` and `Gesture::Erase` with `source: StrokeSource` (`Pointer` vs.
  `Stylus { device_id: u16 }`), and add `suppress_pointer_drag: bool` to `AppState`.
- **XI2 `Press` arrives first (expected common path):**
  - Start the `Stylus` stroke or erase gesture and set `suppress_pointer_drag = true`.
  - While `suppress_pointer_drag` is true (or active gesture is `Stylus`), ignore Rune's
    emulated `Drag(Down / Move)` events; clear `suppress_pointer_drag` on Rune's
    `Drag(Up)` (and never block mouse drags once cleared).
- **Rune `Drag(Down)` arrives first (cross-connection race):**
  - If `Gesture::Stroke(pen)` or `Gesture::Erase` is active with `source == Pointer`,
    started within the last `50 ms`, and its start point is within `12` logical pixels
    of the arriving XI2 `Press { button: 1 }`: **promote** the gesture in place to
    `Stylus { device_id }`, replacing the initial point/time with the coherent XI2 event
    and setting `suppress_pointer_drag = true`.
- **Clean termination:**
  - `StylusKind::Release { button: 1 }` commits the stroke/erase using that event's final
    position, pressure/tilt, and `mods` (X11 keymask decoded to `rune::Mods`).
  - `StylusKind::Leave` (when no contact) or `window_focus(false)` safely ends or commits
    an in-flight stylus gesture and clears `suppress_pointer_drag` so the editor can never
    wedge.
  - Delete `tablet::pressure_for`, `tablet::tilt_for`, and the racy `ERASER_DOWN`
    shortcut once `ToolKind::Eraser` is driven from `take_events()` (keep a test hook
    for injecting `StylusEvent`s in unit tests).

#### 1.4 Sparse valuator carry-forward and invariants

XI2 devices omit unchanged valuator axes from a motion event's mask (`pressure: None` or
`tilt: None`).

- Store `last_pressure: Option<f32>` and `last_tilt: Option<[f32; 2]>` on `Pen`:
  - When a `Motion` event carries `Some(p)`, update `last_pressure = Some(p)`; when it
    carries `None`, reuse `last_pressure`. Same for `tilt`.
  - If `Press` arrived with `pressure: None` and the first `Motion` brings `Some(p)`,
    backfill point 0 with `p` so `pressure.len() == points.len()` holds cleanly.
  - If a stroke finishes with zero valid pressure (or tilt) samples, leave `e.pressure`
    (or `e.tilt`) empty — never invent values.
- Use `ev.time_ms.wrapping_sub(start_x_time_ms)` for `Pen::time_ms` on stylus strokes so
  timing is server-coherent rather than poll-jittered.
- Feed `StylusEvent` pressure into `Calibration` (`src/app/hand.rs`) when
  `Modal::Calibrate` is open so "My hand" learns real pressure dynamics.

#### 1.5 Persisted setting and brush response

- **Setting:** `Settings.pen_pressure: bool` in `src/ai.rs` (`#[serde(default = "default_true")]`,
  default `true`; missing key in older `settings.json` means `true`).
  - Toggle row **Pen pressure** in **Settings → Drawing & input** (`settings-pen-pressure`),
    saving immediately, with status feedback (`"Pen pressure on"` / `"Pen pressure off"`).
  - Register `Command::TogglePenPressure` in `src/app/command.rs` and the Command Palette
    (`src/app/action_registry.rs`).
  - When `pen_pressure` is `false`: the stylus still draws smoothly (and the eraser end
    still erases), but `Pen` leaves `pressure` (and tilt) empty so strokes keep uniform
    tool width.
- **Live preview:** extend `AppState::gesture_pen()` to return
  `(&[Point], &[u32], &[f32], &[[f32; 2]])` and pass `pressure` and `tilt` into
  `StrokeInput` in `src/view/canvas.rs` (`gesture_preview`).
- **Pencil pressure-to-opacity (streak-free):**
  - `Brush::Ink` keeps its strong per-sample width range (`[0.26, 1.14]`).
  - `Brush::Pencil` widens its per-sample width range slightly from `[0.50, 1.05]` to
    `[0.42, 1.15]` **and** modulates stroke-level opacity from recorded pressure:
    - Helper `ink::brush::pencil_opacity_factor(pressure: &[f32]) -> f32`:
      - Returns `1.0` when `pressure.is_empty()` (unchanged for mouse/legacy strokes).
      - Otherwise takes the stroke's median finite clamped pressure `p_med` (0..1) and
        maps `0.0..=1.0` → `0.62..=1.55` (centred near `1.0` at `p_med ≈ 0.45`, clamped
        so effective opacity `0.42 * factor` stays in `[0.26, 0.65]`).
    - Because the opacity multiplier is uniform across the stroke, Pencil keeps rendering
      as **one** seamless triangle soup (`push_painted_translucent` via
      `fill::seamless_triangles`), preserving the streak fix from `613893a` with zero
      band hairlines and zero self-overlap doubling.
    - Apply the same factor in `render/ink.rs`, `view/canvas.rs` (`gesture_preview`), and
      `export/mod.rs` so live preview, canvas, and SVG/PNG/PDF exports match.

---

## 2. Stroke smoothing ("rounded look") On / Off

### Current behaviour (root cause)

The rounded appearance of user-drawn pen strokes is **not** `Hand::Sketch` wobble (wobble,
tremor, and overshoot are already disabled when `natural == true` in `src/ink/mod.rs`):
1. `ink::mode()` unconditionally selects `fit::Mode::Recorded` whenever `input.natural`
   is `true` (every stroke with non-empty `time_ms`), even if `hand == Hand::Clean`.
2. `fit::Mode::Recorded` runs four passes in `src/ink/fit.rs`:
   - `corners()` (only turns `> 60°` windowed or `> 105°` sparse break the curve),
   - `denoise()` (quadratic fit over up to `7 px`, moving points up to `1.1 px`),
   - `thin()` (drops points up to `5 px` apart if turn `< 5°`, or `2.5 px` if `< 16°`),
   - `fair()` (two 4-point fairing passes) + `spline()` (Catmull-Rom cubic spline).
3. `gesture_preview` hardcodes `Hand::Clean` while `Pen::element` commits `defaults.hand`
   (`Hand::Sketch`), causing slight width/taper shifts on pen-up.
4. `brush::widths` clamps `reach(0.0)` to `1e-6`, which causes `ramp(0.0, 1e-6)` to pinch
   the first and last sample down to `tip` even when `taper_in == 0` / `taper_out == 0`.

### Design

#### 2.1 Independent `fit::Mode::Raw` and `smooth: Option<bool>` (Option B)

- **Ink fit (`src/ink/fit.rs`, `src/ink/mod.rs`):**
  - Add `fit::Mode::Raw`: runs `clean()` (drops non-finite / duplicate points within
    `1e-4`), handles `closed` endpoint deduplication, and returns a `Fitted` polyline
    directly through every kept vertex with every interior vertex treated as a polyline
    join — **no** `denoise`, **no** `thin`, **no** `fair`, **no** Catmull-Rom `spline`.
  - Add `pub smooth: bool` to `StrokeInput` (default `true` for all existing callers).
  - Update `ink::mode(input)`:
    - If `input.natural && !input.smooth` → `fit::Mode::Raw`.
    - Else if `input.natural` → `fit::Mode::Recorded`.
    - Else if `input.hand.is_clean()` → `fit::Mode::Exact`.
    - Else → `fit::Mode::Drawn`.
  - In `brush::widths` (`src/ink/brush.rs`): when `hand.taper_in == 0.0` (or
    `hand.taper_out == 0.0`), skip the corresponding end ramp (`1.0`) instead of clamping
    `reach` to `1e-6`.
- **Document schema (`src/scene.rs`):**
  - Add to `Element`:
    ```rust
    /// Whether a recorded freehand stroke is path-smoothed (`None` means legacy true).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smooth: Option<bool>,
    ```
  - Effective value everywhere (`render/ink.rs`, `export/mod.rs`, `ink_key_parts` hash,
    `fingerprint`): `e.smooth.unwrap_or(true)`.
  - Preserve `e.smooth` in `run_to_element` (partial erase splits) and copy/paste/style
    paste.
- **Persisted setting (`src/ai.rs`):**
  - Add `Settings.stroke_smoothing: bool` (`#[serde(default = "default_true")]`, default
    `true`).
  - `Pen::element` writes `e.smooth = (!smooth).then_some(false)` (or `Some(smooth)` when
    explicitly off; omitting `None` when `true` keeps JSON compact and identical to
    current files).
- **Live preview parity (`src/view/canvas.rs`):**
  - Pass `smooth: s.stroke_smoothing()` and the real active pen `hand`
    (`s.defaults.hand` resolved against `s.mine_hand`) into `gesture_preview`'s
    `StrokeInput`, so the live stroke matches the committed stroke pixel-for-pixel.

#### 2.2 User controls

- **Style panel (`src/view/style_panel.rs`):**
  - When `Tool::Pen` is active (or a selection includes `"freehand"` elements), show a
    compact **SMOOTHING** choice row (`Off` / `On`, or `Raw` / `Smooth`) right below
    `BRUSH`.
    - With nothing selected: toggles `Settings.stroke_smoothing` (saved immediately) so
      the next stroke uses it.
    - With freehand stroke(s) selected: updates `e.smooth = Some(on)` on the selected
      strokes in one undoable commit (and updates the setting when `Tool::Pen` is active,
      matching how other style controls behave).
- **Pen brush flyout (`src/view/toolbar.rs`):**
  - Add a compact toggle row (`Stroke smoothing` with On/Off state) below a divider in
    `brush_flyout`, so stylus-only users can flip it in one tap from the top toolbar.
- **Settings → Drawing & input (`src/view/modal.rs`):**
  - Add a **Stroke smoothing** On/Off row (`settings-stroke-smoothing`) alongside Smart
    snap, Hold to shape, and Pen pressure.
- **Command Palette (`src/app/command.rs`, `src/app/action_registry.rs`):**
  - Add `Command::ToggleStrokeSmoothing` ("Toggle stroke smoothing").

---

## 3. Hold-to-shape key, modifiers, and live preview

### Current behaviour

- `Settings.hold_to_shape: bool` exists in `src/ai.rs` (default `false`) and has a switch
  in **Settings → Drawing & input** (`src/view/modal.rs`).
- `AppState::hold_shape_candidate(&self) -> Option<HoldShapeCandidate>` exists in
  `src/app/gesture.rs` (checking `hold_to_shape() && pen.held_at_end()` +
  `recognize_shape(&pen.points)`), but `src/view/canvas.rs` never renders it and
  `app::poll` never wakes at `HOLD_MS` (420 ms).
- There is no `Command`, no Command Palette entry, no keyboard shortcut, no stylus-side
  quick toggle, and no per-stroke modifier key.

### Design

#### 3.1 Setting, Command Palette, shortcut, and quick toggle

- Keep **Settings → Drawing & input → Hold to shape** (`hold_to_shape`, default `false`),
  updating its helper text to document the `Shift` / `Alt` modifiers and toggle shortcut.
- Add `Command::ToggleHoldToShape` in `src/app/command.rs` and register it in
  `src/app/action_registry.rs` (`"view.hold-to-shape"`, title `"Hold to shape"`,
  shortcut `"Alt+Shift+G"`).
- Bind **`Alt+Shift+G`** in `src/app/keys.rs` (verified unused; `Alt+Shift+N` is Smart
  snap, `Alt+Shift+H` is Align Center H, `Alt+Shift+S` is Boolean Subtract). Shows status
  `"Hold to shape on"` / `"Hold to shape off"`.
- Add a compact **Hold to shape** toggle row in the Pen toolbar's `brush_flyout`
  (`src/view/toolbar.rs`) right next to Stroke smoothing, so tablet-only users can toggle
  it without opening Settings or reaching for the keyboard.

#### 3.2 Per-stroke modifier keys

Pass `mods: rune::Mods` into `drag_up` / `drag_up_gesture` (`src/app/gesture.rs`) and
track live modifier state during `Gesture::Stroke` (updated from `drag_move`, stylus
`ev.mods`, and `on_key` / `key_up` while a gesture is active):

| `hold_to_shape` setting | Modifier held at release | Behaviour |
|---|---|---|
| **Off** (default) | None | Always commits freehand (no conversion). |
| **Off** | **`Shift`** | Runs `recognize_shape` immediately (**no 420 ms wait**). If recognised (`line`, `rect`, `ellipse`), converts on release and keeps Pen/Highlighter active; if unrecognised, commits freehand. |
| **On** | None | Converts on release if held still `>= 420 ms` (`HOLD_MS`) and recognised; otherwise commits freehand. |
| **On** | **`Shift`** | Converts immediately on release if recognised (skips the 420 ms wait). |
| **On** | **`Alt`** | Suppresses hold-to-shape for this stroke — always commits freehand (matches `Alt` bypassing Smart snap). |

- Note on `src/app/keys.rs`: during `s.gesture.is_some()`, `on_key` still swallows
  non-Escape keys, while modifier transitions (`Shift`/`Alt`) update the active stroke's
  preview state so pressing or releasing `Shift`/`Alt` while holding the pen down
  immediately shows or hides the ghost preview.

#### 3.3 Before-release ghost preview and wake timer

- **Wake timer:** When `Gesture::Stroke(pen)` is active and `self.hold_to_shape()` is on
  (and `Alt` is not held):
  - Each `Pen::move_to` (or stylus motion that appends a point) schedules
    `tx.wake_after(Duration::from_millis(HOLD_MS + 10))`.
  - In `app::poll`, if `Gesture::Stroke` is active and `hold_shape_candidate()` newly
    became `Some` (crossed the 420 ms threshold while stationary), return `true` so the
    view redraws with the ghost preview.
- **Candidate calculation:** Extend `AppState::hold_shape_candidate(&self)` so it returns
  `Some(HoldShapeCandidate)` when:
  - `Gesture::Stroke(pen)` is active, `pen.points.len() >= 6`, and
  - either `(pen.shift_held && !pen.alt_held)` **or**
    `(self.hold_to_shape() && !pen.alt_held && pen.held_at_end())`,
  - and `recognize_shape(&pen.points)` returns `Some(kind)`.
  - For `kind == "line"`, include the endpoints `[first, last]` on `HoldShapeCandidate`
    so the preview draws the exact diagonal line release will commit (not just a
    bounding box).
- **Canvas rendering (`src/view/canvas.rs`):**
  - When `s.hold_shape_candidate()` is `Some(candidate)`:
    - Dim the underlying live freehand preview slightly (e.g. `0.35×` opacity) and draw
      the recognised shape (`line`, `rect`, or `ellipse`) as a crisp accent-coloured
      preview outline on top.
    - Moving the pen again resets `held_at_end()` (clearing the ghost back to normal live
      freehand), so release never surprises the user.

---

## Changes by file

| File | Changes |
|---|---|
| `src/tablet.rs` | Store `SharedWake`; replace `10 ms` sleep with `poll(2)` on X11 fd + wake on push; keep `take_events()`, add test event injection; remove `pressure_for`, `tilt_for`, and `ERASER_DOWN` once gestures consume the stream. |
| `src/ai.rs` | Add `pen_pressure: bool` (default `true`) and `stroke_smoothing: bool` (default `true`) to `Settings`. |
| `src/scene.rs` | Add `pub smooth: Option<bool>` (`skip_serializing_if = "Option::is_none"`) to `Element`. |
| `src/ink/fit.rs` | Add `Mode::Raw` returning clean polyline without `denoise`/`thin`/`fair`/`spline`. |
| `src/ink/mod.rs` | Add `pub smooth: bool` to `StrokeInput`; route `natural && !smooth` to `fit::Mode::Raw`. |
| `src/ink/brush.rs` | Fix zero-taper endpoint clamp (`taper_in`/`taper_out == 0.0`); widen Pencil width range to `[0.42, 1.15]`; add `pencil_opacity_factor(&[f32]) -> f32`. |
| `src/render/ink.rs`, `src/export/mod.rs` | Pass `smooth: e.smooth.unwrap_or(true)` into `StrokeInput`; apply `pencil_opacity_factor(&e.pressure)` for `Brush::Pencil`; include `e.smooth` in ink cache key / fingerprint. |
| `src/app/gesture.rs` | Drain `tablet::take_events()` with chrome hit-test, dual-stream arbitration/promotion, valuator carry-forward, coherent eraser, and `Stylus` `mods`; store `smooth`, `pressure`, `tilt`, `shift_held`, `alt_held` on `Pen`; pass `mods` to `drag_up`; extend `HoldShapeCandidate` with line endpoints; add `set_pen_pressure` / `toggle_pen_pressure` and `set_stroke_smoothing` / `toggle_stroke_smoothing`; preserve `e.smooth` in `run_to_element`. |
| `src/app/mod.rs` | Wire `tablet::set_waker` in `setup`; drain stylus events and check hold-to-shape 420 ms wakeup in `poll`. |
| `src/app/hand.rs` | Accept stylus `pressure` samples in `Calibration` when `Modal::Calibrate` is open. |
| `src/app/command.rs`, `src/app/keys.rs`, `src/app/action_registry.rs` | Add `Command::TogglePenPressure`, `Command::ToggleStrokeSmoothing`, `Command::ToggleHoldToShape`; bind `Alt+Shift+G` to `ToggleHoldToShape`; track modifier updates during active strokes. |
| `src/app/style.rs`, `src/view/style_panel.rs` | Add `smooth_value()` / `set_smooth(bool)`; show **SMOOTHING** row for `Tool::Pen` and freehand selections. |
| `src/view/toolbar.rs` | Add compact **Stroke smoothing** and **Hold to shape** toggles in `brush_flyout`. |
| `src/view/modal.rs` | Add **Pen pressure** and **Stroke smoothing** rows in Settings → Drawing & input; update **Hold to shape** description with `Shift` / `Alt` / `Alt+Shift+G`. |
| `src/view/canvas.rs` | Pass live `pressure`, `tilt`, `smooth`, and active pen `hand` in `gesture_preview` (plus Pencil opacity factor); render `hold_shape_candidate()` ghost preview over dimmed stroke. |
| `docs/limitations.md`, `docs/tutorials.md`, `docs/features/snap.md`, `docs/keyboard-shortcuts.md` | Update stylus pressure status, stroke smoothing docs, and hold-to-shape shortcut/modifiers. |

---

## Compatibility

- **Existing drawings:** `Element.smooth` defaults to `None` (= smoothed `true`), and
  `pencil_opacity_factor(&[]) == 1.0`, so every previously saved drawing renders
  pixel-identically.
- **Older Crtalo builds:** ignore unknown `"smooth"` JSON fields gracefully (`#[serde(default)]`).
- **Existing `settings.json`:** missing `"pen_pressure"` and `"stroke_smoothing"` both
  default to `true`; missing `"hold_to_shape"` remains `false`.
- **Non-tablet / Wayland / headless runs:** `tablet::take_events()` is always empty, so
  mouse, trackpad, and headless scripted input keep their exact existing routing.

---

## Verification plan (tests to add when implementing)

1. **Stylus pressure & arbitration:**
   - Coherent `StylusEvent` sequence (`Press` → `Motion` with sparse `None` pressure →
     `Release`) produces aligned `points`/`pressure`/`tilt`/`time_ms` with no duplicate
     stroke when emulated Rune `Drag` events arrive either *after* or *within 50 ms
     before* the XI2 `Press`.
   - Stylus `Press` over a chrome rect does not start a canvas stroke.
   - `ToolKind::Eraser` starts and commits an erase (and respects `Shift` in `ev.mods`
     for partial erase); `pen_pressure = false` records empty `pressure`/`tilt`.
   - Pencil `pencil_opacity_factor` returns `1.0` for empty pressure, `< 1.0` for light
     pressure, `> 1.0` for heavy pressure, and translucent parts still emit zero band
     `Area`s/seams (preserving the `613893a` streak fix).
2. **Stroke smoothing:**
   - `fit::Mode::Raw` preserves sharp corners and vertices without `denoise`/`thin`/`fair`
     or Catmull-Rom rounding; `Mode::Recorded` continues to smooth.
   - `e.smooth = None` renders identically to `Some(true)`; `Some(false)` renders raw.
   - `Hand::Clean` with `taper_in = 0` / `taper_out = 0` does not pinch endpoints.
   - Style panel shows the smoothing control for `Tool::Pen` and selected freehand
     strokes; live preview matches committed stroke width and smoothing.
3. **Hold-to-shape:**
   - Setting `Off` + `Shift` held at release converts recognised `line`/`rect`/`ellipse`
     immediately without waiting 420 ms, and returns to Pen/Highlighter.
   - Setting `On` + `Alt` held at release keeps the stroke freehand even after `HOLD_MS`.
   - `Alt+Shift+G` and `Command::ToggleHoldToShape` toggle and persist `hold_to_shape`.
   - `hold_shape_candidate()` returns `Some` (with exact line endpoints) when `Shift` is
     held or after `HOLD_MS`, and returns `None` when `Alt` is held or the stroke moves
     again.

---

## Status as built

Built, as designed:

- **1.1 to 1.4 (stylus stream):** `tablet::set_waker` is installed from `app::setup`; the reader
  waits on the X11 socket with `poll(2)` (50 ms timeout) and wakes the UI per event; both drain
  points call `drain_stylus_events` (`app::poll`, and the top of `drag_with`). Chrome hit-testing,
  `StrokeSource` arbitration, the 50 ms and 12 px promotion, and clean termination (release,
  leave, window focus loss) are in `src/app/gesture.rs`. Sparse valuators carry forward, and
  `time_ms` is relative to the press. `tablet::pressure_for` and `tilt_for` are deleted.
- **1.5 (setting and brush):** `Settings.pen_pressure` (default on), `Pencil` width `[0.42, 1.15]`,
  `ink::brush::pencil_opacity_factor` (applied in the canvas preview, `render/ink.rs`, export
  and replay), and the live pen pressure and tilt in `gesture_preview`.
- **2 (smoothing):** `fit::Mode::Raw`, `StrokeInput.smooth`, `Element.smooth` (absent means
  smoothed, and nothing is written for it when on), the zero-taper fix in `brush::widths`, the
  style panel SMOOTHING row, the brush flyout toggles, the Settings row and the Command Palette
  command.
- **3 (hold to shape):** `Command::ToggleHoldToShape` bound to `Alt+Shift+G`, the flyout toggle,
  the modifier table (Shift at release, Alt to suppress), `Pen::shift_held` and `alt_held` kept
  live from key and stylus events, the wake timer at `HOLD_MS + 10`, the redraw when the
  candidate appears (`hold_preview_ready` in `app::poll`), and the canvas ghost with line
  endpoints (the live stroke dims to 0.35).
- **Docs:** `CHANGELOG.md` (Unreleased, Added and Changed), `docs/features/snap.md`,
  `docs/keyboard-shortcuts.md`, `docs/limitations.md`, `docs/tutorials.md`, and the tutorial card
  in `src/tutorials.rs`, which must match `docs/tutorials.md` (a test checks it).

Deviations from the design:

- **`ERASER_DOWN` is kept.** Section 1.3 says to delete the eraser shortcut once `ToolKind::Eraser`
  comes from `take_events()`. It is still the pointer path's guard. The reader sets it as soon as
  it reads a contact event, so it is normally known before Rune's emulated `Drag` reaches the app.
  Without it, a pointer drag that starts before the XI2 press and runs past the 50 ms promotion
  window could draw a pen stroke with the eraser end. That is reasoning from the code, not a
  measurement; removing the guard needs a check on a real pen first.
- **Replay applies the Pencil pressure factor.** Section 1.5 names the canvas, `render/ink.rs` and
  export; replay also draws recorded Pencil strokes, so it uses the same factor
  (`replay.rs`, with a test in `replay/tests.rs`).
- **Smoothing and clean hands:** `Hand::Clean` strokes keep full width at both ends, because a
  zero taper now skips its ramp instead of clamping it to `1e-6` (section 2.1).

Open:

- **Real hardware.** The stylus path is tested with synthetic `StylusEvent`s and offscreen
  renders only. Pressure, tilt, the eraser end, and the dual-stream race (Rune's `Drag` before
  and after the XI2 press) have not been run on a tablet.
- **The hold-to-shape ghost is not in a picture.** Its candidate and endpoints are tested, but a
  snapshot cannot hold a pen still for 420 ms, so the ghost has no visual check here.
- **Pen calibration with pressure** (`Calibration` in `hand.rs`) records the samples but is not
  tested on a device.
- **Wayland.** Native `zwp_tablet_v2` support is not in this change, as the design says.
