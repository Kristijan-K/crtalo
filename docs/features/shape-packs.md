# Shape packs

[Back to feature tour](../features.md)

Crtalo ships with **60 curated hand-drawn shapes in 4 bundled packs**: Tech & Cloud, Process, UML and
Flowchart. Every shape is drawn for Crtalo under the MIT licence, expands through the ordinary
`shape` element (defaulting to no fill with interior hit-testing and inline text), so the current
hand and brush apply to its outline, and carries its own ports, label placement and default size.
Drawings never depend on a pack being installed: a placed shape saves its outline, ports and style
in the drawing.

This page covers the bundled packs, the pack file format, the `crtalo pack` command line and the
script API (`canvas.stencils`, `crtalo.packs`, stencil placement, ports and Change shape).

## Bundled packs

| Pack | Shapes | What is in it |
|---|---|---|
| **Tech & Cloud** (`network`) | 24 | Curated infrastructure, network and cloud icons and boundaries. |
| **Process** (`bpmn`) | 14 | Curated BPMN-style process events, tasks, gateways and data shapes. |
| **UML** (`uml`) | 12 | Curated UML use case, structure, state and activity shapes with named ports and default relationship presets. |
| **Flowchart** (`flowchart`) | 10 | Curated core flowchart symbols (process, decision, terminator, data, document, database and connectors). |

Each shape has a category, search keywords, a default size in world units, a label position
(`inside`, `below`, `above`, `right` or `none`) and ports. Most use the four midpoint ports
`n`, `e`, `s`, `w`; shapes with slanted edges carry ports on their real outline. Icons keep their
aspect ratio; boxes and frames stretch.

## Icon packs and two looks

A pack can hold SVG icons as well as path shapes. Build one from a folder of SVG files with
`crtalo pack build`; icon shapes keep their aspect ratio, default to a four-point box of ports
and carry their SVG inline. A placed icon saves everything it needs in the drawing: the embedded
SVG in the Picture look, or the converted outline parts in the Ink look.

- **Picture** is the faithful SVG, drawn as a picture with its label as a separate text element
  grouped with it (group id `icon-<uuid>`). Recolour and picture edits work as on any SVG picture.
- **Ink** converts the SVG once with the importer into one `shape` element: every path becomes a
  part, the largest closed path is the outline and the rest are strokes, all in the drawing's
  current stroke colour and width (internal glyphs keep their relative stroke weights from the
  SVG), with the icon's dominant non-grey colour as a translucent `marker` fill wash so the
  glyphs stay readable on light and dark paper. The drawing's current hand applies, so an icon
  can be sketched like the rest of a hand-drawn diagram.
- **Change look** in the right-click menu (also a command-palette action) switches a selected
  icon between Picture and Ink in place, keeping its id, size, label, ports, bindings and group
  as one undo step. Insertion chooses the default look from the Settings `icon_look` setting.

The SVG importer used for diagrams and Ink handles the SVG that icon sets tend to use: local
`<symbol>`/`<use>` references (and `xlink:href`) are resolved with their transforms, nesting up to
8 with cycles refused; simple `.class { fill: … }` style sheets apply (other selectors are
skipped with a warning); gradients and other `url(#…)` paints use the average of the gradient's
stop colours as a flat fill with one warning; and a root `clip-path` that is exactly the full
viewBox is ignored.

## Elements drawer in the app

Open the **Elements drawer** from the Insert menu's first item **Browse Elements & Shapes…** (`/` then `S`, or `Shift+S`) or from the
command palette's **Shapes…** action. It is a left-side searchable browser with **`Elements`** and
**`My components`** tabs over every enabled pack plus core elements, **`Data`** tiles and
synthetic UML tiles (Class, Sequence, Activity partitions). The search field takes focus on open and
filters live as you type; pack chips narrow the grid (right-click or long-press a chip to show only
that pack); and **Esc** clears the query before it closes the drawer.

With an empty query the panel shows **Recent**, **Favourites** and then each pack's categories,
collapsed except the categories of the last pack you placed a shape from. A query shows one flat
ranked grid across the selected packs. Tiles are 56 px and only the visible rows are built, so the
larger vendor packs stay fast. Path shapes are drawn as vector thumbnails at tile size; icon packs
use the assets cache at 64 px. Hovering a tile shows its name, and a star in the corner toggles it
as a favourite.

Click a tile to **arm click-to-place**: the drawer closes and a live ghost preview follows the
pointer so you can click the canvas repeatedly to place copies (**Esc** stops placement). **Drag a
tile onto the canvas** to drop a single copy at the pointer. Components still insert directly at
the centre of the unobstructed canvas. One insert is one undo step and records the shape in Recent.
Inserted shapes use the current hand and stroke defaults; packs that set their own style keep the
pack's fill and colours. Shapes from packs whose fill is set are clickable across their interior.
An **Icon look** toggle in the panel (also **Settings > Drawing & input > Icon look**) switches
icon-pack inserts between **Picture** and **Ink**; the setting is remembered.

The gear in the panel header opens the **pack manager**: every installed pack with its version,
licence, licence URL and attribution (shown as written in the pack), an enable switch, **Install
from file…** for a `.crtalo-pack.json` file through the desktop file chooser, **Remove** for user
packs (bundled packs cannot be removed), any broken user packs with their validation error, and a
**Make a pack from SVG icons** link to this guide. Disabled packs disappear from search, the chip
row and the command palette's dynamic `shape.<pack>.<id>` actions.

Right-click a shape, icon, rectangle, ellipse or diamond and choose **Change shape…** (also in the
command palette) to reopen the panel as **Replace with…**. Choosing a tile swaps the stencil in
place as one undo step, keeping its id, position, size (aspect-fit when the new shape keeps its
aspect), label, style overrides, group, parent and connector bindings; each port-bound connector
end is rebound to the same-named port on the new shape, else the nearest port, else the edge.

UML tiles / shapes with editor-specific placement rules:

- **System boundary** and **Package** insert as **frames** carrying the pack's outline, so existing
  shapes inside the new boundary or package are adopted as children and moving or resizing the
  frame carries them. They keep their named ports and the UML default association for connectors
  started on them.
- **Activity partition** is offered in the UML pack's Activity category (and search) as horizontal
  and vertical **lane** tiles, inserting the existing editable lane element with the label
  `Partition`. Activity diagrams therefore use the same lanes as the rest of Crtalo.

Between two UML use-case shapes, the style panel's RELATIONSHIP picker offers **Include** and
**Extend** first, before association, dependency and the other relationships.

## Script API

Inside `script`, stencils are looked up and placed through the ordinary drawing tools:

- **Search:** `canvas.stencils({ query?, pack?, category?, limit? })` reads the enabled packs and answers `[{stencil, name, pack, category, type, size, ports, keywords}]`. `stencil` is `pack/id`; `limit` defaults to 20 and is at most 100. The call is read-only and spends no revision. `crtalo.packs()` lists every installed pack with its `id`, `name`, `version`, `license`, `enabled`, `source` and `shapes` count, plus any broken user packs under `broken`.
- **Place a stencil:** a `canvas.shapes` item with `kind: 'shape'` and `stencil: 'bpmn/gateway-exclusive'` takes its size, style (`paper`, `ink` or a `$token` resolved against the drawing's tokens, else the pack's) and named ports from the pack unless the call gives `box`, `color`, `fill`, `size`, `ports` and so on. `stencil: 'flowchart/process'` is a path shape; an icon pack stencil with `look: 'picture'` becomes an image (with its label as a grouped text element) and `look: 'ink'` becomes a `shape` with the marker wash. Omitting `look` uses the Settings default. Unknown stencils are refused with the five closest `pack/id` matches.
- **Hand-made shapes:** a `kind: 'shape'` item may instead give `parts` (up to 64 parts, unit-box `M L H V C Q Z` paths, `paint` `outline`/`stroke`/`ink`/`fill`, optional `dash`, `width` and `fill_rule`) for a one-off path shape. `keep_aspect`, `label_at` and `label_box` work on pack and hand-made shapes.
- **Ports on arrows:** `from: {id, port: 'e'}` and `to: {id, port: 'n'}` bind an arrow end to a named connection point; the binding saves both the port name and its fractional anchor, so it follows resizes.
- **Change shape and ports:** `canvas.revise({ stencil: [{ ids, stencil, look? }] })` replaces a shape or icon in place, keeping position, size (aspect-fit when the new shape keeps aspect), label, style overrides, group, parent and bindings; each port-bound end is rebound to the same-named new port, else the nearest, else the edge. `canvas.revise({ ports: [{ ids, ports }] })` sets `{name, at}` ports (or `"box"` / `"none"`) on any element kind that allows them and re-syncs bound connectors.

```js
const gateways = canvas.stencils({ query: 'gateway', pack: 'bpmn', limit: 5 });
canvas.shapes({
  shapes: [
    { id: 'check', kind: 'shape', stencil: 'bpmn/gateway-exclusive', at: [120, 160], label: 'Valid?' },
    { id: 'ok', kind: 'shape', stencil: 'flowchart/process', at: [360, 160], label: 'Approve' },
  ],
  arrows: [{ id: 'yes', from: { id: 'check', port: 'e' }, to: { id: 'ok', port: 'w' }, label: 'yes' }],
});
canvas.revise({ stencil: [{ ids: ['check'], stencil: 'bpmn/gateway-parallel' }] });
```

The skill's `architecture.md` and `diagrams.md` cover when to use stencils and ports, and when to prefer the Ink or Picture look.

## Pack file format

A pack is one JSON file (`*.crtalo-pack.json`) with `"format": "crtalo-pack/1"`. It carries an
`id`, `name`, `version`, `license` (name, optional URL and attribution), `description`,
`categories`, optional `tokens`, optional inline `components`, and `shapes`.

A path shape has:

- `parts`: unit-box path strings (`d` in `0..1`, with a small overshoot allowed; commands
  `M L H V C Q Z`). Paint is `outline` (filled with the fill and stroked; at most one, first),
  `stroke` (stroked only), `ink` (filled with the stroke colour), or `fill` (filled with the fill
  colour). A part can set `dash` (`dashed`/`dotted`), `width` (multiplier) and `fill_rule`
  (`nonzero`/`evenodd`).
- `size` in world units, `keep_aspect`, `label` (`at` and fractional `box` for inside labels) and
  `ports` (`"box"`, `"none"`, or a list of `{name, at}` fractions).
- optional `style` colours (`#rrggbb`, `paper`, `ink`, `auto` or a `$token` from the pack's
  `tokens`) and `stroke_width`.

Icon shapes carry an inline `svg` (no scripts or external references) instead of `parts`, and
component shapes refer to the inline `crtalo-components` library. Validation is strict: failures
list every problem and a pack that fails is never partially loaded. Limits are 32 MiB per file,
5,000 shapes, 64 parts and 200,000 path characters per shape, 512 KiB per SVG and 64 ports per
shape.

## Command line

```bash
crtalo pack validate flow.crtalo-pack.json
crtalo pack install flow.crtalo-pack.json
crtalo pack list [--json]
crtalo pack remove flow

crtalo pack build --svg-dir ./icons --id my-icons --name "My icons" \
  --license "Vendor licence" --attribution "Vendor name" \
  --categories-from dirs --keywords-from filename -o my-icons.crtalo-pack.json
```

`validate` checks a pack and reports warnings; `install` copies a valid pack into your data
folder (`<data>/packs/<id>/pack.json`); `remove` deletes a user pack (bundled packs cannot be
removed); `list` shows each pack, whether it is enabled, and broken user packs with their reason.
A user pack cannot reuse a bundled pack id — rename its id.

`pack build` makes an icon pack from a local folder of SVGs. Names and keywords come from the
file name (`Arch_Amazon-EC2_64.svg` becomes "Amazon EC2" with keywords `amazon` and `ec2`),
categories come from sub-folders with `--categories-from dirs` (or `prefix` for a file-name
prefix), size is scaled to 64 on the long side, and ports default to `box`. SVGs that fail the
image checks are listed and skipped. It reads only the folder you give it and never downloads
anything.

### Building an icon pack from a vendor download

If you prefer a vendor's official icon artwork in your own diagrams, download it yourself from
the vendor's icon page — for example the AWS Architecture Icons, Microsoft Azure Architecture
Icons, Google Cloud architecture icons, or the Kubernetes community icons — unzip it into a local
folder, then run `crtalo pack build` over that folder and `crtalo pack install` the result. Each
vendor publishes its own licence for its artwork: read it and include the required attribution in
`--license` / `--attribution`, and follow the vendor's terms. Crtalo does not download, bundle or
fetch vendor artwork; the bundled packs are Crtalo's own drawings.

## Generator and review sheets

The Flowchart, Process (`bpmn`) and Tech & Cloud (`network`) packs are maintained as source rather than hand-edited
JSON, while the UML pack ships as its own JSON file:

- `assets/packs/src/packlib.py` provides the unit-box path helpers (rectangles, ellipses, arcs,
  dashed frames), ports, labels and styles.
- `assets/packs/src/flowchart.py`, `bpmn.py` and `network.py` describe the shapes.
- `python3 assets/packs/src/generate.py` writes `assets/packs/<id>.crtalo-pack.json` for those
  packs; `--only bpmn` builds one, and `--check` verifies the checked-in JSON is current.

Pack tests check that every bundled shape validates, carries ports unless it declares `none`, has
its inside label box within its outline, and renders a non-blank tile in each offered hand
(clean, careful, sketch and loose). One labelled review sheet per pack lives in
`tests/golden/packs/`; regenerate them after an intended change and review the pictures before
committing:

```bash
CRTALO_UPDATE_GOLDENS=1 cargo test --locked --test pack_goldens -- --ignored
CRTALO_UPDATE_GOLDEN=1 cargo test --locked --test pack_golden -- --ignored
cargo test --locked --test pack_goldens
cargo test --locked --test pack_golden
```

Packs and `pack build` are local only: Crtalo makes no network requests for them.
