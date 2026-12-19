#!/usr/bin/env python3
"""Build Crtalo's bundled shape packs from their Python source modules.

Usage:
    python3 assets/packs/src/generate.py            # write all packs
    python3 assets/packs/src/generate.py --only bpmn
    python3 assets/packs/src/generate.py --check    # fail if checked-in JSON is stale

The generated .crtalo-pack.json files are committed next to this folder's sibling
`assets/packs/` directory. Every bundled pack is drawn for Crtalo under MIT.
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

import bpmn  # noqa: E402
import c4  # noqa: E402
import cloud  # noqa: E402
import flowchart  # noqa: E402
import network  # noqa: E402
from packlib import write_pack  # noqa: E402

BUILDERS = {
    "flowchart": flowchart.build,
    "bpmn": bpmn.build,
    "c4": c4.build,
    "network": network.build,
    "cloud": cloud.build,
}


def render(pack_dict: dict) -> str:
    return json.dumps(pack_dict, indent=2, ensure_ascii=False) + "\n"


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--only", action="append", choices=sorted(BUILDERS), help="pack id to build")
    parser.add_argument("--check", action="store_true", help="only check committed JSON is current")
    args = parser.parse_args()

    selected = args.only or sorted(BUILDERS)
    stale = []
    for pack_id in selected:
        pack_dict = BUILDERS[pack_id]()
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
        print(f"stale bundled packs: {', '.join(stale)}; run generate.py", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
