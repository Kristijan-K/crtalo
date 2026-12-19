"""Shared pictogram-pack builder for Crtalo's own platform packs (`docs/next/shape-packs.md` §7.1).

Platform packs are authored as small TOML tables (`<pack>.toml`) plus a shared library of
original glyphs (`pictograms.svgpaths`). Every glyph is drawn by Crtalo from the service's idea;
nothing is traced or copied from vendor artwork. The builder wraps each glyph in our consistent
badge (a rounded square or circle filled with the pack's accent token) and writes a normal
`crtalo-pack/1` file.

`pictograms.svgpaths` format:

    # comments and blank lines are ignored
    [glyph-id]
    stroke width=0.85 | M0.3 0.5 L0.7 0.5
    ink | M0.5 0.5 ...

Each `[glyph-id]` section holds parts in the shared unit box (glyphs are drawn around
0.24..0.76 so they sit inside the badge). A part line is `<paint> [key=value ...] | <path d>`:
paint is `stroke`, `ink`, `fill` or `outline`; keys are `width`, `dash` (`dashed`/`dotted`) and
`fill_rule` (`nonzero`/`evenodd`). Path data uses only `M L H V C Q Z` as the pack format
requires.

A `<pack>.toml` holds:

    id = "kubernetes"
    name = "Kubernetes"
    version = "1.0.0"
    description = "..."
    accent = "k8s"              # token used for the badge fill (optional)
    badge = "rounded"           # "rounded" (default) or "circle"
    [tokens]
    k8s = "#dcebfa"
    [[categories]]
    id = "cluster"
    name = "Cluster"
    [[shapes]]
    id = "pod"
    name = "Pod"
    category = "workloads"
    pictogram = "pod"           # glyph in pictograms.svgpaths (omit for kind = "frame")
    keywords = ["pod", "workload", "container group"]
    # optional: kind = "frame" (dashed boundary), size = [320, 200], label_box = [...]
    # optional for frames: emblem = "glyph-id", emblem_box = [x, y, w, h] (fractions of the
    # frame; the glyph is scaled into that box as a corner mark)
"""

from __future__ import annotations

import re
import tomllib
from pathlib import Path

from packlib import (
    circle,
    dashed_frame_parts,
    label,
    n,
    outline,
    pack,
    part,
    rounded_rect,
    shape,
    style,
)

HERE = Path(__file__).resolve().parent
GLYPHS_PATH = HERE / "pictograms.svgpaths"

ID_RE = re.compile(r"^[a-z0-9][a-z0-9-]*$")
PAINTS = {"outline", "stroke", "ink", "fill"}
PART_KEYS = {"width", "dash", "fill_rule"}


class PackSourceError(ValueError):
    """A problem in a platform pack source file (not in the generated JSON)."""


def parse_glyphs(path: Path = GLYPHS_PATH) -> dict[str, list[dict]]:
    """Read the shared pictogram library into `{glyph_id: [part dict, ...]}`."""
    glyphs: dict[str, list[dict]] = {}
    current: str | None = None
    for lineno, raw in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
        line = raw.strip()
        if not line or line.startswith("#"):
            continue
        if line.startswith("[") and line.endswith("]"):
            name = line[1:-1].strip()
            if not ID_RE.match(name) or len(name) > 64:
                raise PackSourceError(f"{path}:{lineno}: bad glyph id {name!r}")
            if name in glyphs:
                raise PackSourceError(f"{path}:{lineno}: duplicate glyph {name!r}")
            glyphs[name] = []
            current = name
            continue
        if current is None:
            raise PackSourceError(f"{path}:{lineno}: part outside a [glyph] section")
        spec, sep, d = line.partition("|")
        if not sep or not d.strip():
            raise PackSourceError(f"{path}:{lineno}: expected '<paint> [keys] | <path>'")
        tokens = spec.split()
        paint = tokens[0]
        if paint not in PAINTS:
            raise PackSourceError(f"{path}:{lineno}: unknown paint {paint!r}")
        if paint == "outline":
            raise PackSourceError(
                f"{path}:{lineno}: glyphs use stroke/ink/fill only; the badge is the outline"
            )
        opts: dict[str, object] = {}
        for token in tokens[1:]:
            key, eq, value = token.partition("=")
            if not eq or key not in PART_KEYS or not value:
                raise PackSourceError(f"{path}:{lineno}: bad part option {token!r}")
            if key == "width":
                try:
                    opts["width"] = float(value)
                except ValueError as exc:
                    raise PackSourceError(
                        f"{path}:{lineno}: bad width {value!r}"
                    ) from exc
            elif key == "dash":
                if value not in ("dashed", "dotted"):
                    raise PackSourceError(f"{path}:{lineno}: bad dash {value!r}")
                opts["dash"] = value
            elif key == "fill_rule":
                if value not in ("nonzero", "evenodd"):
                    raise PackSourceError(f"{path}:{lineno}: bad fill_rule {value!r}")
                opts["fill_rule"] = value
        glyphs[current].append(part(d.strip(), paint, **opts))
    empty = [name for name, parts in glyphs.items() if not parts]
    if empty:
        raise PackSourceError(f"{path}: glyphs with no parts: {', '.join(sorted(empty))}")
    return glyphs


PATH_TOKEN_RE = re.compile(r"[MLHVCQZmlhvcqz]|-?(?:\d+\.?\d*|\.\d+)")


def transform_path(d: str, x0: float, y0: float, sx: float, sy: float) -> str:
    """Scale and translate absolute M/L/H/V/C/Q/Z path data into a box."""
    tokens = PATH_TOKEN_RE.findall(d)
    out: list[str] = []
    cmd = ""
    i = 0

    def take() -> float:
        nonlocal i
        if i >= len(tokens) or tokens[i].isalpha():
            raise PackSourceError(f"malformed emblem path {d!r}")
        value = float(tokens[i])
        i += 1
        return value

    def point(x: float, y: float) -> str:
        return f"{n(x0 + x * sx)} {n(y0 + y * sy)}"

    while i < len(tokens):
        token = tokens[i]
        if token.isalpha():
            if token.islower():
                raise PackSourceError("emblem glyphs must use absolute path commands")
            cmd = token
            out.append(cmd)
            i += 1
            continue
        if cmd in ("M", "L"):
            out.append(point(take(), take()))
        elif cmd == "H":
            out.append(n(x0 + take() * sx))
        elif cmd == "V":
            out.append(n(y0 + take() * sy))
        elif cmd == "C":
            coords = [take() for _ in range(6)]
            out.append(" ".join([point(coords[0], coords[1]), point(coords[2], coords[3]), point(coords[4], coords[5])]))
        elif cmd == "Q":
            coords = [take() for _ in range(4)]
            out.append(" ".join([point(coords[0], coords[1]), point(coords[2], coords[3])]))
        elif cmd == "Z":
            pass
        else:
            raise PackSourceError(f"unsupported emblem path command {cmd!r}")
    return " ".join(out)


def transform_part(part_data: dict, x0: float, y0: float, sx: float, sy: float) -> dict:
    out = dict(part_data)
    out["d"] = transform_path(str(part_data["d"]), x0, y0, sx, sy)
    return out


def badge_outline(kind: str) -> str:
    if kind == "rounded":
        return rounded_rect(0.06, 0.06, 0.94, 0.94, 0.17)
    if kind == "circle":
        return circle(0.5, 0.5, 0.44)
    raise PackSourceError(f"unknown badge shape {kind!r} (use 'rounded' or 'circle')")


def build_pack(toml_path: Path, glyphs: dict[str, list[dict]]) -> dict:
    """Build one pack dictionary from a `<pack>.toml` source table."""
    data = tomllib.loads(toml_path.read_text(encoding="utf-8"))
    pack_id = data.get("id")
    if pack_id != toml_path.stem:
        raise PackSourceError(
            f"{toml_path}: id {pack_id!r} does not match file name {toml_path.stem!r}"
        )
    name = data.get("name")
    description = data.get("description")
    if not name or not description:
        raise PackSourceError(f"{toml_path}: name and description are required")
    version = data.get("version", "1.0.0")
    badge = data.get("badge", "rounded")
    tokens = data.get("tokens", {})
    accent = data.get("accent")
    if accent is not None and accent not in tokens:
        raise PackSourceError(f"{toml_path}: accent token {accent!r} is not in [tokens]")
    fill = f"${accent}" if accent else "paper"
    stroke = data.get("stroke", "ink")
    stroke_width = float(data.get("stroke_width", 2.0))
    categories = []
    category_ids = set()
    for category in data.get("categories", []):
        cid, cname = category.get("id"), category.get("name")
        if not cid or not cname:
            raise PackSourceError(f"{toml_path}: every category needs id and name")
        if cid in category_ids:
            raise PackSourceError(f"{toml_path}: duplicate category {cid!r}")
        category_ids.add(cid)
        categories.append((cid, cname))

    shapes = []
    seen_ids = set()
    for entry in data.get("shapes", []):
        shape_id = entry.get("id")
        shape_name = entry.get("name")
        category = entry.get("category")
        if not shape_id or not shape_name or not category:
            raise PackSourceError(
                f"{toml_path}: every shape needs id, name and category ({entry!r})"
            )
        if shape_id in seen_ids:
            raise PackSourceError(f"{toml_path}: duplicate shape id {shape_id!r}")
        seen_ids.add(shape_id)
        if category not in category_ids:
            raise PackSourceError(
                f"{toml_path}: shape {shape_id!r} uses unknown category {category!r}"
            )
        keywords = list(entry.get("keywords", []))
        if not keywords:
            raise PackSourceError(f"{toml_path}: shape {shape_id!r} has no keywords")
        kind = entry.get("kind", "icon")
        shape_style = style(fill, stroke, stroke_width)
        if kind == "frame":
            size = entry.get("size", [320, 200])
            label_box = entry.get("label_box", [0.05, 0.05, 0.9, 0.14])
            frame_parts = dashed_frame_parts(0, 0, 1, 1, 0.03, on=0.045, off=0.03)
            emblem = entry.get("emblem")
            if emblem is not None:
                if emblem not in glyphs:
                    raise PackSourceError(
                        f"{toml_path}: shape {shape_id!r} uses unknown emblem glyph {emblem!r}"
                    )
                box = entry.get("emblem_box", [0.79, 0.04, 0.19, 0.36])
                if not isinstance(box, list) or len(box) != 4:
                    raise PackSourceError(
                        f"{toml_path}: shape {shape_id!r} emblem_box must be [x, y, w, h]"
                    )
                ex, ey, ew, eh = (float(v) for v in box)
                if ew <= 0 or eh <= 0:
                    raise PackSourceError(
                        f"{toml_path}: shape {shape_id!r} emblem_box needs positive size"
                    )
                frame_parts = frame_parts + [
                    transform_part(part_data, ex, ey, ew, eh)
                    for part_data in glyphs[emblem]
                ]
            shapes.append(
                shape(
                    shape_id,
                    shape_name,
                    category=category,
                    keywords=keywords,
                    size=size,
                    keep_aspect=False,
                    parts=frame_parts,
                    label_spec=label("inside", label_box),
                    port_spec=entry.get("ports", "box"),
                    style_spec=shape_style,
                )
            )
            continue
        if kind != "icon":
            raise PackSourceError(
                f"{toml_path}: shape {shape_id!r} has unknown kind {kind!r}"
            )
        glyph_id = entry.get("pictogram")
        if not glyph_id:
            raise PackSourceError(f"{toml_path}: shape {shape_id!r} needs a pictogram")
        if glyph_id not in glyphs:
            raise PackSourceError(
                f"{toml_path}: shape {shape_id!r} uses unknown pictogram {glyph_id!r}"
            )
        glyph_parts = glyphs[glyph_id]
        parts = [outline(badge_outline(badge))] + [dict(part_data) for part_data in glyph_parts]
        size = entry.get("size", [64, 64])
        shapes.append(
            shape(
                shape_id,
                shape_name,
                category=category,
                keywords=keywords,
                size=size,
                keep_aspect=bool(entry.get("keep_aspect", True)),
                parts=parts,
                label_spec=label(entry.get("label_at", "below")),
                port_spec=entry.get("ports", "box"),
                style_spec=shape_style,
            )
        )

    if not shapes:
        raise PackSourceError(f"{toml_path}: no shapes")
    return pack(
        pack_id,
        name,
        description,
        categories,
        shapes,
        tokens=tokens,
        version=version,
    )
