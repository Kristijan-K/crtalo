"""Opt-in raster replay regression: python3 tests/replay_frames.py /path/to/opendraw.

Needs the headless GPU renderer and ffmpeg. Uses isolated XDG directories and tests the actual
pixels with and without the cursor; the unit tests additionally check exact world-space nib poses.
"""
import json
import os
import pathlib
import struct
import subprocess
import sys
import tempfile


def pixels(path):
    data = path.read_bytes()
    width, height = struct.unpack(">II", data[16:24])
    raw = subprocess.check_output(["ffmpeg", "-v", "error", "-i", str(path),
                                   "-frames:v", "1", "-pix_fmt", "rgb24", "-f", "rawvideo", "-"])
    assert len(raw) == width * height * 3
    return width, height, raw


def main():
    binary = pathlib.Path(sys.argv[1] if len(sys.argv) > 1 else "./target/debug/opendraw").resolve()
    parent = "/tmp/opencode" if pathlib.Path("/tmp/opencode").is_dir() else None
    with tempfile.TemporaryDirectory(prefix="opendraw-replay-", dir=parent) as tmp:
        root = pathlib.Path(tmp)
        env = os.environ.copy()
        for name in ("HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_STATE_HOME", "XDG_CACHE_HOME"):
            env[name] = str(root / name.lower())
        env.pop("DISPLAY", None)
        env.pop("WAYLAND_DISPLAY", None)
        for name in ("HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_STATE_HOME", "XDG_CACHE_HOME"):
            pathlib.Path(env[name]).mkdir()

        def render(doc, crop, scale, seconds, tip, tag):
            target = root / (tag + ".png")
            args = [str(binary), "--headless-document", str(doc), "--canvas-only", "--plain",
                    "--theme", "light", "--paper", "#ffffff", "--size", "480x320",
                    "--scale", str(scale), "--replay", "--replay-duration", "6",
                    "--until", str(seconds), "--snap", str(target), "--frames", "1"] + crop
            if tip:
                args.append("--replay-tip")
            subprocess.run(args, env=env, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE,
                           check=True, timeout=60)
            return pixels(target)

        base = {"x": 110, "y": 90, "w": 220, "h": 130,
                "style": {"stroke": "#e01010", "fill": "transparent", "stroke_width": 4}}
        cases = []
        for kind in ("ellipse", "rect", "diamond", "arrow", "freehand"):
            item = dict(base, id=kind, kind=kind)
            if kind in ("arrow", "freehand"):
                item["points"] = [[0, 0], [100, 110], [220, 20]]
            if kind in ("ellipse", "rect", "diamond", "freehand"):
                item["hand"] = "sketch"
            cases.append(item)
        cases += [dict(base, id="letter", kind="freehand", brush="ink", hand="sketch",
                       d="M0 110 C20 0 90 0 120 110 M22 65 L95 65"),
                  dict(base, id="fill", kind="freehand", hand="sketch", closed=True,
                       points=[[0, 0], [220, 0], [220, 130], [0, 130]],
                       style={"stroke": "transparent", "fill": "#e01010", "fill_style": "marker"})]

        for item in cases:
            path = root / "scene.json"
            path.write_text(json.dumps({"version": 2, "meta": {"title": "test"},
                                        "viewport": {"pan_x": 0, "pan_y": 0, "zoom": 1},
                                        "elements": [item]}))
            for name, crop, scale in (("fit", ["--fit"], 1),
                                      ("crop-scale2", ["--view", "0,0,500,350"], 2)):
                # Choose a pen-down frame: every added red pixel is new ink since the preceding
                # frame. Some shapes have several strokes and therefore have pen-up gaps.
                checked = False
                for t in (2.0, 2.6, 3.2, 3.8, 4.4):
                    w, h, before = render(path, crop, scale, t - 0.10, False, "before")
                    _, _, now = render(path, crop, scale, t, False, "now")
                    red = lambda rgb, i: rgb[i] > 160 and rgb[i] - rgb[i + 1] > 35 and rgb[i] - rgb[i + 2] > 35
                    fresh = [(k % w, k // w) for k in range(w * h)
                             if red(now, 3 * k) and not red(before, 3 * k)]
                    if len(fresh) < 15:
                        continue
                    _, _, with_tip = render(path, crop, scale, t, True, "tip")
                    changed = set()
                    for k in range(w * h):
                        i = 3 * k
                        if sum(abs(with_tip[i + c] - now[i + c]) for c in range(3)) > 60:
                            changed.add((k % w, k // w))
                    radius = 8 * scale
                    near = any((x + dx, y + dy) in changed for x, y in fresh
                               for dx in range(-radius, radius + 1)
                               for dy in range(-radius, radius + 1))
                    assert near, f"{item['id']} {name} t={t}: cursor missed growing ink"
                    checked = True
                    break
                assert checked, f"{item['id']} {name}: no pen-down frame found"
                print("PASS", item["id"], name, flush=True)


if __name__ == "__main__":
    main()
