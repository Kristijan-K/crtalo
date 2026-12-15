"""Replay the shipped skill examples and the bench fixtures against a real
isolated service, checking expectations/assertions and reference images.

Examples (skills/crtalo/examples/*.json) carry no assertions of their own;
what must hold is in bench/expectations.json plus generic invariants
(calls succeed, revisions move forwards, exports produce real files, no
model was called). Fixtures (bench/fixtures/*.json) carry their own
assertions in the mini language of assertions.py and optional reference
PNGs compared with images.compare_png.

Expectations (examples) and fixtures may also declare:

- ``assertions``: mini-language checks over {document, results, meta, exports};
- ``expected_failures``: [{index, contains}] for calls that must fail in a
  stated way (a script kept checkpoint, a rollback). A failure that is not
  declared is a failure; a declared failure that succeeds is a failure too;
- ``engine``: "ts" or "rust" to force a script engine, or null. A ts
  expectation with no bun/node runtime is an explicit SKIP (reported with
  its reason and counted), never a silent pass;
- ``engines``: ["ts", "rust", ...] to replay the same example once per
  engine, checking the same assertions and reference PNG on every run (a
  ts run with no runtime is an explicit SKIP for that engine only). Use
  either ``engine`` or ``engines``, not both;
- ``reference``: {png, pixel_tolerance, max_differing_share} naming a PNG
  under bench/references/ (examples) or bench/fixtures/references/
  (fixtures). Every shipped example declares one; a missing or oversized
  reference is a validation failure, a differing one a run failure.
- ``image``: a plain .png file name under bench/fixtures/ to supply as
  the `$image` placeholder (copied into the scratch run root). Examples
  without it get the generated tiny block picture. The screenshot
  example declares the staged app-window fixture (see
  bench/fixtures/stage-app-screenshot.py).

Script examples are recognised by their calls: the isolated service is
started with CRTALO_SCRIPT=1 for them, and with CRTALO_SCRIPT=0 for the
ordinary ones (so those pass with the script tool off, whatever the default
is), and the run fails if the
script tool is not listed when a script call needs it.
"""
import collections
import json
import pathlib
import re
import shutil

from . import assertions as assertions_mod
from . import images
from .service import Service, make_context, run_sequence

BENCH_DIR = pathlib.Path(__file__).resolve().parent.parent
EXAMPLE_REFERENCES = BENCH_DIR / "references"
FIXTURE_REFERENCES = BENCH_DIR / "fixtures" / "references"
# References are thumbnails for eyeballing and regression-spotting, not
# print renders: examples cap their PNG export width to stay under this.
MAX_REFERENCE_BYTES = 600_000
_ASSERTION_OPS = {"eq", "ne", "ge", "le", "gt", "lt", "contains", "exists",
                  "not_exists", "is_type"}


def load_json_dir(directory, suffix=".json"):
    out = {}
    for path in sorted(pathlib.Path(directory).glob(f"*{suffix}")):
        out[path.stem] = json.loads(path.read_text())
    return out


PLACEHOLDERS = ("$drawing", "$revision", "$job", "$folder", "$image", "$workspace", "$workspace_1", "$workspace_2", "$run")
_PLACEHOLDER_TOKEN = re.compile(r"\$[A-Za-z_][A-Za-z0-9_]*")


def _known_placeholder(token):
    """$drawing, $revision, $job, $folder, $image, $workspace, $workspace_N (the Nth workspace begun) and $run (a paused run's id)."""
    return token in PLACEHOLDERS or bool(re.fullmatch(r"\$workspace_[0-9]+", token))


def script_code_text(arguments):
    """A script call's program as one string (examples write `code` as a list of lines)."""
    code = (arguments or {}).get("code")
    if isinstance(code, list):
        return "\n".join(str(line) for line in code)
    return code if isinstance(code, str) else ""


def _is_creating(call):
    """A call that opens or creates a drawing: a canvas_open or create_drawing call without an id, or a
    service-level script whose program calls crtalo.open or crtalo.create_drawing (no id)."""
    args = call.get("arguments") or {}
    if call.get("tool") in ("canvas_open", "create_drawing"):
        return "id" not in args
    if call.get("tool") == "script" and "id" not in args:
        code = script_code_text(args)
        return "crtalo.open(" in code or "crtalo.create_drawing(" in code
    return False


def placeholder_problems(spec, name):
    problems = []
    calls = spec.get("calls") or []
    creating = [c for c in calls if _is_creating(c)]
    if not creating:
        problems.append(f"{name}: no creating call (canvas_open without id, crtalo.open or crtalo.create_drawing)")
    elif creating[0]["tool"] == "script":
        if "$folder" not in script_code_text(creating[0]["arguments"]):
            problems.append(f"{name}: creating program must pass folder: '$folder' to crtalo.open or crtalo.create_drawing")
    elif creating[0].get("arguments", {}).get("folder") != "$folder":
        problems.append(f"{name}: creating call must supply \"folder\": \"$folder\"")
    def walk(value):
        if isinstance(value, str):
            # A token that names a placeholder stem but is not one (a typo such as $drawings) is refused.
            # Other $names are JavaScript or the component API's token references ($brand) and are left alone.
            for token in _PLACEHOLDER_TOKEN.findall(value):
                if not _known_placeholder(token) and re.match(r"\$(drawing|revision|job|folder|image|workspace|run)", token):
                    problems.append(f"{name}: unknown placeholder {token!r}")
        elif isinstance(value, list):
            for v in value:
                walk(v)
        elif isinstance(value, dict):
            for v in value.values():
                walk(v)
    walk(calls)
    return problems


def _expected_failure_map(expect):
    """{call index: required substring or None} from an expected_failures list."""
    out = {}
    for entry in (expect or {}).get("expected_failures") or []:
        if isinstance(entry, dict):
            out[entry.get("index")] = entry.get("contains")
        elif isinstance(entry, int):
            out[entry] = None
    return out


def _validate_expectation_bits(name, spec, expect, references_dir=None):
    problems = []
    expect = expect or {}
    reference = expect.get("reference")
    if not reference:
        problems.append(f"{name}: no reference in bench/expectations.json "
                        "(every example ships a rendered reference PNG)")
    else:
        png = reference.get("png") if isinstance(reference, dict) else None
        if not png or not str(png).endswith(".png") or pathlib.Path(str(png)).name != png:
            problems.append(f"{name}: reference.png must be a plain .png file name, got {png!r}")
        elif references_dir is not None:
            ref_path = pathlib.Path(references_dir) / png
            if not ref_path.exists():
                problems.append(f"{name}: reference image missing "
                                f"({ref_path}); run: examples --update-references")
            elif not images.is_png(ref_path):
                problems.append(f"{name}: reference {ref_path} is not a PNG")
            elif ref_path.stat().st_size > MAX_REFERENCE_BYTES:
                problems.append(f"{name}: reference {ref_path} is {ref_path.stat().st_size} bytes "
                                f"> {MAX_REFERENCE_BYTES} byte cap; cap the example PNG export width")
    seen = set()
    ncalls = len(spec.get("calls") or [])
    for entry in expect.get("expected_failures") or []:
        index = entry.get("index") if isinstance(entry, dict) else entry
        if not isinstance(index, int) or not (0 <= index < ncalls):
            problems.append(f"{name}: expected_failures index {index!r} is not a call index (0..{ncalls - 1})")
        elif index in seen:
            problems.append(f"{name}: expected_failures repeats call {index}")
        seen.add(index)
    for a in expect.get("assertions") or []:
        if not isinstance(a, dict) or "path" not in a or a.get("op") not in _ASSERTION_OPS:
            problems.append(f"{name}: bad assertion {a!r} (needs path and a known op)")
    image = expect.get("image")
    if image is not None:
        if not isinstance(image, str) or not image.endswith(".png") or pathlib.Path(image).name != image:
            problems.append(f"{name}: image must be a plain .png file name under bench/fixtures/, got {image!r}")
        else:
            image_path = BENCH_DIR / "fixtures" / image
            if not image_path.exists():
                problems.append(f"{name}: image fixture missing ({image_path}); "
                                "stage it with bench/fixtures/stage-app-screenshot.py")
            elif not images.is_png(image_path):
                problems.append(f"{name}: image fixture {image_path} is not a PNG")
    if expect.get("engine") not in (None, "ts", "rust", "any"):
        problems.append(f"{name}: engine must be null, ts, rust or any, got {expect.get('engine')!r}")
    engines = expect.get("engines")
    if engines is not None:
        if expect.get("engine") not in (None, "any"):
            problems.append(f"{name}: declare either engine or engines, not both")
        if (not isinstance(engines, list) or not engines
                or any(e not in ("ts", "rust") for e in engines)
                or len(set(engines)) != len(engines)):
            problems.append(f"{name}: engines must be a non-empty list of distinct "
                            f"'ts'/'rust' values, got {engines!r}")
    return problems


def validate_examples(examples, expectations, references_dir=None):
    problems = []
    for name, spec in sorted(examples.items()):
        for field in ("title", "about", "calls"):
            if field not in spec:
                problems.append(f"{name}: missing {field}")
        for i, call in enumerate(spec.get("calls") or []):
            if call.get("tool") != "script":
                problems.append(f"{name} call {i}: {call.get('tool')!r} is not a script call "
                                "(shipped examples are script-only)")
            elif not isinstance(call.get("arguments"), dict):
                problems.append(f"{name} call {i}: a script call needs arguments")
            elif "resume" in call["arguments"] or "cancel" in call["arguments"]:
                # A resume or cancel call names its paused run (and, for a resume, the answer) and carries no program.
                extra = set(call["arguments"]) - {"resume", "cancel", "answer"}
                if extra:
                    problems.append(f"{name} call {i}: a resume or cancel call takes no {sorted(extra)}")
            elif not script_code_text(call["arguments"]).strip():
                problems.append(f"{name} call {i}: a script call needs a non-empty code")
        problems += placeholder_problems(spec, name)
        if name not in (expectations or {}):
            problems.append(f"{name}: no entry in bench/expectations.json")
        else:
            problems += _validate_expectation_bits(name, spec, expectations[name], references_dir)
    return problems


def _document_kinds(document):
    return collections.Counter(str(e.get("kind")) for e in (document or {}).get("elements") or [])


def _assertion_context(record):
    return {
        "document": record.get("document"),
        "results": [{"tool": r["tool"], "ok": r["ok"], "result": r.get("result"),
                     "error": r.get("error")} for r in record["calls"]],
        "meta": record["meta"],
        "exports": record.get("exports") or [],
    }


def _finish_answer(record):
    """A finish call's answer: the `finish` tool's own, or the value a script program returned."""
    result = record.get("result")
    if record["tool"] == "script" and isinstance(result, dict):
        return result.get("value")
    return result


def _is_finish(record):
    if record["tool"] == "finish":
        return True
    value = _finish_answer(record)
    return record["tool"] == "script" and isinstance(value, dict) and "finished" in value


def _check_expectations(name, expect, record):
    failures = []
    meta = record["meta"]
    document = record.get("document")
    expect = expect or {}
    expected = _expected_failure_map(expect)
    for rec in record["calls"]:
        if rec.get("skipped"):
            continue
        if not rec["ok"]:
            if rec["index"] in expected:
                want = expected[rec["index"]]
                if want and want not in json.dumps(rec.get("error") or rec.get("result") or ""):
                    failures.append(f"call {rec['index']} ({rec['tool']}) failed as declared "
                                    f"but without {want!r}: {str(rec.get('error'))[:300]}")
                continue
            failures.append(f"call {rec['index']} ({rec['tool']}) failed: {str(rec.get('error'))[:300]}")
    for index in sorted(k for k in expected if isinstance(k, int)):
        match = [r for r in record["calls"] if r["index"] == index]
        if not match or match[0]["ok"] or match[0].get("skipped"):
            failures.append(f"expected failure at call {index} did not happen "
                            f"(expected_failures in bench/expectations.json)")
    if meta.get("model_called"):
        failures.append("a model was called (fake opencode shim was invoked); model runs are opt-in and separate")
    needs_script = expect.get("requires_script") or any(r["tool"] == "script" for r in record["calls"])
    if needs_script and not meta.get("script_tool_listed"):
        failures.append("script tool not listed by the isolated service "
                        "(script examples need scripting on: the service must not hold an off CRTALO_SCRIPT value)")
    engine = expect.get("engine")
    if engine in ("ts", "rust"):
        engines = meta.get("script_engines") or []
        if not engines:
            failures.append(f"engine {engine}: no script result reported an engine")
        elif any(e != engine for e in engines):
            failures.append(f"engine {engine}: script ran on {engines}")
    elements = meta.get("elements") or 0
    if elements < (expect.get("min_elements") or 0):
        failures.append(f"elements {elements} < min_elements {expect.get('min_elements')}")
    looks = (meta.get("looks") or 0) + (meta.get("script_looks") or 0)
    if looks < (expect.get("min_looks") or 0):
        failures.append(f"looks {looks} < min_looks {expect.get('min_looks')}")
    if expect.get("must_finish"):
        finishes = [r for r in record["calls"]
                    if _is_finish(r) and r["ok"] and not r.get("skipped")]
        if not finishes:
            failures.append("must_finish: no successful finish call")
        else:
            # A finish call whose RPC succeeded can still leave the drawing
            # unfinished (finished: false, e.g. blocking inspector findings
            # the example meant to fix). must_finish therefore requires the
            # LAST successful finish to have actually finished; an earlier
            # unfinished attempt corrected by a retried finish passes.
            result = _finish_answer(finishes[-1])
            finished = result.get("finished") if isinstance(result, dict) else None
            if finished is not True:
                failures.append("must_finish: last finish call did not finish "
                                f"the drawing (finished={finished!r})")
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
    for a in assertions_mod.check_assertions(expect.get("assertions") or [], _assertion_context(record)):
        if not a["passed"]:
            failures.append(f"assertion: {a['message']}")
    return failures


def _apply_reference(record, ref_spec, references_dir, update=False, skip=False):
    """Compare (or, when updating, copy) the last PNG export against a reference.

    Returns (info, failures). A declared reference is never silently skipped:
    skipping needs the explicit --skip-reference flag and is recorded.
    """
    if not ref_spec:
        return None, []
    png = ref_spec.get("png")
    if skip:
        return {"png": png, "skipped": True, "reason": "--skip-reference"}, []
    failures = []
    info = {"png": png, "skipped": False}
    png_exports = [e for e in record["exports"] if e.get("format") == "png" and e.get("exists")]
    ref_path = pathlib.Path(references_dir) / png
    if not png_exports:
        failures.append("reference: no PNG export to compare (not skipped; add a png export to the example or run with --skip-reference)")
        return info, failures
    if update:
        ref_path.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(png_exports[-1]["path"], ref_path)
        info["updated"] = str(ref_path)
        info["bytes"] = ref_path.stat().st_size
        if info["bytes"] > MAX_REFERENCE_BYTES:
            failures.append(f"reference {ref_path} is {info['bytes']} bytes > {MAX_REFERENCE_BYTES} byte cap; cap the example PNG export width")
        return info, failures
    if not ref_path.exists():
        failures.append(f"reference missing: {ref_path} (run with --update-references)")
        return info, failures
    comparison = images.compare_png(png_exports[-1]["path"], ref_path,
                                    pixel_tolerance=int(ref_spec.get("pixel_tolerance", 8)))
    info["comparison"] = comparison
    info["max_differing_share"] = ref_spec.get("max_differing_share", 0.01)
    if comparison["differing_share"] > float(ref_spec.get("max_differing_share", 0.01)):
        failures.append(f"reference image differs: share {comparison['differing_share']:.4f} "
                        f"> {ref_spec.get('max_differing_share', 0.01)} (tol {comparison['pixel_tolerance']}); "
                        "review the render, then regenerate with --update-references if intended")
    return info, failures


def _stage_example_image(expect, run_root):
    """The $image picture for one run: the declared bench/fixtures PNG
    copied into the scratch root, else the generated tiny block picture
    the annotate examples were measured against. Never a user file."""
    run_root = pathlib.Path(run_root)
    image_path = run_root / "screenshot.png"
    image_path.parent.mkdir(parents=True, exist_ok=True)
    declared = (expect or {}).get("image")
    if declared:
        source = BENCH_DIR / "fixtures" / pathlib.Path(str(declared)).name
        shutil.copyfile(source, image_path)
    else:
        images.write_tiny_png(image_path)
    return image_path


def _run_one(binary, spec, expect, run_root, skip_video, wait_timeout, engine=None, profile=None):
    run_root = pathlib.Path(run_root)
    project = run_root / "project"
    image_path = _stage_example_image(expect, run_root)
    ctx = make_context(project, image_path)
    calls = spec.get("calls") or []
    # Ordinary examples run against a service with scripting explicitly off
    # (CRTALO_SCRIPT=0); only script examples set it on.
    needs_script = engine in ("ts", "rust") or any(c.get("tool") == "script" for c in calls)
    expected = set(_expected_failure_map(expect or {}))
    with Service(binary, run_root / "service", script_engine=engine, script=needs_script,
                 profile=profile) as service:
        record = run_sequence(service, calls, ctx,
                              skip_video=skip_video, wait_timeout=wait_timeout,
                              expected_failures=expected)
        try:
            record["meta"]["script_tool_listed"] = "script" in service.tool_names()
        except Exception:
            record["meta"]["script_tool_listed"] = False
        record["service_version"] = (service.server_info.get("serverInfo") or {}).get("version")
    failures = _check_expectations(spec.get("_name"), expect, record)
    return record, failures


def _ts_skip_result(name, engine):
    return {"id": name, "ok": True, "skipped": True,
            "reason": f"requires the {engine} script engine but no bun/node runtime is on PATH",
            "engine": engine, "failures": [], "meta": {"calls": []},
            "exports": [], "reference": None, "document_path": None}


def run_examples(binary, examples_dir, expectations, only=None, out_root=None,
                 skip_video=False, wait_timeout=180.0, update_references=False,
                 skip_reference=False, references_dir=None):
    if references_dir is None:
        references_dir = EXAMPLE_REFERENCES
    examples = load_json_dir(examples_dir)
    names = [n for n in sorted(examples) if not only or n in only]
    missing = [n for n in (only or []) if n not in examples]
    results = []
    for name in names:
        spec = dict(examples[name])
        spec["_name"] = name
        expect = (expectations or {}).get(name) or {}
        # One run, or one run per declared engine ("engines"): every run is
        # checked against the same assertions and reference PNG, so a portable
        # script example is proven on each engine it declares.
        declared = expect.get("engines")
        if isinstance(declared, list) and declared:
            engines = [e for e in declared if e in ("ts", "rust")]
        elif expect.get("engine") in ("ts", "rust"):
            engines = [expect["engine"]]
        else:
            engines = [None]
        reference_updated = False
        for engine in engines:
            if engine == "ts" and not _ts_runtime_available():
                skipped = _ts_skip_result(name, engine)
                skipped["id"] = name
                results.append(skipped)
                continue
            run_root = pathlib.Path(out_root) / name / engine if out_root and engine else (
                pathlib.Path(out_root) / name if out_root else None)
            # The engine check in _check_expectations reads `engine`; a run
            # forced to one engine of several must answer for that engine.
            run_expect = dict(expect)
            run_expect.pop("engines", None)
            run_expect["engine"] = engine
            # Examples run on the default surface (script only): profile None.
            record, failures = _run_one(binary, spec, run_expect,
                                        run_root, skip_video, wait_timeout, engine=engine, profile=None)
            # Updating references copies the first run's render; later engines
            # compare against it like any other run.
            reference, ref_failures = _apply_reference(
                record, expect.get("reference"), references_dir,
                update=update_references and not reference_updated,
                skip=skip_reference)
            if (reference or {}).get("updated"):
                reference_updated = True
            failures += ref_failures
            results.append({"id": name, "engine": engine, "ok": not failures,
                            "skipped": False, "failures": failures,
                            "meta": _summary_meta(record), "exports": record["exports"],
                            "reference": reference,
                            "document_path": record.get("document_path"),
                            "service_version": record.get("service_version")})
    skipped = sum(1 for r in results if r.get("skipped"))
    return {"kind": "examples", "binary": binary, "missing": missing,
            "results": results, "ok": all(r["ok"] for r in results) and not missing,
            "passed": sum(1 for r in results if r["ok"] and not r.get("skipped")),
            "skipped": skipped,
            "references_updated": [r["id"] for r in results
                                    if (r.get("reference") or {}).get("updated")],
            "total": len(results)}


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
        image = spec.get("image")
        if image is not None:
            if not isinstance(image, str) or not image.endswith(".png") or pathlib.Path(image).name != image:
                problems.append(f"{name}: image must be a plain .png file name under bench/fixtures/, got {image!r}")
            elif not (BENCH_DIR / "fixtures" / image).exists():
                problems.append(f"{name}: image fixture missing (fixtures/{image})")
        for a in spec.get("assertions") or []:
            if not isinstance(a, dict) or "path" not in a or a.get("op") not in _ASSERTION_OPS:
                problems.append(f"{name}: bad assertion {a!r}")
        problems += [p for p in placeholder_problems(spec, name) if "folder" in p or "creating" in p]
        ref = spec.get("reference")
        ref_path = FIXTURE_REFERENCES / ref.get("png", "") if ref else None
        if ref and ref_path is not None and not ref_path.exists():
            problems.append(f"{name}: reference image missing "
                            f"(fixtures/references/{ref.get('png')}); run: fixtures --update-references")
        ncalls = len(spec.get("calls") or [])
        seen = set()
        for entry in spec.get("expected_failures") or []:
            index = entry.get("index") if isinstance(entry, dict) else entry
            if not isinstance(index, int) or not (0 <= index < ncalls) or index in seen:
                problems.append(f"{name}: bad expected_failures entry {entry!r}")
            seen.add(index)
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
            results.append(_ts_skip_result(name, engine))
            continue
        run_root = pathlib.Path(out_root) / name if out_root else None
        expect = {"expected_failures": spec.get("expected_failures") or [], "image": spec.get("image")}
        if engine in ("ts", "rust"):
            expect["engine"] = engine
        record, failures = _run_one(binary, spec, expect, run_root, skip_video, wait_timeout, engine=engine,
                                    profile="full")
        checked = assertions_mod.check_assertions(spec.get("assertions") or [], _assertion_context(record))
        failures += [c["message"] for c in checked if not c["passed"]]
        reference, ref_failures = _apply_reference(record, spec.get("reference"),
                                                   fixtures_root / "references",
                                                   update=update_references, skip=skip_reference)
        failures += ref_failures
        results.append({"id": name, "ok": not failures, "skipped": False, "failures": failures,
                        "assertions": checked, "reference": reference,
                        "meta": _summary_meta(record), "exports": record["exports"],
                        "document_path": record.get("document_path")})
    return {"kind": "fixtures", "binary": binary, "missing": missing, "results": results,
            "ok": all(r["ok"] for r in results) and not missing,
            "passed": sum(1 for r in results if r["ok"] and not r.get("skipped")),
            "skipped": sum(1 for r in results if r.get("skipped")), "total": len(results)}
