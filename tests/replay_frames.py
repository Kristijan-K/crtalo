"""Opt-in raster replay regression: python3 tests/replay_frames.py /path/to/opendraw.

Needs the headless GPU renderer and ffmpeg. Uses isolated XDG directories and tests the actual
pixels with and without the cursor; the unit tests additionally check exact world-space nib poses.
"""
import hashlib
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

        redacted_picture(binary, env, root)
        picture_replay_video(binary, env, root)


MARKER = (18, 200, 40)
PICTURE_SIZE = (480, 320)


def is_marker(r, g, b):
    return abs(r - MARKER[0]) < 40 and abs(g - MARKER[1]) < 40 and abs(b - MARKER[2]) < 40


def video_frames(path, width, height):
    raw = subprocess.check_output(["ffmpeg", "-v", "error", "-i", str(path), "-f", "rawvideo",
                                   "-pix_fmt", "rgb24", "-"])
    size = width * height * 3
    assert raw and len(raw) % size == 0, f"{path}: not {width}x{height} frames"
    return [raw[i:i + size] for i in range(0, len(raw), size)]


def redacted_picture(binary, env, root):
    """A replay video of a marker-green picture redacted on its left half: no frame may show the
    marker colour in the redacted half, and the final frame must show the picture's right half."""
    folder = root / "picture.assets"
    folder.mkdir()
    # An asset is named by its content's SHA-256, as the app names the files it stores.
    subprocess.run(["ffmpeg", "-v", "error", "-f", "lavfi", "-i", "color=c=0x12c828:s=200x100",
                    "-frames:v", "1", str(folder / "picture.png")], check=True, timeout=60)
    name = "sha256-" + hashlib.sha256((folder / "picture.png").read_bytes()).hexdigest() + ".png"
    (folder / "picture.png").rename(folder / name)
    document = {"version": 2, "meta": {"title": "redaction"},
                "viewport": {"pan_x": 0, "pan_y": 0, "zoom": 1},
                "elements": [{"id": "picture", "kind": "image", "x": 100, "y": 100, "w": 400,
                              "h": 200, "style": {"stroke": "transparent", "fill": "transparent"},
                              "image": {"asset": name, "natural": [200, 100],
                                        "redact": [[0.0, 0.0, 0.5, 1.0]]}}]}
    scene = root / "picture.json"
    scene.write_text(json.dumps(document))
    video = root / "redacted.mp4"
    subprocess.run([str(binary), "--headless-document", str(scene), "--canvas-only", "--plain",
                    "--theme", "light", "--paper", "#ffffff", "--fit", "--size", "480x320",
                    "--scale", "1", "--replay", "--replay-duration", "2", "--fps", "10",
                    "--frames", "20", "--video", str(video)], env=env, stdout=subprocess.DEVNULL,
                   stderr=subprocess.PIPE, check=True, timeout=120)
    width, height = PICTURE_SIZE
    frames = video_frames(video, width, height)
    middle = None
    for index, raw in enumerate(frames):
        black, green = [], []
        for y in range(height):
            for x in range(width):
                i = 3 * (y * width + x)
                r, g, b = raw[i], raw[i + 1], raw[i + 2]
                if r < 40 and g < 40 and b < 40:
                    black.append(x)
                elif is_marker(r, g, b):
                    green.append(x)
        if not black and not green:
            continue
        left, right = min(black + green), max(black + green)
        middle = (left + right) / 2
        leaked = [x for x in green if x < middle - 4]
        assert not leaked, f"frame {index}: the marker shows in the redacted half at x={leaked[0]}"
    assert middle is not None, "no frame shows the picture"
    assert any(x > middle + 4 for x in green), "the last frame does not show the unredacted half"
    print("PASS redacted picture in the replay video", flush=True)


def picture_replay_video(binary, env, root):
    """A picture drawn before an annotation is in the replay from its first frame, and it is not
    hidden while the annotation draws over it. A picture drawn after an annotation appears once
    the annotation is drawn. A redacted picture never shows its marker colour in the redacted half."""
    folder = root / "picture-first.assets"
    folder.mkdir()
    subprocess.run(["ffmpeg", "-v", "error", "-f", "lavfi", "-i", "color=c=0x12c828:s=200x100",
                    "-frames:v", "1", str(folder / "picture.png")], check=True, timeout=60)
    name = "sha256-" + hashlib.sha256((folder / "picture.png").read_bytes()).hexdigest() + ".png"
    (folder / "picture.png").rename(folder / name)
    line = {"id": "line", "kind": "freehand", "hand": "sketch", "x": 100, "y": 100, "w": 400,
            "h": 200, "points": [[0, 100], [200, 0], [400, 100]],
            "style": {"stroke": "#e01010", "fill": "transparent", "stroke_width": 6}}

    def picture(redact=None):
        item = {"id": "picture", "kind": "image", "x": 100, "y": 100, "w": 400, "h": 200,
                "style": {"stroke": "transparent", "fill": "transparent"},
                "image": {"asset": name, "natural": [200, 100]}}
        if redact:
            item["image"]["redact"] = redact
        return item

    def render(tag, elements):
        # The asset folder is named after the document, as the app names it.
        scene = root / (tag + ".json")
        scene.write_text(json.dumps({"version": 2, "meta": {"title": tag},
                                     "viewport": {"pan_x": 0, "pan_y": 0, "zoom": 1},
                                     "elements": elements}))
        assets = root / (tag + ".assets")
        assets.mkdir(exist_ok=True)
        (assets / name).write_bytes((folder / name).read_bytes())
        video = root / (tag + ".mp4")
        subprocess.run([str(binary), "--headless-document", str(scene), "--canvas-only", "--plain",
                        "--theme", "light", "--paper", "#ffffff", "--fit", "--size", "480x320",
                        "--scale", "1", "--replay", "--replay-duration", "6", "--fps", "10",
                        "--frames", "60", "--video", str(video)], env=env, stdout=subprocess.DEVNULL,
                       stderr=subprocess.PIPE, check=True, timeout=300)
        return video_frames(video, 480, 320)

    def green_columns(raw, width=480):
        return [k % width for k in range(len(raw) // 3) if is_marker(raw[3 * k], raw[3 * k + 1], raw[3 * k + 2])]

    first = render("picture-first", [picture(), line])
    for seconds in (0.5, 3.0, 5.9):
        assert green_columns(first[int(seconds * 10)]), f"no picture at {seconds}s"

    last = render("picture-last", [line, picture()])
    assert not green_columns(last[0]), "the picture shows before the line it follows"
    assert any(green_columns(frame) for frame in last), "the picture never shows"

    redacted = render("picture-redacted", [picture([[0.0, 0.0, 0.5, 1.0]]), line])
    shown = False
    for index, raw in enumerate(redacted):
        black = [k % 480 for k in range(len(raw) // 3)
                 if raw[3 * k] < 40 and raw[3 * k + 1] < 40 and raw[3 * k + 2] < 40]
        green = green_columns(raw)
        if not black and not green:
            continue
        middle = (min(black + green) + max(black + green)) / 2
        leaked = [x for x in green if x < middle - 4]
        assert not leaked, f"frame {index}: the marker shows in the redacted half at x={leaked[0]}"
        shown = shown or bool(green)
    assert shown, "the redacted picture never shows its right half"
    print("PASS picture and annotation in the replay video", flush=True)


if __name__ == "__main__":
    main()
