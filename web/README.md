# Crtalo browser viewer (milestone A)

A read-only web build of Crtalo: the real document renderer (`crate::render::document`,
the same code the desktop editor and exports use) running in a browser through Rune's
wasm32 target. It is a local feasibility build for milestone A of
`docs/next/web-share.md` — no collaboration, no editing, no network service, and
nothing is uploaded anywhere. Opening a drawing reads the file in the browser tab only.

## Build and serve locally

Desktop installs do not need any of this; only this build uses the wasm target.

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.130 --locked   # the version in Cargo.lock
scripts/web-build.sh            # release build into target/web (~minutes, cold)
scripts/web-build.sh --dev      # fast dev build (~2x the wasm; do not ship)
python3 -m http.server 8000 -d target/web   # then open http://localhost:8000
```

`scripts/web-build.sh` resolves the pinned Rune checkout from `Cargo.toml` (or
`$RUNE_DIR`), runs its `web-build.sh` for the `crtalo` package's `cdylib` library
(`src/lib.rs`), and installs `web/index.html` over the generated page. Serve the whole
folder: the host must serve `.wasm` as `application/wasm` and include `snippets/`.
WebGPU works over plain HTTP on `localhost`; from another machine the page needs
HTTPS. If neither WebGPU nor WebGL2 starts, Rune keeps drawing on its CPU canvas and
the viewer toolbar says GPU is unavailable with the reason.

## What it does

- Renders a drawing with the native renderer: wrapped text, bound arrows, strokes,
  rotations, components, charts, diagrams and images (embedded images decode from the
  file in memory; see Limitations for files whose images live beside them).
- Fits the drawing on open (the native headless `--fit` framing: content bounds padded
  24 pt, magnification capped at 8×), then pans with a one-finger/mouse drag or two
  fingers, zooms with pinch, Ctrl/⌘+wheel or trackpad, and zooms with plain wheel as a
  pan. Fit, − and + buttons sit in the bottom toolbar. Navigation changes only the
  viewer's camera, never the document.
- Loads a local drawing three ways: the **Open…** button's file picker, dropping (or
  pasting) a `.rune-canvas.json` / `.crtalo.json` file onto the page, and — for local
  tests — `?fixture=<name>` fetching `fixtures/<name>.crtalo.json` beside the page:

  ```sh
  mkdir -p target/web/fixtures
  cp /path/to/web-dense.crtalo.json target/web/fixtures/
  # open http://localhost:8000/?fixture=web-dense
  ```

  With no file it shows an embedded smoke drawing.

## Limitations (milestone A)

- View only. There is no editing, saving, live sharing or agent access, by design;
  those are later milestones in `docs/next/web-share.md`.
- Only drawings that embed their images (`embed_assets`) show pictures. A drawing
  whose images live in its `.assets` folder beside the file loads with those pictures
  missing (the file picker offers one file; there is no folder access in a browser).
  Embedded-image drawings — the shape the share milestones will send — are complete.
- Files over 64 MiB are refused with a message in the toolbar.
- Presentation scenes/slides, replay/flow animation, connector-flow particles and the
  editor's tile caching are not in the viewer: `render::document` draws the drawing's
  elements at the camera viewport, without the editor chrome. Hidden elements stay
  hidden, as native.
- The merge engine, shape-pack registry/CLI, stamp library file writing and other
  native-only entry points are compiled out of the wasm library (`src/lib.rs` lists the
  shared subset); the document types they produce still parse and render.
## Measured locally (2026-12-19, this machine, desktop Chrome)

- Release build: wasm 18,236,495 bytes raw / 6,577,373 gzip, `app.js` 29 KB gzip,
  Inter fonts 436 KB gzip — about 7.0 MB on the wire with gzip hosting, roughly
  2.8 s of transfer at 20 Mbps before compile/start. (Still large: the wasm carries
  Rune's full default feature set plus the shared import/chart/diagram code;
  `wasm-opt -Oz` was not installed here and is the obvious next trim.)
- Warm-cache first frame on loopback: under 1 s to the first drawn frame; the wasm
  itself transferred from the local server in ~0.6 s. No throttled cold-cache run was
  done, so the 5 s at 20 Mbps gate is an estimate from the transfer size, not a
  measurement.
- The synthetic fixtures (`tests/web-fixtures`, separate repo work) at 800×600 light
  match their native `--fit` captures element for element (bound-arrow endpoints,
  wrapped/clipped text, 24° rotation, dashed stroke, both component instances,
  transparent-image alpha over its backdrop); 390×844 phone emulation fits the same
  way. WebGPU and the WebGL2 fallback (`?backend=webgl`) both render. Navigation
  (drag pan, Fit/−/+ buttons, file picker callback, drag-drop load) was exercised in
  the browser; pinch itself was not synthesized — it arrives through the same
  `on_magnify` handler the buttons' zoom uses.
- Dense fixture (1,000 elements) pan: small scenes produced no long tasks; the dense
  scene's drag produced one ~104 ms long task on the release build (the settle
  rebuild) with the remaining frames under the 50 ms long-task threshold on this
  desktop. That does not meet the proposed p95 ≤ 33 ms phone budget as measured —
  expect a miss on a real phone until the viewer gets the editor's tile cache, and
  treat the phone number as unverified (emulation only, this machine is fast).
- Verified by desktop Chrome (emulated phone viewport included); a physical phone is
  still to be checked before any sharing milestone.
