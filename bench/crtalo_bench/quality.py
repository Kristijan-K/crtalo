"""Selected-model quality runs: opt-in only.

Nothing in this module runs by default. `plan` writes scorecard skeletons
(status "planned") and spends nothing. `run` requires an explicit
--confirm-spend flag plus a *transport*: a user-supplied command that runs
the chosen model against the harness's isolated service and reports a
transcript. The harness never picks a model, never calls one itself, and
never invents token counts: tokens come from the transcript's usage block
or stay null.

Transport contract (see docs/features/bench.md):
  stdin : one JSON object {prompt_id, category, prompt, mode, size, expect,
          service: {url, port, token_file}, folder}
  stdout or <cwd>/transcript.json: one JSON object
          {model, drawing_id, usage: {input_tokens, output_tokens} | null,
           tool_calls: [{tool, ok, warnings?}], exports?: [{format, path}],
           seconds?, notes?}
The transport's cwd is a fresh per-prompt run directory inside the out
root. It must drive the drawing through the service it was given (MCP at
service.url with the bearer token in token_file) and finish + export as
the prompt expects; the harness then re-reads the document, re-checks the
export, and scores completeness deterministically.
"""
import json
import pathlib
import subprocess
import time

from . import SCHEMA, scorecard
from .service import corrections as count_corrections


def load_prompts(path):
    data = json.loads(pathlib.Path(path).read_text())
    prompts = data.get("prompts") if isinstance(data, dict) else data
    if not isinstance(prompts, list):
        raise ValueError("prompts file must contain a list under 'prompts'")
    return prompts


def validate_prompts(prompts):
    problems = []
    seen = set()
    for p in prompts:
        pid = p.get("id")
        if not pid:
            problems.append("prompt without id")
            continue
        if pid in seen:
            problems.append(f"duplicate prompt id {pid}")
        seen.add(pid)
        for field in ("category", "prompt"):
            if not p.get(field):
                problems.append(f"{pid}: missing {field}")
        if not isinstance(p.get("expect"), dict):
            problems.append(f"{pid}: expect must be an object")
        rubric = p.get("rubric") or []
        if not rubric:
            problems.append(f"{pid}: rubric is empty")
        rids = [c.get("id") for c in rubric]
        if len(set(rids)) != len(rids):
            problems.append(f"{pid}: duplicate rubric criterion ids")
    return problems


def plan_scorecard(prompts, model_label=None):
    entries = []
    for p in prompts:
        entries.append({
            "prompt_id": p.get("id"), "category": p.get("category"), "status": "planned",
            "model": model_label,
            "completeness": None, "visual": {"human_rubric": scorecard.rubric_template(p)},
            "warnings": [], "warning_count": 0, "tools": None, "tool_counts": {},
            "scripts": 0, "looks": None, "seconds": None,
            "tokens": None, "tokens_available": False,
            "export": {}, "corrections": None, "failed_calls": None,
            "note": "planned only; no model was called. Run 'quality run --confirm-spend --transport <cmd>' to execute.",
        })
    return {"kind": "scorecard", "schema": SCHEMA, "model": model_label,
            "generated_by": "bench/run.py quality plan", "entries": entries}


def _parse_transcript(proc_stdout, cwd):
    written = pathlib.Path(cwd) / "transcript.json"
    if written.exists():
        return json.loads(written.read_text())
    text = (proc_stdout or "").strip()
    # Last JSON-looking line/block wins (drivers may log first).
    try:
        return json.loads(text)
    except json.JSONDecodeError:
        pass
    for chunk in reversed([c.strip() for c in text.splitlines() if c.strip().startswith("{")]):
        try:
            return json.loads(chunk)
        except json.JSONDecodeError:
            continue
    raise ValueError("transport produced no transcript JSON on stdout and no transcript.json")


def run_transport(service, prompt, transport_cmd, run_dir, timeout=1800):
    run_dir = pathlib.Path(run_dir)
    run_dir.mkdir(parents=True, exist_ok=True)
    folder = run_dir / "project"
    folder.mkdir(parents=True, exist_ok=True)
    payload = {
        "prompt_id": prompt.get("id"), "category": prompt.get("category"),
        "prompt": prompt.get("prompt"), "mode": prompt.get("mode", "diagram"),
        "size": prompt.get("size"), "expect": prompt.get("expect") or {},
        "assets": prompt.get("assets") or {},
        "service": {"url": service.url, "port": service.port, "token_file": str(service.token_file)},
        "folder": str(folder),
    }
    (run_dir / "payload.json").write_text(json.dumps(payload, indent=2) + "\n")
    started = time.time()
    proc = subprocess.run(transport_cmd, shell=True, input=json.dumps(payload),
                          capture_output=True, text=True, cwd=str(run_dir), timeout=timeout)
    seconds = round(time.time() - started, 3)
    (run_dir / "transport-stdout.txt").write_text(proc.stdout or "")
    (run_dir / "transport-stderr.txt").write_text(proc.stderr or "")
    if proc.returncode != 0:
        raise RuntimeError(f"transport exited {proc.returncode}: {(proc.stderr or '')[-500:]}")
    transcript = _parse_transcript(proc.stdout, run_dir)
    transcript.setdefault("seconds", seconds)
    return transcript, run_dir


def score_transcript(service, prompt, transcript, run_dir):
    """Score one finished transport transcript against its prompt."""
    tool_calls = transcript.get("tool_calls") or []
    sequence = [c.get("tool") for c in tool_calls if isinstance(c, dict)]
    tool_counts = {}
    failed = 0
    warnings = []
    for c in tool_calls:
        if not isinstance(c, dict):
            continue
        tool_counts[c.get("tool")] = tool_counts.get(c.get("tool"), 0) + 1
        if c.get("ok") is False:
            failed += 1
        for w in c.get("warnings") or []:
            warnings.append(w if isinstance(w, str) else json.dumps(w, sort_keys=True))
    drawing_id = transcript.get("drawing_id")
    document = None
    document_path = transcript.get("document_path")
    if document_path and pathlib.Path(document_path).exists():
        document = json.loads(pathlib.Path(document_path).read_text())
    elif drawing_id:
        state, _raw, is_error, _s, _h, _b = service.tool("get_state", {"id": drawing_id})
        if not is_error and isinstance(state, dict):
            document_path = state.get("document_path")
            # canvas_open documents live under the service data dir; the
            # summary state may not carry the path, so fall back to a
            # full read's elements.
            full, _r, ferr, _s, _h, _b = service.tool(
                "get_state", {"id": drawing_id, "detail": "full"})
            if not ferr and isinstance(full, dict):
                elems = full.get("full_elements") or []
                document = {"elements": elems}
    exports_meta = {}
    png_path = None
    for exp in transcript.get("exports") or []:
        if isinstance(exp, dict) and exp.get("path"):
            p = pathlib.Path(exp["path"])
            exists = p.exists()
            exports_meta[exp.get("format")] = {"path": str(p), "exists": exists,
                                                "size": p.stat().st_size if exists else 0}
            if exp.get("format") == "png" and exists:
                png_path = p
    if png_path is None and drawing_id and document is not None:
        # The harness exports PNG itself for scoring; recorded as such.
        exported, _raw, is_error, _s, _h, _b = service.tool(
            "export", {"id": drawing_id, "format": "png", "crop": "page", "theme": "light"})
        if not is_error and isinstance(exported, dict):
            exp = exported.get("export") or {}
            # export jobs may still be running; the runner's poll is the
            # caller's job in sequence mode, here poll wait once.
            if exported.get("status") == "running":
                waited, _r, _e, _s, _h, _b = service.tool("wait", {"id": drawing_id, "seconds": 30})
                if isinstance(waited, dict):
                    exp = waited.get("export") or exp
            if exp.get("path") and pathlib.Path(exp["path"]).exists():
                png_path = pathlib.Path(exp["path"])
                exports_meta["png"] = {"path": str(png_path), "exists": True,
                                       "size": png_path.stat().st_size, "by": "harness"}
    meta = {
        "tool_counts": tool_counts, "tools": sum(tool_counts.values()),
        "looks": tool_counts.get("look", 0),
        "script_looks": 0, "scripts": tool_counts.get("script", 0),
        "warnings": warnings, "warning_count": len(warnings),
        "failed_calls": failed, "seconds": transcript.get("seconds"),
        "corrections": count_corrections(sequence),
        "exports": [{"format": f, "exists": v["exists"], "path": v["path"]} for f, v in exports_meta.items()],
        "export": exports_meta,
        "export_ok": bool(exports_meta.get("png", {}).get("exists")) if (prompt.get("expect") or {}).get("export") == "png" else None,
    }
    result = scorecard.completeness(prompt.get("expect"), document, meta, sequence)
    visual = scorecard.visual_for_png(png_path) if png_path else {}
    visual["human_rubric"] = scorecard.rubric_template(prompt)
    entry = scorecard.build_entry(prompt, "scored" if document else "unscored-no-document",
                                  meta, document, result, visual,
                                  tokens=transcript.get("usage"),
                                  model=transcript.get("model"),
                                  transcript_summary={"tool_sequence": sequence})
    entry["drawing_id"] = drawing_id
    entry["document_path"] = document_path
    if transcript.get("notes"):
        entry["notes"] = transcript["notes"]
    return entry


def scorecard_from_entries(entries, model_label=None):
    return {"kind": "scorecard", "schema": SCHEMA, "model": model_label,
            "generated_by": "bench/run.py quality run", "entries": entries}
