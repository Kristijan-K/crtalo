#!/usr/bin/env python3
"""Crtalo local drawing-quality benchmark harness (no CI, no model spend
unless explicitly confirmed). See bench/README.md and docs/features/bench.md.

Subcommands:
  validate                                  offline checks (prompts, examples, fixtures)
  examples [--only a,b] [--skip-video]      replay skill examples on an isolated service
  fixtures [--only a,b] [--update-references]
  perf [--sizes 100,500,1000,5000] [--repeat N] [--out FILE] [--update-baseline]
  quality plan [--only a,b] [--model-label X] [--out FILE]
  quality run --transport CMD --confirm-spend [--model-label X] [--only a,b]
  compare OLD.json NEW.json [--strict]
  image-compare A.png B.png [--tol N] [--max-share F]
"""
import argparse
import json
import pathlib
import shutil
import sys
import tempfile

HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parent
sys.path.insert(0, str(HERE))

from crtalo_bench import assertions as _assertions  # noqa: E402,F401  (re-exported for tests)
from crtalo_bench import images, perf as perf_mod, quality, runner, scorecard  # noqa: E402
from crtalo_bench.service import Service, default_binary  # noqa: E402


def scratch_root(out_arg, prefix):
    if out_arg:
        path = pathlib.Path(out_arg)
        path.mkdir(parents=True, exist_ok=True)
        return path
    parent = "/tmp/opencode" if pathlib.Path("/tmp/opencode").is_dir() else None
    return pathlib.Path(tempfile.mkdtemp(prefix=f"crtalo-bench-{prefix}-", dir=parent))


def read_json(path):
    return json.loads(pathlib.Path(path).read_text())


def write_json(path, data):
    path = pathlib.Path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(data, indent=2) + "\n")
    return path


def cmd_validate(args):
    problems = []
    prompts_path = HERE / "prompts.json"
    try:
        prompts = quality.load_prompts(prompts_path)
        problems += quality.validate_prompts(prompts)
    except Exception as exc:
        problems.append(f"prompts.json: {exc}")
    examples = runner.load_json_dir(ROOT / "skills/crtalo/examples")
    expectations = read_json(HERE / "expectations.json")
    problems += runner.validate_examples(examples, expectations,
                                         references_dir=HERE / "references")
    baseline = HERE / "baselines" / "perf.json"
    if baseline.exists():
        recorded = read_json(baseline).get("binary", "")
        if pathlib.Path(str(recorded)).is_absolute() or "/home/" in str(recorded):
            problems.append("baselines/perf.json: binary must be a base name, not an absolute path (it is committed)")
    fixtures = runner.load_fixtures(HERE / "fixtures")
    problems += runner.validate_fixtures(fixtures)
    # fixture reference presence is checked by validate_fixtures above
    if problems:
        print("VALIDATION FAILED:")
        for p in problems:
            print(f"  - {p}")
        return 1
    print(f"validate: OK ({len(prompts)} prompts, {len(examples)} examples, {len(fixtures)} fixtures)")
    if not runner._ts_runtime_available():
        print("  note: no bun/node on PATH; TS-engine examples/fixtures will be reported as explicit SKIPs at run time")
    return 0


def _only(text):
    return [s.strip() for s in text.split(",") if s.strip()] if text else None


def cmd_examples(args):
    binary = default_binary(args.binary)
    out = scratch_root(args.out, "examples")
    expectations = read_json(HERE / "expectations.json")
    summary = runner.run_examples(binary, ROOT / "skills/crtalo/examples", expectations,
                                  only=_only(args.only), out_root=out,
                                  skip_video=args.skip_video, wait_timeout=args.timeout,
                                  update_references=args.update_references,
                                  skip_reference=args.skip_reference)
    for r in summary["results"]:
        if r.get("skipped"):
            print(f"SKIP {r['id']}: {r.get('reason')}")
            continue
        mark = "PASS" if r["ok"] else "FAIL"
        engine = f" on {r['engine']}" if r.get("engine") else ""
        print(f"{mark} {r['id']}{engine}: {r['meta'].get('elements')} elements, "
              f"{r['meta'].get('looks')} looks, {r['meta'].get('seconds')}s")
        for f in r["failures"]:
            print(f"    {f}")
        ref = r.get("reference") or {}
        if ref.get("updated"):
            print(f"    reference updated: {ref['updated']} ({ref.get('bytes')} bytes)")
        elif ref.get("skipped"):
            print(f"    reference SKIPPED: {ref.get('reason')}")
    if summary["missing"]:
        print(f"missing examples: {summary['missing']}")
    print(f"examples: {summary['passed']} passed, {summary['skipped']} skipped, "
          f"{summary['total']} total; artefacts in {out}")
    write_json(out / "examples-summary.json", summary)
    return 0 if summary["ok"] else 1


def cmd_fixtures(args):
    binary = default_binary(args.binary)
    out = scratch_root(args.out, "fixtures")
    summary = runner.run_fixtures(binary, HERE / "fixtures", only=_only(args.only),
                                  out_root=out, skip_video=not args.include_video,
                                  wait_timeout=args.timeout,
                                  update_references=args.update_references,
                                  skip_reference=args.skip_reference)
    for r in summary["results"]:
        if r.get("skipped"):
            print(f"SKIP {r['id']}: {r.get('reason')}")
            continue
        mark = "PASS" if r["ok"] else "FAIL"
        failed_assertions = sum(1 for a in r.get("assertions") or [] if not a["passed"])
        print(f"{mark} {r['id']}: {failed_assertions} failed assertion(s)")
        for f in r["failures"]:
            print(f"    {f}")
    if summary["missing"]:
        print(f"missing fixtures: {summary['missing']}")
    print(f"fixtures: {summary['passed']} passed, {summary['skipped']} skipped, "
          f"{summary['total']} total; artefacts in {out}")
    write_json(out / "fixtures-summary.json", summary)
    return 0 if summary["ok"] else 1


def _parse_sizes(text):
    sizes = []
    for part in (text or "100,500,1000,5000").split(","):
        part = part.strip()
        if part:
            sizes.append(int(part))
    return sizes or list(perf_mod.SIZES)


def cmd_perf(args):
    binary = default_binary(args.binary)
    out = scratch_root(args.out, "perf")
    sizes = _parse_sizes(args.sizes)
    with Service(binary, out / "service") as service:
        result = perf_mod.run_perf(service, binary, out / "work", sizes=sizes, repeats=args.repeat)
    for size, r in sorted(result["results"].items(), key=lambda kv: int(kv[0])):
        print(f"{size}: seen={r['elements_seen']} build={r['build_ms']['median']}ms "
              f"get_state={r['get_state_ms']['median']}ms "
              f"export={r['export_ms']['median'] if r['export_ms'] else '-'}ms "
              f"doc={r['document_bytes']}B export_ok={r['export_ok']}")
    write_json(out / "perf.json", result)
    print(f"perf results: {out / 'perf.json'}")
    if args.update_baseline:
        target = pathlib.Path(args.update_baseline)
        write_json(target, result)
        print(f"baseline updated: {target}")
    if args.compare_baseline:
        baseline = read_json(args.compare_baseline)
        comparison = scorecard.compare_perf(baseline, result, ratio=args.regression_ratio)
        write_json(out / "perf-compare.json", comparison)
        for d in comparison["regressions"]:
            print(f"REGRESSION {d['elements']} {d['metric']}: {d['from_ms']}ms -> {d['to_ms']}ms ({d['note']})")
        for w in comparison["warnings"]:
            print(f"warning: {w}")
        if comparison["verdict"] == "regression" and args.strict:
            return 1
    return 0


def cmd_quality_plan(args):
    prompts = quality.load_prompts(HERE / "prompts.json")
    only = _only(args.only)
    selected = [p for p in prompts if not only or p.get("id") in only]
    missing = [n for n in (only or []) if n not in {p.get("id") for p in prompts}]
    if missing:
        print(f"unknown prompts: {missing}")
        return 1
    card = quality.plan_scorecard(selected, model_label=args.model_label)
    out = pathlib.Path(args.out) if args.out else scratch_root(None, "quality-plan") / "scorecard.json"
    write_json(out, card)
    print(f"planned {len(selected)} prompt(s); no model called. Scorecard: {out}")
    print("to execute for real: quality run --confirm-spend --transport '<your driver command>'")
    return 0


def cmd_quality_run(args):
    if not args.confirm_spend:
        print("refusing: a selected-model run spends model credits and needs --confirm-spend.\n"
              "The harness itself never calls a model; your transport command does, against an isolated service.",
              file=sys.stderr)
        return 2
    if not args.transport:
        print("refusing: --transport <cmd> is required (see bench/README.md for the contract)", file=sys.stderr)
        return 2
    prompts = quality.load_prompts(HERE / "prompts.json")
    only = _only(args.only)
    selected = [p for p in prompts if not only or p.get("id") in only]
    missing = [n for n in (only or []) if n not in {p.get("id") for p in prompts}]
    if missing:
        print(f"unknown prompts: {missing}")
        return 1
    binary = default_binary(args.binary)
    out = pathlib.Path(args.out) if args.out else scratch_root(None, "quality")
    out.mkdir(parents=True, exist_ok=True)
    entries = []
    with Service(binary, out / "service") as service:
        for prompt in selected:
            run_dir = out / prompt["id"]
            try:
                transcript, run_dir = quality.run_transport(service, prompt, args.transport, run_dir, timeout=args.timeout)
                entry = quality.score_transcript(service, prompt, transcript, run_dir)
            except Exception as exc:
                entry = {"prompt_id": prompt.get("id"), "category": prompt.get("category"),
                         "status": "failed", "error": str(exc),
                         "transcript_dir": str(run_dir)}
            entries.append(entry)
            print(f"{entry.get('status')} {prompt['id']}: "
                  f"completeness={((entry.get('completeness') or {}).get('score'))} "
                  f"tokens={'yes' if entry.get('tokens_available') else 'n/a'}")
    card = quality.scorecard_from_entries(entries, model_label=args.model_label)
    write_json(out / "scorecard.json", card)
    print(f"scorecard: {out / 'scorecard.json'}")
    return 0 if all(e.get("status") == "scored" for e in entries) else 1


def cmd_compare(args):
    old, new = read_json(args.old), read_json(args.new)
    comparison = scorecard.compare_any(old, new, ratio=args.regression_ratio)
    if args.out:
        write_json(args.out, comparison)
    for d in comparison.get("regressions") or []:
        print(f"REGRESSION {d}")
    for d in comparison.get("improvements") or []:
        print(f"improvement {d}")
    for w in comparison.get("warnings") or []:
        print(f"warning: {w}")
    print(f"verdict: {comparison['verdict']}")
    return 1 if (args.strict and comparison["verdict"] == "regression") else 0


def cmd_image_compare(args):
    result = images.compare_png(pathlib.Path(args.a), pathlib.Path(args.b), pixel_tolerance=args.tol)
    print(json.dumps(result, indent=2))
    return 1 if result["differing_share"] > args.max_share else 0


def main(argv=None):
    parser = argparse.ArgumentParser(prog="bench/run.py", description=__doc__.splitlines()[0])
    sub = parser.add_subparsers(dest="command", required=True)

    p = sub.add_parser("validate", help="offline checks; no service, no model")
    p.set_defaults(fn=cmd_validate)

    p = sub.add_parser("examples", help="replay skills examples on an isolated service")
    p.add_argument("--binary"); p.add_argument("--only"); p.add_argument("--out")
    p.add_argument("--skip-video", action="store_true", help="skip mp4/gif exports (recorded skipped)")
    p.add_argument("--update-references", action="store_true", help="regenerate bench/references PNGs from this run")
    p.add_argument("--skip-reference", action="store_true", help="skip reference comparison (recorded skipped, never silent)")
    p.add_argument("--timeout", type=float, default=180.0)
    p.set_defaults(fn=cmd_examples)

    p = sub.add_parser("fixtures", help="run deterministic bench fixtures")
    p.add_argument("--binary"); p.add_argument("--only"); p.add_argument("--out")
    p.add_argument("--include-video", action="store_true")
    p.add_argument("--skip-reference", action="store_true")
    p.add_argument("--update-references", action="store_true", help="regenerate reference PNGs from this run")
    p.add_argument("--timeout", type=float, default=180.0)
    p.set_defaults(fn=cmd_fixtures)

    p = sub.add_parser("perf", help="N shapes + N-1 connectors workloads (N=100,500,1000,5000)")
    p.add_argument("--binary"); p.add_argument("--sizes", default="100,500,1000,5000")
    p.add_argument("--repeat", type=int, default=1); p.add_argument("--out")
    p.add_argument("--update-baseline", help="write this run as the baseline JSON")
    p.add_argument("--compare-baseline", help="compare this run against a baseline JSON")
    p.add_argument("--strict", action="store_true", help="exit 1 on a perf regression")
    p.add_argument("--regression-ratio", type=float, default=1.25)
    p.set_defaults(fn=cmd_perf)

    p = sub.add_parser("quality", help="selected-model runs (opt-in only)")
    q = p.add_subparsers(dest="quality_command", required=True)
    qp = q.add_parser("plan", help="write scorecard skeletons; spends nothing")
    qp.add_argument("--only"); qp.add_argument("--model-label"); qp.add_argument("--out")
    qp.set_defaults(fn=cmd_quality_plan)
    qr = q.add_parser("run", help="execute via your transport; requires --confirm-spend")
    qr.add_argument("--transport"); qr.add_argument("--confirm-spend", action="store_true")
    qr.add_argument("--model-label"); qr.add_argument("--only"); qr.add_argument("--out")
    qr.add_argument("--binary"); qr.add_argument("--timeout", type=int, default=1800)
    qr.set_defaults(fn=cmd_quality_run)

    p = sub.add_parser("compare", help="compare two scorecards or perf baselines")
    p.add_argument("old"); p.add_argument("new"); p.add_argument("--out")
    p.add_argument("--strict", action="store_true")
    p.add_argument("--regression-ratio", type=float, default=1.25)
    p.set_defaults(fn=cmd_compare)

    p = sub.add_parser("image-compare")
    p.add_argument("a"); p.add_argument("b")
    p.add_argument("--tol", type=int, default=8); p.add_argument("--max-share", type=float, default=0.01)
    p.set_defaults(fn=cmd_image_compare)

    args = parser.parse_args(argv)
    return args.fn(args)


if __name__ == "__main__":
    raise SystemExit(main())
