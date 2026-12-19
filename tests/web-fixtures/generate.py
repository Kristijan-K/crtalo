#!/usr/bin/env python3
"""Generate the synthetic Crtalo Web (milestone A) fixtures, deterministically.

Stdlib only. Writes compact JSON drawings with their image embedded the way
native Crtalo writes an embedded drawing (version 3, ``embed_assets: true``,
``embedded_assets`` = base64 keyed by ``sha256-<content hash>.png``), so the
files load with no ``.assets`` sidecar folder. The transparent PNG below is
synthesised pixel by pixel; its SHA-256 name is computed, never hand-written.

Outputs (into ``generated/`` by default, git-ignored -- see ``.gitignore``):

* ``web-small.crtalo.json``  -- the milestone-A comparison scene
* ``web-dense.crtalo.json``  -- exactly 1,000 elements
* ``manifest.json``          -- hashes, sizes, element counts, required coverage

The loader accepts any file name; native Crtalo's own saved suffix is
``.rune-canvas.json`` (use ``--ext rune-canvas.json`` for that spelling).

Usage:  python3 generate.py [--out DIR] [--ext crtalo.json|rune-canvas.json]
        [--dense-count N]
"""

import argparse
import base64
import hashlib
import json
import struct
import sys
import zlib
from pathlib import Path

HERE = Path(__file__).resolve().parent


def chunk(tag: bytes, data: bytes) -> bytes:
    return (struct.pack(">I", len(data)) + tag + data
            + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF))


def png_rgba(width: int, height: int, pixel) -> bytes:
    """A minimal deterministic 8-bit RGBA PNG from a pixel(x, y) function."""
    raw = bytearray()
    for y in range(height):
        raw.append(0)  # filter: none
        for x in range(width):
            raw += bytes(pixel(x, y))
    ihdr = struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0)
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr)
            + chunk(b"IDAT", zlib.compress(bytes(raw), 9)) + chunk(b"IEND", b""))


def transparent_png() -> tuple[str, bytes]:
    """64x48 test image: transparent corners, semi-transparent ring, opaque disc."""
    w, h = 64, 48

    def pixel(x, y):
        dx, dy = (x - w / 2) / (w / 2), (y - h / 2) / (h / 2)
        d = dx * dx + dy * dy
        if d <= 0.36:      # opaque orange disc (checker keeps it non-uniform)
            return (230, 110, 30, 255) if (x // 8 + y // 8) % 2 else (200, 80, 20, 255)
        if d <= 0.81:      # semi-transparent teal ring: alpha must survive rendering
            return (20, 160, 170, 128)
        return (0, 0, 0, 0)

    data = png_rgba(w, h, pixel)
    return f"sha256-{hashlib.sha256(data).hexdigest()}.png", data


def style(stroke="#112233", fill="#e0e0e0", width=2, radius=8, **extra):
    s = {"stroke": stroke, "fill": fill, "stroke_width": width,
         "corner_radius": radius, "roughness": 0}
    s.update(extra)
    return s


def el(id_, kind, x, y, w, h, st=None, label=None, **extra):
    e = {"id": id_, "kind": kind, "x": x, "y": y, "w": w, "h": h,
         "style": st or style()}
    if label is not None:
        e["label"] = label
    e.update(extra)
    return e


def small_document(asset: str, encoded: str) -> dict:
    tpl_root = el("tpl-root", "rect", 0, 0, 168, 72,
                  style("#1971c2", "#d0ebff"), "Card")
    tpl_dot = el("tpl-dot", "ellipse", 10, 14, 28, 44,
                 style("transparent", "#1971c2", 0, 12))
    master = {"id": "card-master", "name": "Card", "revision": 1,
              "root_template_id": "tpl-root", "size": [168, 72],
              "elements": [tpl_root, tpl_dot],
              "ports": [{"name": "out", "template_id": "tpl-root", "at": [1, 0.5]}]}

    def instance(prefix, ox, oy, label):
        return [
            el(f"{prefix}-root", "rect", ox, oy, 168, 72,
               style("#1971c2", "#d0ebff"), label, group=f"grp-{prefix}",
               component={"master_id": "card-master", "template_id": "tpl-root",
                          "root": True}),
            el(f"{prefix}-dot", "ellipse", ox + 10, oy + 14, 28, 44,
               style("transparent", "#1971c2", 0, 12), group=f"grp-{prefix}",
               component={"master_id": "card-master", "template_id": "tpl-dot"}),
        ]

    elements = [
        # Bound arrow: endpoints are bound to src-a / dst-b, not free points.
        el("src-a", "rect", 20, 20, 120, 64, style("#5541bf", "#eeebff"), "Source A"),
        el("dst-b", "ellipse", 300, 20, 140, 80, style("#1971c2", "#d0ebff"), "Target B"),
        el("bound-arrow", "arrow", 140, 52, 160, 0,
           style("#112233", "transparent"), "bound arrow",
           points=[[0, 0], [160, 0]],
           bindings={"start_id": "src-a", "end_id": "dst-b"}),
        # Wrapped label text, plus a text element whose long word must clip.
        el("wrapped", "rect", 20, 120, 190, 84, style("#e67700", "#fff3bf", 2, 6),
           "Wrapped text wraps inside this box and should clip at its edges, "
           "not spill over its neighbours.", font_size=14),
        el("clipped", "text", 230, 120, 90, 44,
           style("auto", "transparent", 2, 12, font_size=16, align="left"),
           "SupercalifragilisticExpialidocious"),
        # Rotated shape and a freehand stroke.
        el("rotated", "rect", 470, 30, 120, 60, style("#c2255c", "#ffdeeb"),
           "Rotated 24 deg", rotation=24),
        el("stroke", "freehand", 470, 130, 140, 90,
           style("#e67700", "#ffd43b", 3, 12),
           points=[[0, 70], [35, 10], [70, 70], [105, 10], [140, 70]]),
        el("dashed", "rect", 20, 230, 120, 56,
           style("auto", "transparent", 2, 12, dash="dashed"), "Dashed"),
        # Component: two linked instances of card-master.
        *instance("inst-a", 250, 240, "Card A"),
        *instance("inst-b", 450, 240, "Card B"),
        # Transparent image over a known backdrop, so alpha is checkable.
        el("backdrop", "rect", 560, 300, 200, 150, style("#2b8a3e", "#d3f9d8"),
           "alpha backdrop"),
        el("transparent-img", "image", 585, 325, 150, 112,
           style("transparent", "transparent"), image={
               "asset": asset, "natural": [64, 48],
               "alt": "Synthetic disc: transparent corners, semi-transparent ring"}),
    ]
    # `font_size` lives inside style in the native format.
    for e in elements:
        if "font_size" in e:
            e["style"]["font_size"] = e.pop("font_size")
    return document("Web fixture small (synthetic)", elements,
                    components=[master], asset=asset, encoded=encoded)


PALETTE = [("#5541bf", "#eeebff"), ("#1971c2", "#d0ebff"), ("#e67700", "#fff3bf"),
           ("#2b8a3e", "#d3f9d8"), ("#c2255c", "#ffdeeb")]


def dense_document(asset: str, encoded: str, total: int) -> dict:
    """`total` elements: a node grid, bound arrows between neighbours, 1 image."""
    cols, rows, cw, ch, gap = 32, 25, 90, 60, 20
    nodes_n = total - 1 - min(199, total // 5)  # remainder: arrows, then the image
    nodes_n = max(1, nodes_n)
    elements, nodes = [], []
    for i in range(nodes_n):
        r, c = divmod(i, cols)
        kind = ("rect", "ellipse", "diamond")[i % 3]
        stroke, fill = PALETTE[i % len(PALETTE)]
        node = el(f"n{i}", kind, c * (cw + gap), r * (ch + gap), cw, ch,
                  style(stroke, fill, 1, 6), f"n{i}")
        nodes.append(node)
        elements.append(node)
    arrows = 0
    for a, b in zip(nodes, nodes[1:]):
        if arrows >= total - 1 - nodes_n or b["y"] != a["y"]:
            continue
        w = b["x"] - (a["x"] + a["w"])
        elements.append(el(f"arr{arrows}", "arrow", a["x"] + a["w"],
                           a["y"] + a["h"] / 2, w, 0,
                           style("#112233", "transparent", 1, 12),
                           points=[[0, 0], [w, 0]],
                           bindings={"start_id": a["id"], "end_id": b["id"]}))
        arrows += 1
    elements = elements[: total - 1]
    elements.append(el("transparent-img", "image", 0, rows * (ch + gap) + 10, 150, 112,
                       style("transparent", "transparent"),
                       image={"asset": asset, "natural": [64, 48],
                              "alt": "Synthetic disc"}))
    assert len(elements) == total, (len(elements), total)
    return document("Web fixture dense (synthetic)", elements,
                    components=[], asset=asset, encoded=encoded)


def document(title, elements, components, asset, encoded):
    doc = {"version": 3,  # EMBEDDED_VERSION in src/scene.rs
           "meta": {"title": title, "grid_size": 16},
           "viewport": {"pan_x": 0, "pan_y": 0, "zoom": 1},
           "elements": elements,
           "embed_assets": True,
           "embedded_assets": {asset: encoded}}
    if components:
        doc["components"] = components
        doc["requires"] = ["components"]
    return doc


def write(path: Path, doc: dict) -> None:
    path.write_text(json.dumps(doc, sort_keys=True, separators=(",", ":"),
                               ensure_ascii=False) + "\n", encoding="utf-8")


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--out", type=Path, default=HERE / "generated")
    ap.add_argument("--ext", choices=("crtalo.json", "rune-canvas.json"),
                    default="crtalo.json")
    ap.add_argument("--dense-count", type=int, default=1000)
    args = ap.parse_args()
    if args.dense_count < 10:
        ap.error("--dense-count must be >= 10")

    asset, data = transparent_png()
    encoded = base64.b64encode(data).decode()
    args.out.mkdir(parents=True, exist_ok=True)
    docs = {"small": small_document(asset, encoded),
            "dense": dense_document(asset, encoded, args.dense_count)}
    manifest = {"asset": asset, "asset_bytes": len(data),
                "asset_sha256": hashlib.sha256(data).hexdigest(), "files": {}}
    for name, doc in docs.items():
        path = args.out / f"web-{name}.{args.ext}"
        write(path, doc)
        kinds = {}
        for e in doc["elements"]:
            kinds[e["kind"]] = kinds.get(e["kind"], 0) + 1
        manifest["files"][path.name] = {
            "bytes": path.stat().st_size,
            "sha256": hashlib.sha256(path.read_bytes()).hexdigest(),
            "elements": len(doc["elements"]), "kinds": kinds,
            "components": len(doc.get("components", [])),
            "ids": [e["id"] for e in doc["elements"] if e["kind"] in
                    ("arrow", "image", "freehand") or "component" in e][:12]}
    (args.out / "manifest.json").write_text(
        json.dumps(manifest, indent=1, sort_keys=True) + "\n", encoding="utf-8")
    for name, info in manifest["files"].items():
        print(f"{name}: {info['bytes']} bytes, {info['elements']} elements, "
              f"sha256 {info['sha256'][:12]}...")
    print(f"asset {asset} ({len(data)} bytes) -> {(args.out / 'manifest.json')}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
