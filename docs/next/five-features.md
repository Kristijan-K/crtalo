# Five features: shape packs, native UML, diagram-source blocks, narrated video, connector flow, picture blur

Plan, 2026-12-19. Based on `main` at `dc8c3ec` (0.16.2). Each feature has its own low-level design.
This page is the index and the **handoff contract** every work package follows.

**Owner decisions (2026-12-19):**

1. The app has no users yet: **no backward compatibility** with older builds or old drawings
   (no feature tags, no read-only refusals, no migrations).
2. Connector flow shows **only in the app and in replays/MP4** (GIF follows the MP4); still
   exports never draw it, and there is no animated SVG.
3. Vendor icons: **we draw our own** Kubernetes, AWS, Azure and GCP packs (SP7) instead of bundling
   vendor artwork.
4. Pasted Mermaid defaults to an editable **diagram source block** (saved as text, re-laid out on
   edit); loose shapes remain an explicit option in the paste chooser and through **Convert to
   shapes** ([diagram-source.md](diagram-source.md) §4).

| # | Feature | Design | Packages | Can start |
|---|---|---|---|---|
| 1 | Shape packs (icons, stencils, ports, Insert search) | [shape-packs.md](shape-packs.md) | SP1–SP7 | SP1 now; SP2 after DS1 |
| 2 | Native UML (class, sequence, use case, state, activity) | [uml.md](uml.md) | U1–U6 | U1 now; U2/U3 after DS1 |
| 3 | Mermaid / D2 blocks that stay text | [diagram-source.md](diagram-source.md) | DS1–DS6 | now |
| 4 | Narrated explainer video with configurable TTS | [narrated-video.md](narrated-video.md) | NV1–NV6 | now |
| 5 | Animated flow on connectors | [connector-flow.md](connector-flow.md) | CF1–CF5 | now |
| 6 | Blur and pixelate on pictures | [picture-obscure.md](picture-obscure.md) | PO1–PO4 | now |

Features 1, 2 and 3 share one foundation, the **source element** (`src/source_element.rs`, DS1):
a single element whose saved data is source text (or structured data) and which is expanded into
ordinary elements when drawn, exactly like `timeline` and `chart`. DS1 lands first; the `diagram`
kind (DS2), `uml_class` (U2), `uml_sequence` (U3) and the pack `shape` kind (SP2) all register with
it instead of adding hooks across the renderer.

## Dependency graph

```text
PO1 ─┬─ PO2 ─┐
     ├─ PO3 ─┼─ PO4 (docs, API)
     └───────┘
CF1 ─┬─ CF2 (editor + present) ── CF3 (replay/video) ─┐
     └─ CF4 (API, dash fix) ──────────────────────────┴─ CF5 (docs)
NV1 (narration data) ─┐
NV2 (voice engines) ──┼─ NV3 (settings UI) ─────────────┐
                      └─ NV4 (timing, mux, captions) ─ NV5 (dialog, API) ─┴─ NV6 (docs)
DS1 (dispatcher) ─┬─ DS2 (diagram kind, Mermaid) ─┬─ DS3 (D2) ─┬─ DS4 (editor, paste)
                  │                               │            └─ DS5 (text out) ─ DS6 (API, docs)
                  ├─ U2 (uml_class)  ◀── U1 (relationships, starts now) 
                  ├─ U3 (uml_sequence) ─┬─ U5 (Mermaid/D2 ↔ UML) ─ U6 (API, docs)
                  │                     │
SP1 (pack format) ┴─ SP2 (shape kind, ports) ─┬─ SP3 (icons) ─┬─ SP4 (Shapes panel)
                                              │               └─ SP5 (API)
                                              ├─ U4 (UML pack, needs U1)
                                              └─ SP6 (bundled packs, docs) ─ SP7 (our k8s/AWS/Azure/GCP packs)
```

A package never starts before every package it hangs off is **merged to `main`** (not merely
queued).

## Suggested waves

Hard packages run one at a time (budget); medium/mechanical ones can run beside a hard one when
their owned files do not overlap.

| Wave | Hard (one at a time, in this order) | Alongside |
|---|---|---|
| 1 | DS1 (blocks `render/mod.rs`, `replay.rs`, `geometry.rs` for others while it runs) | SP1, NV1, CF1 |
| 2 | PO1, NV2, U1 | CF4 |
| 3 | PO2, CF2, DS2 | PO3, PO4, NV3 |
| 4 | SP2, NV4, U2, U3 | CF3, DS3 |
| 5 | DS4, SP3, SP4 | CF5, NV5, DS5, SP5, U4, U5 |
| 6 | – | NV6, DS6, U6, SP6 |
| 7 | – | SP7 (one platform pack per run: Kubernetes, AWS, Azure, GCP) |

**Do not run together** (same exhaustive destructures or same hot functions): CF1 with U1 (both edit
`Style`/`Element` hashes and connector heads), DS1 with anything touching `render/mod.rs`,
`replay.rs` or `geometry.rs`, SP2 with U1 (geometry). Conflicts elsewhere are additive: kinds at
the end of `KINDS`, lines appended to
`drawing-fields.txt`; after a rebase regenerate `skills/crtalo/functions.md` instead of merging it
by hand.

## Handoff contract (every package)

Give the subagent: this section, the feature's design file, and its package section. Nothing else
should be needed. The package section lists **owned files**: the subagent may change those freely
and must not touch other source files except for the mechanical edits the package names (new field in
struct literals, a new arm in a `match`, a registry entry).

1. **Worktree.** `git worktree add -b feat/<package-id-slug> ../crtalo-<slug> main`, then
   `cp -a --reflink=auto ~/dev/crtalo/target ../crtalo-<slug>/target`. Use that directory's own
   `CARGO_TARGET_DIR`. Never commit to `main`; never run `git-mq run`.
2. **Read first:** `DESIGN.md`, the design file, and for script functions
   `skills/crtalo/scripting.md` and `docs/features/registry.md`.
3. **Document fields.** The app has no users yet: **no backward compatibility work**. No feature
   tags, no read-only refusal for older builds, no migration of old drawings. Still required: each
   new saved key gets a line `<path> baseline` in `tests/fixtures/drawing-fields.txt` (the test
   `compat_tests::every_drawing_field_is_listed_with_a_known_tag` lists every key a drawing writes),
   and a save/load round-trip test. New kinds go into `KINDS` (`src/scene.rs:105`) and
   `valid_content` (`src/scene.rs:1119`).
   Adding a field to a struct breaks every literal of it: do the mechanical `field: Default`
   pass (`bgrep -n "StructName \{"`), never reformat unrelated code.
4. **Change hashes.** A new field that changes what is drawn is added to the tile-cache
   `fingerprint` (`src/render/mod.rs:1426`) and to `spatial::hash_element` (`src/spatial.rs:133`).
   Forgetting this shows a stale picture after an edit.
5. **Script functions** (no new MCP tools; MCP lists only `script`): an `Entry` in
   `src/canvas_api/registry.rs` (`ENTRIES`), its schema builder in `src/canvas_api/schema.rs`,
   a runnable example in `src/canvas_api/functions_doc.rs`, regenerated `skills/crtalo/functions.md`
   (`CRTALO_REGEN_DOCS=1 cargo test --locked functions_md`), and a **service-level** test (through
   `script`, not `canvas_api::call`). The parity test runs every example on both engines.
6. **Tests that must fail without the change.** `cargo test --locked`,
   `cargo clippy --all-targets -- -D warnings`, `cargo fmt --check` (on touched files only).
7. **Look at the result yourself**: export PNG/MP4 frames or snap the window offscreen
   (`target/debug/crtalo --file X --snap out.png --size 1400x900 [--script s.json]`); `cargo test`
   does not rebuild that binary, so `cargo build` first. Put the pictures you checked in the
   report.
8. **Docs ride with the code.** User docs (`docs/features.md` or a `docs/features/*.md` page),
   `docs/keyboard-shortcuts.md` for new keys, the skill (`skills/crtalo/*.md`, which ships inside the
   app), and a `CHANGELOG.md` line under **Unreleased**. A package marked *(docs)* owns the long-form
   text; code packages still add their one CHANGELOG line.
9. **Finish:** commit on the branch, `git-mq add feat/<slug>`, and report: branch, commits,
   tests added (names), pictures checked, anything left undone. Stop there.

## Prompt template for a package

```text
You are implementing work package <ID> of Crtalo (repo ~/dev/crtalo, Rust + Rune).
Read, in order: docs/next/five-features.md (the handoff contract: follow every numbered step),
docs/next/<feature>.md (the whole design, then section "<package section>" in detail), DESIGN.md.
Use the crtalo-dev skill for build, test and queue commands.
Branch: feat/<id-slug>, worktree ../crtalo-<id-slug> from main (copy target/ for a warm build).
You own exactly the files listed for <ID>; other files only for the mechanical edits the design
names. If the design is wrong about the code (a line moved, a function differs), adapt minimally
and say so in your report; if it is wrong about behaviour, stop and report instead of inventing.
Done = tests named in the design added and failing without your change, cargo test/clippy/fmt
clean, pictures checked by you, docs/skill/CHANGELOG updated, committed, `git-mq add feat/<id-slug>`.
Report: branch, commits, tests added, pictures checked (paths), deviations, anything left undone.
```

## Conventions the designs rely on

- **Source elements** (`timeline`, `chart`, and the new `diagram`, `uml`): saved data is text;
  `parse → layout → expand(e, reveal) -> Vec<Element>` produces ordinary rects, paths and text;
  render, export, look and replay draw the children with existing code. Every call site of
  `timeline::expand` / `chart::expand` is a hook the new kind also needs; DS1 replaces those
  scattered pairs with one `source_element::expand` dispatcher so the next kind needs no new hooks.
- **Fail closed for anything that hides content** (pictures): if a processed picture is not ready,
  draw the region opaque, never the original pixels.
- **Nothing leaves the machine by default.** A feature that can call a network service (cloud TTS)
  is opt-in per engine, disclosed in `docs/privacy.md`, and never on by default.
- **One undo step per user action**, and **one revision per script call**.
- Models: `claude-agent/claude-sonnet-5` for packages marked *hard*, `claude-agent/haiku` for
  *mechanical* ones (docs, registry wiring). Run hard packages **one at a time**.
