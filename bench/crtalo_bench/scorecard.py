"""Scorecards: deterministic completeness, visual proxies, human rubric,
and regression comparison between two scorecards or two perf baselines.

A scorecard is JSON with "kind": "scorecard", "schema": "crtalo-bench/1".
Each run entry carries: completeness (requested features present), visual
(deterministic proxies + optional human rubric), warnings, tool/script/look
counts, seconds, tokens (null when unavailable — never invented), export
result and corrections. See docs/features/bench.md for the schema.
"""
import collections

from . import images
from .service import corrections as count_corrections

# Completeness weights (fixed so scores are comparable across runs).
W_LABELS = 0.50
W_KINDS = 0.30
W_PROCESS = 0.20

REGRESSION = "regression"
IMPROVEMENT = "improvement"


def document_labels(document):
    return [str(e.get("label") or "") for e in (document or {}).get("elements") or []]


def document_kinds(document):
    counts = collections.Counter()
    for e in (document or {}).get("elements") or []:
        counts[str(e.get("kind") or "")] += 1
    return dict(counts)


def document_groups(document):
    groups = {e.get("group") for e in (document or {}).get("elements") or [] if e.get("group")}
    return sorted(groups)


def completeness(expect, document, meta, tool_sequence=None):
    """Deterministic 'did the drawing contain what was asked for' score.

    expect.labels: case-insensitive substrings that must appear in some
      element label (fraction found).
    expect.kinds_min: {kind: minimum count} (fraction satisfied).
    expect.element_min / expect.groups_min: thresholds (binary, folded
      into the kinds part).
    expect.tools_min / expect.looks_min / expect.export: process part,
      from the runner meta (tool counts, looks, verified exports).
    """
    expect = expect or {}
    meta = meta or {}
    labels = expect.get("labels") or []
    haystack = [l.lower() for l in document_labels(document)]
    found = [want for want in labels if any(want.lower() in h for h in haystack)]
    missing = [want for want in labels if want not in found]
    label_score = (len(found) / len(labels)) if labels else 1.0

    kinds = document_kinds(document)
    kinds_min = expect.get("kinds_min") or {}
    kind_checks = []
    for kind, minimum in kinds_min.items():
        kind_checks.append({"kind": kind, "minimum": minimum, "actual": kinds.get(kind, 0),
                            "ok": kinds.get(kind, 0) >= minimum})
    if expect.get("element_min") is not None:
        total = sum(kinds.values())
        kind_checks.append({"kind": "__total__", "minimum": expect["element_min"],
                            "actual": total, "ok": total >= expect["element_min"]})
    if expect.get("groups_min") is not None:
        ngroups = len(document_groups(document))
        kind_checks.append({"kind": "__groups__", "minimum": expect["groups_min"],
                            "actual": ngroups, "ok": ngroups >= expect["groups_min"]})
    kind_score = (sum(1 for c in kind_checks if c["ok"]) / len(kind_checks)) if kind_checks else 1.0

    process_checks = []
    counts = meta.get("tool_counts") or {}
    for tool, minimum in (expect.get("tools_min") or {}).items():
        process_checks.append({"check": f"tool:{tool}", "minimum": minimum,
                               "actual": counts.get(tool, 0), "ok": counts.get(tool, 0) >= minimum})
    if expect.get("looks_min") is not None:
        looks = (meta.get("looks") or 0) + (meta.get("script_looks") or 0)
        process_checks.append({"check": "looks", "minimum": expect["looks_min"],
                               "actual": looks, "ok": looks >= expect["looks_min"]})
    if expect.get("export"):
        ok = any(e.get("format") == expect["export"] and e.get("exists") for e in (meta.get("exports") or []))
        # meta.exports is filled by callers that have export records; also
        # accept a plain boolean.
        if isinstance(meta.get("export_ok"), bool):
            ok = meta["export_ok"]
        process_checks.append({"check": f"export:{expect['export']}", "minimum": 1,
                               "actual": 1 if ok else 0, "ok": bool(ok)})
    process_score = (sum(1 for c in process_checks if c["ok"]) / len(process_checks)) if process_checks else 1.0

    parts = {
        "labels": {"weight": W_LABELS, "score": round(label_score, 4), "found": found, "missing": missing},
        "kinds": {"weight": W_KINDS, "score": round(kind_score, 4), "checks": kind_checks},
        "process": {"weight": W_PROCESS, "score": round(process_score, 4), "checks": process_checks},
    }
    score = W_LABELS * label_score + W_KINDS * kind_score + W_PROCESS * process_score
    return {"score": round(score, 4), "parts": parts}


def rubric_template(prompt):
    """Blank human rubric for one prompt: {criterion_id: {label, score: null}}."""
    return {c["id"]: {"label": c.get("label", c["id"]), "score": None, "note": ""}
            for c in (prompt.get("rubric") or [])}


def merge_rubric(entry_rubric, human):
    """Merge a filled human rubric {criterion_id: score|{score,note}} into a
    rubric template. Raises ValueError on unknown ids or scores outside 1..5.
    Returns (merged, mean_or_None).
    """
    merged = {}
    scores = []
    for cid, spec in (entry_rubric or {}).items():
        value = (human or {}).get(cid)
        if value is None:
            merged[cid] = {"label": spec.get("label", cid), "score": None, "note": spec.get("note", "")}
            continue
        if isinstance(value, dict):
            score, note = value.get("score"), value.get("note", "")
        else:
            score, note = value, ""
        if not isinstance(score, int) or isinstance(score, bool) or not 1 <= score <= 5:
            raise ValueError(f"rubric {cid}: score must be an integer 1..5, got {score!r}")
        merged[cid] = {"label": spec.get("label", cid), "score": score, "note": note}
        scores.append(score)
    unknown = set(human or {}) - set(entry_rubric or {})
    if unknown:
        raise ValueError(f"rubric has unknown criteria: {sorted(unknown)}")
    mean = round(sum(scores) / len(scores), 4) if scores else None
    return merged, mean


def corrections_from(sequence):
    return count_corrections(sequence or [])


def build_entry(prompt, status, meta, document, completeness_result, visual,
                tokens=None, model=None, transcript_summary=None):
    sequence = (transcript_summary or {}).get("tool_sequence") or meta.get("tool_sequence") or []
    return {
        "prompt_id": prompt.get("id"),
        "category": prompt.get("category"),
        "status": status,
        "model": model,
        "completeness": completeness_result,
        "visual": visual or {},
        "warnings": (meta or {}).get("warnings") or [],
        "warning_count": (meta or {}).get("warning_count", len((meta or {}).get("warnings") or [])),
        "tools": (meta or {}).get("tools"),
        "tool_counts": (meta or {}).get("tool_counts") or {},
        "scripts": (meta or {}).get("scripts", 0),
        "looks": ((meta or {}).get("looks") or 0) + ((meta or {}).get("script_looks") or 0),
        "seconds": (meta or {}).get("seconds"),
        "tokens": tokens,
        "tokens_available": tokens is not None,
        "export": (meta or {}).get("export") or {},
        "corrections": (meta or {}).get("corrections") if (meta or {}).get("corrections") is not None
        else corrections_from(sequence),
        "failed_calls": (meta or {}).get("failed_calls"),
        "elements": sum(document_kinds(document).values()) if document else None,
        "kind_counts": document_kinds(document) if document else {},
    }


def visual_for_png(png_path, human_rubric=None):
    visual = {}
    if png_path:
        try:
            visual["proxies"] = images.png_stats(png_path)
        except Exception as exc:
            visual["proxies_error"] = str(exc)
    if human_rubric is not None:
        visual["human_rubric"] = human_rubric
    return visual


def compare_scorecards(old, new, completeness_drop=0.05, time_growth=1.25, warn_growth=3):
    """Compare two scorecard dicts entry-by-entry (matched by prompt_id)."""
    def index(card):
        return {e.get("prompt_id"): e for e in (card.get("entries") or [])}
    o, n = index(old), index(new)
    diffs = []
    for pid in sorted(set(o) & set(n)):
        a, b = o[pid], n[pid]
        sa = ((a.get("completeness") or {}).get("score"))
        sb = ((b.get("completeness") or {}).get("score"))
        if sa is not None and sb is not None:
            if sb < sa - completeness_drop:
                diffs.append({"prompt_id": pid, "kind": REGRESSION, "metric": "completeness",
                              "from": sa, "to": sb, "note": f"dropped by {sa - sb:.3f} (> {completeness_drop})"})
            elif sb > sa + completeness_drop:
                diffs.append({"prompt_id": pid, "kind": IMPROVEMENT, "metric": "completeness",
                              "from": sa, "to": sb})
        ta, tb = a.get("seconds"), b.get("seconds")
        if ta and tb and tb > ta * time_growth and tb - ta > 1.0:
            diffs.append({"prompt_id": pid, "kind": REGRESSION, "metric": "seconds",
                          "from": ta, "to": tb, "note": f"time grew x{tb / ta:.2f} (> {time_growth})"})
        wa, wb = a.get("warning_count") or 0, b.get("warning_count") or 0
        if wb >= wa + warn_growth and wb > wa:
            diffs.append({"prompt_id": pid, "kind": REGRESSION, "metric": "warnings",
                          "from": wa, "to": wb, "note": f"warnings grew by {wb - wa} (>= {warn_growth})"})
        ha = ((a.get("visual") or {}).get("human_mean"))
        hb = ((b.get("visual") or {}).get("human_mean"))
        if ha is not None and hb is not None and hb < ha - 0.5:
            diffs.append({"prompt_id": pid, "kind": REGRESSION, "metric": "human_rubric",
                          "from": ha, "to": hb, "note": "human mean dropped by > 0.5"})
    regressed = any(d["kind"] == REGRESSION for d in diffs)
    return {"kind": "comparison", "of": "scorecard", "regressions": [d for d in diffs if d["kind"] == REGRESSION],
            "improvements": [d for d in diffs if d["kind"] == IMPROVEMENT],
            "only_in_old": sorted(set(o) - set(n)), "only_in_new": sorted(set(n) - set(o)),
            "verdict": "regression" if regressed else "ok"}


def compare_perf(old, new, ratio=1.25, min_delta_ms=20.0):
    """Compare two perf results/baselines: {results: {"100": {...}}} shape."""
    def index(card):
        res = card.get("results") or {}
        if isinstance(res, list):
            return {str(r.get("elements")): r for r in res}
        return {str(k): v for k, v in res.items()}
    o, n = index(old), index(new)
    diffs = []
    warnings = []
    if old.get("machine") and new.get("machine") and old["machine"] != new["machine"]:
        warnings.append(f"machine differs ({old['machine']} vs {new['machine']}): timings are indicative only")
    for size in sorted(set(o) & set(n), key=lambda s: int(s) if s.isdigit() else 0):
        for metric in ("build_ms", "get_state_ms", "export_ms"):
            a = ((o[size].get(metric) or {}).get("median"))
            b = ((n[size].get(metric) or {}).get("median"))
            if a is None or b is None:
                continue
            if a > 0 and b > a * ratio and (b - a) > min_delta_ms:
                diffs.append({"elements": size, "metric": metric, "kind": REGRESSION,
                              "from_ms": a, "to_ms": b, "note": f"x{b / a:.2f} (> {ratio})"})
            elif a > 0 and b < a / ratio and (a - b) > min_delta_ms:
                diffs.append({"elements": size, "metric": metric, "kind": IMPROVEMENT,
                              "from_ms": a, "to_ms": b})
    return {"kind": "comparison", "of": "perf",
            "regressions": [d for d in diffs if d["kind"] == REGRESSION],
            "improvements": [d for d in diffs if d["kind"] == IMPROVEMENT],
            "warnings": warnings,
            "only_in_old": sorted(set(o) - set(n)), "only_in_new": sorted(set(n) - set(o)),
            "verdict": "regression" if any(d["kind"] == REGRESSION for d in diffs) else "ok"}


def compare_any(old, new, **kw):
    if (old.get("kind") == "perf") or (new.get("kind") == "perf"):
        return compare_perf(old, new, ratio=kw.get("ratio", 1.25))
    return compare_scorecards(old, new)
