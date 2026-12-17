# Smart import — render/extract backends (F02) and isolated render host (R10)

**Status:** measured on Linux x86_64 only, 2026-12-17, branch `feat/si-render` from `main` 5208e82.
Windows and macOS are **not verified**: see [§7 Gaps](#7-gaps-and-what-would-settle-them).
Parent design: `docs/next/smart-import.md` (commit `d8fb977`, branch `feat/smart-import-design`), §5.2 renderer gate, §6, §12 rows F02 and R10.

**Verdict in one paragraph.** Poppler's CLI tools (`pdfinfo`, `pdftocairo`) are good enough for the
first render path: page enumeration, rotation, exact whole-page rasters with a known point-to-pixel
transform, transparent backgrounds, pixel crops and word boxes all behave as the design needs, and the
helper can be killed with its whole process group. They are **not** enough for isolated objects,
glyph boxes, object order, clip/group visibility or display lists; those need a library (PDFium is the
candidate, not yet measured here). For PPTX, LibreOffice works as a reference renderer, but its
default PDF export **silently drops hidden slides**, so whole-deck page mapping must use
`ExportHiddenSlides=true`. No backend is linked into the crate and `Cargo.toml` is unchanged.

## 1. Go / no-go per capability (Linux x86_64, measured)

| Capability (§5.2, §6) | Tool used | Result | Verdict |
| --- | --- | --- | --- |
| Page count and per-page box, `/Rotate` | `pdfinfo -f N -l N` | Reports `Pages:`, `Page N size: W x H pts`, `Page N rot: R`. Page past end exits non-zero; the helper checks the count first. | **Go** (tested) |
| Whole-page raster, exact transform | `pdftocairo -png -singlefile -r <dpi>` | Scale is exactly `dpi/72`. Output size is `ceil(pt × scale)`. A rectangle at PDF x 20 lands at pixel 40 at 2×. Rotated page shows landscape. Tests `poppler_whole_page_matches_the_declared_transform`, `poppler_rotated_page_reports_displayed_size`. | **Go** |
| Transparent background | `pdftocairo -transp` | RGBA (colour type 6), corner alpha 0, painted content opaque. Test `poppler_transparent_background_keeps_alpha`. | **Go** for whole pages |
| Pixel crop of the raster | `-x -y -W -H` | Exact size and transform translation when inside. Past the edge, **exit 0 and a silently shortened image** (requested 40×40, got 10×40; probe `poppler-crop-past-edge`). The helper pre-checks the clip; the host rejects any PNG whose size is not the clip size. | **Go with guard** |
| Word boxes | `pdftotext -bbox` | Returns a box for each word (`ROTATED` on the rotated page). Coordinates were **not** checked against the drawn text geometry. | **Go** for words, geometry unverified |
| Per-glyph boxes, Unicode map quality | none in CLI | `pdftotext` gives words only. Glyph boxes need a library. | **No-go** for D21 glyph reconstruction |
| Object order, clip and group visibility, form XObjects, display list | none in CLI | Not exposed. | **No-go**; needs PDFium/MuPDF-class library |
| Isolated subtree on transparent background | none | Poppler paints the whole page. `RenderRequest::target = Isolated` returns `unsupported_target`. | **No-go**; caller falls back (§5) |
| Image listing / extraction | `pdfimages -list` | Listing works. Extraction not measured in this run. | **Partial** |
| Hidden PPTX slides, whole-deck page mapping | LibreOffice `--convert-to pdf` | Default export **omits** a slide with `show="0"`: 3 slides gave 2 pages and page 2 was "VISIBLE THREE". With `ExportHiddenSlides=true` gives 3 pages, page 2 "HIDDEN TWO". | **Go only with `ExportHiddenSlides=true`** |
| LibreOffice FODP `presentation:visibility="hidden"` | LibreOffice import | Ignored (slide kept visible). Hidden fixtures must be produced by editing the PPTX (`hide_slide.py`). | Gap for authoring fixtures |
| Transparent PNG (alternative engine) | Ghostscript `-sDEVICE=pngalpha` | RGBA output, 300×200 at 72 dpi. | Available, **AGPL** (see §2) |
| OCR of a rendered page | `tesseract` 5.5.5 (eng, osd) | Read `ROTATED` from a 150 dpi raster. No confidence or word-box run measured. | **Go for smoke**; calibration (<0.85) not measured |
| PDFium | not installed | Not probed; no download made. | **Unknown**; needed for the D20 isolation row |

Measured runtime: the whole `probe.sh` run took about 5.5 s on this machine (includes two LibreOffice conversions).
Per-request cost of the Poppler path was not benchmarked.

## 2. Licence, package and ABI matrix

Licence entries are the upstream projects' published terms as I understand them. **They were not re-checked
in this run; confirm each one before any redistribution.** The crate currently links none of them.

| Component | Used as | Upstream licence (to confirm) | Pinned / observed | Packaging implication |
| --- | --- | --- | --- | --- |
| Poppler `pdftocairo`, `pdfinfo`, `pdftotext`, `pdfimages` | separate CLI processes found on `PATH` | GPL-2.0-or-later | Poppler 26.11.0 (`pdftocairo -v`) | Not bundled. Shipping the binaries would need a GPL compliance review; the CLI boundary is the intended separation. Reliance on the system package is a gap (§7). |
| Ghostscript `gs` | not used by the crate; probed only | AGPL-3.0 or commercial | 10.08.0 | Do not bundle without a licence decision. |
| LibreOffice `soffice` | not used by the crate; probed only | MPL-2.0 (with LGPL parts) | 26.8.3.1 | Large runtime dependency; start-up cost per conversion (~1 s here). Do not require it for ordinary native extraction (§5.2). |
| Tesseract `tesseract` | not used by the crate; probed only | Apache-2.0 | 5.5.5, tessdata `eng`, `osd` | Language data is separate. |
| qpdf | probed only | Apache-2.0 | 12.4.2 | Not needed by the pipeline so far. |
| PDFium | candidate, not installed | BSD-3-Clause | not measured | Would be vendored or fetched at a pinned revision; ABI is C API, so the helper must own it. |
| `image` crate (already a dependency) | PNG header and dimension checks | MIT OR Apache-2.0 | Cargo.lock pin | No change. |
| `serde_json`, `uuid`, `libc` (already dependencies) | protocol, private directories, process-group kill | MIT/Apache-2.0 | Cargo.lock pin | No change. |

**ABI.** The host talks to Poppler only through its command-line output and exit codes. Parsed
forms: `pdftocairo -v` (`pdftocairo version X`), `pdftocairo -h` (option tokens `-transp`, `-singlefile`,
`-r <fp>`, `-W <int>`, `-png`), `pdfinfo -f N -l N` (`Pages:`, `Page N size:`, `Page N rot:`). A
Poppler release that changes any of these fails the probe with `backend_unusable` or `bad_input`, not
with a wrong picture. Re-run `bench/import-probe/probe.sh` and the module tests on every Poppler bump.

## 3. Render host (R10): design and API

Code: `src/doc_import/render_host/` (`mod.rs` API, `child.rs` killable runner, `protocol.rs` wire
format, `poppler.rs` backend, `helper.rs` helper side, `tests.rs`). No Cargo edits. Std plus existing
dependencies only.

**Process model.** The app spawns a *helper* (`HelperCommand`: program, args, env). The helper
validates the request itself, runs `pdfinfo`/`pdftocairo` as its own children, and writes one PNG into
a host-created private directory. The host re-validates the answer. Every child leads its own process
group (`process_group(0)`); a deadline, a cancel flag, output overflow or a crash sends SIGTERM to the
group, then SIGKILL after a 2 s grace, and sweeps the group after a normal exit.

**Sandbox (Linux, fail-closed).** Before any backend work the helper checks that Landlock ABI ≥1 and
seccomp filters are available and runs a canary under the exact child policy. The canary must see
reads, writes, removals, directory listings and execs outside its grants denied, socket creation
denied with `EPERM`, `no_new_privs` set, and a write inside its scratch directory succeed. A missing
kernel feature or a failing canary makes `probe` and `render` return `Fault::Unavailable`
(`backend_unusable`) without starting Poppler. Every `pdfinfo`/`pdftocairo` child is started with its
resolved absolute binary and the ELF interpreter granted `exec`, system libraries/fonts/poppler data
read-only, the staged input read-only, and one private scratch directory writable (`HOME` and
`XDG_CACHE_HOME`) with a scrubbed environment (`PATH=/usr/bin:/bin`, `LC_ALL=C`, `LANG=C`). Landlock,
a seccomp denylist (sockets, tracing, io_uring, mounts, keyrings, module loading), rlimits (4 GiB AS,
64 MiB file, 90 s CPU, 64 fds, no core) and `no_new_privs` are installed between fork and exec.
Poppler writes its PNG into scratch and the helper copies it to the host's output path. Off Linux the
helper reports `Unavailable` instead of running a backend. Test builds can simulate an unavailable or
no-op sandbox only through test-only environment variables; product builds have no off switch.

**Wire format.** Request: one JSON line on stdin, `op` = `probe` or `render`, `v` = 1, unknown fields
rejected, at most 16 KiB. Answer: one frame `CRTALO-RPC/1 {json}` (the helper starts it on a fresh
line; the host finds the prefix anywhere on a line, so stray library output is tolerated). Zero or two
frames is malformed. Stdout is capped at 256 KiB.

**Public surface (crate-private):**

```text
render_host::RenderHost::new(helper: HelperCommand, work_root: PathBuf) -> RenderHost
render_host::RenderHost::probe(&self, cancel: Option<&AtomicBool>) -> Result<Renderer, Fault>
render_host::RenderHost::render(&self, req: &RenderRequest, cancel) -> Result<Rendered, Fault>
render_host::helper::helper_main() -> i32          // helper process entry (stdin → stdout)
render_host::binary_helper_command() -> io::Result<HelperCommand> // crtalo binary + hidden arg

RenderRequest { unit: &str, input: &Path (absolute, private staged copy), page: u32 (1-based),
                target: Thumbnail | Reference | Isolated, long_edge_px: u32 (1..=4096),
                clip: Option<Clip{x,y,w,h} in output px}, transparent: bool, deadline: Duration }
Rendered { unit, page, width_px, height_px, transform: [a,b,c,d,tx,ty], renderer: String,
           png: Vec<u8> }   // transform maps displayed page points (top-left, y down, after /Rotate)
                            // to PNG pixels: [s,0,0,s,-clip.x,-clip.y], s = long_edge / longest pt
Renderer { name: "poppler pdftocairo 26.11.0", features: [png, singlefile, transparent, resolution, crop] }
Fault::{ Unavailable{reason}, Timeout, Cancelled, Crashed{detail}, Malformed{detail},
         TooLarge{detail}, Rejected{code,message}, Io{detail} }
```

Budgets: long edge ≤ 4096 px; PNG ≤ 32 MiB and ≤ 16 Mpx; input ≤ 256 MiB; helper deadline ≤ 60 s;
probe ≤ 30 s total (10 s per tool); host waits helper deadline + 2 s so the helper can answer `timeout`.

**Capability is a result, not a crash.** A missing helper, a missing `pdfinfo`/`pdftocairo`, or a tool
without the needed options is `Fault::Unavailable`. Callers must show a warning; they must not
substitute a blank picture. Non-Unix platforms return `Unavailable` from every entry point because the
process-group kill is not implemented there.

**Host checks on every answer:** response shape and version; echoed `unit`, `page` and `out` equal to
the request; the output path is the host's own private file; PNG signature and IHDR size equal the
answer's size; with a clip, size equals the clip; without one, size equals `ceil(page_pt × scale)` ±1
px; scale and page size finite and positive.

**Fallback mapping (design §5.2, §6).** `Isolated` target → `Rejected{unsupported_target}` today. The
caller must then offer a full-page image *instead of* the objects, AI redraw, explicit exclusion, or
deselection, with a warning. A missing helper → `Unavailable`; show a capability warning.

**Binary wiring.** `src/main.rs` answers two hidden arguments before Rune or any window starts:
`--render-helper` runs `doc_import::render_host::helper::helper_main()` and exits with its code;
`--render-sandbox-canary` runs the sandbox canary. `render_host::binary_helper_command()` returns
`HelperCommand { program: crate::process::this_program()?, args: ["--render-helper"], envs: [] }`
for the host. `src/doc_import/mod.rs` still declares `render_host` with `#[allow(dead_code)]` until a
reader consumes it; expect a trivial conflict with F00, which also owns `doc_import` declarations.

## 4. Test evidence

- `cargo test --locked doc_import`: **30 passed, 0 failed** (`protocol_*` 3, `fake_*` 10, `poppler_*` 10, `helper_entry`, and `sandbox_*` 5 + `sandbox_canary_entry`). Real-backend tests run the test binary as the helper (`CRTALO_RENDER_HELPER_TEST=1`) inside the real Linux sandbox; without Poppler they print SKIP, they do not pass silently. A missing-tool test always runs (PATH emptied for the helper). Sandbox tests cover a passing real canary, fail-closed when the test hook disables the sandbox, a no-op sandbox rejected by the canary before probe/render, scrubbed environment and filesystem confinement of a spawned process, and the hidden helper command wiring.
- Fake-helper faults covered: crash (SIGKILL), non-zero exit with stderr detail, timeout with a grandchild that must be dead afterwards, cancel, malformed output, two frames, oversized stdout, refusals mapped to `Unavailable`/`Rejected`, unknown fields, answers that do not echo the request, missing helper, bad input (relative path, directory).
- Real-helper faults covered: unknown page, page 0, clip out of bounds, `Isolated` target, long edge > 4096, not-a-PDF input (`bad_input`), private directory removed after each request.
- `cargo clippy --locked --all-targets -- -D warnings`: fails on **5 pre-existing** `field_reassign_with_default` errors in `src/templates.rs`, `src/app/templates.rs`, `src/app/template_ui.rs` (base `5208e82`, not touched here). With that one lint excluded, clippy exits 0 for this branch.
- `rustfmt --edition 2024 --check src/doc_import/mod.rs` (covers the module tree): clean.
- Windows: the module alone, compiled for `x86_64-pc-windows-gnu` in a scratch crate (`#[path]` include, pure-Rust deps): clean. The crate-level Windows check cannot run here (see §7).
- `bench/import-probe/probe.sh`: all present checks pass; ABSENT lines mean unverified.
- Not run: the full crate test suite (3,654 tests outside `doc_import`); this change only adds a module declaration and new files.

## 5. Fixture facts the later packages can rely on

- Poppler: `ceil(pt × scale)` output size; `-r` gives the exact scale; a crop past the edge is silently shortened.
- LibreOffice PPTX→PDF: hidden slides are omitted unless `ExportHiddenSlides=true`; use that option and map pages 1:1 by ordinal, or render per slide. Do not rely on the default.
- LibreOffice ignores FODP `presentation:visibility`; create hidden fixtures by editing the PPTX (`bench/import-probe/hide_slide.py`).

## 6. Recommendation for the next package

1. Keep the Poppler CLI path for page rasters and word boxes; it is measured and isolated.
2. Measure PDFium (pinned binary, BSD-3, C ABI) in a separate helper before deciding D20 isolation, glyph boxes and clip visibility. Until then, objects from PDFs stay on the "full-page image" fallback.
3. For PPTX reference rendering (P13), use LibreOffice behind the same helper with `ExportHiddenSlides=true` and ordinal mapping, and treat LibreOffice as optional (no Office dependency for native extraction).
4. Decide the licence route for Poppler and Ghostscript before any packaging (GPL/AGPL).

## 7. Gaps and what would settle them

| Gap | Effect | What would settle it |
| --- | --- | --- |
| Windows and macOS not run | `platform_gate` returns `Unavailable` off Unix; on Unix-like non-Linux the helper fails closed because confinement is Linux-only; packaging unknown | Run `cargo test --locked doc_import` and `probe.sh` on each target; add a job-object or equivalent kill and confinement for Windows before enabling. |
| Windows compile of the whole crate | `cargo check --locked --target x86_64-pc-windows-gnu` fails in the `ring` build script: no MinGW C compiler on this machine. The render module alone compiles for that target in a scratch crate with pure-Rust dependencies (no warnings). | A machine with MinGW (or the Windows CI job) running the crate-level check. |
| PDFium not measured | no isolated objects, no glyph boxes | Fetch a pinned PDFium build, run the same probe matrix. |
| Helper sandbox scope | Poppler children are confined on Linux; the helper process that validates RPC requests still runs with the app's rights (it does not parse documents) | Run the helper itself under a host-prepared policy if the boundary is widened; measure per platform. |
| Non-Linux confinement | The sandbox is Linux-only; other platforms return `Unavailable` and never start Poppler | Build platform sandboxes (macOS sandbox profile / Windows job+restricted token+AppContainer) before enabling. |
| `PATH` lookup of tools | tools are resolved to absolute paths before each confined run, but the selected path is not reported in the capability; a different Poppler on PATH is still used silently | Resolve once at probe time and report the path in the capability. |
| No per-request benchmark | timing unknown beyond the probe total | Benchmark cold and warm renders on a real deck. |
| LibreOffice start-up | ~1 s per conversion here; profile directory per job needed | Measure with a pinned profile and parallel jobs. |
| Image extraction not measured | `pdfimages` listing only | Extract and compare against the source streams. |
| Licences not re-verified | §2 entries are upstream claims to confirm | Read each project's licence file at the pinned version. |
| OCR calibration not measured | the 0.85 threshold in §6 is untested | Run tesseract with word confidences on the annotated fixture set. |
