#!/usr/bin/env python3
"""Verify the generated fixtures with the real native Crtalo binary.

Checks, with no display and an isolated HOME/XDG (the same flags the service
render child uses, see tests/headless_render.rs):

1. Structure: version 3 + embed_assets, embedded asset hash matches its name,
   PNG decodes, required milestone-A elements present, no local paths.
2. Determinism: regenerating into a temp folder reproduces the files byte for byte.
3. Native captures: `--headless-document ... --snap` at desktop (800x600) and
   phone (390x844) sizes; each PNG has the requested dimensions and is not blank.

Captures are evidence for the browser comparison -- they are not committed.

Usage: python3 capture_native.py [--bin PATH] [--docs-dir generated]
       [--out generated/native-captures] [--skip-capture]
Binary discovery: --bin, $CRTALO_BIN, `crtalo` on PATH, <repo>/target/debug/crtalo,
~/.local/bin/crtalo.
"""

import argparse
import base64
import hashlib
import json
import os
import shutil
import struct
import subprocess
import sys
import tempfile
import zlib
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[2]


def find_bin(explicit):
    cands = [explicit, os.environ.get("CRTALO_BIN"), shutil.which("crtalo"),
             str(REPO / "target/debug/crtalo"), str(Path.home() / ".local/bin/crtalo")]
    for c in cands:
        if c and Path(c).is_file() and os.access(c, os.X_OK):
            return Path(c)
    sys.exit("error: no native crtalo binary found; pass --bin PATH (build with `cargo build`)")


def png_pixels(path: Path):
    """(width, height, [pixel tuples]) for a non-interlaced 8-bit PNG, stdlib only."""
    data = path.read_bytes()
    assert data[:8] == b"\x89PNG\r\n\x1a\n", f"{path}: not a PNG"
    pos, idat, ihdr = 8, bytearray(), None
    while pos < len(data):
        n, tag = struct.unpack(">I4s", data[pos:pos + 8])
        body = data[pos + 8:pos + 8 + n]
        if tag == b"IHDR":
            ihdr = struct.unpack(">IIBBBBB", body)
        elif tag == b"IDAT":
            idat += body
        pos += n + 12
    w, h, depth, ctype, _, _, interlace = ihdr
    assert depth == 8 and interlace == 0 and ctype in (0, 2, 6), f"{path}: unsupported PNG {ihdr}"
    bpp = {0: 1, 2: 3, 6: 4}[ctype]
    raw, stride = zlib.decompress(bytes(idat)), w * bpp + 1
    rows, prev = [], bytearray(w * bpp)
    for y in range(h):
        line = bytearray(raw[y * stride + 1:(y + 1) * stride])
        filt = raw[y * stride]
        for i in range(len(line)):
            a = line[i - bpp] if i >= bpp else 0
            b = prev[i]
            c = prev[i - bpp] if i >= bpp else 0
            if filt == 1:
                line[i] = (line[i] + a) & 0xFF
            elif filt == 2:
                line[i] = (line[i] + b) & 0xFF
            elif filt == 3:
                line[i] = (line[i] + (a + b) // 2) & 0xFF
            elif filt == 4:
                p = a + b - c
                pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
                line[i] = (line[i] + (a if pa <= pb and pa <= pc else b if pb <= pc else c)) & 0xFF
        rows.append(bytes(line))
        prev = line
    px = [tuple(r[i:i + bpp]) for r in rows for i in range(0, len(r), bpp)]
    return w, h, px


def check_document(path: Path, dense_expected: int) -> dict:
    doc = json.loads(path.read_text(encoding="utf-8"))
    assert doc["version"] == 3 and doc["embed_assets"] is True, path
    assert set(doc["embedded_assets"]) == {e["image"]["asset"] for e in doc["elements"]
                                           if e["kind"] == "image"}, path
    for name, text in doc["embedded_assets"].items():
        raw = base64.b64decode(text)
        assert hashlib.sha256(raw).hexdigest() in name, f"{path}: asset hash mismatch"
        assert raw[:8] == b"\x89PNG\r\n\x1a\n" and len(raw) < 65536, name
    assert "/home/" not in path.read_text(encoding="utf-8"), path
    if "dense" in path.name:
        assert len(doc["elements"]) == dense_expected, (path, len(doc["elements"]))
        assert sum(e["kind"] == "arrow" for e in doc["elements"]) >= 190
    else:
        ids = {e["id"]: e for e in doc["elements"]}
        for required in ("wrapped", "clipped", "bound-arrow", "stroke", "rotated",
                         "transparent-img", "inst-a-root", "inst-b-root"):
            assert required in ids, f"small: missing {required}"
        assert ids["bound-arrow"]["bindings"] == {"start_id": "src-a", "end_id": "dst-b"}
        assert ids["rotated"]["rotation"] == 24
        assert ids["stroke"]["kind"] == "freehand" and ids["stroke"]["points"]
        assert ids["transparent-img"]["image"]["natural"] == [64, 48]
        assert doc.get("components") and doc["components"][0]["id"] == "card-master"
    return {"file": path.name, "elements": len(doc["elements"]),
            "bytes": path.stat().st_size}


def capture(binpath: Path, doc: Path, out: Path, size: str) -> dict:
    # Isolated HOME/XDG: embedded images materialise under that HOME, never the user's.
    with tempfile.TemporaryDirectory(prefix="crtalo-web-fixtures-") as td:
        root = Path(td)
        env = {k: v for k, v in os.environ.items()
               if k not in ("DISPLAY", "WAYLAND_DISPLAY", "WAYLAND_SOCKET")}
        env.update(HOME=str(root), XDG_CONFIG_HOME=str(root / "config"),
                   XDG_DATA_HOME=str(root / "data"), XDG_STATE_HOME=str(root / "state"),
                   XDG_CACHE_HOME=str(root / "cache"))
        cmd = [str(binpath), "--headless-document", str(doc), "--canvas-only",
               "--theme", "light", "--fit", "--plain", "--size", size,
               "--scale", "1", "--snap", str(out), "--frames", "1"]
        r = subprocess.run(cmd, env=env, capture_output=True, text=True, timeout=120)
        assert r.returncode == 0, f"native capture failed for {doc.name} @{size}:\n{r.stderr}"
    w, h, px = png_pixels(out)
    want = tuple(int(n) for n in size.split("x"))
    assert (w, h) == want, (out, (w, h), want)
    corner = px[0]
    differing = sum(p != corner for p in px)
    assert differing * 100 > len(px), f"{out}: blank ({differing} differing pixels)"
    return {"png": out.name, "size": size, "bytes": out.stat().st_size,
            "sha256": hashlib.sha256(out.read_bytes()).hexdigest()[:16],
            "colours": len(set(px)), "nonblank_pct": round(differing * 100 / len(px), 1)}


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--bin")
    ap.add_argument("--docs-dir", type=Path, default=HERE / "generated")
    ap.add_argument("--out", type=Path, default=HERE / "generated/native-captures")
    ap.add_argument("--dense-count", type=int, default=1000)
    ap.add_argument("--skip-capture", action="store_true")
    args = ap.parse_args()

    docs = sorted(args.docs_dir.glob("web-*.json"))
    assert docs, f"no web-*.json in {args.docs_dir}; run generate.py first"
    report = {"documents": [check_document(d, args.dense_count) for d in docs]}

    with tempfile.TemporaryDirectory(prefix="crtalo-web-fixtures-regen-") as td:
        subprocess.run([sys.executable, str(HERE / "generate.py"), "--out", td,
                        "--dense-count", str(args.dense_count)],
                       check=True, capture_output=True, text=True)
        for d in docs:
            assert (Path(td) / d.name).read_bytes() == d.read_bytes(), \
                f"{d.name}: regeneration is not byte-identical"
    report["deterministic"] = True

    if not args.skip_capture:
        binpath = find_bin(args.bin)
        report["binary"] = str(binpath)
        args.out.mkdir(parents=True, exist_ok=True)
        report["captures"] = [
            capture(binpath, d, args.out / f"{d.stem}-{size}.png", size)
            for d in docs for size in ("800x600", "390x844")]
    print(json.dumps(report, indent=1))
    return 0


if __name__ == "__main__":
    sys.exit(main())
