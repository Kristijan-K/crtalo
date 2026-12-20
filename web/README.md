# Crtalo browser viewer

A read-only web build of Crtalo: the real document renderer (`crate::render::document`,
the same code the desktop editor and exports use) running in a browser through Rune's
wasm32 target. It works both offline (opening a local file in the browser tab, with
nothing uploaded anywhere) and as the read-only client for persistent Live Share rooms
over `/v1/live` (see [Live rooms](#live-rooms-read-only-browser-client) below).

## Build and serve locally

Release installers and `bin/install` build this fresh and ship it beside the program by default (see [Building from source](../docs/building.md)); building it by hand is only needed to look at the viewer on its own. `scripts/web-build.sh` installs the two prerequisites below when they are missing (set `CRTALO_WEB_BUILD_NO_SETUP=1` to refuse instead); only here is the wasm target used.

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

## Live rooms (read-only browser client)

With a `#v1.<link-id>.<base64url-secret>` fragment the viewer joins the service's
`/v1/live` room over a same-origin WebSocket (JS bridge, exponential-backoff
reconnect): Welcome snapshot, live commits from other participants, presence
(yours out; peers' cursors and selections drawn in per-peer colours), and
AssetGet fetching for referenced images. The browser client is view-only by
design: there are no editing tools and it never submits edits, regardless of
the room access the service reports. Navigation is pan (one finger or drag),
pinch/wheel zoom and Fit. A sequence gap triggers a rejoin for a fresh snapshot.
`web/mock_server.py` is a read-only stdlib test double for local checks (it
refuses any edit submission); the real service is the integration target.

One packaging note: the service sends `script-src 'self'`, so the boot code lives in
external `boot.js`, never inline. A loopback service restart moves the ephemeral
web port, so a browser tab cannot reconnect to the old origin after one — reopen
the invitation link (public tunnel origins are stable across restarts).

## Limitations

- View only. Browser guests can watch live rooms and see peers' cursors/selections, but
  there is no editing, saving or agent access from a browser, by design.
- In standalone local mode, only drawings that embed their images (`embed_assets`) show
  pictures. A drawing whose images live in its `.assets` folder beside the file loads
  with those pictures missing (the file picker offers one file; there is no folder
  access in a browser). In live rooms, referenced images are fetched from the service
  over `AssetGet` (with any `redact`/`obscure` regions baked server-side).
- Files over 64 MiB are refused with a message in the toolbar.
- Presentation scenes/slides, replay/flow animation, connector-flow particles and the
  editor's tile caching are not in the viewer: `render::document` draws the drawing's
  elements at the camera viewport, without the editor chrome. Hidden elements stay
  hidden, as native.
- The merge engine, shape-pack registry/CLI, stamp library file writing and other
  native-only entry points are compiled out of the wasm library (`src/lib.rs` lists the
  shared subset); the document types they produce still parse and render.
## Measured locally (2026-12-19, this machine, desktop Chrome)

- Release build: wasm 18,860,158 bytes raw / 6,751,563 gzip, `app.js` 29 KB gzip,
  Inter fonts 436 KB gzip — about 7.2 MB on the wire with gzip hosting, roughly
  2.9 s of transfer at 20 Mbps before compile/start. (Still large: the wasm carries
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
- Dense fixture (1,000 elements) pan, measured in steps on this desktop (release
  build, CDP drags): a long task per pan step with tiles (19 tasks of 50-100 ms),
  9 with range-sync deferred, 6 with the whole-document layer. Root cause was
  `view()` itself: Rune runs it per live frame, and each run rebuilt the document
  layer. The layer is now memoized (`rune::memo`, keyed on document version,
  built camera, size and picture readiness), which cut a dense
  drag to 3 long tasks (56-63 ms — the settle/decode rebuilds, not per-step)
  with the remaining frames under the 50 ms long-task threshold. That still does
  not prove the proposed p95 <= 33 ms phone budget — expect a miss on a real
  phone until profiled there (emulation only, this machine is fast). Cold
  loopback transfer of the 18.9 MB wasm took ~0.35 s; warm reload to first frame
  was <0.9 s including tool overhead. A throttled cold load (20 Mbps shaping,
  gzip) reached the first fixture frame in ~7.5 s — over the 5 s target; the
  6.75 MB gzip wasm plus compile time is the cost to attack (wasm-opt).
- Live read-only interop was verified against the real service (rev 3f3a7ca,
  >= cb01e08) in the earlier editing-enabled client and re-verified for this
  read-only build on loopback: Welcome/commits render, downgrade and
  re-escalation (old socket ended, old URL generically refused, fresh URL
  rejoins) behave, and service-restart rejoin via a fresh link works. Browser
  editing itself was removed by owner decision and is not part of this client.
  Pinch was not synthesized (trusted-event bridges ignore synthetic gestures;
  the magnify handler path is unit-tested). A physical phone is still to be
  checked before any sharing milestone.
