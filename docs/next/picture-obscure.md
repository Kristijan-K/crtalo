# Pictures: blur and pixelate regions

Low-level design, 2026-12-19, `main` at `dc8c3ec`. Index and handoff contract: [five-features.md](five-features.md).

## 1. What and why

Today a picture has **Crop**, **Redact** (solid black, burned into SVG/PDF exports) and **Spotlight**.
Screenshot work also wants the softer looks every annotation tool has: **Blur** (frosted) and
**Pixelate** (mosaic) over faces, names, emails, keys. They read as "hidden" without a black slab.

Decisions:

1. **Obscured pixels are computed on the CPU, once, by one function**, and that processed picture
   is what every output draws: the window, PNG, MP4/GIF, Copy as PNG, `canvas.look`, SVG and PDF.
   Not the GPU `El::blur` (it is capped at 64 device pixels and skipped nowhere predictable, so the
   window and the SVG would disagree, and a weak GPU blur can leave text readable).
2. **Fail closed.** While the processed picture is not ready, the region is drawn as an opaque
   neutral grey box, never as the original pixels. Same for a decode error.
3. **Blur and pixelate are not secure.** Mosaics and blurs of text can sometimes be reversed
   (e.g. Depix). The UI, skill and docs say: *Blur and Pixelate hide things from a casual look; use
   Redact for secrets.* Minimum strengths (below) keep the cheap reversals out, but the promise
   stays "obscure", never "redact". The existing stance in `docs/next/design.md:167` is kept.
4. Like redaction, they change **exports only**. The source picture in the drawing is untouched and
   **Reset** brings everything back.

## 2. Data model (`src/scene.rs`)

```rust
/// A region of a picture whose pixels are blurred or pixelated in every output.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Obscure {
    /// `[x, y, w, h]` fractions of the whole, uncropped picture (same space as `redact`).
    pub rect: [f32; 4],
    pub kind: ObscureKind,
    /// Strength as a fraction of the picture's longer natural side: the pixelate block side,
    /// or the blur radius. Clamped to [MIN_OBSCURE, MAX_OBSCURE] on write.
    #[serde(default = "obscure_default")]
    pub strength: f32,
}
names!(ObscureKind { Blur = "blur", Pixelate = "pixelate" });

pub const MIN_OBSCURE: f32 = 0.006;   // 12 px on a 2000 px screenshot
pub const MAX_OBSCURE: f32 = 0.08;
pub const OBSCURE_PRESETS: [(&str, f32); 3] = [("light", 0.008), ("medium", 0.015), ("strong", 0.03)];
fn obscure_default() -> f32 { 0.015 }
```

`ImageData` gains:

```rust
/// Blurred and pixelated regions, applied in order, before redactions and before the crop.
#[serde(default, skip_serializing_if = "Vec::is_empty")]
pub obscure: Vec<Obscure>,
```

- **Strength is relative to the picture**, not to screen pixels, so an SVG rasterized at 2× for
  export and the 2048-px window texture look the same. `px = strength * max(natural_w, natural_h)
  * (raster_side / natural_side)`, rounded, at least 2 px.
- **Validation** (`valid_content`, `src/scene.rs:1134`): `obscure.len() <= 200`,
  `redact.len() + obscure.len() <= 1_000`, each `rect` passes `valid_fraction`, each `strength` is
  finite and in `MIN_OBSCURE..=MAX_OBSCURE`.
- **Feature tag** `PICTURE_OBSCURE_FEATURE = "picture-obscure"` in `KNOWN_FEATURES`, added by
  `required_features` when any picture has a non-empty `obscure`. Without it an older build would
  silently drop the field on save and **reveal** the content: this is a privacy bug, not a cosmetic
  one, so the tag is mandatory.
- `tests/fixtures/drawing-fields.txt`: `image.obscure picture-obscure`,
  `image.obscure[].rect picture-obscure`, `.kind`, `.strength`.
- Struct literals to fix: `src/compat_tests.rs:83-100`, `src/collab/mod.rs:745-755`, plus the
  `ImageData {` literals that do not use `..Default` (`bgrep -n "ImageData \{"`).
- Change hashes: add `obscure` to `render/mod.rs` `fingerprint` (loop at `:1524`) and to the
  destructure in `spatial.rs:259` (compile error until done).
- Merge and Live Share need nothing: `image` is one opaque merge key (`merge/engine.rs:788`) and
  sync sends whole elements. Add the field to the populated `image` JSON in
  `merge/references.rs:233`'s test so the test keeps covering every field.

## 3. The pixel engine (`src/picture_fx.rs`, new)

One pure module, no Rune, no I/O. Both outputs call it.

```rust
/// Applies every obscure region, in order, to a picture's own pixels (before redaction and crop).
pub fn apply(picture: &mut image::RgbaImage, natural: [f32; 2], regions: &[Obscure]);
/// The pixels a region covers: the same floor/ceil span as redactions.
pub fn region_pixels(rect: [f32; 4], w: u32, h: u32) -> [u32; 4];
/// Hash of the regions for cache keys (stable across runs: f32 bits + kind).
pub fn regions_hash(regions: &[Obscure]) -> u64;
```

- **Move** `redaction_pixels` and `pixel_span` from `export/mod.rs:685-700` into this module
  (`pub(crate)`), and have `export::black_out` call them. One definition of "the pixels a region
  touches".
- **Pixelate:** grid anchored at the region's top-left pixel; block side `b = px(strength)`; each
  block (clipped to the region) is filled with the **mean** of its RGBA (alpha-weighted colour, so
  transparent PNG edges do not go dark). Deterministic, integer maths (u64 sums).
- **Blur:** three passes of a separable box blur with radius `r = px(strength)` (approximates a
  Gaussian of σ ≈ r), **sampling only inside the region** (clamp to region edge). Sampling inside
  only means the blurred block never pulls in neighbouring visible pixels and the result depends
  only on the region's own pixels. Then add a fixed-seed dither of ±1 per channel (seeded by
  `regions_hash` and pixel index), which costs nothing visually and defeats exact-match
  deconvolution against a candidate text rendering.
- **Cost bound:** O(region pixels × 6) for blur, O(region pixels) for pixelate. A 4096² picture
  fully blurred is ~100 M ops, fine on a worker thread; the export path already runs off the UI
  thread.
- **Order** in every output: obscure → redact (black always wins) → crop → spotlight (vector dim).

Unit tests in the module:
`pixelate_blocks_are_the_mean_of_their_pixels`, `pixelate_never_changes_pixels_outside_the_region`,
`blur_never_reads_outside_the_region` (put a red stripe just outside; assert no red inside),
`blur_of_high_contrast_text_reduces_edge_energy_below_threshold` (render "SECRET" in a tiny bitmap
font via `image` primitives; assert Sobel energy drops by ≥ 90% at medium),
`strength_is_relative_to_the_natural_size` (same fraction on 1000 px and 2000 px → block sides
differ by 2×), `regions_hash_is_stable`.

## 4. File export (SVG, PDF)

`src/export/mod.rs`:

- `edited(data)` (`:653`): add `|| !data.obscure.is_empty()` so a vector SVG with obscured regions
  is rasterized (otherwise the SVG would be embedded as vector and keep the content).
- `picture_file` (`:629`): after decoding/rasterizing and **before** `black_out`, call
  `picture_fx::apply(&mut picture, data.natural, &data.obscure)`.
- PDF needs nothing: it decodes the data URI `picture_file` produced (`pdf.rs:341`).

Tests in `src/export/picture_tests.rs`: add `blur` and `pixelate` and `pixelate+redact` to
`features()` (`:30`) with an `assert_obscured` helper (no pixel in the region equals the
original's high-contrast marker colour; the region's variance is below a bound); and
`an_svg_with_an_obscured_region_is_rastered_without_its_source_text` (mirror of
`canvas_api/picture.rs:540`, asserting the SVG `SECRET` text is absent from the export).

## 5. Window path (editor, PNG, MP4/GIF, Copy as PNG, look)

All of these draw through `render::cards::image` (`src/render/cards.rs:933`) with the texture from
`Assets::picture_as` (`src/assets.rs:746`).

**Assets** (`src/assets.rs`):

- Extend `PictureKey` (`:60`) with `fx: u64` (`picture_fx::regions_hash`, 0 when none).
- New `Assets::picture_fx(name, colors, px, natural, regions) -> Picture`: same worker-thread
  decode as `picture_as`, but decode to `RgbaImage` (raster: `image::load_from_memory`; SVG:
  `rune::image::svg_rgba` at `svg_pixels()`), call `picture_fx::apply`, then `cache.rgba(w, h, ..)`.
  When `regions` is empty it is exactly `picture_as` (no extra decode, same key with `fx = 0`).
- Memory: a processed picture is a second texture of the same asset. It counts toward
  `MAX_CACHE_BYTES`; evict the unprocessed one first when both exist and the element no longer
  shows it.

**Render** (`src/render/mod.rs`): `picture_of` (`:640`) and `picture_pixels` (`:653`) pass the
element's `obscure` through, so `tiles.rs` slots (`:607`, `:1763`, `:2118`) key on it. The tile
`fingerprint` already includes `obscure` (section 2).

**Card** (`cards::image`):

- The `pixels` drawn are the processed texture.
- **Fail closed:** when the element has obscure regions and the processed picture is `Loading` or
  `Broken`, draw the unprocessed picture if it is ready **plus an opaque `#8a8f98` rect over each
  region**, or the placeholder when nothing is ready. The snapshot/video children already wait for
  pictures to be `Ready` before the frame they write; add obscure to that readiness check (find it
  next to `drawable_picture`, `tiles.rs:607`) so an export never captures the grey fallback.
- Draw nothing extra over a processed region (no border) except in the editor when the picture is
  selected and the Blur or Pixelate mode is on: a 1 px dashed accent outline per region, so people
  can see what is obscured. Exports never draw it (it is editor chrome, keyed on selection).

Tests: `tests/headless_render.rs` gains `an_obscured_picture_is_pixelated_in_the_png_export` and
`an_obscured_picture_is_pixelated_in_the_replay_video` (copy `redacted_picture_document` `:618`;
assert the region's pixel variance is far below the original's and equals the CPU engine's
output within ±3 per channel). `src/replay/milestone_replay_tests.rs`: extend
`a_picture_alone_is_shown_whole_in_every_frame_with_its_redactions` to obscure.

## 6. Editor UI

**Mode** (`src/app/annotate.rs:21`): `Mode { Off, Crop, Redact, Blur, Pixelate, Spotlight }`.

- `finish_image_gesture` (`:865`): `Blur`/`Pixelate` push
  `Obscure { rect: to_original(e, drag), kind, strength: self.obscure_strength }` via a new
  `obscure_picture` beside `redact_picture` (`:248`), one `change_image` commit (one undo step).
- `AppState.obscure_strength: f32` (session only, default medium), not saved in settings.
- `reset_picture` (`:264`) also clears `obscure`.
- Drag preview (`src/view/canvas.rs:579-591`): for Blur/Pixelate fill with a light diagonal hatch
  of `p.ink.alpha(0.35)` (Redact keeps its solid fill), so the three are distinguishable while
  dragging.

**Bar** (`src/view/image_tools.rs:31`):

- Tools become `Crop · Redact · Blur · Pixelate · Spotlight` (keys `image-Blur`, `image-Pixelate`).
- When Blur or Pixelate is active, a three-chip strength group **Light · Medium · Strong**
  (keys `image-strength-light|medium|strong`) appears after the tools.
- `edited` (`:36`) includes `!obscure.is_empty()` so **Reset** shows.
- Hints (`fn hint`, `:19`): Blur: *"Drag over what to blur. Use Redact for secrets."*; Pixelate:
  *"Drag over what to pixelate. Use Redact for secrets."*

**Remove one region** (small, in scope because Reset-all is too blunt once there are three kinds):
in Redact/Blur/Pixelate mode, **Alt+click** inside an existing region of that kind removes the
topmost one (one undo step). Hint text mentions it. Helper `remove_region_at(e, world, mode)` in
`annotate.rs`.

**Keys**: none new globally. Esc and Enter unchanged (`keys.rs:160`, `:483`).

**Tutorials**: add a card "Blur or pixelate part of a picture" to `src/tutorials.rs` with keywords
blur, pixelate, mosaic, hide, privacy, face; no live walkthrough needed.

Tests (`annotate.rs` tests block, `:1546+`): `each_blur_is_a_fraction_rectangle_in_one_step`,
`pixelate_uses_the_chosen_strength`, `alt_click_removes_the_topmost_region_of_the_mode`,
`reset_clears_obscured_regions`; `image_tools.rs` view test for the strength chips.

## 7. Script API (`canvas.picture`)

`src/canvas_api/picture.rs`:

- `ACTIONS` (`:29`) and `enum Action` (`:32`) gain `Blur`, `Pixelate` (keep enum order equal to the
  array: `name()` indexes by discriminant). `takes_rect` true for both.
- New optional argument `strength`: `"light" | "medium" | "strong"` or a number in
  `MIN_OBSCURE..=MAX_OBSCURE`; add to `FIELDS` (`:21`). Refuse a number outside the range with the
  range in the message.
- Cap: `obscure.len() < 200` and the combined 1,000 cap, refused with "too many regions".
- `report` (`:186`): add `obscured` (count) and in `say`: *"Blurred and pixelated regions hide
  things from a casual look in SVG, PDF, PNG and MP4 exports; they are not a redaction."*
- `reset` clears `obscure` too.
- Schema (`schema.rs:648`): extend `choice(...)` and the description; add `strength`.
- `functions_doc.rs:124`: add a second example
  `canvas.picture({picture:'shot', action:'pixelate', rect:[0.62,0.08,0.3,0.06], strength:'strong'})`,
  regenerate `functions.md`.
- Skill: `skills/crtalo/annotate.md:58-74` table gains two rows; the rule "use `redact` for keys,
  passwords and personal data; `pixelate`/`blur` for faces and incidental detail".
  `function-reference.md:522-536` argument table. `SKILL.md:113` unchanged.

Tests in `picture.rs`: `a_pixelated_region_is_the_editors_data_and_the_picture_is_kept`,
`a_pixelated_svg_picture_is_rastered_without_its_source_text`,
`a_strength_out_of_range_is_refused_and_changes_nothing`,
`reset_brings_obscured_pixels_back`; service-level test in `canvas_api/headless/tests.rs` next to
`headless_routes_picture_to_the_picture_it_names` (`:1497`).

## 8. Not in this change

- Automatic detection ("blur every email/face"): needs OCR/face detection; later, through Ask AI.
- Per-region editing beyond Alt+click remove (move/resize handles on regions).
- Blur of non-picture elements (a region of the canvas): use a picture of the canvas instead.

## 9. Work packages

| Id | Title | Owns | Depends | Size |
|---|---|---|---|---|
| **PO1** | Data model + pixel engine + SVG/PDF export | `src/picture_fx.rs` (new), `src/scene.rs` (ImageData, validation, feature tag), `src/export/mod.rs` (picture_file, edited, move pixel helpers), `src/export/picture_tests.rs`, `tests/fixtures/drawing-fields.txt`, mechanical literal fixes, `render/mod.rs` fingerprint + `spatial.rs` hash lines only | – | hard |
| **PO2** | Window path: processed texture, fail-closed card, export readiness | `src/assets.rs`, `src/render/cards.rs` (`image`), `src/render/mod.rs` (`picture_of`, `picture_pixels`), `src/render/tiles.rs` (picture slots/readiness), `tests/headless_render.rs`, `src/replay/milestone_replay_tests.rs` | PO1 | hard |
| **PO3** | Editor UI: modes, strength chips, Alt+click remove, tutorial card | `src/app/annotate.rs`, `src/app/gesture.rs` (only if the gesture needs the mode), `src/view/image_tools.rs`, `src/view/canvas.rs` (`image_drag`), `src/tutorials.rs` | PO1 | medium |
| **PO4** | Script API + skill + docs | `src/canvas_api/picture.rs`, `schema.rs` (`picture_tool`), `functions_doc.rs`, `skills/crtalo/{annotate,function-reference,functions}.md`, `docs/features.md` (Images and annotation), `CHANGELOG.md` | PO1 (PO2/PO3 for the docs wording) | mechanical |

PO2, PO3 and PO4 run in parallel after PO1 merges. Acceptance for the feature: a screenshot with an
email pixelated and a face blurred exports to PNG, SVG, PDF and MP4 with the same look, the
email's original pixels are absent from SVG/PDF bytes, an older build opens the drawing read-only,
and Reset restores the picture.
