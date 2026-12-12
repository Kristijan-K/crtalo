"""PNG helpers: a deterministic tiny fixture picture, a pure-stdlib PNG
decoder, image comparison and simple visual statistics.

The decoder supports non-interlaced 8-bit PNGs (colour types 0, 2, 3, 4, 6),
which is what Crtalo exports. Anything else is an error, not a silent pass.
"""
import collections
import pathlib
import struct
import zlib


def _chunk(name, data):
    return struct.pack(">I", len(data)) + name + data + struct.pack(">I", zlib.crc32(name + data) & 0xFFFFFFFF)


def tiny_png_bytes(width=400, height=240, paper=(251, 248, 241), block=(58, 36, 26)):
    """A deterministic picture: a dark block on light paper (the annotate fixture)."""
    rows = []
    for y in range(height):
        row = bytearray(b"\x00")
        for x in range(width):
            row += bytes(block if (120 <= x < 280 and 70 <= y < 170) else paper)
        rows.append(bytes(row))
    ihdr = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    return (b"\x89PNG\r\n\x1a\n" + _chunk(b"IHDR", ihdr)
            + _chunk(b"IDAT", zlib.compress(b"".join(rows), 9)) + _chunk(b"IEND", b""))


def write_tiny_png(path, **kw):
    path.write_bytes(tiny_png_bytes(**kw))
    return path


_CHANNELS = {0: 1, 2: 3, 3: 1, 4: 2, 6: 4}


def decode_png(data):
    """Return (width, height, RGBA bytes). Raises ValueError on unsupported PNGs."""
    if data[:8] != b"\x89PNG\r\n\x1a\n":
        raise ValueError("not a PNG")
    pos = 8
    idat = bytearray()
    plte = []
    trns_alpha = {}
    width = height = depth = ctype = interlace = None
    while pos + 8 <= len(data):
        length = struct.unpack(">I", data[pos:pos + 4])[0]
        kind = data[pos + 4:pos + 8]
        body = data[pos + 8:pos + 8 + length]
        if kind == b"IHDR":
            width, height, depth, ctype, _comp, _filt, interlace = struct.unpack(">IIBBBBB", body)
        elif kind == b"PLTE":
            plte = [tuple(body[i:i + 3]) for i in range(0, len(body), 3)]
        elif kind == b"tRNS" and ctype == 3:
            trns_alpha = {i: a for i, a in enumerate(body)}
        elif kind == b"IDAT":
            idat += body
        elif kind == b"IEND":
            break
        pos += 12 + length
    if depth != 8 or interlace != 0 or ctype not in _CHANNELS:
        raise ValueError(f"unsupported PNG (depth={depth}, colour type={ctype}, interlace={interlace})")
    bpp = _CHANNELS[ctype]  # bytes per pixel at depth 8
    stride = width * bpp
    raw = zlib.decompress(bytes(idat))
    out = bytearray()
    prev = bytearray(stride)
    p = 0
    for _y in range(height):
        filt = raw[p]; p += 1
        row = bytearray(raw[p:p + stride]); p += stride
        if filt == 1:
            for i in range(bpp, stride):
                row[i] = (row[i] + row[i - bpp]) & 0xFF
        elif filt == 2:
            for i in range(stride):
                row[i] = (row[i] + prev[i]) & 0xFF
        elif filt == 3:
            for i in range(stride):
                left = row[i - bpp] if i >= bpp else 0
                row[i] = (row[i] + ((left + prev[i]) >> 1)) & 0xFF
        elif filt == 4:
            for i in range(stride):
                a = row[i - bpp] if i >= bpp else 0
                b = prev[i]
                c = prev[i - bpp] if i >= bpp else 0
                pa, pb, pc = abs(b - c), abs(a - c), abs(a + b - 2 * c)
                pred = a if (pa <= pb and pa <= pc) else (b if pb <= pc else c)
                row[i] = (row[i] + pred) & 0xFF
        elif filt != 0:
            raise ValueError(f"unknown PNG filter {filt}")
        out += row
        prev = row
    rgba = bytearray(width * height * 4)
    for i in range(width * height):
        px = out[i * bpp:(i + 1) * bpp]
        o = i * 4
        if ctype == 6:
            rgba[o:o + 4] = px
        elif ctype == 2:
            rgba[o:o + 3] = px; rgba[o + 3] = 255
        elif ctype == 0:
            rgba[o] = rgba[o + 1] = rgba[o + 2] = px[0]; rgba[o + 3] = 255
        elif ctype == 4:
            rgba[o] = rgba[o + 1] = rgba[o + 2] = px[0]; rgba[o + 3] = px[1]
        else:  # palette
            idx = px[0]
            r, g, b = plte[idx] if idx < len(plte) else (0, 0, 0)
            rgba[o] = r; rgba[o + 1] = g; rgba[o + 2] = b
            rgba[o + 3] = trns_alpha.get(idx, 255)
    return width, height, bytes(rgba)


def decode_png_file(path):
    return decode_png(pathlib.Path(path).read_bytes())


def compare_png(path_a, path_b, pixel_tolerance=8):
    """Per-pixel comparison with a per-channel tolerance.

    Returns dict with differing_share (pixels where any channel differs by
    more than the tolerance), mean_abs_diff over RGB, and sizes. A size
    mismatch is a total difference (share 1.0), never a pass.
    """
    wa, ha, pa = decode_png_file(path_a)
    wb, hb, pb = decode_png_file(path_b)
    if (wa, ha) != (wb, hb):
        return {"same_size": False, "size_a": [wa, ha], "size_b": [wb, hb],
                "differing_share": 1.0, "mean_abs_diff": 255.0, "max_abs_diff": 255,
                "pixel_tolerance": pixel_tolerance}
    differing = 0
    total = 0
    maxd = 0
    n = wa * ha
    for i in range(0, n * 4, 4):
        dmax = 0
        for c in range(3):
            d = abs(pa[i + c] - pb[i + c])
            total += d
            if d > dmax:
                dmax = d
        if dmax > pixel_tolerance:
            differing += 1
        if dmax > maxd:
            maxd = dmax
    return {"same_size": True, "size": [wa, ha], "differing_share": differing / n if n else 0.0,
            "mean_abs_diff": total / (3 * n) if n else 0.0, "max_abs_diff": maxd,
            "pixel_tolerance": pixel_tolerance, "differing_pixels": differing, "total_pixels": n}


def png_stats(path):
    """Deterministic visual proxies: ink coverage and colour variety.

    Ink = pixels far from white (any channel < 240). Sampled colours are
    counted on every 16th pixel to keep this cheap on large exports.
    """
    w, h, px = decode_png_file(path)
    n = w * h
    ink = 0
    colours = collections.Counter()
    step = 16
    for i in range(n):
        o = i * 4
        if px[o] < 240 or px[o + 1] < 240 or px[o + 2] < 240:
            ink += 1
        if i % step == 0:
            colours[(px[o] // 16, px[o + 1] // 16, px[o + 2] // 16)] += 1
    return {"width": w, "height": h, "ink_coverage": ink / n if n else 0.0,
            "blank": (ink / n if n else 0.0) < 0.001,
            "sampled_distinct_colours": len(colours)}


def is_png(path):
    try:
        return pathlib.Path(path).read_bytes()[:8] == b"\x89PNG\r\n\x1a\n"
    except OSError:
        return False
