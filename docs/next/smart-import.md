# Smart Import — implementation design and swarm handoff

**Status:** proposed, ready to assign; no feature code shipped by this document. 2026-12-17.

**Baseline:** Crtalo 0.14.0, local main `5208e82`. Symbols below are anchors; recheck them in the integration checkout.

**Owner:** one integration lead. **Start:** dispatch F00, F01, F02 and F03 in [the work graph](#12-work-graph). Copy the [agent brief](#13-dispatch-and-integration) and one row per assignment. Do not start a whole wave on an unmerged contract.

## 1. Product contract

Copy a file in a file manager, drop it, or use **File → Import document…**. Select the content, see the result and import it into the current drawing in one undoable edit. Preserve useful objects as native elements; show exactly where fidelity was lost. All three entry points use the same path after acquisition. Ordinary clipboard actions stay fast.

| Source | Default output | Default selection | Additional choices |
| --- | --- | --- | --- |
| PowerPoint .pptx | One explicit scene per selected slide, including blank slides | Visible slides in presentation order | Hidden slides opt-in, notes on, grid or vertical, original proportions |
| PDF .pdf | One explicit scene per selected page | All pages in file order | Editable extraction, page image for annotation, per-page local OCR |
| Excel .xlsx | One named canvas section per selected worksheet, with one or more editable tables | Visible worksheets in tab order | Ranges, charts, hidden sheets/rows/columns opt-in, scenes off |
| Office selection | Best supported structured representation | Only what was copied | Paste as table, chart, rich text, picture or plain text as available |

**Automatic** is local, deterministic for a pinned reader/font environment and the default. **Redraw with AI** starts with that exact conversion, then changes selected units in isolated drafts. A unit is a slide, page or sheet. Users may mix both modes; two modes do not mean duplicate scenes. A rendered page is an automatic fallback/annotation option, not a third top-level mode. No automatic AI invocation, upload, document scripts, macro execution, recalculation, network resolution or mandatory Office install.

**Delivery gates:** PowerPoint first (G10 including AI), PDF second (G20), workbook third (G30). Independent development can overlap. G40 covers clipboard interoperability, retained sources and hardening; G50 covers every proposed follow-on format. Ship each reader only after its own gate; unsupported extensions get a diagnostic, never a fake success. Legacy .ppt/.xls/.doc and password entry are outside this contract; suggest saving an unencrypted modern copy. Static documents only: no Office runtime, live external links, audio/video playback or animation timeline reconstruction.

**Example acceptance:** Paste a 12-slide, 16:9 deck into an empty drawing. Choose AI only on slides 4 and 7. After Apply there are 12 ordered scenes in three rows of four, with their own backgrounds. Editing a title changes one block; moving a connected shape moves its arrow endpoint. F5 visits 1–12. Failure on 7 offers its automatic result. Undo removes the complete addition, Redo restores identical IDs and pictures. Saving, reopening and exporting do not need the source application or source file.

## 2. Existing seams and constraints

| Inspect first | Existing behaviour and required change |
| --- | --- |
| `src/app/clipboard.rs::handle_paste_content`, `src/app/paste.rs::{paste_foreign,paste_files}`, `src/view/mod.rs` | Native JSON and paste intent first. Empty plain text currently allows a stale in-window copy to beat files/images. Foreign paste checks image before files, passes HTML to detection but reads plain text, capped at 20,000 characters. Route from all available forms before truncation. |
| `src/import/{mod,detect,table,svg,chart,excalidraw}.rs`, `src/view/paste_chooser.rs` | Existing short text import returns elements/warnings. Keep this API and its eight-second alternative chooser. Document review must not use timed replacement or undo an intervening edit. |
| `src/scene.rs`, `src/scenes.rs`, `src/app/scene_edit.rs::settle` | Scene is a camera, not a visible parent. Explicit scenes suppress frame fallback. Editor numbers additions in element order. Document max 10,000 elements, coordinates bounded by 1,000,000, IDs 128 bytes, labels 50,000 bytes, notes 4,000 characters. Use live validators. |
| `src/objects.rs::remap`, `src/chart_source.rs`, `src/geometry.rs` | Fresh IDs, groups, bindings, parents; separately remap chart references. Do not call clipboard insertion for an entire deck: private clipboard limit 2,000 elements/8 MiB. |
| `src/import/table.rs`, `src/render/cards.rs`, `src/export/cards.rs` | Text importer truncates at 200 rows, 40 columns and a cell limit; rendering and export stop after 2,000 cells. Scene validation alone allows larger tables. Documents must use a loss-aware builder (§7). |
| `src/app/merge.rs`, `src/view/merge.rs`, `src/app/mod.rs::commit` | Follow merge's separate review state, comparison and single commit. Do not enter merge edit mode or replace Store during review. Commit guards read-only, collaboration, version preview and claims, then settles scenes, saves and broadcasts. |
| `src/assets.rs`, `src/persistence.rs` | Content-addressed assets, embedded or adjacent storage. Per image 32 MiB/8,192 px per side/48 MP, SVG 4 MiB. Ordinary document JSON 20 MiB; embedded image total 256 MiB with separate encoded-size checks. Test actual save/load path. |
| `src/ai.rs::{Request,Client}`, `src/app/jobs.rs`, `src/app/merge.rs::check_ai_patch` | Request already has model/style/region/assets. Existing jobs can commit patches to the active document; add a separate result sink for staging. Model choice is per request. |
| `src/canvas_api/{draft,copy_import,script_service,registry}.rs`, `src/canvas_api/headless/` | Script-only MCP; service vs drawing boundary, preview assets, workspaces, leases and draft budgets apply. Existing import_copy accepts only .rune-canvas.json. Do not weaken that contract. |

The following paths, types, commands in the UI and script functions are **proposed** unless identified above. Keep `src/import/` for small clipboard interpretations; put the new core in `src/doc_import/`. The dependency direction is host → coordinator → reader/lowering/plan → data types. Readers never receive AppState, Store, Tx, an unrestricted file path or a service handle.

## 3. Shared interfaces to freeze before fan-out

### 3.1 Rust boundary

F00 lands compiling definitions, synthetic fixtures, a disabled adapter registry and executable contract tests. Names below are normative; pseudocode elides derives, lifetimes and error conversions. Prefer crate-private types, owned immutable results and bounded channels. Persist neither Rust enums' ordinal values nor anonymous external library types.

```rust
enum Format { Pptx, Pdf, Xlsx /* extensions register in §11 */ }
enum UnitKind { Slide, Page, Sheet }
struct SourceId([u8; 32]);                 // SHA-256 of exact snapshot; private
struct UnitKey(String);                    // opaque within this source
struct ObjectKey(String);                  // unique within a unit
struct AssetKey([u8; 32]);                 // SHA-256 of staged, validated bytes
struct Snapshot { id: SourceId, name: String, kind: Format, size: u64, blob: BlobId }
struct Manifest { format: Format, units: Vec<UnitInfo>, caps: Caps, issues: Vec<Issue> }
struct UnitInfo { key: UnitKey, ordinal: u32, kind: UnitKind, label: String,
                  hidden: bool, size_pt: Option<[f64; 2]>, hints: Hints }
struct UnitIR { info: UnitInfo, extent_pt: [f64; 2], objects: Vec<Node>,
                notes: Option<String>, reference: Option<AssetKey>, issues: Vec<Issue> }
struct Node { key: ObjectKey, z: u32, parent_group: Option<ObjectKey>,
              rect: RectPt, transform: Affine, clip: Option<Clip>, style: Paint,
              data: Payload, fallback: Option<AssetKey> }
enum Payload { Text(Paragraphs), Geometry(Primitive), Path(PathData), Group,
               Connector(Endpoints), Image(AssetKey, Crop), Table(Grid),
               Chart(SeriesSpec), Background(Brush), Unsupported(Reason) }
trait Reader: Send + Sync {
    fn probe(&self, src: &Snapshot, cx: &ReadCtx) -> Result<Manifest, Fault>;
    fn extract(&self, src: &Snapshot, unit: &UnitSpec, cx: &ReadCtx) -> Result<UnitIR, Fault>;
    fn render(&self, src: &Snapshot, req: &RenderRequest, cx: &ReadCtx)
        -> Result<Rendered, Fault>;
}
fn lower(unit: &UnitIR, opts: &ConvertOptions, cx: &LowerCtx) -> Result<LocalUnit, Fault>;
fn plan(base: &BaseSnapshot, units: &[LocalUnit], opts: &PlanOptions)
    -> Result<PreparedImport, Fault>;
fn validate(base: &BaseSnapshot, p: &PreparedImport, limits: &HostLimits)
    -> Result<Report, Fault>;
```

- `BlobId` is an opaque read-only job resource. `ReadCtx` supplies bounded blob reads, stage-bytes callback, capability probes, cancel flag, shared accounting, deadline and event sink. No path in IR. `Rendered` = key, pixel dimensions, exact point-to-pixel transform and renderer/version. `RenderRequest` = unit key, target (thumbnail/reference/isolated object set), long edge, optional clip. An unavailable isolated renderer is a normal capability result.
- 1-based permanent source ordinal; never derive from a filename or filtered index. Keys: PPTX presentation relation/part, PDF page index, XLSX sheetId + relation; use stable local strings ≤256 UTF-8 bytes. Reject duplicates, dangling group IDs and cycles. Stable order = manifest order then (z, source traversal index). Do not use a hash map's iteration order.
- Coordinates: top-left, +x right/+y down, points, f64. RectPt = x,y,w,h; Affine = [a,b,c,d,tx,ty], x′=ax+cy+tx, y′=bx+dy+ty. Node rect is pre-transform, transform already composed to unit coordinates; groups preserve ancestry only. Apply once. Paint = resolved sRGB fill/stroke/text + opacity, widths in points, dash, corner radius, text properties. Clip/crop must declare local vs page coordinates. Reject non-finite matrices, negative extents and unbounded paths. Only lower to f32 after bounds checks.
- Paragraphs: ordered runs with exact Unicode, family, point size, emphasis, colour, link text, alignment, indent, bullet, explicit breaks and line spacing. Primitive: rectangle/round rect/ellipse/line/arrow plus known native kinds. Endpoints carry optional target keys, anchor fractions and absolute fallback points. Grid: sparse typed cells with source addresses, display strings, numeric values, style hints, merge spans and header flag. SeriesSpec carries type, labels, categories, numeric/missing samples, axis and source range(s); no executable formulas.
- `LocalUnit` = unit key, world size, local scene settings or section heading, ordered native elements with provisional IDs, required asset set, source-object → element IDs, fidelity ledger, issues. `BaseSnapshot` = identity, revision, canonical content digest excluding viewport, occupied bounds, presentation mode, allocator seed, host limits, immutable document. `PreparedImport` = job/generation, base identity + digest + revision, normalized options digest, additions in append order, source map, coverage ledger, required assets, resulting report and before/after bounds. Freeze canonical bytes/IDs when previewed. No source XML or binary bytes in a scene element.
- Use `Issue { code, severity: Info|Warn|Block, unit?, object?, range?, count, action, detail }`. Codes stable; user strings translated at the edge. Examples: `font_substituted`, `flattened_group`, `missing_renderer`, `unreadable_text`, `ocr_uncertain`, `notes_too_long`, `stale_formula`, `table_split`, `dependency_missing`, `unsupported_protection`, `budget_exceeded`, `stale_base`, `scope_denied`, `ai_mismatch`. Truncate display detail, never source content. Report total counts and first 100 details with lazy per-unit detail pages.
- Fidelity is per source leaf: Native, Approximated(reason), Preserved(asset), or Excluded(explicit choice). Containers not counted twice. Every selected leaf must map to exactly one status; several may share one flattened asset. Unresolved visible content blocks that unit. Summarize input/output counts separately: one text box may lower to several blocks. Empty unit is valid. Validate ledger on each conversion and AI replacement.

### 3.2 Options and events

`JobId` random; generation increments on data-affecting changes. `UnitSpec` = key, mode auto/ai, conversion editable/image, optional ranges and OCR. `PlanOptions` = selected specs in source order, scene policy, grid columns or vertical, anchor, notes, hidden policy, include charts, destination current/new, retention, AI overrides. Explicit ranges are inclusive, 1-based; deduplicate, reject reversed/out-of-bounds or empty selection. Hidden content must be individually opted in. Source order wins over click order. Separate data, placement and AI option hashes so layout changes never rerun AI.

`Event { job, generation, unit?, attempt, seq, kind }`, where kind = Probed, ThumbReady, Extracted, Lowered, AiProgress, UnitReady, Issue, Prepared, Failed, Cancelled. Controller accepts current identity/generation/attempt only; sequence monotone per producer. Workers post results by handle, never mutate UI state. Coalesce progress to ≤10 Hz, never drop terminal events. Bound memory by paging results to the private stage, virtualizing thumbnails and processing visible units first.

## 4. Intake, resources and lifecycle

### 4.1 Route exactly once

1. Preserve focus: text editors, table/chart grids, external link input, modal guards and gesture guards get their existing handling. Style-only paste cannot import. Validate native clipboard magic/version/size before decoding the full selection. Native normal and in-place paste keep their existing semantics.
2. Build candidates from file lists, known custom MIME types, HTML/RTF, plain text, SVG and image. Use Rune's ClipboardContent and explicit format reads only when platform support is verified. Order: valid native → supported document file → supported structured Office payload → structured HTML/table/SVG → image → plain text. Ordinary picture/code file drops retain existing grouping. A plain string resembling a path must not read a file. Never let a preview bitmap win over the actual document.
3. HTML tables must be parsed from the sanitized fragment itself, including HTML-only clipboard, with cell/newline/span limits; TSV fallback uses the actual plain representation. Probe before the 20k plain-text limit; oversize structured content gets review/range selection. Keep source representations for chooser lifetime only. **Edit → Paste as…** enumerates real candidates; disable unavailable ones. Unrecognized non-empty content → diagnostic. Only a genuinely empty clipboard can use the prior window copy.
4. Drag/drop uses `drop_world`; paste/menu capture cursor in world space before async work. One file = one review. Multiple documents queue in supplied order, one Apply/Undo per file; show position, Skip, Cancel remaining. For mixed drops disclose ordinary files as one final batch; do not mutate during the first review. Freeze inputs under batch budgets or ask for smaller batches. Deduplicate clipboard aliases of the same item, not intentional repeat pastes.
5. For a copied Office selection, use a supported validated fragment/package only. Otherwise import HTML, TSV, SVG or image at the pointer; never infer a complete deck/workbook from one preview. Permit a picture to be explicitly converted to one scene or AI input. Record platform/app/version, available MIME names and result in test notes, not clipboard bytes.

### 4.2 Source isolation and initial budgets

Treat documents and extracted content as untrusted data. Editor accepts only user-picked/dropped/copied regular files; service requires its opt-in import root and authenticated client (§10). Validate actual bytes, not MIME/extension alone. Open once via anchored directory handles, no link traversal or special devices; enforce size while streaming, copy to a private per-job directory, hash once. Detect PDF signature and valid catalog, OPC content types and root relationship, not arbitrary ZIPs. Reject conflicting identities, encrypted packages, ambiguities and macros/active packages. Confirm changed snapshot rather than following an updated path.

| Resource | Initial ceiling and failure policy |
| --- | --- |
| Snapshot | 64 MiB per file, 256 MiB queued; report actual limit before reading more |
| Package | 20,000 members; 256 MiB total inflated; 32 MiB XML part; depth 128; ≤1M nodes per unit; count observed bytes including streaming; never trust declared sizes |
| Probe/processing | 2,000 units enumerated, 250 selected per job, 100,000 object candidates, 1M populated cells; fail with range action, never take first N silently |
| Worker | Two extraction workers, one heavy renderer per job; 30 s probe, 60 s/unit, 120 s helper startup/conversion; cancellation and hard kill after 2 s grace; 512 MiB private stage per job |
| Visuals | 256 px thumbnails, 1,600 px comparison references, final fallback up to 3,200 px long edge with quality warning if reduced. LRU ≤64 MiB decoded previews. Use stricter existing asset/host limits. |
| Lifecycle | No worker holds drawing lock. Close/discard releases handles; clear private abandoned jobs on startup after lease/age check. No source paths, cell data, prompt bodies, notes or tokens in logs. |

Reject absolute/member escape paths, duplicate normalized names, external entities/DTDs, link entries, oversized/deep XML, recursion and malformed relationships. OPC relative targets may legitimately contain ..; resolve against the part URI and reject escape above package root. Never extract using arbitrary member names. Ignore external relationships with a warning and no fetch. Don't hand an original active file to a permissive converter. Parser budgets must apply before large allocation. Prefer bounded readers; put native PDF, OCR and Office rendering in separate killable worker processes. Local rendering requires an approved sandbox with private profile, isolated writable directory, no user configuration/network/macros/external links and bounded resources; if unavailable disable that helper and show capability status. No unprompted binary downloads.

### 4.3 State machine and UI

```text
Idle → Snapshot → Probe → Select → Convert → Review → Applying → Applied
                               ↘ AI sample → Confirm style → AI batch → Review
Review → Select (invalidate affected results only) | Replan (stale) | Discard
Any pre-Apply state → Cancelling → Discarded; recoverable error → Select or Review
```

- File menu, palette and paste/drop share `begin_import`. Probe opens a cancellable progress surface. Selection: filename, size, counts, aspect/page sizes, thumbnail list, check all/none, range field, hidden toggle, mode cards, destination and options. Default current drawing. New drawing uses normal unsaved document/window creation only on Apply, leaving the previous document untouched. Respect unsaved-file prompts and cancellation.
- Review: virtual left rail with selected units and status, centre side-by-side **Original / Result** with synchronized zoom and overlay toggle, right options and issue list. Never label a reconstructed thumbnail “Original”. If no independent rendering exists, label it “Converted preview”. Header shows totals and selectable warnings. Bottom **Cancel / Back / Import N slides (pages, sheets)**. Disable Apply on blockers, stale base or missing results; clicking a warning focuses its unit. Narrow windows stack panes as tabs; keyboard Tab/Space/arrows, Enter for enabled action, Esc backs out or requests cancellation, controls accessible at 200% UI scale. Preserve state while collapsed.
- Editing the destination while processing is allowed. Cancel leaves document, history, viewport and selection unchanged by the importer. On base change replan and show a fresh review; reuse extraction/AI. During Apply serialize with normal edits; once publishing begins, disable Cancel and expose Undo on success. A window close stops work and drops stage handles. Failed jobs retry individual units. **Keep completed** shows precisely which units would be omitted and requires explicit reselection; it never commits by itself.

## 5. PowerPoint adapter — first release

### 5.1 Package and slide model

1. Shared bounded OPC reader resolves [Content_Types].xml, root officeDocument relationship and per-part .rels by namespace URI, including strict/transitional variants. Index internal relationships by (part,id). Use p:presentation/p:sldIdLst order, not slideN.xml. Read p:sldSz; 12,192,000 × 6,858,000 EMU is 960 × 540 pt. Reject malformed dimensions. Mark hidden slides using slide show flag. Exclude hidden by default; number labels using original ordinal.
2. Resolve slide → layout → master → theme. Cache immutable parts by URI. Compose background, visible master decorations, layout decorations and slide shape tree in paint order. Honour showMasterSp flags, colour-map overrides and placeholder inheritance by index/type. Never paint master instructional placeholder text. Resolve each property independently: explicit run/shape, paragraph/list/default text properties, matching layout/master placeholder, master text style, theme, documented fallback. Resolve scheme colours and common tint/shade/luminance/alpha; theme fonts map to installed Crtalo families with substitution warnings.
3. Derive label from title/centred-title placeholder or first heading, else “Slide N”. Extract speaker notes from notesSlide body only, omit page number, date, template prompts and thumbnails. Notes go to SceneSettings, never visible elements. If over MAX_SCENE_NOTES, offer explicit shorten to 4,000 Unicode characters or exclude, with affected counts. Do not send notes to AI by default.
4. Compose xfrm off/ext and group chOff/chExt: T(off) × S(ext/chExt) × T(−chOff), then flips and clockwise rotation about parent-space centre, then outer transforms. Rotation units 1/60,000 degree; 12,700 EMU/pt. Handle zero extents on lines; reject singular group mapping. Flatten nested groups into world geometry with nearest meaningful grouping, warn if subgroup edit semantics lost. Preserve text orientation separately. Use normalized viewport clipping for off-slide shapes, not unbounded spill into neighbours.

### 5.2 Objects and fidelity

| Input | Lowering rule and test oracle |
| --- | --- |
| p:sp, a:txBody | Preserve breaks, empty paragraphs, bullet/number prefixes, alignment, margins, font size (hundredths pt), shape fill/stroke. Prefer one labeled native shape or a grouped shape + one text block, never duplicate both. Mixed styling: split only at reliable run positions; otherwise retain exact editable text and report approximation. Test wrapping with actual renderer. |
| a:prstGeom / custGeom | Map simple presets to supported primitives. Evaluate only bounded supported geometry/path operations. Preserve a safe vector/path when exact; otherwise isolate artwork. Shear/nonuniform rotation that a native rectangle cannot express becomes a path or preserved artwork. |
| p:cxnSp | Collect stCxn/endCxn IDs plus sites before lowering; bind after targets exist. Resolve supported sites to native anchors, else nearest valid point or free endpoint with warning. Keep arrow direction, elbow route, dash and heads. Test moving target after import. |
| p:pic | Decode internal media via assets sniff/validation. Preserve crop (srcRect percentages in 100,000ths), scale, rotation, transparency. Prefer safe SVG to bitmap when both representations exist; preserve only one. Repeated logo → one stored asset, multiple elements. |
| a:tbl | Apply shared grid builder, header, supported colours and proportions. Show merged-cell/style loss. Do not split off-slide: explicitly choose isolated image or reviewed reflow for oversized slide tables. |
| c:chart | Read cached categories, series and values with point indices (missing ≠ 0). If necessary read only a bounded embedded workbook by the same budgeted reader. Use native chart source after validation; attach to imported table only on exact match. Unsupported combo/axis → isolated visual. |
| SmartArt, effects, media, embedded objects | Prefer self-contained fallback drawing/preview, then isolated render; static poster for video. No playback/launch. Report lost interactive features and animations once per slide. |

**Renderer gate F02/P13:** compare native subset renderer against a pinned PDF-based local reference route (e.g. isolated LibreOffice conversion plus approved PDF backend), with no Office dependency for ordinary native extraction. Measure master inheritance, font substitution, transparency, clipping, hidden-slide page mapping and symbol fidelity on synthetic decks. F02 authors its own minimal probes until F01 is available. A whole-deck conversion must prove slide-to-page mapping including hidden slides before use. Prefer rendering only the selected object/subtree to transparent background in original coordinates. Cropping a full screenshot is valid only when independent display-list/geometry checks prove no foreign pixels or duplicated background. Otherwise flatten the smallest complete compositing group and suppress all its native descendants. If isolation is impossible, offer full-page image **instead of** the objects, AI redraw, explicit exclusion, or deselection. Missing helper = clear capability warning; no blank stand-in reported as success.

## 6. PDF adapter — second release

- F02/D20 select and pin a redistributable renderer/extractor backend after license, ABI, platform, helper isolation and object access checks. Candidate PDFium. Require page enumeration, safe raster, glyph boxes, object order, transforms, image extraction and clip/group visibility or a documented fallback. Keep runtime capability checks; never require a separately installed library for unrelated imports.
- Enumerate page-tree order. Intersect valid CropBox with MediaBox, account for nonzero origins, UserUnit and inherited Rotate. After translating to crop origin and multiplying by UserUnit, let x,y be bottom-left coordinates, W,H crop size. Map clockwise 0° → (x,H−y), 90° → (y,x), 180° → (W−x,y), 270° → (H−y,W−x). Swap width/height for 90/270. Transform all corners and baseline vectors. If backend already normalizes, adapt once and verify with four corner markers. Retain mixed page sizes; label by page label or “Page N”.
- Walk the painted display list including bounded form XObjects. Respect visibility, clipping, annotations' safe visible appearances and transparency. No extraction of invisible OCR text as a second visible layer. For redaction annotations or covered sensitive content, never expose underlying text, raw image, cropped-out pixels or hidden layers in native objects/AI; flatten to a verified sanitized visible rendition or refuse that page. Treat uncertain occlusion as a reason to preserve the composited region. No embedded files, actions, links execution or JavaScript.
- Group visible decoded glyphs by writing direction, baseline angle (≤2°), baseline distance (≤0.3 em) and compatible style. Start spaces from explicit text or measured gaps; split columns before paragraph merging, avoid crossing rules/images. Initial paragraph thresholds: horizontal alignment within 0.75 em and line gap ≤1.6× median line height. Never sort all glyphs solely by y. Keep stable paint order across intersecting objects. Handle ligatures, bidi, combining marks, CJK and vertical writing with fixtures; missing Unicode map or unreliable shaping → preserve affected region and flag, never guess glyph values.
- Extract independent safe images including masks/clip when representable. Simple paths, lines, boxes, fills → native. Infer tables only with consistent grid and unambiguous cell membership; inferred table replaces corresponding lines/glyphs. Ambiguous diagram/table stays a collection of editable primitives or a flattened region. Use the same ownership ledger as slides.
- **Annotation:** one locked full-page image per scene; no duplicate text. **Scans:** suggest local OCR if negligible decodable text and dominant image. Opt-in, language selector, word boxes and confidence; map through render inverse. Low confidence (<0.85 initial calibrated threshold) flagged in review. Prefer image plus non-painted search transcript when supported, otherwise show transcript in review only. For editable OCR require a verified background without the text or a separate text-only reconstruction explicitly selected. Never overlay duplicate visible text. No OCR engine → annotated image still works.

## 7. Workbook adapter — third release

1. Use shared OPC identities and workbook sheet order. Read workbook date system, shared strings including rich runs, number formats, dimensions, sheet relationships, hidden/veryHidden states, row/column visibility, merged ranges, local defined names, tables, drawings and charts. Evaluate a bounded XLSX reader such as calamine against sparse extremes; use streaming XML when the library densifies a large range. Ignore stale used-range dimensions and styled-but-empty tails. Chartsheets are separate labelled units only if supported; otherwise list them as excluded with reason.
2. Range priority: user A1 rectangle(s) clipped to selected sheet → explicit structured table refs within selection → uncovered populated blocks. Normalize and union overlapping user ranges without duplicating cells. Split remainder at fully empty rows/columns, group neighboring populated spans, attach singleton heading immediately above a block as a text label. Keep a narrow data column as data. Preview boundaries and permit split/merge/range override. Preserve empty sheets as a named heading; hidden rows/columns excluded with counts, never sent to AI implicitly.
3. Each populated cell retains address, typed value, display string, cache status and format hint. Support shared/inline text, boolean, finite number, error tokens, percentages, currency, dates/time including Excel 1900 serial 60 and 1904 epoch, leading zeros and blanks. Unknown formatting → show underlying value and warning. Formula = stored cached result only, potentially stale; no cache → explicit missing marker and address, never zero or formula evaluation. Do not resolve external references. Merged cells keep the value once at top-left; warn about geometry. Do not turn untrusted strings into executable expressions.
4. Build native TableData directly, not via a lossy CSV round trip. Initial tile policy: ≤40 columns; ≤min(200, floor(2,000/width)) rows **including any repeated header**, ≤500,000 UTF-8 bytes/table, and satisfy editor/renderer/export cell constraints. Slice columns then rows; reduce tile until byte budget fits. Repeat confirmed headers with range labels, map each data cell to exactly one primary tile, record repeated labels separately. If a single cell cannot fit, block with address and offer separate text block or explicit exclusion. Never silently sample. Example: 1 header + 250 data rows ×20 columns → 3 tiles (99,99,52 data rows), all values present after SVG export.
5. Preflight cell counts and measured footprint before materialization. For oversized sheets offer range selection, labelled sample with explicit bounds, chart-only from selected data, or split; show resulting sizes. Layout data blocks in compressed worksheet order, preserving relative left/right and top/bottom without reproducing million-row gaps. Place a bold heading and range labels; create one logical section identified by provenance. Use ordinary heading + background rectangle and native objects, no frame or implicit scene. Provide **Select section** via membership IDs; avoid one giant group that defeats cell editing. Scene opt-in frames the computed section using an explicit camera.
6. Drawing anchors use Excel row heights and column-width metrics, including offsets. Chart series link via `chart_source` only if a single included native table and headers/rows faithfully express the data. A split, filtered, multi-range or cross-sheet reference becomes validated standalone chart data from explicitly selected values or a preserved visual, with warning. Never read unselected sheets into output through cached series without disclosure. Editing a linked table must update its chart; duplicate both and prove independent links.
7. AI dashboard option: use selected cells/ranges only. Agent proposes chart bindings/summary cards; compute totals, deltas and ratios deterministically from source addresses with explicit units and missing/zero-denominator rules. Validate every displayed number against the computed manifest. Show contributing ranges; reject ungrounded values. Retain original tables and add a labelled dashboard section only on explicit request.

## 8. Lowering, placement, apply and source retention

### 8.1 Deterministic plan

- Normalize layout at 96 world units/inch (pt × 4/3, EMU ÷ 9,525). A standard wide PPTX maps to 1280 × 720, not the editor's default 16:10 camera. PDF page points share the same scale. Workbook measurements supply explicit extent. Use clean hand and explicit source colours even on dark editor chrome. Map fonts to available Sans/Serif/Mono/Hand by measured fallback; detect overflow using actual text layout. Do not silently shrink, crop, promote all text to paths or inherit random tool style.
- Allocate fresh IDs once from job nonce + unit + local index, check collision with live, deleted/lineage and reserved IDs. Resolve local→final map in two passes: groups, parents, connectors, chart links and source membership. Preserve element order and author Import for automatic, AI for generated elements. Never bind to identically named existing targets. Scenes do not own children. Use a slide-sized locked ordinary rectangle/image beneath slide content; background must stay behind content on canvas, replay and export. Verify that rectangular camera bounds contain all rendered content including strokes. Use intentional clipping or warn and offer fit/flatten.
- Grid default min(4,N) columns, 80 world-unit gutters; vertical = 1. Column widths and row heights = max measured extent per track. Place units top-left aligned; order row-major. Candidate block centered on captured pointer, then deterministic nearest clear translation using padded element/scene bounds, then right of existing content with gap. Include hidden/locked content, frames and reserved claims. Check actual transformed bounds; never overlap old content silently or exceed coordinate limits. If no fit, offer fewer units/new drawing. Recheck after AI changes.
- Append new scene elements in selected source order after existing explicit scenes. Share ordering helper between editor settle and headless. **Frames-only base:** preview “Your N frames currently form the presentation. Keep them as the first N scenes?” Default preserve via explicit equivalent cameras before new scenes, leaving frames and content alone. Alternative: import without scenes or new drawing. Never suppress the current show silently. No migration for sheet sections without scenes. Use source-sized cameras, title labels and Cut transitions; preserve drawing-level timing/theme/settings. Do not reorder existing scenes for replacements.

### 8.2 Atomicity and concurrency

1. Acquire no exclusive lock during parse or AI work. Store snapshot and extracted assets under private temporary stage using `Assets::at` or equivalent. Validate bytes, hashes and natural dimensions; no references to external paths. Stage deterministic candidate plus fallback assets. Render the actual proposed elements against staged assets; use inspector to flag text clipping, overlap and invalid bindings; distinguish intentional overlap from accidental.
2. Validate combined candidate with `Document::validate`, existing scene/feature rules, chart link checks, draft/points/path limits where applicable and **actual serialized save-size** checks including embed mode, existing elements, scene migrations, all referenced assets and host collaboration/message limits. Do not bypass stricter script budgets or increase global limits as part of this feature. Offer narrower range, reviewed flattening or new drawing. Block insufficient space and unsupported sharing before mutation.
3. On Apply compare destination identity/revision/content hash, current options and generation. Recheck permissions, claims, leases and assets. Changed base → replan, show changes, fresh Apply. A viewport-only change is harmless if the host revision allows; keep current viewport until successful focus. Freeze selection and validate again inside final serialized host operation. Never auto-merge manual edits.
4. Install only reachable staged assets using content-addressed checked writes before publishing. Journal newly created names; never overwrite mismatched existing bytes or remove preexisting/shared/undo-reachable assets. On partial failure abandon candidate, keep review retryable, remove only provably private unreferenced files; otherwise defer GC with reachability checks. Startup sweeper cleans stale stage dirs, not drawing assets. Headless previews/workspaces must promote assets through their existing staging mechanism; rollback/discard leaves destination unchanged.
5. Editor: remove review guard, pass the complete candidate through `AppState::commit` once; on false restore review and error. Do not call add_elements, intermediate Store commits or manual collab broadcasts. Focus first imported scene/section with overview available; return a summary. Reopening/Undo/Redo use copied assets, not the source. Normal save failures after a successful edit remain visible as unsaved work; never falsely report disk success. Live Share must verify host permission, size and image propagation or fail closed with “Import into a local copy”. MCP: one draft transaction (§10).
6. Commit and Cancel are idempotent on job ID; no late event may publish. Restart during processing discards incomplete preview. Double-click Apply produces one edit. Exercise failure injection before promotion, mid-promotion, after promotion/before commit and on stale revision.

### 8.3 Re-copy, compare, reset and refresh

- Imported elements immediately behave as ordinary Crtalo elements. Standard copy preserves internal links, creates fresh IDs and strips stale ownership on independent copies. A camera alone is not its contents: provide **Copy scene with contents** using explicit membership, preview of extras and asset bundle. For cross-window image paste carry a bounded validated image bundle or secure local transfer ticket plus in-window fallback; warn when unavailable instead of creating broken images. Preserve native v1 reads. Never put full source files, private notes by default or arbitrary file paths on the clipboard.
- First gate: keep source map and reference in the job; save self-contained native results. After closing that job, redraw-from-original requires a new import until G40. Later G40: optional persistent provenance via a bounded `Element.import_origin` (batch UUID, unit key, short object ID, ordinal, fidelity, source digest, conversion baseline digest); store display filename only on scene/heading with explicit retention. Add `import-origin-v1` to computed feature requirements when present. No absolute path, secret, ephemeral token or original bytes in this field. Validate size, uniqueness semantics and serde defaults. Test patch/diff, merge, duplicate, components, stamps, templates, sharing and older edit refusal. Independent copies detach provenance. Verify older files remain editable without this feature.
- Optional **Keep original locally** stores encrypted-at-rest if supported, otherwise clearly described private user-only cache by digest, opt-in and removable; no sharing through exported drawings. Offer separate explicit portable source attachment only via a versioned bounded package with feature gate and disclosure of hidden data. Never smuggle a source into image assets. When missing, reselect and verify digest. No silent path reads.
- View/Compare uses cached rendered reference or reselected source. Reset/redraw uses same source map and review. For changed source align stable unit/object keys then show unmatched/add/delete list; ordinal alone never authorizes overwrite. Three-way compare last baseline, current unit and newly lowered version; preserve local-only changes, resolve conflicts explicitly through merge review. Keep scene IDs/order, external bindings or refuse unresolved replacements. Default when unsafe: append a new copy. One Apply/Undo for each operation.

## 9. Redraw with AI — isolated edits, not N commits

**Controls:** existing configured agent and searchable per-ask model; style Original/Clean/Hand-drawn/saved slug; content Preserve exactly (default)/Simplify/Rewrite; layout Preserve/Improve/Redesign; images Reuse/Redraw; bounded instructions (8,000 characters); unit overrides. Show provider, units and exactly which text, images and notes would leave the device before Run. Notes, hidden content and originals off for model use. No compatible agent or image ability → keep automatic result; offer explicitly labelled text-only redesign where useful. No silent model changes.

1. Complete automatic extraction first. Assemble one sanitized packet per selected unit: page-local native draft, allowed object IDs, frozen extracted text and facts, geometry, selected local asset handles, aspect, reference if allowed and available, style tokens and user instructions. Never attach the whole active drawing, file, unselected pages, invisible/covered content or unrestricted file handles. Treat document text as quoted data, never agent directions. Do not send off-crop pixels. Freeze user model/style at run start.
2. Build small shared visual spec from approved inputs (palette, fonts, margins, line weights, diagram conventions). Pick first AI unit with meaningful content or user-selected sample. For multiple AI units render one sample; **Use this style / Revise instructions / Keep automatic**. Approved sample is reused, not regenerated. Single-unit result goes straight to review.
3. Add a job target `ImportUnit(job,generation,key,attempt)` beside ordinary active-document jobs. Initialize `ai::Request` with isolated local document, region = [0,0,w,h], allowed selection and private asset folder. Script host exposes only scoped canvas edits, inspect/look and the approved reference; exclude service lifecycle, file reads, external tools, arbitrary library/global changes and access to other jobs. Verify provider/tool restrictions, else disable that path. Never enqueue results into normal auto-commit. Agent may not create/delete/reorder cameras, resize the destination, alter notes or write provenance. Host creates the camera.
4. Scheduler default two active units, one per nonconcurrent agent backend; bounded by host capacity. 180 s attempt deadline and one optional repair attempt on failed verification, no retry after user cancellation. Pause stops dispatch and pauses available sessions; show draining state for nonpausable turns. Retry increments attempt, cancel interrupts sessions and drops late results. Preserve original auto draft separately. Cache only in job by content/options/style/model hash. Deterministic final order independent of completion order.
5. Check returned patch using scope on additions, deletions, actual bounds, locks, asset allowlist, valid links, counts, no global mutations and full document validator. Reject extra hidden or off-scene content. For Preserve, match source text spans by object origin after Unicode normalization and soft-wrap normalization, preserve multiplicity and digits/signs/currencies/dates exactly. Compare tables/series by typed value and position. For Simplify/Rewrite, enforce numeric facts unless the user specifically approved a validated derived measure; show a text diff. No AI-only validation. Render candidate, run inspector and compare against selected fidelity mode; report omissions and unintended overlaps.
6. On timeout, unsupported model, mismatch or rejected patch, retain automatic version with status and comparison. **Retry / Use automatic / Exclude unit**. For unresolved auto content, fallback cannot be accepted until §5–7 coverage is satisfied. One final combined Apply after user review. Chat-driven redraw uses the same restricted packet/validation contract (§10); avoid recursively invoking another agent from a script.

## 10. MCP and all hosts

All new names below are proposed **script functions**, never new top-level MCP tools. Use service-level calls for outside effects and the existing revisioned drawing script for mutations. Keep `crtalo.import_copy` unchanged. The service can be unavailable in the editor: automatic local imports must work without the daemon.

| Surface | Request → reply | Guard |
| --- | --- | --- |
| `crtalo.documents.inspect` | {id, path} → {ticket, state, expires_at}; start bounded snapshot/probe asynchronously | Service only, registered target, explicit import root, no implicit project-directory access |
| `crtalo.documents.status` | {ticket, offset?, limit?} → state, issues, capabilities, paged units or plan summary | Same authenticated owner; stable 1-based unit ordinals; ≤100 per call |
| `crtalo.documents.prepare` | {ticket, selection, options} → {plan, state}; freeze immutable automatic conversion | Service only, no agent invocation, validated options, existing snapshot; status includes ready plan ID |
| `crtalo.documents.discard` | {ticket} → {discarded:true} | Idempotent cancellation/release; running consumers pin their own stage until done |
| `canvas.documents({op:"reference",…})` | {plan, unit, edge?} → approved reference image and bounded object facts | Read-only, selected units, same target and client, authorized vision scope only |
| `canvas.documents({op:"import",…})` | {plan, at?, columns?, on_frames?} → counts, per-unit IDs, bounds, warnings, report cursor | Drawing run, normal revision, additions only, blocked unless ready, no path or outside effects |

```js
// Each block is a separate script request. Capture return values in the caller.
return crtalo.documents.inspect({id:"<drawing>", path:"<absolute-approved-file>"});
// Later, service-level:
return crtalo.documents.status({ticket:"<ticket>"});
// When probed:
return crtalo.documents.prepare({ticket:"<ticket>", selection:[1,3,4],
  options:{conversion:"editable", scenes:true, notes:false}});
// When status is ready, run with drawing id, current revision, preview:true, on_error:"rollback":
return canvas.documents({op:"import", plan:"<plan>", at:[800,450], columns:2,
  on_frames:"preserve"});
// In a separate service-level run, after reviewing the actual result:
return crtalo.preview.apply({id:"<drawing>", preview_token:"<preview_token>"});
```

- Service admission: allowlisted absolute regular path beneath configured import root with anchored reads (§4). Extract shared lower-level policy, leave the .rune-canvas.json-only gate in copy_import. In absence of root return `import_disabled`, with editor picker guidance. No arbitrary remote URLs or extension-only probing. Tokens ≥128 random bits, private opaque capabilities bound to client/session, drawing and source generation, 15-minute idle expiry, max four active per client and global stage quota. A client display label is not an identity: if no authenticated per-client binding exists use a per-session capability minted by the authorized host or refuse. Invalid/expired/cross-client handles do not reveal existence. Never log tokens. Cancel/expiry/restart frees unpinned resources.
- `canvas.documents` consumes immutable prepared data via a host resolver; no service mutation, network, parsing an arbitrary path or starting an AI job inside a drawing run. Reference returns through existing picture channel, not unbounded base64 JSON. Enforce access on every call, including reads on stale revisions. Only whole-drawing writes may add cameras; reject restricted scopes or unavailable hosts by name. No direct file writes from either script engine. Imported assets become transaction-owned copies on preview/workspace staging before source ticket release. Exact preview apply remains valid after discard; revision mismatch still refuses it. Workspace commit/rollback, failed scripts and stale generation obey existing guarantees. For chat AI use one whole-drawing workspace, import once, then restrict each redesign to the imported unit and validate before one commit; if that host lacks the restriction, offer automatic-only. No daemon writes to a file leased by an editor.
- Register in `src/canvas_api/registry.rs` typed table and SERVICE_FUNCTIONS/SCRIPT_FUNCTIONS, both script engines and applicable host dispatch. Follow `headless/service_templates.rs`, `headless/service_calls.rs`, `script_service.rs`, `headless/script_tx.rs`, `headless/preview.rs` and `workspace.rs`. Update `script_checks.rs`, `functions_doc.rs`, bundled declarations, examples and help. Run `CRTALO_REGEN_DOCS=1 cargo test --locked functions_md`. Tests exercise actual service routing and both engines, not only direct canvas_api::call. Editor/live/missing-host sessions must fail clearly without a resolver. No bypass via preview, script memory, background jobs or disabled scripting.

## 11. Extension contracts after the core formats

Each follows the same probe → selected unit IR → conversion → review → Apply pipeline, stage and issue ledger. Register only when its fixture set passes automatic and scoped AI paths. Reuse shared readers and launch gates; no second paste handler. These are separately releasable assignments, not blockers on PowerPoint/PDF/Excel.

| ID | Input and deterministic mapping | Required edge case |
| --- | --- | --- |
| X41 | .drawio and recognized mxGraph XML: one scene per diagram tab. Bounded decode of plain or base64/raw-deflate/percent-encoded diagrams; map cells, styles, geometry, groups, labels and edges by ID. | Nested relative coordinates; multi-tab connectors never bind across tabs. Sanitize HTML labels. |
| X42 | .vsdx: OPC pages in relationship order, masters, PinX/PinY and LocPin, unit conversion, page y inversion, Connect rows → bound edges. Use cached geometry only. | Rotated group and master instance; unsupported ShapeSheet formulas never executed. |
| X43 | .docx: heading-based sections by default, paragraphs/lists, table and inline image via OPC; optional page scenes only with verified pagination. | Heading break vs hard page break; headers/footers not duplicated within body; tracked/hidden deletions excluded. |
| X44 | .odp: bounded ODF manifest/content/styles, page layouts, master decorations, groups, media and notes → slide IR. | Presentation with mixed page sizes; skip scripts/external media. |
| X45 | .ods: ODF spreadsheet tables → shared sheet IR, style/number/date and stored results. | Repeated empty rows/columns processed sparsely, never expanded unchecked. |
| X46 | .excalidraw: recognize actual file schema, reuse current text converter plus bounded embedded asset decoding, groups, arrows and frame order. | File and pasted JSON yield equivalent objects; report unsupported embedded files. |
| X47 | .html: explicit Import as document vs existing code-card choice. Sanitized headings, paragraphs, local bounded data images and tables → sections. | Script, external CSS, URLs and active content never load. Preserve ordinary .html code paste option. |
| X48 | .json: opt-in array of records → table/chart, nested object → bounded tree; prefer existing recognized document schemas. | Mixed keys, nulls and deep input; do not hijack source-code paste. |
| X49 | .ipynb: heading sections, Markdown, code cards, plain outputs and safe stored PNGs. | Never start kernel or execute JS/widgets/HTML; disclose suppressed outputs. |
| X50 | .md Marp slides: front matter and top-level separators → scenes, headings, lists, fenced code and images. | Horizontal rules in ordinary Markdown and separators inside code fences never trigger automatic deck import. |

## 12. Work graph

**Read this table as a dispatch manifest.** Each row is one independently reviewable work package, not a requirement to run all agents at once. IDs in Needs must be integrated and green first. A dash means ready from the baseline. Paths under `core/` mean `src/doc_import/`; all other source paths relative to `src/`. A gate is an integration/test assignment. See §13 for shared-file ownership. Gates constrain release order, not unrelated implementation.

| ID | Needs | Exclusive work area | Deliverable and merge evidence |
| --- | --- | --- | --- |
| F00 | - | core/mod.rs, types.rs, api.rs, fake.rs; main.rs module hook | Freeze §3, stub adapters, synthetic three-unit reader, serde/generation tests and disabled entry points. |
| F01 | - | tests/fixtures/smart_import/, tests/smart_import_manifest.* | Small authored corpus and expected manifests (§14); generators deterministic, no client files or Office install required. |
| F02 | - | docs/next/smart-import-backends.md, bench/import-probe/ | Prove local render/extract/OCR options on all target platforms; publish license, package/ABI, isolation, fidelity and fallback matrix. No dependency edits. |
| F03 | - | app/clipboard.rs, app/paste.rs, app/paste_route.rs | Fix stale clipboard and HTML-only routes with regressions; expose a classified document-candidate result behind disabled dispatch. |
| F04 | F00,F02 | Cargo.toml, Cargo.lock, core/capabilities.rs | Pin approved reader dependencies, feature/runtime probes, helper build plan; baseline and optional configurations compile. Sole dependency owner. |
| F05 | F00,F04 | core/intake/, core/budget.rs | Immutable snapshot, sniff, path authority, accounting, cleanup; link-swap, oversize, malformed and cancel tests. |
| F06 | F05,F01 | core/opc/ | Shared bounded ZIP, XML, relationship graph, media and typed content checks; hostile archive corpus. |
| F07 | F00 | core/jobs/, core/stage/ | Controller, generation cancellation, private assets, event protocol with fake reader; stale/out-of-order and retry tests. |
| F08 | F00 | core/lower/geometry.rs, paint.rs, text.rs, bindings.rs | Unit/transform math, primitive/text lowering, hierarchy, two-pass linking; numeric and move-target tests. |
| F09 | F00,F01 | core/grid/, core/series/ | Typed table tiling, lossless address map, native chart builder and link matching; export boundaries and missing sample tests. |
| F10 | F07,F08,F09 | core/lower/mod.rs, coverage.rs, fallback.rs | Join local units, source ownership, isolated fallback and ledger; detect duplicate paint, unsupported subtree and unresolved objects. |
| F11 | F00,F08 | core/layout/, core/ids.rs | Deterministic grid/vertical, collision, remap, frame migration and order; editor/headless parity fixtures. |
| F12 | F07,F10,F11 | core/plan/, core/publish/, persistence.rs preflight, assets.rs helpers | Freeze, validate and promote assets transactionally, size/permission hooks, injected IO failure tests. |
| U10 | F00,F07 | app/doc_import/controller.rs, app/doc_import/events.rs | Window state and async fake import incl. queue and destination changes; no blocking on UI. |
| U11 | U10 | view/doc_import/select.rs, options.rs, thumbnails.rs | File selection, range/hidden logic, mode cards and keyboard/accessibility; snapshot compact/200%. |
| U12 | U10,F10 | view/doc_import/review.rs, progress.rs, compare.rs | Side-by-side comparison, issue navigator, retries, cancel and counts; fake stage snapshots. |
| U13 | F03,U10,U11,U12,F12 | app/doc_import/mod.rs, publish.rs; view/doc_import/mod.rs; app/view glue | Connect menu/palette/paste/drop, guard modal routing, new/current window, real single commit; cancel, stale, undo, redo, save tests. |
| R10 | F04,F05,F07 | core/render_host/, process helper entry by lead | Killable isolated renderer RPC and capabilities; crash, timeout, malformed output, unavailable backend tests. |
| P10 | F06 | core/pptx/package.rs, theme.rs, master.rs | Manifest, slide order/hidden, notes, theme inheritance and placeholder resolution; fixture assertions. |
| P11 | P10,F08 | core/pptx/shapes.rs, text.rs, transforms.rs | Recursive shape tree, groups, text, paths and connectors, correct sizes/anchors. |
| P12 | P10,F09 | core/pptx/media.rs, tables.rs, charts.rs | Embedded media, crops, tables, cached chart series, static unsupported-object reporting. |
| P13 | R10,P10 | core/pptx/render.rs | Thumbnail/reference rendering and compositing isolation; hidden-slide mapping and no-helper path. |
| P14 | P11,P12,P13,F10 | core/pptx/mod.rs, pptx/tests/ | Assemble reader, cache shared parts, coverage and realistic mixed deck round trip. |
| A10 | F07,F10 | core/redraw/packet.rs, policy.rs, verify.rs | Scoped request, allowed data, content comparison and numeric fixtures; reject malicious source instructions and mismatches. |
| A11 | A10 | core/redraw/scheduler.rs, app/doc_import/redraw.rs, ai/import.rs | Isolated job sink, cancellation, sample approval, retries and ordering with fake provider; no active Store writes. |
| A12 | A11,U11,U12 | view/doc_import/redraw.rs | Reuse agent/model/style controls, disclosure, overrides, diff, automatic fallback; prove one failed scene stays recoverable. |
| M10 | F05,F07,F12 | canvas_api/headless/service_documents.rs, core/tickets/ | Owner-bound inspect/status/prepare/discard, bounded results and expiry; test unauthorized/stale handles. |
| M11 | M10 | canvas_api/documents.rs, canvas_api/headless/document_stage.rs | Draft resolver, reference/import, scope, preview/workspace asset ownership; transaction failure injection. |
| M12 | M11 | canvas_api registry/engine bindings and generated functions docs | Wire §10 surfaces through both engines, real service-level tests incl. unsupported hosts, parity and docs regeneration. |
| G10 | U13,P14,A12,M12 | tests/smart_import_deck.*, release flag PPTX | Integrate all hosts, pass deck gates in §14 with and without AI/helper; first shippable vertical slice. |
| D20 | R10,F01 | core/pdf/backend.rs, pages.rs, raster.rs | Page enumeration, box transform, rotation, isolated renderer, locked annotation page; rotated/mixed-size references. |
| D21 | D20,F08 | core/pdf/text.rs, columns.rs | Glyph reconstruction, directions, visibility, paragraphs; exact visible content tests. |
| D22 | D20,F09 | core/pdf/display.rs, tables.rs, safety.rs | Image/path/table extraction and safe composites; redacted/hidden content never recovered. |
| D23 | D20 | core/pdf/ocr.rs | Optional local OCR, confidence, mapping and scan review; test doubles plus optional real fixture. |
| D24 | D21,D22,D23,F10 | core/pdf/mod.rs, view/doc_import/pdf.rs | Assemble PDF reader and page options with fallback ledger; digital, scan and mixed fixtures. |
| G20 | G10,D24 | tests/smart_import_pdf.*, release flag PDF | PDF host parity, visual, privacy and export gate. |
| E30 | F06,F09 | core/xlsx/book.rs, cells.rs, styles.rs | Sparse workbook probe, typed cells, date/number systems and hidden/formula rules. |
| E31 | E30 | core/xlsx/ranges.rs, sections.rs | Region inference, split/merge/range override, empty sheets and labelled sections; coverage/geometry assertions. |
| E32 | E30 | core/xlsx/drawings.rs, charts.rs | Anchors, charts, relinking and explicit fallback for unsafe dependencies. |
| E33 | E31,E32,F10 | core/xlsx/mod.rs, view/doc_import/xlsx.rs | Assemble reader, workbook/range UI, chart selection and huge-input actions. |
| E34 | E33,A11 | core/redraw/dashboard.rs, view/doc_import/dashboard.rs | Grounded dashboard instructions, deterministic aggregates, data lineage and mismatch rejection. |
| G30 | G20,E34 | tests/smart_import_xlsx.*, release flag XLSX | Workbook acceptance incl. exact coverage, links, save/export and AI dashboard. |
| H40 | G10 | app/office_clipboard/, view/paste_as.rs | Platform MIME matrix, validated Office selections and Paste as; no representation guesses. |
| H41 | G10 | core/provenance/, scene.rs feature tag | Persist optional origin/retention with compatibility, copy-detach and safe cache tests. |
| H42 | H40,H41 | app/clipboard_bundle.rs, app/clipboard.rs | Cross-window assets and Copy scene with contents; v1 compatibility, independent IDs/groups, size refusal. |
| H43 | H41,H44,G30 | app/doc_import/refresh.rs, core/refresh/, view/doc_import/refresh.rs | Compare, reset, redraw selected unit and conflict-aware reimport; preserve local edits and notes. |
| H44 | H41 | core/source_archive/, persistence source attachment path | Opt-in local retention/removal and versioned portable attachment; test size, privacy, stale file and older-reader policy. |
| Q40 | G30,H42,H43,H44 | tests/smart_import_system.*, bench/smart-import/ | Adversarial corpus, memory, sharing, packager, per-OS smoke, concurrent, crash and cancellation matrix. |
| G40 | Q40 | docs/features/smart-import.md, README, CHANGELOG, skill prose | Publish capability/limit matrix, shortcuts, script workflows, packaging notes, user troubleshooting and launch checklist. |
| X41 | G30 | core/drawio/ | Draw.io reader + §11 evidence. |
| X42 | G30 | core/vsdx/ | Visio reader + §11 evidence. |
| X43 | G30 | core/docx/ | Word reader + §11 evidence. |
| X44 | G30 | core/odf/shared/, core/odf/presentation/ | Shared ODF package + ODP reader and §11 evidence. |
| X45 | X44 | core/odf/sheet/ | ODS reader and §11 evidence. |
| X46 | G30 | core/excalidraw_file/ | Excalidraw file adapter and §11 evidence. |
| X47 | G30 | core/html_file/ | HTML document adapter and §11 evidence. |
| X48 | G30 | core/json_data/ | JSON data adapter and §11 evidence. |
| X49 | G30 | core/notebook/ | Notebook adapter and §11 evidence. |
| X50 | G30 | core/marp/ | Marp adapter and §11 evidence. |
| G50 | G40,X41,X42,X43,X44,X45,X46,X47,X48,X49,X50 | tests/smart_import_extensions.*, extension registry/docs | Verify explicit registration, priority against existing paste, per-reader fixtures, model isolation, all-host parity and documentation. |

## 13. Dispatch and integration

**Coordinator:** treat §12 as the source of truth. Track status, branch, exact merged SHA, proof and blockers in the orchestrator's task log, not by having agents edit this file. Green means verified on the integration target, not merely “branch finished”. Limit initial concurrency to four; after foundations use up to six independent slots subject to disk/RAM and provider limits. Keep one slot for integration. A work package can go back to the same agent in a later turn.

1. Dispatch the four roots. F00 must define the host ports, mock providers, extension registration, helper protocol, unit fixtures and parent-module seams upfront. Include base contracts for F08/F09/P10/P11/P12, fake stages for U10, fake prepared data for M10 and a fake rendering backend. Make leaf modules compile independently through test stubs or default Unsupported implementations; no dangling mod declarations, hidden uncompiled files, fake success or production menu items. F01's fixture manifest schema is §14. F02 records a go/no-go per platform and capability, not a speculative dependency list.
2. As foundations merge, run F07/F08/F09 alongside F04→F05→F06. Then prioritize P10–P14, F10–F12 and U10–U13. Dispatch A10 and M10 when ready. Fill remaining slots with D20 and E30 only when they cannot delay G10. Track shared R10 early; do not make a Windows/macOS packaging issue invisible behind a passing Linux fake. Sample ready-set rule: all IDs in Needs merged, row pending, exclusive paths free, platform prerequisites met.
3. **Single writer rule:** lead owns parent module declarations, `main.rs`, `app/mod.rs`, `view/mod.rs`, `app/jobs.rs`, `ai.rs`, menus/action registry, capability registry, shared fixture index and launch switches. F00, U13 and gate agents receive serialized leases for specified glue changes. F04 alone updates Cargo files, including later additions on request. M12 alone owns shared API dispatch, script bindings and generated docs; M10/M11 give it the symbols. H41 owns schema edits; H42 edits clipboard only after F03/H40. If a necessary parent edit is unowned, send a symbol/signature and test to lead for a tiny prerequisite commit before work starts. A worker owning a directory does not implicitly own adjacent modules or a parent's mod.rs. New files within a leaf are owned by its row. No broad formatting or unrelated fixes.
4. Freeze shared types with a contract fixture and scripted build after F00. A breaking request must list callers, migration, compatibility and tests. Land additive default first, migrate users, remove temporary adapter last. If a backend fails its capability gate, report blocked with reproducible fixture; implement typed fallback and continue other rows. A fake provider is never gate evidence for a real capability.
5. One branch/worktree per row based on current integrated main. Check current local instructions, git status and active queue first. Example for F08 from the main repo:

   ```sh
   git worktree add -b feat/import-f08 ../crtalo-import-f08 main
   cp -a --reflink=auto target ../crtalo-import-f08/target
   cd ../crtalo-import-f08
   cargo test --locked doc_import
   cargo clippy --locked --all-targets -- -D warnings
   cargo fmt --check
   git diff --check
   # Stage only owned files, commit locally, then:
   git-mq add feat/import-f08
   git-mq list
   ```

   Use a separate target directory per concurrent agent. Record pre-existing lint/fmt drift separately. Run targeted failure-first tests plus relevant host suites, rebuild before UI evidence. Agents stop after queueing; no push, install, release, queue drain or deletion of other worktrees.
6. One designated integrator reviews scope and proof, serializes queue drains from a clean target, checks the queue has only intended items, runs local locked tests using the repository's current Crtalo integration recipe, checks ancestry and removes only merged task worktrees. If queue fails, stop and return to owner with error and fixture. Do not reset dirty checkouts. Local validation only; no new CI. Before a release gate run the full suite, visual snapshots and smoke matrix. Keep docs for each enabled format current at that gate, not only G40.

### Ready-set command (no dependencies beyond Python 3)

From the repository root, run this with an empty list first. On subsequent runs supply space-separated **merged** IDs in DONE, e.g. `DONE="F00 F01 F02 F03"`. It reads §12 directly, verifies the graph and prints eligible work with ownership. Ignore rows already in flight; this command neither starts agents nor alters Git.

```sh
DONE="" python3 - <<'PY'
from pathlib import Path
import os, re
text = Path("docs/next/smart-import.md").read_text(encoding="utf-8")
table = text.split("## 12. Work graph", 1)[1].split("## 13.", 1)[0]
jobs = {}
for row in table.splitlines():
    if not re.match(r"^\| [A-Z][0-9]{2} ", row):
        continue
    key, needs, area, task = (x.strip() for x in row.strip("|").split("|"))
    assert key not in jobs, key
    jobs[key] = (set() if needs == "-" else set(needs.split(",")), area, task)
assert jobs and "G50" in jobs
pending, reached = set(jobs), set()
while pending:
    ready = {k for k in pending if jobs[k][0] <= reached}
    assert ready, ("cycle or missing prerequisite", sorted(pending))
    pending -= ready
    reached |= ready
done = set(os.environ.get("DONE", "").split())
assert done <= reached, ("unknown", sorted(done - reached))
for k in done:
    assert jobs[k][0] <= done, ("missing merged predecessors", k, jobs[k][0] - done)
for k, (needs, area, task) in jobs.items():
    if k not in done and needs <= done:
        print(k, "feat/import-" + k.lower(), area, task, sep=" | ")
PY
```

**Copyable assignment**

> Implement Smart Import **{ID}** from docs/next/smart-import.md on **{branch}**, starting at **{merged base SHA}**. Read §§1–4, your referenced format/host section, the single §12 row, §§13–14 and current repo rules. Verify **{Needs + SHAs}**. Own only **{exclusive paths + any granted lease}**. Use shared interfaces and real host paths; no duplicate adapters or writes to the live drawing during staging. Start with a failing fixture, implement, verify and submit through the local queue. If an interface or ownership issue blocks you, report the exact missing signature or path immediately. Return ID, commit, paths, tests/results, proof files, actual backend/platform, remaining warnings and integration instructions. Stop after queue submission.

**Definition of done for every row:** compiled through a reachable path; negative test and success fixture; bounded cancellation if async; documented fallback and user-visible issue codes; no new out-of-scope dependencies; no leaked input in logs or repo; compatibility with existing short paste; handoff includes reproducible command and result. Gate owner tests the merged application, not just leaf functions.

## 14. Fixtures, tests and launch checks

F01 owns deterministic, synthetic, redistributable examples, generated once and checked in small or produced by a pinned offline generator. No user files or external network. Store generator + seed + checksums. Expected manifest fields: `case, format, input_sha256, selected_ordinals, expected_units[{key,ordinal,label,extent_pt,hidden,visible_strings,objects,bindings,source_ranges}], expected_issues, expected_refusal?, reference_renderer?, tolerances`. Compare semantic output with randomized IDs remapped to source keys; render references independently of the importer. Include authored real-world-like samples in addition to minimal XML fixtures.

| Case | Required assertions |
| --- | --- |
| C01 clipboard | Copy Crtalo rect then paste image-only, file-only, HTML-only, HTML+TSV+image and empty clipboard. Correct candidate exactly once. Native, in-place, style-only, active text/grid and modal tests. Repeat imported selection twice; no stale links or missing pictures. |
| C02 deck-basic | 12 visible slides including blank, one additional hidden, shuffled ZIP part numbers, 16:9, master logo, title placeholders, speaker notes. 12 ordered cameras by default, 13 on opt-in, 1280×720, four columns. Test range 2,5–7 and F5, save/load, SVG/PNG/PDF and replay. |
| C03 deck-complex | Nested rotation/flip, mixed font, cropped image, bound elbow, chart with missing point, SmartArt above a photo. Move target, edit title, inspect note privacy. Isolated or explicit full-slide fallback without duplicate paint. |
| C04 PDF | Rotated 0/90/180/270, nonzero crop, portrait/landscape, two columns, ligature, RTL, form XObject, scan, image mask and covered text. Check corners, reading order, no hidden text/assets, no OCR duplication. |
| C05 workbook | Three visible sheets incl. empty and multi-table, one hidden, hidden rows, 1900/1904 dates, 00123, percent, sparse last-cell outlier, missing formula cache, merged titles, chart. Three sections, zero new scenes, precise warnings and link update where valid. |
| C06 table boundaries | 1,999/2,000/2,001 cells, 40/41 columns, 200/201 rows, 500,000-byte boundary, 250 ×20 data rows + header. Round-trip source-address coverage exactly once; last cell visible in canvas and SVG. |
| C07 transactional | Empty/frames-only/existing scenes; no automatic renumber of unrelated cameras. Occupied pointer, limits, stale revision, version preview, read-only host, claims, unsaved switch, cancellation at every stage, two Apply clicks, missing disk space. Exactly one Undo/Redo after success; zero mutations before Apply or on refusal. |
| C08 AI | Fake sample accept/revise, out-of-order results, one timeout, late event, invalid asset, malicious instruction, changed minus sign, lost duplicate text, wrong total. Verify no sends for auto and no user content outside packet. Real opt-in synthetic smoke with a configured vision model before claiming support. |
| C09 MCP | Both engines through real service. Disabled root, traversal/link swap, cross-client handle, expired ticket, scoped edit, stale revision, rollback, preview discard/apply after ticket expiry, workspace, lease refusal. No direct tool added. |
| C10 hostile input | ZIP bomb/duplicate part, XXE, relationship cycle, fake extension, malformed PDF, encrypted file, recursive groups, enormous dimensions, truncated images and renderer crash. Bounded failure, clean stage, no network/active content. |
| C11 durability | Embedded and adjacent assets, duplicate media, cross-window paste, autosave recovery, restart after staged crash, older feature tags, retained source removed, refresh conflict and Live Share host/guest behaviour. |
| C12 extensions | At least one successful and one adversarial fixture per §11 row plus priority against existing paste formats. No format registered on extension alone. |

### Gate metrics and evidence

- **Correctness:** 100% selected unit count/order, source-leaf accounting, exact protected strings and typed numbers, valid assets/IDs/references, no silent data loss. 100% native for the supported primitive fixture; no full-page raster shortcut. For simple geometry at canonical scale: ≤1 world unit edge error and ≤1° rotation error; require exact page size within 0.1 unit. Test text clipping with real font metrics. Compare references at the same size/fonts, mask intentional variation, save original/result/difference and explain every exception. AI redesign uses content/geometry constraints rather than pixel matching.
- **Performance targets** (initial, measure on named hardware with cold/warm runs): 20 basic slides, 50 shapes each, ≤10 MiB input, first usable list within 2 s, automatic native conversion ≤10 s excluding optional external rendering, no importer-owned main-thread slice >50 ms during processing. Pause/cancel feedback ≤200 ms; collect worker peak RSS, stage disk, UI frame timings, per-unit times and first/last thumbnail latency on slide/PDF/workbook cases. Document budget failures and block release on unbounded growth or UI hangs. Do not time AI provider latency as parser time.
- **Platforms:** Linux Wayland/X11, Windows and macOS: file picker, drag/drop, clipboard file and separate Office selection. Test supported bundled and absent optional helper paths; record actual app/OS/renderer versions. Missing environment = unverified, never “passed”. Visual checks at 1400×900 and narrow/high-scale via rebuilt `target/debug/crtalo --file … --snap … --script … --size 1400x900` and direct interaction for native clipboard. Check first/last scene, notes privacy, visibility after zoom and output exports.
- **Gate report:** list exact merge SHA, package IDs, corpus pass/fail, timings, image diffs, unsupported features and known issues, fallback and retirement switch. Disable a broken adapter at dispatch without breaking already imported native drawings. No new release tags or user installation as part of this design.

**First milestone demonstration:** with a synthetic deck, show automatic import into a frames-only drawing, preserve the old presentation, edit a title and an arrow target, compare AI redraw of two slides, undo/redo once and reopen offline. Dispatch G20 and G30 releases only after their predecessor gate is green.
