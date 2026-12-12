"""Workload/performance baselines: N shapes + N-1 connectors per size.

Each size N (100/500/1000/5000) builds N rect shapes joined by N-1 bound
arrows, so the saved drawing holds 2N-1 elements (reported as
``elements_seen``). Each size is built for real through the MCP `shapes`
tool (batches), then
measured three ways: build time (shapes calls), read time (get_state
summary) and render time (the installed binary's headless PNG export of
the saved document, at a fixed 1200x800 output so render cost tracks
elements, not canvas size). Nothing here calls a model.
"""
import json
import math
import pathlib
import platform
import statistics
import subprocess
import time

from . import SCHEMA

SIZES = (100, 500, 1000, 5000)
BATCH = 200


WORKLOAD_LABEL = "N shapes + N-1 connectors (2N-1 elements seen)"


def binary_label(binary):
    """Label for a perf result: the binary base name only, never a path.

    Baselines are committed, so an absolute path would leak the generating
    machine's home directory into the repo.
    """
    return pathlib.Path(str(binary)).name or str(binary)


def workload(n):
    """Deterministic grid layout: N shapes + N-1 connectors.

    Returns (canvas_size, shapes, arrows) with len(shapes) == n and
    len(arrows) == n - 1."""
    cols = max(1, min(50, math.ceil(math.sqrt(n * 1.5))))
    pitch_x, pitch_y = 150, 110
    width = cols * pitch_x + 80
    rows = math.ceil(n / cols)
    height = rows * pitch_y + 80
    shapes = []
    for i in range(n):
        r, c = divmod(i, cols)
        shapes.append({"id": f"n{i}", "kind": "rect",
                       "at": [40 + c * pitch_x, 40 + r * pitch_y],
                       "box": [110, 70], "label": f"N{i}"})
    arrows = [{"id": f"e{i}", "from": f"n{i}", "to": f"n{i + 1}"} for i in range(n - 1)]
    return [width, height], shapes, arrows


def binary_version(binary):
    try:
        out = subprocess.run([binary, "--version"], capture_output=True, text=True, timeout=30)
        return (out.stdout or out.stderr).strip()
    except Exception as exc:
        return f"unavailable: {exc}"


def _timed(fn):
    start = time.time()
    result = fn()
    return result, (time.time() - start) * 1000.0


def _summarise(samples_ms):
    return {"median": round(statistics.median(samples_ms), 2),
            "min": round(min(samples_ms), 2), "samples": [round(s, 2) for s in samples_ms]}


def run_size(service, binary, scratch, n, repeats=1):
    """Build + measure one size `repeats` times on a running service."""
    canvas, shapes, arrows = workload(n)
    scratch = pathlib.Path(scratch)
    scratch.mkdir(parents=True, exist_ok=True)
    build_samples, read_samples, export_samples = [], [], []
    document_bytes = 0
    elements_seen = 0
    exports_ok = True
    for rep in range(max(1, repeats)):
        folder = scratch / f"n{n}-r{rep}"
        folder.mkdir(parents=True, exist_ok=True)
        opened, _raw, is_error, _s, _h, _b = service.tool(
            "canvas_open", {"title": f"Perf {n}", "mode": "diagram", "folder": str(folder),
                            "size": canvas})
        if is_error or not isinstance(opened, dict) or not opened.get("id"):
            raise RuntimeError(f"canvas_open failed for {n} elements: {opened}")
        drawing = opened["id"]
        revision = opened.get("revision", 0)

        def build():
            nonlocal revision
            for i in range(0, len(shapes), BATCH):
                res, _r, err, _s, _h, _b = service.tool(
                    "shapes", {"id": drawing, "revision": revision, "shapes": shapes[i:i + BATCH]})
                if err:
                    raise RuntimeError(f"shapes batch failed: {res}")
                revision = res.get("revision", revision)
            for i in range(0, len(arrows), BATCH):
                res, _r, err, _s, _h, _b = service.tool(
                    "shapes", {"id": drawing, "revision": revision, "arrows": arrows[i:i + BATCH]})
                if err:
                    raise RuntimeError(f"arrows batch failed: {res}")
                revision = res.get("revision", revision)

        _res, build_ms = _timed(build)
        build_samples.append(build_ms)

        def read_state():
            res, _r, err, _s, _h, _b = service.tool("get_state", {"id": drawing})
            if err:
                raise RuntimeError(f"get_state failed: {res}")
            return res

        state, read_ms = _timed(read_state)
        read_samples.append(read_ms)
        elements_seen = ((state.get("canvas") or {}).get("total")) or 0
        document_path = opened.get("document_path")
        if document_path:
            document_bytes = pathlib.Path(document_path).stat().st_size
            out_png = scratch / f"n{n}-r{rep}.png"
            cmd = [binary, "--headless-document", document_path, "--export", str(out_png),
                   "--theme", "light", "--canvas-only", "--plain",
                   "--size", "1200x800", "--fit", "20"]
            start = time.time()
            proc = subprocess.run(cmd, capture_output=True, text=True, timeout=600,
                                  env=service.env)
            export_samples.append((time.time() - start) * 1000.0)
            if proc.returncode != 0 or not out_png.exists():
                exports_ok = False
    return {
        "elements": n,
        "elements_seen": elements_seen,
        "canvas": canvas,
        "repeats": max(1, repeats),
        "build_ms": _summarise(build_samples),
        "get_state_ms": _summarise(read_samples),
        "export_ms": _summarise(export_samples) if export_samples else None,
        "export_ok": exports_ok,
        "document_bytes": document_bytes,
    }


def run_perf(service, binary, scratch, sizes=SIZES, repeats=1):
    results = {}
    for n in sizes:
        results[str(n)] = run_size(service, binary, scratch, n, repeats=repeats)
    return {
        "kind": "perf",
        "schema": SCHEMA,
        "machine": platform.platform(),
        "binary": binary_label(binary),
        "workload": WORKLOAD_LABEL,
        "binary_version": binary_version(binary),
        "note": "Workload is N shapes + N-1 connectors (2N-1 elements seen) for each N. Timings are machine-specific; compare warns when machines differ. export_ms includes headless-process startup, so use --repeat 3+ for export-sensitive comparisons.",
        "results": results,
    }


def write_json(path, data):
    path = pathlib.Path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(data, indent=2) + "\n")
    return path
