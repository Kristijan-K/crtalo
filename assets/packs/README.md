# Crtalo shape packs

A shape pack is one JSON file (`*.crtalo-pack.json`) holding vector path shapes and icons.
Every placed shape copies its outline, ports and SVG into the drawing, so drawings never
depend on a pack being installed. Packs are local files: Crtalo never downloads a pack.

The bundled packs are written for Crtalo under MIT and compiled into the binary.
`test.crtalo-pack.json` is the tiny unit-test fixture (`cfg(test)` only, never listed by the
shipped binary); the bundled Flowchart, BPMN, C4, Network, Cloud, UML, Kubernetes, AWS, Azure
and GCP packs live here too. The Kubernetes, AWS, Azure and
GCP packs are built from `src/kubernetes.toml`, `src/aws.toml`, `src/azure.toml` and
`src/gcp.toml` plus the shared `src/pictograms.svgpaths` glyph library with
`python3 src/generate_platform.py`; those glyphs are original Crtalo artwork drawn from each
service's concept, never copied or traced from vendor icons. Dashed frames may scale a library
glyph into a corner `emblem` with `emblem_box`.

## Format

`format` is `crtalo-pack/1`. Pack ids match `[a-z0-9-]{1,40}` and may not reuse a bundled id.
A shape is a `path`, an `icon` or a `component`:

- **path**: `parts` are path strings (`d`) in a unit box, 0..1 on both axes (a slight
  overshoot to -0.1..1.1 is allowed). Only `M L H V C Q Z` (absolute or relative) are
  accepted. `paint` is `outline` (filled with the element fill and stroked; at most one,
  the first part), `stroke` (stroked only), `ink` (filled with the stroke colour) or `fill`
  (filled with the fill colour). A part may carry a `dash` of `dashed` or `dotted`, a `width`
  multiplier, and a `fill_rule` of `nonzero` or `evenodd`.
- **icon**: `svg` is inline SVG text, at most 512 KiB, with no scripts or external references.
- **component**: refers to the optional inline `components` library (`crtalo-components`
  version 1).

Each shape has a `name`, an optional `category` (listed in `categories`), `keywords`, a
default `size`, and `ports`: a list of `{ "name": ..., "at": [x, y] }` fractions, `"box"`
for the midpoint ports `n`, `e`, `s`, `w`, or `"none"`. A `label` is placed `inside`,
`below`, `above`, `right` or `none`; `box` is `[x, y, w, h]` fractions for an inside label.

`style` colours are `#rrggbb`, `paper`, `ink`, `auto`, or a `$token` from the pack's
`tokens` map. `stroke_width` is the default stroke width in world units.

Limits: file at most 32 MiB, at most 5000 shapes, at most 64 parts and 200000 path
characters per shape, SVG at most 512 KiB each, at most 64 ports per shape, and names at
most 80 characters. Validation is strict: a pack that fails is reported broken with the
reason and never partially loaded.

## Command line

```text
crtalo pack validate FILE
crtalo pack install FILE
crtalo pack remove ID
crtalo pack list [--json]
crtalo pack build --svg-dir DIR --id ID --name NAME \
  [--license NAME] [--license-url URL] [--attribution TEXT] \
  [--categories-from dirs|prefix] [--keywords-from filename] -o OUT
```

`install` copies a validated user pack to `<data>/packs/<id>/pack.json`. `remove` deletes
only user packs; bundled packs cannot be removed. `list` shows each pack, whether it is
enabled, and any broken user packs with the reason.

`pack build` makes an icon pack from a local folder of SVGs: names and keywords come from
the file name (`Arch_Amazon-EC2_64.svg` becomes "Amazon EC2" with keywords `amazon` and
`ec2`), categories come from sub-folders (or the filename prefix), size is scaled to 64 on
the long side, and ports default to `box`. SVGs that fail the image checks are listed and
skipped. The tool reads only the folder given, never downloads anything, and does not
modify the source SVGs.

Give attribution in the pack's `license` block and follow the terms of any artwork you
build into a local pack.
