#!/usr/bin/env python3
"""Writes a macOS .icns file from PNG images, without iconutil (which needs a Mac).

Usage: make_icns.py OUTPUT.icns TYPE=PNG [TYPE=PNG ...]

Each TYPE is an ICNS element type that holds a PNG: ic07 (128 px), ic08 (256 px),
ic09 (512 px) or ic10 (1024 px). An element is its four-byte type, a four-byte
big-endian length that counts the eight header bytes, then the PNG bytes. The file
is the four bytes 'icns', its own big-endian total length, then the elements.
"""
import struct
import sys

PNG_SIGNATURE = b"\x89PNG\r\n\x1a\n"
KNOWN_TYPES = {"ic07": 128, "ic08": 256, "ic09": 512, "ic10": 1024}


def element(kind, png):
    if not png.startswith(PNG_SIGNATURE):
        raise SystemExit(f"{kind}: the file is not a PNG")
    return kind.encode("ascii") + struct.pack(">I", len(png) + 8) + png


def main(argv):
    if len(argv) < 3:
        raise SystemExit(__doc__)
    output, pairs = argv[1], argv[2:]
    body = b""
    for pair in pairs:
        kind, _, path = pair.partition("=")
        if kind not in KNOWN_TYPES or not path:
            raise SystemExit(f"unknown element {pair!r}; use one of {sorted(KNOWN_TYPES)}")
        with open(path, "rb") as handle:
            body += element(kind, handle.read())
    with open(output, "wb") as handle:
        handle.write(b"icns" + struct.pack(">I", len(body) + 8) + body)


if __name__ == "__main__":
    main(sys.argv)
