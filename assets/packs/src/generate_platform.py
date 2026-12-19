#!/usr/bin/env python3
"""Build Crtalo's own platform pictogram packs (Kubernetes, AWS, Azure, GCP).

Usage:
    python3 assets/packs/src/generate_platform.py              # write all platform packs
    python3 assets/packs/src/generate_platform.py --only kubernetes
    python3 assets/packs/src/generate_platform.py --check      # fail if JSON is stale

Sources are `<pack>.toml` tables and the shared `pictograms.svgpaths` library in this folder.
The generated packs live in `assets/packs/<pack>.crtalo-pack.json`. Every glyph is original
Crtalo artwork drawn from the service's concept, under MIT; no vendor artwork is used.
"""

from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path

sys.dont_write_bytecode = True
HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
OUT_DIR = ROOT / "assets" / "packs"
sys.path.insert(0, str(HERE))

from pictogram_pack import GLYPHS_PATH, PackSourceError, build_pack, parse_glyphs  # noqa: E402
from packlib import write_pack  # noqa: E402

PLATFORM_PACKS = ("kubernetes", "aws", "azure", "gcp")


def available_packs() -> dict[str, Path]:
    found = {}
    for pack_id in PLATFORM_PACKS:
        path = HERE / f"{pack_id}.toml"
        if path.exists():
            found[pack_id] = path
    return found


def render(pack_dict: dict) -> str:
    return json.dumps(pack_dict, indent=2, ensure_ascii=False) + "\n"


def main() -> int:
    available = available_packs()
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--only",
        action="append",
        choices=sorted(available),
        help="pack id to build",
    )
    parser.add_argument("--check", action="store_true", help="only check committed JSON is current")
    args = parser.parse_args()

    if not available:
        print("no platform pack sources found", file=sys.stderr)
        return 1
    try:
        glyphs = parse_glyphs(GLYPHS_PATH)
    except PackSourceError as exc:
        print(f"bad pictogram library: {exc}", file=sys.stderr)
        return 1
    selected = args.only or sorted(available)
    stale = []
    for pack_id in selected:
        try:
            pack_dict = build_pack(available[pack_id], glyphs)
        except PackSourceError as exc:
            print(f"bad source: {exc}", file=sys.stderr)
            return 1
        if pack_dict["id"] != pack_id:
            raise SystemExit(f"{pack_id} builder returned pack id {pack_dict['id']!r}")
        text = render(pack_dict)
        path = OUT_DIR / f"{pack_id}.crtalo-pack.json"
        if args.check:
            current = path.read_text(encoding="utf-8") if path.exists() else ""
            if current != text:
                stale.append(pack_id)
        else:
            write_pack(pack_dict, OUT_DIR)
            print(f"wrote {path.relative_to(ROOT)} ({len(pack_dict['shapes'])} shapes)")
    if stale:
        print(
            f"stale platform packs: {', '.join(stale)}; run generate_platform.py",
            file=sys.stderr,
        )
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
