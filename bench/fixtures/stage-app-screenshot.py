"""Stage bench/fixtures/app-screenshot.png: a real Crtalo app window, offscreen.

This is the fixture the screenshot-pins-callouts example annotates. It is
made from our own app on a scratch drawing in a throwaway folder: no user
files, accounts or windows are involved. An isolated bench service draws
a small "Orders pipeline" diagram, the service stops (so no editing
banner appears in the shot), and the app binary renders its window
offscreen with --snap at --scale 1.

Usage (from the repo root):

    python3 bench/fixtures/stage-app-screenshot.py [--binary ./target/debug/crtalo]

--binary defaults to ./target/debug/crtalo when it exists, else the
crtalo on PATH. --out/--size/--scratch override the fixture path, window
size (WxH points) and scratch root. The picture is 1120x700 by default;
the example's pin/callout fractions are measured from this exact file,
so regenerate the example positions (grid look) if the size changes.
"""
import argparse
import json
import pathlib
import shutil
import subprocess
import sys
import tempfile

HERE = pathlib.Path(__file__).resolve().parent
BENCH_DIR = HERE.parent
sys.path.insert(0, str(BENCH_DIR))

from crtalo_bench import images  # noqa: E402
from crtalo_bench.service import Service, make_context, run_sequence  # noqa: E402

# The staged diagram sits low in the page so the floating toolbar (top
# centre) and the file pill (top left) never cover it in the shot.
CALLS = [
    {"note": "scratch drawing, isolated folder", "tool": "canvas_open",
     "arguments": {"folder": "$folder", "title": "Orders pipeline", "mode": "diagram",
                   "brief": "staged scratch orders pipeline for a screenshot fixture",
                   "size": [1000, 620], "theme": "light"}},
    {"note": "the staged orders pipeline", "tool": "shapes",
     "arguments": {"id": "$drawing", "revision": "$revision", "shapes": [
         {"id": "stage_title", "kind": "text", "at": [70, 120], "box": [520, 44],
          "label": "Orders pipeline", "font_size": 30},
         {"id": "web", "kind": "rect", "at": [70, 210], "box": [220, 84],
          "label": "Web client", "color": "#e8833a", "fill": "#fff4e6"},
         {"id": "api", "kind": "rect", "at": [400, 210], "box": [220, 84],
          "label": "API service", "color": "#1971c2", "fill": "#e7f5ff"},
         {"id": "db", "kind": "database", "at": [400, 400], "box": [220, 84],
          "label": "Orders DB", "color": "#2f9e44", "fill": "#ebfbee"}],
      "arrows": [
         {"id": "r1", "from": "web", "to": "api", "label": "HTTPS"},
         {"id": "r2", "from": "api", "to": "db", "label": "SQL"}]}},
    {"note": "save the staged drawing", "tool": "finish",
     "arguments": {"id": "$drawing", "revision": "$revision",
                   "summary": "Staged scratch diagram for an app screenshot fixture"}},
]


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--binary", default=None,
                        help="crtalo binary (default: ./target/debug/crtalo if present, else PATH)")
    parser.add_argument("--out", default=str(HERE / "app-screenshot.png"))
    parser.add_argument("--size", default="1120x700", help="window size WxH in points")
    parser.add_argument("--scratch", default=None, help="scratch root (default: a temp dir)")
    args = parser.parse_args()

    binary = args.binary
    if not binary:
        local = BENCH_DIR.parent / "target" / "debug" / "crtalo"
        binary = str(local) if local.exists() else shutil.which("crtalo")
    if not binary or not pathlib.Path(binary).exists():
        parser.error(f"crtalo binary not found: {binary!r} (build it or pass --binary)")
    binary = str(pathlib.Path(binary).resolve())  # the snap runs in the scratch dir

    scratch = pathlib.Path(args.scratch) if args.scratch else pathlib.Path(
        tempfile.mkdtemp(prefix="crtalo-screenshot-stage-"))
    scratch.mkdir(parents=True, exist_ok=True)
    project = scratch / "project"
    ctx = make_context(project)
    with Service(binary, scratch / "service", script=False) as service:
        record = run_sequence(service, CALLS, ctx)
    failures = [c for c in record["calls"] if not c["ok"]]
    if failures:
        for c in failures:
            print(f"stage call {c['index']} ({c['tool']}) failed: {c['error']}", file=sys.stderr)
        return 1
    drawing = record.get("document_path")
    if not drawing or not pathlib.Path(drawing).exists():
        print(f"staged drawing not found (document_path={drawing!r})", file=sys.stderr)
        return 1

    out = pathlib.Path(args.out)
    out.parent.mkdir(parents=True, exist_ok=True)
    # The service has stopped, so the shot carries no editing banner. --snap
    # renders the window offscreen; --scale 1 keeps the fixture small.
    cmd = [binary, "--file", drawing, "--snap", str(out),
           "--size", args.size, "--scale", "1", "--theme", "light"]
    print("+", " ".join(cmd))
    done = subprocess.run(cmd, cwd=str(scratch), capture_output=True, text=True, timeout=180)
    if done.returncode != 0 or not out.exists() or not images.is_png(out):
        print(done.stdout[-2000:], done.stderr[-2000:], file=sys.stderr)
        print("offscreen snap failed (no PNG written)", file=sys.stderr)
        return 1
    width, height, _px = images.decode_png_file(out)
    print(f"wrote {out} ({width}x{height}, {out.stat().st_size} bytes) from {drawing}")
    print(f"scratch kept at {scratch}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
