# Crtalo next: build contract

The product design is [design.md](design.md). This file fixes the boundaries between modules so several people can build at once. If you must change a boundary, change it here in the same commit and say so in your hand-off.

## Decisions

- Images are embedded in the document (version 3). Legacy version 2 drawings keep images in `<document stem>.assets/sha256-<hash>.<ext>`, which is read but not written.
- Live drawing from an OpenCode chat is an opt-in switch per window, off by default.
- New pen strokes use `hand: sketch` in Draw mode. Shapes use `hand: clean` in every mode unless the call names a hand. A person drawing with the pen gets brush `ink` and their own recorded stroke, smoothed but never wobbled.
- Version 1 documents load and look the same apart from real ellipses and explicit ink colours. A document becomes version 3 the first time it is edited, and version 2 drawings are written as version 3 on their next save.

## Rules for everyone

- Rust 1.98.1, edition 2024. `cargo fmt`, `cargo clippy --locked --all-targets -- -D warnings` and `cargo test --locked` must pass.
- Never panic on document, clipboard, model or network data. Bound every size. Untrusted text is never a path, a shell argument or an instruction.
- The document is changed only through `Store::commit`, one commit per user action.
- Stable output: anything random is seeded from the element ID.
- No new dependency unless this file lists it. Present for this work: rune-kit (default features off), sha2, strsim, kurbo, roxmltree, serde_yaml_ng, image (png, jpeg, webp).
- Tests prove behaviour. For anything visible, render it with `--snap` and look at the picture before calling it done.
- Rune is pinned at `ba32e19f24218abe8f4ca8de59bb010b2663e199`; read its source and AGENTS.md in the cargo git checkout instead of guessing its API.

## Document (`src/scene.rs`)

The version 2 types are in place. `auto` is a valid colour: it is the only ink that adapts to dark mode. Explicit colours never change. Absent `brush` means a uniform version 1 line; absent `hand` means clean.

## `src/ink`: pure, no Rune types

```rust
pub struct StrokeInput<'a> { pub points: &'a [[f32; 2]], pub d: Option<&'a str>, pub closed: bool,
    pub brush: Brush, pub hand: &'a HandProfile, pub size: f32,
    pub pressure: &'a [f32], pub time_ms: &'a [u32], pub seed: &'a str, pub natural: bool }
pub struct Sample { pub x: f32, pub y: f32, pub width: f32, pub t: f32 }      // t: seconds from stroke start
pub struct InkStroke { pub samples: Vec<Sample>, pub duration: f32 }          // plus bounds(), slice(t), segments(tolerance)
pub fn ink(input: &StrokeInput) -> InkStroke;                                 // natural = recorded by a person: smooth only
pub fn profile(hand: Hand) -> HandProfile;                                    // Mine falls back to Sketch
pub fn calibrate(strokes: &[Recorded]) -> HandProfile;                        // serde, saved by the app
pub fn flatten(d: &str, tolerance: f32) -> Result<Vec<Subpath>, String>;      // SVG path data
pub fn simplify(points, pressure, time_ms, tolerance) -> ...;                 // for recorded input
pub fn solid(region: &[[f32; 2]]) -> Vec<Vec<[f32; 2]>>;                      // simple polygons, safe for self-intersections
pub fn hatch(region: &[[f32; 2]], options: &Hatch, seed: &str) -> Vec<Vec<[f32; 2]>>;   // zig-zag passes inside the region
pub fn outline(kind, w, h, radius) -> Vec<Vec<[f32; 2]>>;                     // rect, ellipse, diamond as separate hand strokes
pub fn letter(text: &str, size: f32) -> Lettering;                            // strokes per glyph, advance, line breaks; fallback glyph list
pub fn arrowhead(tip, from, style, size) -> ...;
pub fn timeline(strokes: &[Timed], target: Option<f32>, seed: &str) -> Timeline; // pen-up moves, pauses; at(t) -> Pose
pub fn metrics(strokes, timeline) -> Metrics;                                 // the four numbers in design section 1
```

## `src/import`: pure, no Rune types

```rust
pub enum Format { Crtalo, Excalidraw, Svg, Mermaid, Sql, Compose, OpenApi, Table, Code, Url, Prose, Text }
pub struct Candidate { pub format: Format, pub detail: String, pub confidence: f32 }
pub fn detect(text: &str, html: Option<&str>) -> Vec<Candidate>;              // best first, never empty for nonempty text
pub struct Options { pub at: [f32; 2], pub hand: Hand, pub dark: bool }
pub struct Imported { pub elements: Vec<Element>, pub warnings: Vec<String> } // centred on `at`, one shared group, author import
pub fn import(format: Format, text: &str, options: &Options) -> Result<Imported, String>;
pub fn to_mermaid(elements: &[Element]) -> String;                            // best effort
pub fn guess_language(text: &str) -> Option<&'static str>;
```

## `src/canvas_api`: pure tool core used by both MCP servers and HTTP

```rust
pub struct Draft { .. }              // a Document being drawn, revision, strokes by stage, asset folder
pub fn call(draft: &mut Draft, name: &str, args: &Value, host: &mut dyn Host) -> ToolResult;
pub trait Host { fn look(..); fn export(..); fn place_image(..); fn strokes_added(..); }   // rendering and delivery
pub fn tools(profile: Profile) -> Vec<Value>;    // MCP schemas; Profile::{Headless, Editor, Live}
pub fn guide() -> &'static str;                  // resource crtalo://guide/drawing
```

Arguments are checked strictly on JSON before deserialising: unknown fields are errors with "did you mean", and every problem is reported together, each with its path. Bounds are always computed from points; supplied values are ignored.

## Rendering (`src/render`)

```rust
pub struct RenderContext<'a> { pub viewport: &'a Viewport, pub size: [f32; 2], pub dark: bool, pub assets: &'a Assets, .. }
pub fn document(root: El, document: &Document, context: &RenderContext) -> El;
```

One cached `Shape` per stroke, never one element per segment. Brush opacity goes on the element so overlaps inside a stroke do not double up.

Headless flags, all with `--headless-document FILE --canvas-only`:

| Flag | Meaning |
|---|---|
| `--view X,Y,W,H` | World rectangle to show, fitted inside `--size` |
| `--fit [PADDING]` | Show all content |
| `--paper COLOUR` | Paper colour; `none` is transparent |
| `--plain` | No dots |
| `--grid-overlay` | Labelled coordinate grid for models |
| `--only ID,ID` | Draw only these elements |
| `--until SECONDS` / `--replay` | A moment of the replay / the whole replay |

`--theme light|dark` is Rune's own flag and is always passed explicitly by our callers.

## Who owns what

| Area | Files |
|---|---|
| Structure and renderer fixes | `src/app/**`, `src/view/**`, `src/render/**`, `src/replay.rs`, `src/persistence.rs`, `src/main.rs` |
| Ink | `src/ink/**` |
| Import | `src/import/**` |
| AI and MCP | `src/canvas_api/**`, `src/mcp.rs`, `src/ai.rs`, `src/service.rs`, `tests/headless_service.py`, `tests/import_copy_service.py` |

Outside your area, make only the one-line changes you need to compile, and list them in your hand-off.

## Git

Work in your own worktree and feature branch. Commit, then `git-mq add <branch>` from it and stop. Do not run `git-mq run`, merge to main, push, install the app, or touch the running service on port 7332. Use `CARGO_BUILD_JOBS=4`.
