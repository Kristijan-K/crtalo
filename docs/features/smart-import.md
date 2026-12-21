# Smart Import

[Back to README](../../README.md)

Smart Import turns a document you already have into editable Crtalo content. A PowerPoint deck becomes one explicit scene per selected slide, a PDF becomes one scene per selected page with native text and shapes where they can be read safely, and an Excel workbook becomes named sections with editable tables and charts. You choose what to bring in, review the converted result, and Import adds everything in one undoable edit. The source application and the source file are not needed afterwards: images are embedded in the drawing.

## Opening an import

- **File → Import document…** opens the desktop file chooser for `.pptx`, `.pdf` and `.xlsx` files.
- **Drop** a single `.pptx`, `.pdf` or `.xlsx` file, or **paste** one of those or a recognized document file extension (`.drawio`, `.docx`, `.odp`, `.ods`, `.vsdx`, `.ipynb`, `.excalidraw`). A document on the clipboard opens the same window instead of pasting a preview picture or falling back to an older copy; a plain string that looks like a path is never read. Ordinary `.md`, `.json` and `.html` files keep their existing note/code paste behaviour in the editor.
- The **Command Palette** lists **Import document…** under File. There is no dedicated shortcut; the window uses **Enter** for the primary action (Convert, then Import) and **Esc** to back out or cancel.
- **Edit → Paste as…** still lists the readings a clipboard actually offers (Table, Picture, Text, Code). Pasting a copied Office or web table still uses its HTML when one is present.

Every entry point uses the same probe, select, convert, review and Apply path.

## Formats and what you get

| Source | Default result | Selection | Notes |
| --- | --- | --- | --- |
| PowerPoint `.pptx` | One explicit scene per selected slide, with editable text, shapes, images, native tables and cached-data charts | Visible slides in presentation order; type a range such as `2, 5-7` | Hidden slides are opt-in and keep their original slide numbers. Speaker notes go to scene notes, never visible elements. Master prompts are never content. |
| PDF `.pdf` | One explicit scene per selected page, with editable text, simple shapes, inferred tables and safe images (`Editable` mode); or **Page images** mode (`PdfMode::PageImages`) to rasterize each selected page as a single image when layouts are complex | All pages in file order; range selection | Rotated, cropped and mixed-size pages use the displayed page size. **Editable** keeps preserved regions as locked placeholders unless the optional local `pdftoppm` helper is installed to flatten them; **Page images** requires the local renderer. |
| Excel `.xlsx` | One named section per selected worksheet, with one or more editable tables, headings, native charts and pictures | Visible worksheets in tab order | Scenes are off by default for workbooks; turn scenes on to frame each section. Hidden rows/columns and hidden sheets are excluded unless opted in. |
| Additional readers (13 formats total) | `.drawio`: one scene per diagram tab; `.vsdx`: scenes per page; `.odp`: scenes per slide; `.excalidraw`: scene; `.docx`: heading sections; `.ods`: sheet sections; `.html`/`.htm`, `.json`: bounded sections/tables; `.ipynb`: notebook sections; `.md` with Marp front matter: scenes per slide | Units in source order with the same range/hidden rules | Available through the MCP document functions and the shared backend by extension. `.drawio`, `.docx`, `.odp`, `.ods`, `.vsdx`, `.ipynb` and `.excalidraw` files pasted as document files also open the Import window; the File picker and drop route still offer the three primary formats. Ordinary Markdown, JSON and HTML pastes keep their existing note/code behaviour. |

PPTX and XLSX need no Office installation, macro execution, formula evaluation or network access. Charts use cached series and keep missing points as gaps; formula cells use the stored cached result and report a missing cache instead of evaluating a formula. Unsupported or approximated objects are reported as warning/block issues in the review. Secondary readers are local and bounded too; unsupported content reports warnings and HTML labels are sanitized, external images/relationships are skipped, and Markdown is only read as a document with `marp: true`.

## Selecting and converting

After probing, the window lists the document's units with labels, size, object counts and visibility. Tick the units to import, or type an inclusive 1-based range. Hidden units are listed only when **Show hidden** is ticked and are never selected by a range.

**Convert** works through the selected units on a worker while you can keep moving around the window. Turn **Scenes** on or off for slides/pages (workbooks default to off), choose whether **Notes** are kept, and for PDFs pick **Editable** (native text, shapes, tables and images) or **Page images** (`PdfMode::PageImages`, one rasterized page image per unit for complex layouts). Changing scenes, notes or PDF mode converts again; placement choices do not rerun conversion.

The **Review** shows **Original** and **Converted preview** side by side at one shared zoom; in a narrow window the panes stack with Original above the preview, and the side rails narrow first. The converted preview is drawn with the Crtalo canvas renderer from the unit's converted elements. The Original pane is an independent render of the source unit, never the converted result relabelled:

- **PDF:** the selected page is rendered at a 1,600 px long edge through the isolated local render host (`pdftocairo`/`pdfinfo` inside the helper's Linux sandbox), using the page's CropBox so cropped and rotated pages match their displayed size. The PNG is staged privately under the source stage and is not installed in the drawing on Apply. If the helper, Poppler tools or sandbox are unavailable, or the render fails, the pane says **Original not rendered** with the reason.
- **PowerPoint, Excel and the additional readers:** there is no safe local reference renderer in this build, so the pane says **Original not rendered** with the format named in the reason. It never shows a reconstruction or the converted preview as the original.

The Review also lists the warnings/blockers found and the AI redraw controls when they are available. A blocker stops Apply for that unit; you can retry a failed unit or exclude it. Back returns to selection without losing finished conversions.

**Import** adds the chosen units in source order as placed beside existing content, in one commit. One **Undo** removes the complete import; **Redo** restores it with the same IDs and pictures. If the drawing changed while the review was open, Replan reviews the import against the current drawing instead of merging into it silently.

## AI redraw (optional)

If an AI agent is configured in **Settings** (OpenCode, Claude Code, Codex, Antigravity or Gemini CLI), the review offers **Run AI redraw for this unit**. The automatic conversion is always kept as the base and fallback.

- AI redraw works on one isolated unit at a time: a page-local draft, its text/object facts and its approved local images, not the active drawing, other units, speaker notes or hidden content. When a real PDF Original was rendered for the unit, that approved image is also given to the agent as a comparison reference only; it is never added to the placeable asset allowlist.
- Style, content policy (Preserve, Simplify, Rewrite), layout policy (Preserve, Improve, Redesign), image policy (Reuse, Redraw) and bounded instructions are frozen when a run starts. **Style** offers the built-in looks **Original**, **Clean** and **Hand-drawn**, plus **Saved style**: the built-in **Default** and every compiled style from Styles mode (uncompiled styles are listed as needing compile and disabled). Choosing a saved style freezes its slug; the backend refuses the run with a clear reason if the style is missing or uncompiled, and the agent prompt tells it to read and follow that style with `crtalo.style('<slug>')` (the saved style is actually used, not just named in the UI). Clean and Hand-drawn are prompt looks, not saved style slugs.
- The answer is verified for scope, locked elements, text/numbers, asset allowlists and document validity. If the agent fails, times out, is cancelled or returns an unverified answer, the automatic result stays and the unit reports why. Changing any redraw choice drops redraws shaped by the old choice but keeps the automatic results.
- No AI call is made automatically. A build without a configured agent still imports automatically and shows the controls as unavailable.

## Paste as and clipboard

**Edit → Paste as…** is in the right-click menu and the Command Palette. It reads the clipboard once (including async MIME types) and enables only the representations actually present: Table (a valid bounded HTML table, JSON table, or table-shaped text), Picture (raster, offered SVG MIME, or single `data:image/...` HTML image), Text and Code. A disabled row stays listed with its reason.

Document files on the clipboard take the Import route when a reader is available. Offered SVG MIME types beat raster preview bitmaps, Chart DSL and JSON tables paste natively, and pasted or imported elements adapt their colours to the active theme with WCAG contrast protection. Pasting a picture or text over a document is never guessed as a whole document, and an ordinary picture/code file keeps its existing paste behaviour.

## MCP and scripts

The headless service can inspect, prepare and import a document from its configured import folder. Start the service with `--import-root <folder>` (without it these functions return `import_disabled`). The same native readers as the window are used, so PPTX, PDF, XLSX and the additional extension formats above (including `.html`, `.json` and Marp `.md`) convert the same way; the service never writes to a drawing from `inspect`, `status` or `prepare`.

```js
// Service-level script: admit a file under the import root and poll the probe.
const t = crtalo.documents.inspect({ id: "<drawing>", path: "<absolute file in the import root>" });
return crtalo.documents.status({ ticket: t.ticket, limit: 20 });
```

```js
// Service-level script: when status reports state "probed", freeze the selected units.
return crtalo.documents.prepare({
  ticket: "<ticket>",
  selection: [1, 3],
  options: { conversion: "editable", scenes: true, notes: false },
});
```

```js
// Drawing run: import the ready plan (or preview:true first).
return canvas.documents({ op: "import", plan: "<plan id>", columns: 2, on_frames: "preserve" });
// Preview apply is a separate service-level call:
// crtalo.preview.apply({ id: "<drawing>", preview_token: "<token>" })
```

`crtalo.documents.discard({ ticket })` releases a ticket and its plans. `canvas.documents({op: "reference", plan, unit})` returns a reference picture when the conversion rendered one; automatic native conversion does not require a reference and the service's native editable prepare path does not render one. The desktop Review's PDF Original comes from its separate isolated reference render, described above. `canvas.documents` is a drawing-run function and needs a whole-drawing run to add scenes. MCP conversion is automatic; AI redraw is not started from the service path. See `skills/crtalo/functions.md` for the generated signatures and examples.

## Limits and safety

- **Files:** one source is limited to **64 MiB**; a queued job is bounded by the snapshot and package budgets. Package member counts, inflated sizes, XML depth and node counts, cells, elements and table cells are bounded; limits fail with a range/block message rather than silently sampling. A document import may add at most 10,000 elements.
- **Images:** each image is at most 32 MiB, 8,192 px per side and 48 MP (SVG up to 4 MiB); total embedded images in a drawing are capped at 256 MiB. Assets are content-addressed and staged privately; only reachable staged images referenced by the imported elements are installed on Apply, transactionally, and never overwrite different bytes.
- **Unsafe inputs:** only regular files without link traversal are accepted; encrypted, legacy binary (`.ppt`/`.xls`/`.doc`), macro-enabled/active packages and unsupported extensions are refused with a reason. DTDs/external entities, member path escapes, duplicate ZIP names, scripts, external links and document actions are refused or ignored; no document script, macro, formula or external link is executed or fetched.
- **PDF:** redaction annotations and covered/unsafe content are not exposed as native text or images; a refused page reports why. The optional local `pdftoppm` helper (found in trusted system directories or configured) rasterizes preserved regions only; without it, preserved regions remain explicit locked placeholders with a warning. Review Original previews use a separate isolated `pdftocairo`/`pdfinfo` helper behind the killable render host's Linux sandbox (nothing is spawned when confinement fails); without Poppler or the sandbox, the Original pane is the honest placeholder. OCR is not run automatically.
- **Privacy:** automatic conversion is local. AI redraw sends only the selected unit's sanitized draft to the configured agent/provider; notes, hidden units, other units and source files are not sent. A rendered PDF Original stays in the private source stage and is only attached to the redraw as the validated comparison reference, never as a placeable asset; the stage is removed when the window closes. No source file is retained after its job closes.
- **Compatibility:** imported elements are ordinary Crtalo elements (scenes, text, shapes, tables, charts, images, groups, connectors). Smart Import is a desktop feature; the headless service functions need `--import-root`.

## Limitations

- No Office runtime, embedded object execution, audio/video playback or animation timeline reconstruction. SmartArt, effects, media and unsupported objects become preserved placeholders or warnings when no safe native representation exists.
- Legacy `.ppt`, `.xls`, `.doc`, password-protected files and extensions without a registered reader are refused with guidance to save an unencrypted modern copy. The editor picker and drop route cover the three primary formats; additional readers are reachable through the MCP document functions, pasted document extensions, and the shared backend API as listed above.
- PDF OCR and isolated visual fallbacks for arbitrary PDF regions are not automatic; the optional raster helper is local and may be absent. Review's PDF Original also needs the optional local Poppler `pdftocairo`/`pdfinfo` tools and the Linux render sandbox; on platforms without that sandbox it fails closed to the labelled placeholder.
- Original previews in Review are PDF-only in this build: PowerPoint, Excel and the additional readers have no safe local reference renderer, so their Original pane honestly says **Original not rendered** with the reason. They never show a made-up original; the converted preview and import are unaffected.
- AI redraw needs a configured working agent and model; no compatible agent means automatic-only import. Saved styles must be compiled in Styles mode before redraw can use them.
- Native Wayland drag-and-drop delivery is still unverified; File → Import document… and paste always work.
- `canvas.documents` references are only available when a reader produced one; native editable conversion does not render full-page references, and the service prepare path does not produce them.

## Safety of Apply

Apply validates the candidate drawing (IDs, coordinates, bindings, chart links and serialized size), checks the review is not stale, validates all referenced staged assets, installs missing content-addressed images, and commits once through the normal editor guards (read-only, collaboration, version preview, claims). If the commit is refused, newly installed unreferenced private assets are removed and the review stays open with the reason. Saving embeds the imported images; the drawing works offline afterwards.
