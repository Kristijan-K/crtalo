"""Offline unit tests for the benchmark harness (no service, no model).

Run: python3 -m unittest discover -s bench -p 'test_*.py' -v
"""
import json
import pathlib
import sys
import tempfile
import unittest

HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parent
sys.path.insert(0, str(HERE))

from crtalo_bench import assertions, images, perf, quality, runner, scorecard  # noqa: E402
from crtalo_bench.service import corrections, substitute  # noqa: E402


class SubstituteTest(unittest.TestCase):
    def test_placeholders(self):
        ctx = {"drawing": "d1", "job": "j1", "folder": "/tmp/proj", "image": "/tmp/a.png", "revision": 7}
        out = substitute({"id": "$drawing", "revision": "$revision", "folder": "$folder",
                          "image": "$image", "nested": ["$job", "x-$drawing-y"]}, ctx)
        self.assertEqual(out, {"id": "d1", "revision": 7, "folder": "/tmp/proj",
                               "image": "/tmp/a.png", "nested": ["j1", "x-d1-y"]})


class AssertionsTest(unittest.TestCase):
    CTX = {"document": {"elements": [{"label": "Browser"}, {"label": "Web API"}]},
           "results": [{"result": {"engine": "ts", "value": {"count": 5}}}],
           "meta": {"looks": 2, "model_called": False}}

    def check(self, items):
        return assertions.check_assertions(items, self.CTX)

    def test_ops(self):
        results = self.check([
            {"path": "document.elements[*].label", "op": "contains", "value": "Browser"},
            {"path": "results[0].result.engine", "op": "eq", "value": "ts"},
            {"path": "results[0].result.value.count", "op": "ge", "value": 5},
            {"path": "results[-1].result.value.count", "op": "eq", "value": 5},
            {"path": "meta.looks", "op": "is_type", "value": "integer"},
            {"path": "meta.model_called", "op": "eq", "value": False},
            {"path": "meta.nope", "op": "exists"},
            {"path": "meta.nope", "op": "not_exists"},
        ])
        self.assertEqual([r["passed"] for r in results], [True] * 6 + [False, True])

    def test_bad_assertion_is_a_failure_not_a_crash(self):
        results = self.check([{"path": "meta.looks", "op": "frobnicate"}, {"bogus": 1}])
        self.assertEqual([r["passed"] for r in results], [False, False])


class ImagesTest(unittest.TestCase):
    def test_tiny_png_roundtrip_and_compare(self):
        with tempfile.TemporaryDirectory() as tmp:
            a = pathlib.Path(tmp) / "a.png"
            b = pathlib.Path(tmp) / "b.png"
            images.write_tiny_png(a)
            images.write_tiny_png(b)
            same = images.compare_png(a, b)
            self.assertEqual(same["differing_share"], 0.0)
            self.assertTrue(images.is_png(a))
            stats = images.png_stats(a)
            self.assertGreater(stats["ink_coverage"], 0.05)
            self.assertFalse(stats["blank"])
            images.write_tiny_png(b, block=(250, 250, 250))
            different = images.compare_png(a, b)
            self.assertGreater(different["differing_share"], 0.05)
            self.assertLessEqual(different["differing_share"], 1.0)

    def test_size_mismatch_is_total_difference(self):
        with tempfile.TemporaryDirectory() as tmp:
            a = pathlib.Path(tmp) / "a.png"; b = pathlib.Path(tmp) / "b.png"
            images.write_tiny_png(a, width=10, height=10)
            images.write_tiny_png(b, width=20, height=10)
            result = images.compare_png(a, b)
            self.assertFalse(result["same_size"])
            self.assertEqual(result["differing_share"], 1.0)


class ExamplesValidationTest(unittest.TestCase):
    EXPECTED = {
        "annotate-screenshot", "auto-layout-diagram", "auto-repair-loop", "background-loop-job",
        "checkout-plan", "checklist-finish", "cloud-architecture", "component-library",
        "dashboard-linked-charts", "feature-tour-scenes", "fox-sleeping", "handoff-decision",
        "import-diagrams", "inspector-repair", "large-document-bulk-edit", "login-sequence",
        "login-wireframe", "orders-erd", "presentation-five-slides", "sales-chart",
        "paused-run", "savepoint-search", "screenshot-pins-callouts", "script-restyle-existing",
        "script-rollback-recovery", "teapot-still-life", "timeline-milestones", "two-workspaces",
        "workspace-commit", "stamp-colours",
    }

    def test_all_shipped_examples_are_script_only_and_supply_folder(self):
        examples = runner.load_json_dir(ROOT / "skills/crtalo/examples")
        self.assertEqual(set(examples), self.EXPECTED)
        expectations = json.loads((HERE / "expectations.json").read_text())
        self.assertEqual(runner.validate_examples(examples, expectations, references_dir=HERE / "references"), [])
        for name, spec in examples.items():
            self.assertTrue(all(c["tool"] == "script" for c in spec["calls"]), name)
            creating = [c for c in spec["calls"] if runner._is_creating(c)]
            self.assertTrue(creating, name)
            self.assertIn("$folder", runner.script_code_text(creating[0]["arguments"]), name)
            # the folder rides only on the creating program: later calls continue the drawing by id
            for call in spec["calls"][1:]:
                if call is creating[0]:
                    continue
                self.assertNotIn("$folder", runner.script_code_text(call.get("arguments", {})), (name, call))

    def test_missing_folder_is_reported(self):
        spec = {"title": "t", "about": "a", "calls": [
            {"note": "n", "tool": "canvas_open", "arguments": {"title": "x"}}]}
        problems = runner.placeholder_problems(spec, "demo")
        self.assertTrue(any("$folder" in p for p in problems), problems)


class ScriptOnlyExamplesTest(unittest.TestCase):
    def test_a_direct_tool_call_in_an_example_is_reported(self):
        spec = {"title": "t", "about": "a", "calls": [
            {"note": "n", "tool": "shapes", "arguments": {"id": "$drawing", "revision": "$revision", "shapes": []}}]}
        problems = runner.validate_examples({"demo": spec}, {"demo": {"reference": {"png": "x.png"}}})
        self.assertTrue(any("is not a script call" in p for p in problems), problems)

    def test_code_as_lines_is_joined_like_a_string(self):
        self.assertEqual(runner.script_code_text({"code": ["a();", "return 1;"]}), "a();\nreturn 1;")
        self.assertEqual(runner.script_code_text({"code": "x"}), "x")

    def test_placeholders_are_substituted_longest_token_first(self):
        ctx = {"workspace": "w0", "workspace_1": "w1", "workspace_2": "w2", "drawing": "d", "revision": 9}
        out = substitute({"code": "crtalo.commit('$workspace_2'); $workspace; $drawing", "revision": "$revision"}, ctx)
        self.assertEqual(out, {"code": "crtalo.commit('w2'); w0; d", "revision": 9})
        self.assertEqual(substitute("$brand stays", ctx), "$brand stays")

    def test_a_misspelt_placeholder_is_refused_but_a_token_reference_is_not(self):
        self.assertEqual(runner.placeholder_problems({"title": "t", "about": "a", "calls": [
            {"tool": "script", "arguments": {"code": ["return crtalo.open({folder: '$folder'});"]}},
            {"tool": "script", "arguments": {"id": "$drawing", "revision": "$revision",
                                             "code": ["canvas.draw({fill: '$brand'});"]}}]}, "ok"), [])
        problems = runner.placeholder_problems({"title": "t", "about": "a", "calls": [
            {"tool": "script", "arguments": {"code": ["return crtalo.open({folder: '$folder'});", "$drawings"]}}]}, "typo")
        self.assertTrue(any("$drawings" in p for p in problems), problems)

    def test_the_creating_program_must_pass_the_folder(self):
        spec = {"title": "t", "about": "a", "calls": [
            {"note": "n", "tool": "script", "arguments": {"code": ["return crtalo.open({title: 'x'});"]}}]}
        problems = runner.placeholder_problems(spec, "demo")
        self.assertTrue(any("folder: '$folder'" in p for p in problems), problems)

    def test_a_script_answer_hands_on_its_drawing_workspace_and_job_revision(self):
        from crtalo_bench import service as svc
        ctx = {"revision": 0}
        svc._script_value_update(ctx, "return crtalo.open({folder: '$folder'});",
                                 {"id": "d1", "revision": 0, "document_path": "/x/d1.json"})
        self.assertEqual((ctx["drawing"], ctx["revision"]), ("d1", 0))
        svc._script_value_update(ctx, "return crtalo.workspace.begin({id: '$drawing'});", {"workspace": "ws-a"})
        svc._script_value_update(ctx, "return crtalo.workspace.begin({id: '$drawing'});", {"workspace": "ws-b"})
        self.assertEqual((ctx["workspace"], ctx["workspace_1"], ctx["workspace_2"]), ("ws-b", "ws-a", "ws-b"))
        svc._script_value_update(ctx, "return crtalo.wait({id: '$drawing'});",
                                 {"status": "succeeded", "result": {"revision": 7}})
        self.assertEqual(ctx["revision"], 7)
        svc._script_value_update(ctx, "return crtalo.wait({id: '$drawing'});",
                                 {"status": "running", "result": {"revision": 99}})
        self.assertEqual(ctx["revision"], 7)

    def test_a_video_export_is_recognised_in_either_quote_style(self):
        from crtalo_bench import service as svc
        self.assertTrue(svc.VIDEO_EXPORT.search("return crtalo.export({id: 'd', format: 'mp4'});"))
        self.assertTrue(svc.VIDEO_EXPORT.search('return crtalo.export({format: "gif"});'))
        self.assertFalse(svc.VIDEO_EXPORT.search("return crtalo.export({format: 'png'});"))


class ExampleReferencesTest(unittest.TestCase):
    def test_every_example_declares_a_compact_reference(self):
        expectations = json.loads((HERE / "expectations.json").read_text())
        for name, expect in expectations.items():
            ref = expect.get("reference") or {}
            path = HERE / "references" / ref.get("png", "")
            self.assertTrue(path.exists(), f"{name}: {path} missing")
            self.assertTrue(images.is_png(path), f"{name}: not a PNG")
            self.assertLessEqual(path.stat().st_size, runner.MAX_REFERENCE_BYTES, name)

    def test_missing_reference_is_reported(self):
        spec = {"title": "t", "about": "a", "calls": [
            {"note": "n", "tool": "canvas_open", "arguments": {"folder": "$folder"}}]}
        expect = {"reference": {"png": "nope.png"}}
        problems = runner._validate_expectation_bits("demo", spec, expect, references_dir=HERE / "references")
        self.assertTrue(any("missing" in p for p in problems), problems)

    def test_bad_expected_failure_index_is_reported(self):
        spec = {"calls": [{"tool": "canvas_open"}]}
        expect = {"reference": {"png": "x.png"}, "expected_failures": [{"index": 9}]}
        problems = runner._validate_expectation_bits("demo", spec, expect)
        self.assertTrue(any("expected_failures" in p for p in problems), problems)


class DualEngineExamplesTest(unittest.TestCase):
    """An example may declare ``engines``: the runner replays it once per
    engine under the same assertions and reference (component-library does,
    so its script calls are proven on the default TS engine and on Rust)."""

    def _record(self):
        return {"meta": {"elements": 3, "looks": 1, "seconds": 0.1},
                "calls": [{"index": 0, "tool": "script", "ok": True,
                           "skipped": False, "seconds": 0.1, "error": None}],
                "exports": [], "document_path": None, "service_version": "test"}

    def _run_with_mocks(self, ts_available, update_references=True):
        import unittest.mock as mock

        expectations = json.loads((HERE / "expectations.json").read_text())
        seen = {"engines": [], "expects": [], "updates": []}

        def fake_run_one(binary, spec, expect, run_root, skip_video, wait_timeout, engine=None, profile=None):
            seen["engines"].append(engine)
            seen["expects"].append(dict(expect))
            return self._record(), []

        def fake_reference(record, ref_spec, references_dir, update=False, skip=False):
            seen["updates"].append(update)
            info = {"png": (ref_spec or {}).get("png")}
            if update:
                info["updated"] = "reference.png"
            return info, []

        with tempfile.TemporaryDirectory() as tmp, \
                mock.patch.object(runner, "_run_one", fake_run_one), \
                mock.patch.object(runner, "_apply_reference", fake_reference), \
                mock.patch.object(runner, "_ts_runtime_available", lambda: ts_available):
            summary = runner.run_examples(
                "fake-binary", ROOT / "skills" / "crtalo" / "examples", expectations,
                only=["component-library"], out_root=pathlib.Path(tmp),
                update_references=update_references)
        return summary, seen

    def test_component_library_declares_both_engines(self):
        expectations = json.loads((HERE / "expectations.json").read_text())
        expect = expectations["component-library"]
        self.assertEqual(expect.get("engines"), ["rust", "ts"])
        self.assertNotIn("engine", expect)
        problems = runner._validate_expectation_bits(
            "component-library", {"calls": []}, expect,
            references_dir=HERE / "references")
        self.assertEqual(problems, [])

    def test_bad_engines_declaration_is_reported(self):
        for bad in ([], ["ts", "ts"], ["wasm"], "ts", ["ts", "rust", "any"]):
            expect = {"reference": {"png": "x.png"}, "engines": bad}
            problems = runner._validate_expectation_bits(
                "demo", {"calls": []}, expect)
            self.assertTrue(any("engines" in p for p in problems), (bad, problems))
        both = {"reference": {"png": "x.png"}, "engine": "rust", "engines": ["ts"]}
        problems = runner._validate_expectation_bits("demo", {"calls": []}, both)
        self.assertTrue(any("either engine or engines" in p for p in problems), problems)

    def test_run_examples_runs_once_per_engine_and_updates_reference_once(self):
        summary, seen = self._run_with_mocks(ts_available=True)
        self.assertEqual(seen["engines"], ["rust", "ts"])
        # Each engine run is checked as that engine (no leftover `engines`).
        for expect, engine in zip(seen["expects"], ["rust", "ts"]):
            self.assertEqual(expect.get("engine"), engine)
            self.assertNotIn("engines", expect)
        self.assertEqual(seen["updates"], [True, False])
        self.assertTrue(summary["ok"], summary)
        self.assertEqual([r["engine"] for r in summary["results"]], ["rust", "ts"])
        self.assertEqual({r["id"] for r in summary["results"]}, {"component-library"})
        self.assertEqual(summary["references_updated"], ["component-library"])

    def test_a_missing_ts_runtime_skips_only_the_ts_run(self):
        summary, seen = self._run_with_mocks(ts_available=False)
        self.assertEqual(seen["engines"], ["rust"])
        by_engine = {r.get("engine"): r for r in summary["results"]}
        self.assertFalse(by_engine["rust"]["skipped"])
        self.assertTrue(by_engine["ts"]["skipped"])
        self.assertIn("ts", by_engine["ts"]["reason"])
        self.assertTrue(summary["ok"], summary)


class ScreenshotFixtureTest(unittest.TestCase):
    """The screenshot example annotates a real staged app window, not the
    generated solid block: the fixture is a committed PNG under
    bench/fixtures, declared per example as an image name.
    """

    def test_screenshot_example_declares_the_staged_app_fixture(self):
        expectations = json.loads((HERE / "expectations.json").read_text())
        self.assertEqual(expectations["screenshot-pins-callouts"].get("image"), "app-screenshot.png")
        fixture = HERE / "fixtures" / "app-screenshot.png"
        self.assertTrue(fixture.exists(), fixture)
        self.assertTrue(images.is_png(fixture))
        width, height, _px = images.decode_png_file(fixture)
        self.assertEqual((width, height), (1120, 700))
        stats = images.png_stats(fixture)
        self.assertFalse(stats["blank"])
        # A real app window, not a two-colour block: many sampled colours.
        self.assertGreaterEqual(stats["sampled_distinct_colours"], 20)
        self.assertGreater(stats["ink_coverage"], 0.02)
        self.assertLess(stats["ink_coverage"], 0.8)

    def test_declared_image_is_staged_into_the_run_root(self):
        fixture = HERE / "fixtures" / "app-screenshot.png"
        with tempfile.TemporaryDirectory() as tmp:
            staged = runner._stage_example_image({"image": "app-screenshot.png"}, tmp)
            self.assertEqual(staged.name, "screenshot.png")
            self.assertEqual(staged.read_bytes(), fixture.read_bytes())
            # No declaration: the generated tiny block (annotate examples).
            tiny = runner._stage_example_image({}, pathlib.Path(tmp) / "other")
            width, height, _px = images.decode_png_file(tiny)
            self.assertEqual((width, height), (400, 240))

    def test_bad_image_declaration_is_reported(self):
        spec = {"calls": []}
        for bad in ("../secret.png", "missing-fixture.png", "not-a-png.jpg"):
            expect = {"reference": {"png": "x.png"}, "image": bad}
            problems = runner._validate_expectation_bits("demo", spec, expect)
            self.assertTrue(any("image" in p for p in problems), (bad, problems))

class ExpectedFailuresTest(unittest.TestCase):
    def _record(self, calls):
        return {"meta": {"elements": 3, "looks": 0, "model_called": False, "script_tool_listed": True},
                "document": {"elements": []}, "exports": [], "calls": calls}

    def _call(self, index, ok, error=None):
        return {"index": index, "tool": "script", "ok": ok, "error": error,
                "result": None if error else {}, "skipped": False}

    def test_declared_failure_passes_and_undeclared_fails(self):
        expect = {"expected_failures": [{"index": 1, "contains": "kept"}]}
        record = self._record([self._call(0, True), self._call(1, False, {"kept": True})])
        self.assertEqual(runner._check_expectations("demo", expect, record), [])
        undeclared = self._record([self._call(0, False, {"boom": 1})])
        failures = runner._check_expectations("demo", expect, undeclared)
        self.assertTrue(any("failed" in f for f in failures), failures)
        succeeded = self._record([self._call(0, True), self._call(1, True)])
        failures = runner._check_expectations("demo", expect, succeeded)
        self.assertTrue(any("did not happen" in f for f in failures), failures)

    def _finish_record(self, finishes):
        calls = [{"index": i, "tool": "finish", "ok": ok, "error": None,
                  "result": result, "skipped": False}
                 for i, (ok, result) in enumerate(finishes)]
        return {"meta": {"elements": 3, "looks": 0, "model_called": False,
                        "script_tool_listed": True},
                "document": {"elements": []}, "exports": [], "calls": calls}

    def test_must_finish_requires_finished_true(self):
        # Regression: a clean RPC whose result is finished=False (the
        # login-wireframe label_overlap before its fix) used to pass.
        expect = {"must_finish": True}
        record = self._finish_record([(True, {"finished": False, "warnings": [{"code": "label_overlap"}]})])
        failures = runner._check_expectations("demo", expect, record)
        self.assertTrue(any("must_finish" in f and "finished=False" in f for f in failures), failures)

    def test_must_finish_passes_when_finished_true(self):
        expect = {"must_finish": True}
        record = self._finish_record([(True, {"finished": True, "warnings": []})])
        self.assertEqual(runner._check_expectations("demo", expect, record), [])

    def test_must_finish_passes_after_corrected_retry(self):
        # First attempt refuses (finished=False), the fix lands, the retried
        # finish completes: the LAST finish result is what counts.
        expect = {"must_finish": True}
        record = self._finish_record([
            (True, {"finished": False, "warnings": [{"code": "text_clipped"}]}),
            (True, {"finished": True, "warnings": []}),
        ])
        self.assertEqual(runner._check_expectations("demo", expect, record), [])

    def test_must_finish_uses_the_last_finish_not_any(self):
        expect = {"must_finish": True}
        record = self._finish_record([
            (True, {"finished": True, "warnings": []}),
            (True, {"finished": False, "warnings": []}),
        ])
        failures = runner._check_expectations("demo", expect, record)
        self.assertTrue(any("must_finish" in f and "finished=False" in f for f in failures), failures)

    def test_must_finish_without_a_successful_finish_call_fails(self):
        expect = {"must_finish": True}
        for record in (self._finish_record([]),
                       self._finish_record([(False, None)]),
                       self._finish_record([(True, {"warnings": []})]),
                       self._finish_record([(True, None)])):
            failures = runner._check_expectations("demo", expect, record)
            self.assertTrue(any("must_finish" in f for f in failures), (record, failures))

    def test_script_calls_require_the_listed_tool(self):
        record = self._record([self._call(0, True)])
        record["meta"]["script_tool_listed"] = False
        failures = runner._check_expectations("demo", {}, record)
        self.assertTrue(any("CRTALO_SCRIPT" in f for f in failures), failures)


class BaselineTest(unittest.TestCase):
    def test_committed_baseline_has_no_absolute_binary_path(self):
        baseline = json.loads((HERE / "baselines" / "perf.json").read_text())
        self.assertFalse(pathlib.Path(baseline["binary"]).is_absolute(), baseline["binary"])
        self.assertNotIn("/home/", baseline["binary"])
        self.assertIn("N shapes + N-1 connectors", baseline["workload"])

    def test_binary_label_strips_directories(self):
        self.assertEqual(perf.binary_label("/home/someone/bin/crtalo"), "crtalo")
        self.assertEqual(perf.binary_label("crtalo"), "crtalo")


class FixturesValidationTest(unittest.TestCase):
    def test_fixtures_validate_and_cover_both_engines(self):
        specs = runner.load_fixtures(HERE / "fixtures")
        self.assertEqual(runner.validate_fixtures(specs), [])
        engines = {s.get("engine") for s in specs}
        self.assertTrue({None, "ts", "rust"} <= engines, engines)
        for spec in specs:
            self.assertTrue(spec.get("assertions"), spec["_name"])
            self.assertTrue(spec.get("reference"), spec["_name"])


class PromptsTest(unittest.TestCase):
    def test_prompts_are_fixed_and_valid(self):
        prompts = quality.load_prompts(HERE / "prompts.json")
        self.assertEqual(quality.validate_prompts(prompts), [])
        self.assertGreaterEqual(len(prompts), 8)
        categories = {p["category"] for p in prompts}
        self.assertTrue({"hand-drawing", "diagram", "chart"} <= categories)

    def test_plan_spends_nothing_and_scores_nothing(self):
        prompts = quality.load_prompts(HERE / "prompts.json")[:1]
        card = quality.plan_scorecard(prompts, model_label="demo")
        entry = card["entries"][0]
        self.assertEqual(entry["status"], "planned")
        self.assertIsNone(entry["tokens"])
        self.assertFalse(entry["tokens_available"])
        self.assertIsNone(entry["completeness"])


class CompletenessTest(unittest.TestCase):
    def test_scoring(self):
        document = {"elements": [
            {"kind": "rect", "label": "Browser"}, {"kind": "database", "label": "Orders DB"},
            {"kind": "rect", "label": "Web API"}]}
        expect = {"labels": ["browser", "Orders DB", "Missing"],
                  "kinds_min": {"database": 1, "rect": 2}, "element_min": 3,
                  "tools_min": {"shapes": 1}, "looks_min": 1, "export": "png"}
        meta = {"tool_counts": {"shapes": 1}, "looks": 1,
                "exports": [{"format": "png", "exists": True}]}
        result = scorecard.completeness(expect, document, meta)
        self.assertAlmostEqual(result["parts"]["labels"]["score"], 2 / 3, places=3)
        self.assertEqual(result["parts"]["kinds"]["score"], 1.0)
        self.assertEqual(result["parts"]["process"]["score"], 1.0)
        self.assertAlmostEqual(result["score"], 0.5 * 2 / 3 + 0.3 + 0.2, places=3)
        self.assertIn("Missing", result["parts"]["labels"]["missing"])


class RubricTest(unittest.TestCase):
    def test_merge_and_validation(self):
        template = {"a": {"label": "A", "score": None, "note": ""}, "b": {"label": "B", "score": None, "note": ""}}
        merged, mean = scorecard.merge_rubric(template, {"a": 5, "b": {"score": 3, "note": "ok"}})
        self.assertEqual(mean, 4.0)
        self.assertEqual(merged["b"]["note"], "ok")
        with self.assertRaises(ValueError):
            scorecard.merge_rubric(template, {"a": 9})
        with self.assertRaises(ValueError):
            scorecard.merge_rubric(template, {"zzz": 3})


class CorrectionsTest(unittest.TestCase):
    def test_edits_after_first_look(self):
        seq = ["canvas_open", "shapes", "look", "revise", "draw", "look", "finish"]
        self.assertEqual(corrections(seq), 2)
        self.assertEqual(corrections(["shapes", "draw"]), 0)


class PerfTest(unittest.TestCase):
    def test_workload_sizes(self):
        for n in (100, 500, 1000, 5000):
            canvas, shapes, arrows = perf.workload(n)
            self.assertEqual(len(shapes), n)
            self.assertEqual(len(arrows), n - 1)
            self.assertEqual(len({s["id"] for s in shapes}), n)
            self.assertGreater(canvas[0], 0)
            self.assertGreater(canvas[1], 0)

    def test_perf_regression_compare(self):
        old = {"kind": "perf", "machine": "m", "results": {"100": {"build_ms": {"median": 100.0}}}}
        new = {"kind": "perf", "machine": "m", "results": {"100": {"build_ms": {"median": 200.0}}}}
        comparison = scorecard.compare_perf(old, new)
        self.assertEqual(comparison["verdict"], "regression")
        same = scorecard.compare_perf(old, old)
        self.assertEqual(same["verdict"], "ok")


class CompareTest(unittest.TestCase):
    def _entry(self, score, seconds, warnings):
        return {"prompt_id": "p", "completeness": {"score": score},
                "seconds": seconds, "warning_count": warnings, "visual": {}}

    def test_scorecard_regression(self):
        old = {"kind": "scorecard", "entries": [self._entry(0.9, 10.0, 0)]}
        new = {"kind": "scorecard", "entries": [self._entry(0.7, 20.0, 4)]}
        comparison = scorecard.compare_scorecards(old, new)
        self.assertEqual(comparison["verdict"], "regression")
        metrics = {d["metric"] for d in comparison["regressions"]}
        self.assertTrue({"completeness", "seconds", "warnings"} <= metrics)

    def test_no_regression(self):
        old = {"kind": "scorecard", "entries": [self._entry(0.9, 10.0, 1)]}
        new = {"kind": "scorecard", "entries": [self._entry(0.92, 11.0, 1)]}
        self.assertEqual(scorecard.compare_scorecards(old, new)["verdict"], "ok")


if __name__ == "__main__":
    unittest.main()
