# look: crops, contact sheets, comparisons and highlights

The look tool (`canvas.look` in a script) now returns several pictures per call. The plain
single-crop call is unchanged: top-level shows (world, pixels, scale), note,
and layout for beside, one picture. Everything below is additive, and every
field is optional. Agent calls and `canvas.look` calls in scripts share the same
dispatcher, so the same arguments work in both.

## Multiple crops

- crops: up to 8 specs in one call, one picture each, no extra round-trips.
  Each spec is a crop value ([x,y,w,h], "drawing", a keyword, id, group or
  scene) or an object {crop, label, scale, max_px, size, ids} overriding the
  call-level defaults for that view. crop itself also accepts a list of
  specs when it is not a plain [x,y,w,h].
- views[] in the result describes every requested view in order: index,
  label, shows, note, requested (scale, max_px, size, byte_limit), actual
  (pixels, mime, bytes), resized, and scale_reduced when the long-side cap
  cut the asked scale. Top-level shows/note mirror the first successful
  view; for a one-view call scale_reduced and layout are mirrored too, as
  before.
- A view that fails to render gets an entry with error plus a warnings[]
  entry (code view_failed); the other views still return. If every view
  fails, the result is the error shape with drawing bounds and views[].
- Byte budget: each picture is at most max_bytes (default 1,200,000) and
  all pictures together at most 3,000,000, shared fairly, so an 8-crop call
  allows about 375,000 bytes per picture. bytes_total and byte_budget say
  what was spent. When re-encoding shrinks a picture, actual.pixels and
  resized say so honestly instead of reporting the framed size.

## Actual export resolution

- size: [width,height] renders exactly that many pixels (frame_at
  semantics: the world grows to the aspect, never distorted or cropped).
  Aliases px and "1920x1080" text. size and scale are mutually exclusive.
- max_px: the long-side cap for scale-based looks (default 1000, up to
  4096). Asking for scale 0.3 over a 7,000-unit crop with max_px 4096 now
  honours the scale instead of silently reducing it.
- max_bytes: stricter per-picture byte limit (1024 to 1,200,000).

## Scene contact sheets

- contact_sheet:true renders every scene (replay order; frames when the
  drawing has no scene elements) into one labelled grid and returns a
  single picture. scenes:[ids] shows a named subset in the given order;
  columns (1-6) sets the grid; size or max_px sets the sheet size (default
  long side 1600). At most 12 scenes are shown; contact_sheet.scenes
  reports the matched total and shown how many were drawn.
- Each cell has a dark label bar with legible text (bundled Inter SemiBold,
  at least 24 px tall): "n. label". Labels that do not fit are truncated
  with an ellipsis. views[] per scene gives n, id, label, label_drawn,
  truncated, shows, cell and image pixel rects in the sheet, and error
  when that scene failed (its cell shows "(no picture)").
- contact_sheet does not combine with crop, crops, problems, before or
  beside. scale does not apply (cells are exact sizes); grid, theme, ids
  (only), highlight and highlight_changed apply per cell.

## Before and after

- before: "base" (or true) renders the frozen document this run started
  from at the same frame. For headless runs that is the document as the
  session opened it; for editor/live runs the document before this run.
- before: an image (id, base64 or path, same rules as beside) compares
  against that picture.
- before: {document: {...}} renders an explicit prior drawing state,
  supplied as a full document JSON (at most 4 MB, 5,000 elements).
- compare: "side_by_side" (default), "overlay" (before ghosted at 50% over
  the current picture) or "diff" (changed pixels highlighted, the rest
  faded; compare.changed_fraction/changed_pixels/total_pixels/threshold
  are reported). Giving compare without before implies before:"base".
- Side-by-side order is chronological: before on the left, current on the
  right, with layout.before_px/after_px/gap. The older beside field keeps
  its meaning and order: current drawing left, reference right, including
  reference_error instead of a failed picture when the reference cannot be
  read. before and beside together are refused.
- A comparison multiplies renders: each view renders the current document
  and, for base/document, the before document too (two renders per view).

## Highlights

- highlight: [ids] outlines those elements (id or group names) in every
  view; highlight:"changed" or highlight_changed:true outlines everything
  that differs from the base document (or from an explicit before document).
  Deleted elements are outlined at their base bounds.
- highlight_color (#rrggbb, default #e03131) and highlight_width (pixels,
  1-16, default 3) set the outline. views[].highlighted lists id, kind
  (specified, added, modified, deleted), world bounds and pixel rect (null
  and outside:true when the bounds lie outside the frame). Outlines are
  axis-aligned bounding boxes of the painted ink. At most 256 outlines per
  call; highlights_truncated counts the rest.
- In overlay and diff modes outlines are drawn on the composite; in
  side-by-side and plain modes on the current picture before joining.

## Problem areas

- problems: [...] crops each problem area and returns one picture per area
  (at most 8), with views[].problem {label, code, severity, source}.
  An item is an element id or group (cropped to its padded ink), a keyword
  or scene, a [x,y,w,h] zone (padded), or an object {id|element|crop|rect|
  zone|at+box, label|title|say, code, severity|level}. Extra object keys
  are ignored, so inspector output can be passed through. Rect zones are
  padded slightly for context.
- problems:true crops each id in ids individually; in that mode ids are the
  problems, not an only filter. In list mode ids keeps its only meaning.
- Aliases: issues for problems, outline for highlight, comparison for
  compare, scene_ids for scenes, max_pixels for max_px, px for size.

## Examples

Multi-crop with labels and a changed-elements outline:

{"crops":[{"crop":"head","label":"front","scale":2},[0,0,400,300]],"highlight_changed":true}

Scene sheet, three columns, at export size:

{"contact_sheet":true,"columns":3,"size":[1920,1080]}

Before/after against the run's starting document, as a diff:

{"crop":"drawing","before":"base","compare":"diff","highlight_changed":true}

Inspector problems passed through, ids and zones mixed:

{"problems":[{"id":"title","code":"overflow","severity":"high"},[900,600,200,120]],"max_px":800}

Existing calls are unchanged:

{"crop":"head","grid":true}
{"crops":[[0,0,7000,700]],"scale":0.3,"max_px":4096}

## Rust interface

For the preview and quality builders (crate::canvas_api::look and
crate::canvas_api::look_views):

- CropSpec::parse and crop_target(document, canvas, spec) resolve a crop
  value to a world rectangle without a draft (scene names frame exactly;
  ids/groups frame padded ink; "drawing" means all ink here).
- changed_elements(base, current) -> Vec<ChangedElement> {id, kind
  (Added/Modified/Deleted), bounds} distinguishes added, modified and
  deleted elements between two documents.
- plan_contact_sheet(document, only, columns, box_px) -> SheetPlan
  {layout, scenes[{n, id, label, rect, frame}], total}; render each
  scene.frame, then composite with look_views::composite_sheet(images,
  labels, layout). labels are "n. label" strings; look_views::sheet_label
  predicts exactly what will be drawn, including truncation.
- render_view(host, document, assets, frame, dark, paper, grid, only) is
  the one-call door to Host::look.
- look_views pixel helpers: join_side_by_side, join_layout,
  overlay_images, diff_images, diff_stats, outline_rect, world_to_px,
  draw_text, text_width, fit_label, sheet_layout, composite_sheet,
  parse_color. Constants: MAX_CROPS, MAX_SHEET_SCENES, DEFAULT_MAX_PX,
  SHEET_DEFAULT_MAX_PX, MAX_TOTAL_BYTES, MAX_BEFORE_ELEMENTS.

## Limitations

- before cannot name an arbitrary past revision: there is no document
  store access in the look dispatcher. Use base, an explicit document, or
  a prior picture. (A future preview builder with revision access can pass
  that revision's document as {document} once it has fetched it, or render
  the pair itself with the helpers above.)
- Each crop and each before document is a separate render through the
  host, so an 8-crop before/after call renders up to 16 pictures. The
  sheet renders one picture per scene (maximum 12).
- Highlights are bounding-box outlines drawn over the render, not part of
  the drawing; they never change the document.
- Sheet labels use the bundled Inter SemiBold; characters it lacks render
  as the font fallback glyph. label_drawn always reports the drawn text.
