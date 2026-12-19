# Crtalo Web fixtures (milestone A, synthetic)

Deterministic, stdlib-only generation of two valid Crtalo drawings with their
image embedded, plus the commands to produce **native reference captures** for
the browser comparison in `docs/next/web-share.md` milestone A. No real user
drawings, no network, no public exposure. Generated files and captures live in
`generated/` and are git-ignored; this folder commits only the generators,
these instructions, and `manifest.json` (hashes/sizes of the last generation).

Native Crtalo drawings are `*.rune-canvas.json`; an *embedded* drawing is
version 3 with `embed_assets: true` and `embedded_assets` = base64 images
keyed by content-hash name (`src/scene.rs` `EMBEDDED_VERSION`, `src/persistence.rs`).
The loader accepts any file name, so the default output suffix is
`crtalo.json` (`web-small.crtalo.json`); pass `--ext rune-canvas.json` for the
native spelling. Embedded images materialise into the app-data
`embedded-assets` cache on load — `capture_native.py` isolates that under a
temporary `HOME`, never your real profile.

## Generate

```sh
cd tests/web-fixtures
python3 generate.py                      # -> generated/web-small.crtalo.json
                                           #    generated/web-dense.crtalo.json
                                           #    generated/manifest.json
python3 generate.py --ext rune-canvas.json --dense-count 1000
cp generated/manifest.json manifest.json   # only if you changed the generator
```

Regeneration is byte-identical (no timestamps, UUIDs, or dict-order drift);
`capture_native.py` asserts that.

## Fixtures

| File | Elements | Covers (milestone A §5) |
|---|---|---|
| `web-small.crtalo.json` | 14 | bound arrow `bound-arrow` (`src-a`→`dst-b`), wrapped label `wrapped`, clipping long word `clipped`, freehand `stroke`, `rotated` (24°), component master `card-master` with two linked instances (`inst-a-*`, `inst-b-*`) and a named port, dashed rect, transparent PNG `transparent-img` over the `backdrop` rect |
| `web-dense.crtalo.json` | exactly 1,000 by default | 800 grid nodes (rect/ellipse/diamond, labelled) + 199 bound arrows + the same transparent image, for pan/pinch performance and connector-endpoint checks |

The embedded asset is a synthesised 64×48 RGBA PNG (326 bytes): transparent
corners, semi-transparent ring (alpha 128), opaque checker disc. Its name is
`sha256-<hash>.png`, computed from its bytes — the same rule native uses.

## Native reference captures

One command does structural checks, the determinism check, and captures at
desktop and phone sizes with the binary's headless (no-display) path — the
same flags as `tests/headless_render.rs`:

```sh
python3 capture_native.py --bin /path/to/crtalo        # or $CRTALO_BIN / PATH / target/debug/crtalo
# -> generated/native-captures/web-small.crtalo-{800x600,390x844}.png
#    generated/native-captures/web-dense.crtalo-{800x600,390x844}.png
python3 capture_native.py --skip-capture               # structural + determinism only
```

Equivalent raw command (isolated profile):

```sh
env -u DISPLAY -u WAYLAND_DISPLAY HOME="$PWD/generated/tmp-home" \
  XDG_DATA_HOME="$PWD/generated/tmp-home/data" \
  crtalo --headless-document generated/web-small.crtalo.json --canvas-only \
  --theme light --fit --plain --size 800x600 --scale 1 \
  --snap generated/native-captures/web-small-800x600.png --frames 1
```

Verified 2026-12-19 against `target/debug/crtalo` built from `main` (`f968fe2`)
(the installed `~/.local/bin/crtalo` was also spot-checked on the small fixture):
both drawings load and render non-blank at 800×600 and 390×844 (small:
19.4% / 6.9% pixels differ from the corner; dense: 36.6% / 15.8%). Visually
confirmed in the captures: bound-arrow endpoints land on both shapes, wrapped
text clips inside its box, the long word clips, rotation/stroke/dash render,
both component instances draw, and the image corners show the backdrop
through (alpha preserved). `manifest.json` records drawing sizes/hashes for
that generation; PNG bytes/hashes will vary with GPU/driver and are *not*
committed.

## Comparing the web build

Render the same two files in the browser at the **same** `--fit` viewports
(800×600 desktop, 390×844 phone), light theme, scale 1, and check, per spec:

- wrapped text wraps/clips identically; long word does not overflow its box;
- bound-arrow endpoints stay attached to `src-a`/`dst-b` after pan and zoom;
- freehand stroke shape, 24° rotation, dashed stroke, both component
  instances (master + links must not need the master drawn on canvas);
- transparent image: corners show the backdrop through, ring alpha blends,
  disc stays opaque and checker-crisp;
- dense fixture: fit, drag and pinch stay smooth; navigation does not mutate
  document content (re-serialisation unchanged).
- Measure against the proposed gate-A budgets (small scene interactive
  within 5 s at 20 Mbps cold cache; p95 pan frame ≤ 33 ms on the reference
  phone). These are targets from the proposal, not results — record browser,
  OS, hardware, backend (WebGPU/WebGL2), fixture bytes, and timings.

## Limitations

- Reference captures are native-only evidence; this milestone's owner for
  WASM/browser comparison is separate. No browser, phone, or WebGPU/WebGL2
  result is claimed here.
- Pixel-identical output across renderers/GPUs is not expected (font metrics,
  antialiasing); compare per-element behaviour and use a diff tolerance.
- The fixture exercises one embedded PNG type; SVG-as-image, cropped/redacted
  images, hidden layers and scenes are covered by existing fixtures
  (`tests/fixtures/showcase.json`), not duplicated here.
- Dense labels are intentionally short (`n<id>`); it stresses count,
  connectors and pan, not text layout at scale.
