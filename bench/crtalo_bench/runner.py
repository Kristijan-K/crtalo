"""Replay the shipped skill examples and the bench fixtures against a real
isolated service, checking expectations/assertions and reference images.

Examples (skills/crtalo/examples/*.json) carry no assertions of their own;
what must hold is in bench/expectations.json plus generic invariants
(calls succeed, revisions move forwards, exports produce real files, no
model was called). Fixtures (bench/fixtures/*.json) carry their own
assertions in the mini language of assertions.py and optional reference
PNGs compared with images.compare_png.
"""
import collections
import json
import pathlib
import shutil

from . import assertions as assertions_mod
from . import images
from .service import Service, make_context, run_sequence


def load_json_dir(directory, suffix=".json"):
    out = {}
    for path in sorted(pathlib.Path(directory).glob(f"*{suffix}")):
        out[path.stem] = json.loads(path.read_text())
    return out


def placeholder_problems(spec, name):
    problems = []
    calls = spec.get("calls") or []
    creating = [c for c in calls if c.get("tool") in ("canvas_open", "create_drawing")
                and "id" not in (c.get("arguments") or {})]
    if not creating:
        problems.append(f"{name}: no creating call (canvas_open without id, or create_drawing)")
    elif creating[0].get("arguments", {}).get("folder") != "$folder":
        problems.append(f"{name}: creating call must supply \"folder\": \"$folder\"")
    known = {"$drawing", "$revision", "$job", "$folder", "$image"}
    def walk(value):
        if isinstance(value, str) and value.startswith("$") and value in known | {"$revision"}:
            return
        if isinstance(value, str) and "$" in value:
            for token in value.replace("[" , " ").replace("]", " ").split():
                if token.startswith("$") and token not in known:
                    problems.append(f"{name}: unknown placeholder {token!r}")
        elif isinstance(value, list):
            for v in value:
                walk(v)
        elif isinstance(value, dict):
            for v in value.values():
                walk(v)
    walk(calls)
    return problems


def validate_examples(examples, expectations):
    problems = []
    for name, spec in sorted(examples.items()):
        for field in ("title", "about", "calls"):
            if field not in spec:
                problems.append(f"{name}: missing {field}")
        problems += placeholder_problems(spec, name)
        if name not in (expectations or {}):
            problems.append(f"{name}: no entry in bench/expectations.json")
    return problems


def _document_kinds(document):
    return collections.Counter(str(e.get("kind")) for e in (document or {}).get("elements") or [])


def _check_expectations(name, expect, record):
    failures = []
    meta = record["meta"]
    document = record.get("document")
    for rec in record["calls"]:
        if rec.get("skipped"):
            continue
        if not rec["ok"]:
            failures.append(f"call {rec['index']} ({rec['tool']}) failed: {str(rec.get('error'))[:300]}")
    if meta.get("model_called"):
        failures.append("a model was called (fake opencode shim was invoked); model runs are opt-in and separate")
    expect = expect or {}
    elements = meta.get("elements") or 0
    if elements < (expect.get("min_elements") or 0):
        failures.append(f"elements {elements} < min_elements {expect.get('min_elements')}")
    looks = (meta.get("looks") or 0) + (meta.get("script_looks") or 0)
    if looks < (expect.get("min_looks") or 0):
        failures.append(f"looks {looks} < min_looks {expect.get('min_looks')}")
    if expect.get("must_finish"):
        if not any(r["tool"] == "finish" and r["ok"] for r in record["calls"]):
            failures.append("must_finish: no successful finish call")
    for fmt in expect.get("must_export") or []:
        ok = any(e.get("format") == fmt and e.get("exists") for e in record["exports"])
        if fmt == "png":
            ok = ok and any(e.get("is_png") for e in record["exports"] if e.get("format") == "png" and e.get("exists"))
        if not ok:
            failures.append(f"must_export {fmt}: no verified {fmt} file")
    kinds = _document_kinds(document)
    for kind in expect.get("kinds_present") or []:
        if not kinds.get(kind):
            failures.append(f"kinds_present {kind}: absent (kinds: {dict(kinds)})")
    labels = []
    for e in (document or {}).get("elements") or []:
        labels.append(str(e.get("label") or ""))
        rows = ((e.get("table") or {}).get("rows")) or []
        if rows and rows[0]:
            labels.append(str(rows[0][0]))  # ERD table title row
    for want in expect.get("labels_present") or []:
        if not any(want.lower() in lab.lower() for lab in labels):
            failures.append(f"labels_present {want!r}: not found in {labels}")
    return failures


def _run_one(binary, spec, expect, run_root, skip_video, wait_timeout, engine=None):
    run_root = pathlib.Path(run_root)
    project = run_root / "project"
    image_path = run_root / "screenshot.png"
    image_path.parent.mkdir(parents=True, exist_ok=True)
    images.write_tiny_png(image_path)
    ctx = make_context(project, image_path)
    with Service(binary, run_root / "service", script_engine=engine, script=True) as service:
        # Substitute inside the service-backed run only; the spec is untouched.
        record = run_sequence(service, spec.get("calls") or [], ctx,
                              skip_video=skip_video, wait_timeout=wait_timeout)
        record["service_version"] = (service.server_info.get("serverInfo") or {}).get("version")
    failures = _check_expectations(spec.get("_name"), expect, record)
    return record, failures


def run_examples(binary, examples_dir, expectations, only=None, out_root=None,
                 skip_video=False, wait_timeout=180.0):
    examples = load_json_dir(examples_dir)
    names = [n for n in sorted(examples) if not only or n in only]
    missing = [n for n in (only or []) if n not in examples]
    results = []
    for name in names:
        spec = dict(examples[name])
        spec["_name"] = name
        run_root = pathlib.Path(out_root) / name if out_root else None
        record, failures = _run_one(binary, spec, (expectations or {}).get(name),
                                    run_root, skip_video, wait_timeout)
        results.append({"id": name, "ok": not failures, "failures": failures,
                        "meta": _summary_meta(record), "exports": record["exports"],
                        "document_path": record.get("document_path"),
                        "service_version": record.get("service_version")})
    return {"kind": "examples", "binary": binary, "missing": missing,
            "results": results, "ok": all(r["ok"] for r in results) and not missing,
            "passed": sum(1 for r in results if r["ok"]), "total": len(results)}


def _summary_meta(record):
    meta = dict(record["meta"])
    meta["calls"] = [{"index": r["index"], "tool": r["tool"], "ok": r["ok"],
                       "skipped": r.get("skipped", False), "seconds": r.get("seconds"),
                       "error": str(r.get("error"))[:300] if r.get("error") else None}
                      for r in record["calls"]]
    return meta


# ---- fixtures -------------------------------------------------------------

def load_fixtures(directory):
    specs = []
    for path in sorted(pathlib.Path(directory).glob("*.json")):
        spec = json.loads(path.read_text())
        spec["_name"] = path.stem
        spec["_path"] = str(path)
        specs.append(spec)
    return specs


def validate_fixtures(specs):
    problems = []
    for spec in specs:
        name = spec.get("_name")
        for field in ("id", "title", "calls"):
            if field not in spec:
                problems.append(f"{name}: missing {field}")
        if spec.get("engine") not in (None, "ts", "rust"):
            problems.append(f"{name}: engine must be null, ts or rust")
        for a in spec.get("assertions") or []:
            if not isinstance(a, dict) or "path" not in a or "op" not in a:
                problems.append(f"{name}: bad assertion {a!r}")
        problems += [p for p in placeholder_problems(spec, name) if "folder" in p or "creating" in p]
    return problems


def _ts_runtime_available():
    return bool(shutil.which("bun") or shutil.which("node"))


def run_fixtures(binary, fixtures_dir, only=None, out_root=None, skip_video=True,
                 wait_timeout=180.0, update_references=False, skip_reference=False):
    specs = load_fixtures(fixtures_dir)
    selected = [s for s in specs if not only or s.get("_name") in only or s.get("id") in (only or [])]
    missing = [n for n in (only or []) if n not in {s.get("_name") for s in specs} and n not in {s.get("id") for s in specs}]
    results = []
    fixtures_root = pathlib.Path(fixtures_dir)
    for spec in selected:
        name = spec.get("_name")
        engine = spec.get("engine")
        if engine == "ts" and not _ts_runtime_available():
            results.append({"id": name, "ok": True, "skipped": True,
                            "reason": "no bun/node runtime for the TS script engine", "failures": [],
                            "assertions": [], "reference": None, "meta": {}})
            continue
        run_root = pathlib.Path(out_root) / name if out_root else None
        record, failures = _run_one(binary, spec, {}, run_root, skip_video, wait_timeout, engine=engine)
        context = {
            "document": record.get("document"),
            "results": [{"tool": r["tool"], "ok": r["ok"], "result": r.get("result")} for r in record["calls"]],
            "meta": record["meta"],
            "exports": record["exports"],
        }
        checked = assertions_mod.check_assertions(spec.get("assertions") or [], context)
        failures += [c["message"] for c in checked if not c["passed"]]
        reference = None
        ref_spec = spec.get("reference")
        if ref_spec and not skip_reference:
            png_exports = [e for e in record["exports"] if e.get("format") == "png" and e.get("exists")]
            ref_path = fixtures_root / "references" / ref_spec.get("png", f"{name}.png")
            if not png_exports:
                failures.append("reference: no PNG export to compare")
            elif update_references:
                ref_path.parent.mkdir(parents=True, exist_ok=True)
                shutil.copyfile(png_exports[-1]["path"], ref_path)
                reference = {"updated": str(ref_path), "png": ref_spec.get("png")}
            elif not ref_path.exists():
                failures.append(f"reference missing: {ref_path} (run with --update-references)")
            else:
                comparison = images.compare_png(png_exports[-1]["path"], ref_path,
                                                pixel_tolerance=int(ref_spec.get("pixel_tolerance", 8)))
                reference = {"comparison": comparison, "max_differing_share": ref_spec.get("max_differing_share", 0.01)}
                if comparison["differing_share"] > float(ref_spec.get("max_differing_share", 0.01)):
                    failures.append(f"reference image differs: share {comparison['differing_share']:.4f} "
                                    f"> {ref_spec.get('max_differing_share', 0.01)} (tol {comparison['pixel_tolerance']})")
        results.append({"id": name, "ok": not failures, "skipped": False, "failures": failures,
                        "assertions": checked, "reference": reference,
                        "meta": _summary_meta(record), "exports": record["exports"],
                        "document_path": record.get("document_path")})
    return {"kind": "fixtures", "binary": binary, "missing": missing, "results": results,
            "ok": all(r["ok"] for r in results) and not missing,
            "passed": sum(1 for r in results if r["ok"] and not r.get("skipped")),
            "skipped": sum(1 for r in results if r.get("skipped")), "total": len(results)}
