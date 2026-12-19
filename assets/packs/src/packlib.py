"""Small authoring helpers for Crtalo's bundled shape packs.

The bundled packs are drawn for Crtalo under MIT. Paths use only M L H V C Q Z in
a unit box (0..1, a slight overshoot is allowed). This module only builds Python
dictionaries; `generate.py` writes the .crtalo-pack.json files.
"""

from __future__ import annotations

import json
import math
from pathlib import Path

KAPPA = 0.5522847498307936

LICENSE = {
    "name": "MIT",
    "url": "https://opensource.org/licenses/MIT",
    "attribution": "Crtalo authors",
}


def n(value: float, digits: int = 4) -> str:
    """A compact number for SVG path data."""
    text = f"{value:.{digits}f}".rstrip("0").rstrip(".")
    if text in ("", "-0"):
        return "0"
    return text


def num(value):
    """A JSON-friendly number: integers stay integers."""
    if isinstance(value, int):
        return value
    rounded = round(float(value), 4)
    if rounded == int(rounded):
        return int(rounded)
    return rounded


def poly(points, closed: bool = True) -> str:
    head, *rest = points
    d = f"M{n(head[0])} {n(head[1])}"
    d += " " + " ".join(f"L{n(x)} {n(y)}" for x, y in rest)
    return d + (" Z" if closed else "")


def line(x1: float, y1: float, x2: float, y2: float) -> str:
    return f"M{n(x1)} {n(y1)} L{n(x2)} {n(y2)}"


def polyline(points, closed: bool = False) -> str:
    head, *rest = points
    d = f"M{n(head[0])} {n(head[1])} " + " ".join(f"L{n(x)} {n(y)}" for x, y in rest)
    return d + (" Z" if closed else "")


def rect(x0: float, y0: float, x1: float, y1: float) -> str:
    return poly([(x0, y0), (x1, y0), (x1, y1), (x0, y1)])


def rounded_rect(x0: float, y0: float, x1: float, y1: float, r: float) -> str:
    w, h = x1 - x0, y1 - y0
    r = max(0.0, min(r, w / 2.0, h / 2.0))
    if r <= 0.0001:
        return rect(x0, y0, x1, y1)
    k = KAPPA * r
    return " ".join(
        [
            f"M{n(x0 + r)} {n(y0)}",
            f"L{n(x1 - r)} {n(y0)}",
            f"C{n(x1 - r + k)} {n(y0)} {n(x1)} {n(y0 + r - k)} {n(x1)} {n(y0 + r)}",
            f"L{n(x1)} {n(y1 - r)}",
            f"C{n(x1)} {n(y1 - r + k)} {n(x1 - r + k)} {n(y1)} {n(x1 - r)} {n(y1)}",
            f"L{n(x0 + r)} {n(y1)}",
            f"C{n(x0 + r - k)} {n(y1)} {n(x0)} {n(y1 - r + k)} {n(x0)} {n(y1 - r)}",
            f"L{n(x0)} {n(y0 + r)}",
            f"C{n(x0)} {n(y0 + r - k)} {n(x0 + r - k)} {n(y0)} {n(x0 + r)} {n(y0)}",
            "Z",
        ]
    )


def ellipse(cx: float, cy: float, rx: float, ry: float) -> str:
    kx, ky = KAPPA * rx, KAPPA * ry
    return " ".join(
        [
            f"M{n(cx + rx)} {n(cy)}",
            f"C{n(cx + rx)} {n(cy + ky)} {n(cx + kx)} {n(cy + ry)} {n(cx)} {n(cy + ry)}",
            f"C{n(cx - kx)} {n(cy + ry)} {n(cx - rx)} {n(cy + ky)} {n(cx - rx)} {n(cy)}",
            f"C{n(cx - rx)} {n(cy - ky)} {n(cx - kx)} {n(cy - ry)} {n(cx)} {n(cy - ry)}",
            f"C{n(cx + kx)} {n(cy - ry)} {n(cx + rx)} {n(cy - ky)} {n(cx + rx)} {n(cy)}",
            "Z",
        ]
    )


def circle(cx: float, cy: float, r: float) -> str:
    return ellipse(cx, cy, r, r)


def arc(
    cx: float,
    cy: float,
    rx: float,
    ry: float,
    start: float,
    end: float,
    move: bool = True,
) -> str:
    """An elliptical arc in degrees, 0 right and 90 down, as cubic curves."""
    total = end - start
    if abs(total) <= 0.0001:
        return ""
    segments = max(1, int(math.ceil(abs(total) / 90.0 - 1e-9)))
    delta = math.radians(total / segments)
    k = 4.0 / 3.0 * math.tan(delta / 4.0)
    parts = []
    angle = math.radians(start)
    x0 = cx + rx * math.cos(angle)
    y0 = cy + ry * math.sin(angle)
    if move:
        parts.append(f"M{n(x0)} {n(y0)}")
    for _ in range(segments):
        a1, a2 = angle, angle + delta
        x1, y1 = cx + rx * math.cos(a2), cy + ry * math.sin(a2)
        c1x = x0 - k * rx * math.sin(a1)
        c1y = y0 + k * ry * math.cos(a1)
        c2x = x1 + k * rx * math.sin(a2)
        c2y = y1 - k * ry * math.cos(a2)
        parts.append(
            f"C{n(c1x)} {n(c1y)} {n(c2x)} {n(c2y)} {n(x1)} {n(y1)}"
        )
        angle, x0, y0 = a2, x1, y1
    return " ".join(parts)


def rounded_rect_points(
    x0: float, y0: float, x1: float, y1: float, r: float, segments: int = 6
) -> list[tuple[float, float]]:
    """Sample a rounded rectangle's perimeter clockwise, starting at the top left corner."""
    w, h = x1 - x0, y1 - y0
    r = max(0.0, min(r, w / 2.0, h / 2.0))
    points: list[tuple[float, float]] = []
    if r <= 0.0001:
        return [(x0, y0), (x1, y0), (x1, y1), (x0, y1)]
    corners = [
        (x1 - r, y0 + r, -90.0),
        (x1 - r, y1 - r, 0.0),
        (x0 + r, y1 - r, 90.0),
        (x0 + r, y0 + r, 180.0),
    ]
    points.append((x0 + r, y0))
    for cx, cy, start in corners:
        for i in range(segments + 1):
            angle = math.radians(start + 90.0 * i / segments)
            points.append((cx + r * math.cos(angle), cy + r * math.sin(angle)))
    return points


def dashed_path(points, on: float = 0.045, off: float = 0.03, closed: bool = True) -> str:
    """Split a polyline into dash segments as separate M/L subpaths."""
    pts = list(points)
    if closed:
        pts.append(pts[0])
    dashes: list[list[tuple[float, float]]] = []
    current: list[tuple[float, float]] = []
    drawing = True
    left = on
    for i in range(len(pts) - 1):
        a, b = pts[i], pts[i + 1]
        seg_len = math.hypot(b[0] - a[0], b[1] - a[1])
        if seg_len <= 1e-9:
            continue
        pos = 0.0
        while pos < seg_len - 1e-9:
            step = min(left, seg_len - pos)
            t0, t1 = pos / seg_len, (pos + step) / seg_len
            p0 = (a[0] + (b[0] - a[0]) * t0, a[1] + (b[1] - a[1]) * t0)
            p1 = (a[0] + (b[0] - a[0]) * t1, a[1] + (b[1] - a[1]) * t1)
            if drawing:
                if not current:
                    current = [p0, p1]
                else:
                    current.append(p1)
            pos += step
            left -= step
            if left <= 1e-9:
                if drawing and current and len(current) >= 2:
                    dashes.append(current)
                current = []
                drawing = not drawing
                left = on if drawing else off
    if drawing and current and len(current) >= 2:
        dashes.append(current)
    return " ".join(
        "M" + n(seg[0][0]) + " " + n(seg[0][1]) + " " + " ".join(f"L{n(p[0])} {n(p[1])}" for p in seg[1:])
        for seg in dashes
    )


def dashed_frame_parts(
    x0: float, y0: float, x1: float, y1: float, r: float, on: float = 0.045, off: float = 0.03
):
    """A filled rounded frame with hand-dashed edges, without an outline part (box hit test)."""
    points = rounded_rect_points(x0, y0, x1, y1, r)
    return [
        fill(rounded_rect(x0, y0, x1, y1, r)),
        stroke(dashed_path(points, on=on, off=off)),
    ]


def document_path(x: float, y: float, w: float, h: float) -> str:
    """A sheet with a wavy bottom edge, placed at (x, y) with size (w, h)."""
    return " ".join(
        [
            f"M{n(x)} {n(y)}",
            f"L{n(x + w)} {n(y)}",
            f"L{n(x + w)} {n(y + 0.82 * h)}",
            f"C{n(x + 0.78 * w)} {n(y + 1.02 * h)} {n(x + 0.62 * w)} {n(y + 0.74 * h)} {n(x + 0.4 * w)} {n(y + 0.88 * h)}",
            f"C{n(x + 0.26 * w)} {n(y + 0.96 * h)} {n(x + 0.12 * w)} {n(y + 0.94 * h)} {n(x)} {n(y + 0.9 * h)}",
            "Z",
        ]
    )


def part(
    d: str,
    paint: str | None = None,
    *,
    dash: str | None = None,
    width: float | None = None,
    fill_rule: str | None = None,
) -> dict:
    out = {"d": d}
    if paint and paint != "outline":
        out["paint"] = paint
    if dash:
        out["dash"] = dash
    if width is not None:
        out["width"] = num(width)
    if fill_rule:
        out["fill_rule"] = fill_rule
    return out


def outline(d: str, **kw) -> dict:
    return part(d, "outline", **kw)


def stroke(d: str, **kw) -> dict:
    return part(d, "stroke", **kw)


def ink(d: str, **kw) -> dict:
    return part(d, "ink", **kw)


def fill(d: str, **kw) -> dict:
    return part(d, "fill", **kw)


def box_ports():
    return "box"


def ports(items):
    if isinstance(items, str):
        return items
    if items and isinstance(items[0], dict):
        return items
    return [{"name": name, "at": [num(at[0]), num(at[1])]} for name, at in items]


def label(at: str = "inside", box=None) -> dict:
    out = {"at": at}
    if box is not None:
        out["box"] = [num(v) for v in box]
    return out


def style(fill_color: str, stroke_color: str, stroke_width: float = 2) -> dict:
    return {
        "fill": fill_color,
        "stroke": stroke_color,
        "stroke_width": num(stroke_width),
    }


def shape(
    shape_id: str,
    name: str,
    *,
    category: str | None = None,
    keywords=(),
    size=(100, 60),
    keep_aspect: bool = False,
    parts=None,
    label_spec: dict | None = None,
    port_spec=None,
    style_spec: dict | None = None,
) -> dict:
    out = {"id": shape_id, "name": name}
    if category:
        out["category"] = category
    if keywords:
        out["keywords"] = list(keywords)
    out["type"] = "path"
    out["size"] = [num(size[0]), num(size[1])]
    if keep_aspect:
        out["keep_aspect"] = True
    out["parts"] = list(parts or [])
    out["label"] = label_spec or label("inside")
    out["ports"] = ports(port_spec if port_spec is not None else "box")
    if style_spec is not None:
        out["style"] = style_spec
    return out


def pack(
    pack_id: str,
    name: str,
    description: str,
    categories,
    shapes,
    tokens=None,
    version: str = "1.0.0",
) -> dict:
    return {
        "format": "crtalo-pack/1",
        "id": pack_id,
        "name": name,
        "version": version,
        "license": dict(LICENSE),
        "description": description,
        "categories": [{"id": cid, "name": cname} for cid, cname in categories],
        "tokens": dict(tokens or {}),
        "shapes": shapes,
    }


def write_pack(pack_dict: dict, out_dir: Path) -> Path:
    out_dir.mkdir(parents=True, exist_ok=True)
    path = out_dir / f"{pack_dict['id']}.crtalo-pack.json"
    text = json.dumps(pack_dict, indent=2, ensure_ascii=False) + "\n"
    path.write_text(text, encoding="utf-8")
    return path
