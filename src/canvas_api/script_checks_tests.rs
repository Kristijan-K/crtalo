//! Unit tests of the validation toolkit (script_checks.rs), on the Rust engine: each function, its
//! refusals, and the self-correction patterns of docs/next/script-workspaces.md section 4.

use super::*;
use crate::canvas_api::script::{self, Context, ScriptOutcome};
use crate::canvas_api::script_graph::{graph, strongly_connected};
use crate::canvas_api::testing::Recorder;
use crate::canvas_api::{Mode, Profile, Scope};
use crate::scene::{Bindings, Document, Element};
use std::sync::Arc;

fn headless() -> Draft {
    Draft::new(Document::default(), 0, Profile::Headless, Mode::Draw)
}

/// Runs a program on the Rust engine, the default in tests.
fn run(draft: &mut Draft, code: &str) -> ScriptOutcome {
    script::run_in(draft, code, &Context::default(), &mut Recorder::default())
}

fn ids_of(draft: &Draft) -> Vec<String> {
    draft
        .document
        .elements
        .iter()
        .map(|e| e.id.clone())
        .collect()
}

/// The ids of the boxes (not the arrows) a drawing holds.
fn boxes_of(draft: &Draft) -> Vec<String> {
    draft
        .document
        .elements
        .iter()
        .filter(|e| e.kind == "rect")
        .map(|e| e.id.clone())
        .collect()
}

/// A program's value, asserting the run succeeded.
fn value(draft: &mut Draft, code: &str) -> Value {
    let out = run(draft, code);
    assert!(out.ok, "{:?}", out.error);
    out.value
}

/// The error a program throws (the run must fail, uncaught).
fn fails(draft: &mut Draft, code: &str) -> String {
    let out = run(draft, code);
    assert!(!out.ok, "expected a failure, got {}", out.value);
    out.error
        .map(|e| e["message"].to_string())
        .unwrap_or_default()
}

const TWO_BOXES: &str = "canvas.shapes({shapes:[
    {id:'a', kind:'rect', at:[0,0], box:[120,60], label:'Start'},
    {id:'b', kind:'rect', at:[300,0], box:[120,60], label:'End'}],
    arrows:[{from:'a', to:'b'}]})";

// --- savepoints ------------------------------------------------------------------------------------

#[test]
fn try_layout_a_restore_then_layout_b_keeps_only_b() {
    let mut d = headless();
    let out = value(
        &mut d,
        "const sp = canvas.savepoint();
         canvas.shapes({shapes:[{id:'a1', kind:'rect', at:[0,0], box:[100,60]},
                                {id:'a2', kind:'rect', at:[200,0], box:[100,60]}]});
         canvas.restore(sp);
         canvas.shapes({shapes:[{id:'b1', kind:'rect', at:[0,0], box:[300,60]}]});
         return canvas.ids();",
    );
    assert_eq!(out, json!(["b1"]));
    assert_eq!(ids_of(&d), ["b1"]);
}

#[test]
fn diff_names_what_changed_since_a_savepoint() {
    let mut d = headless();
    value(
        &mut d,
        "canvas.shapes({shapes:[{id:'keep', kind:'rect', at:[0,0], box:[80,40]},
                                {id:'gone', kind:'rect', at:[200,0], box:[80,40]}]});",
    );
    let out = value(
        &mut d,
        "const sp = canvas.savepoint();
         canvas.revise({delete:['gone']});
         canvas.revise({move:[{ids:['keep'], by:[10,0]}]});
         canvas.shapes({shapes:[{id:'new', kind:'rect', at:[400,0], box:[80,40]}]});
         return canvas.diff(sp);",
    );
    assert_eq!(out["added"], json!(["new"]), "{out}");
    assert_eq!(out["modified"], json!(["keep"]), "{out}");
    assert_eq!(out["deleted"], json!(["gone"]), "{out}");
}

#[test]
fn restore_drops_later_savepoints_and_keeps_its_own() {
    let mut d = headless();
    let message = fails(
        &mut d,
        "const first = canvas.savepoint();
         const second = canvas.savepoint();
         canvas.restore(first);
         canvas.restore(first);
         canvas.restore(second);",
    );
    assert!(message.contains("no savepoint"), "{message}");
    assert!(message.contains("restore"), "{message}");
}

#[test]
fn a_savepoint_from_another_run_is_refused() {
    let mut d = headless();
    let id = value(&mut d, "return canvas.savepoint();");
    let text = id.as_str().unwrap().to_owned();
    assert!(text.starts_with("sp"), "{text}");
    // A new run has its own token, so the id from the run above names nothing here.
    let message = fails(&mut d, &format!("canvas.restore('{text}');"));
    assert!(message.contains("no savepoint"), "{message}");
}

#[test]
fn a_run_holds_at_most_sixty_four_savepoints() {
    let mut d = headless();
    let message = fails(
        &mut d,
        "for (let i = 0; i < 64; i++) canvas.savepoint();
         canvas.savepoint();",
    );
    assert!(message.contains("at most 64 savepoints"), "{message}");
}

#[test]
fn restore_rewinds_the_previews_the_run_kept() {
    let mut d = headless();
    let out = run(
        &mut d,
        "const sp = canvas.savepoint();
         canvas.look({});
         canvas.restore(sp);
         return 'done';",
    );
    assert!(out.ok, "{:?}", out.error);
    assert!(
        out.pictures.is_empty(),
        "a look after the savepoint was restored away"
    );
    // The calls are counted: the look was still made, the restore is not a refund.
    assert_eq!(out.calls, 3, "savepoint, look and restore are three calls");
}

// --- fixes and scores ------------------------------------------------------------------------------

#[test]
fn apply_fixes_reduces_the_score_of_a_clipped_label() {
    let mut d = headless();
    value(
        &mut d,
        "canvas.shapes({shapes:[{id:'tiny', kind:'rect', at:[40,40], box:[160,30], label:'Quarterly results', font_size:40}]});",
    );
    let out = value(
        &mut d,
        "const before = canvas.score({}).score;
         const report = canvas.inspect({min_severity:'blocking'});
         const applied = canvas.applyFixes(report.findings, {});
         const after = canvas.score({}).score;
         return { before, after, applied: applied.applied, errors: applied.errors };",
    );
    let before = out["before"].as_f64().unwrap();
    let after = out["after"].as_f64().unwrap();
    assert!(before > 0.0, "{out}");
    assert!(after < before, "score did not improve: {out}");
    assert!(out["applied"].as_u64().unwrap() >= 1, "{out}");
    assert_eq!(out["errors"], json!([]), "{out}");
}

#[test]
fn apply_fixes_takes_codes_skips_advice_and_does_not_stop_at_a_failure() {
    let mut d = headless();
    let out = value(
        &mut d,
        "const findings = [
           { code: 'advice', fix: { action: 'move it by hand' } },
           { code: 'wanted', fix: { tool: 'revise', delete: ['zz'] } },
           { code: 'wanted', fix: { tool: 'shapes', shapes: [{ id: 'extra', kind: 'rect', at: [0, 0], box: [50, 50] }] } },
           { code: 'unlisted', fix: { tool: 'shapes', shapes: [{ id: 'never', kind: 'rect', at: [0, 0], box: [50, 50] }] } },
         ];
         return canvas.applyFixes(findings, { codes: ['wanted', 'advice'] });",
    );
    assert_eq!(out["applied"], 1, "{out}");
    assert_eq!(out["errors"].as_array().unwrap().len(), 1, "{out}");
    assert_eq!(out["errors"][0]["tool"], "revise", "{out}");
    let skipped = out["skipped"].as_array().unwrap();
    assert!(
        skipped
            .iter()
            .any(|s| s["reason"].as_str().unwrap().starts_with("advice only")),
        "{out}"
    );
    assert!(skipped.iter().any(|s| s["code"] == "unlisted"), "{out}");
    assert_eq!(boxes_of(&d), ["extra"]);
}

#[test]
fn apply_fixes_skips_a_fix_outside_the_runs_claim_instead_of_forcing_it() {
    let mut doc = Document::default();
    // Element::new centres on the point it is given, so the top-left corner is set after it.
    for (id, x) in [("a", 0.0), ("b", 300.0)] {
        let mut e = Element::new("rect", 0.0, 0.0);
        e.id = id.into();
        (e.x, e.y, e.w, e.h) = (x, 0.0, 80.0, 40.0);
        doc.elements.push(e);
    }
    let mut d = Draft::new(doc, 0, Profile::Editor, Mode::Diagram);
    d.scope = Scope::everything().restricted_to(&["a".to_owned()]);
    let out = value(
        &mut d,
        "return canvas.applyFixes([
           { code: 'overlap', ids: ['b'], fix: { tool: 'revise', move: [{ ids: ['b'], by: [5, 5] }] } },
           { code: 'overlap', ids: ['a'], fix: { tool: 'revise', move: [{ ids: ['a'], by: [5, 5] }] } }
         ], {});",
    );
    assert_eq!(out["applied"], 1, "{out}");
    let skipped = out["skipped"].as_array().unwrap();
    assert_eq!(skipped.len(), 1, "{out}");
    assert!(
        skipped[0]["reason"]
            .as_str()
            .unwrap()
            .contains("outside this run's claim"),
        "{out}"
    );
    let b = d.element("b").unwrap();
    assert_eq!(
        (b.x, b.y),
        (300.0, 0.0),
        "the element outside the claim did not move"
    );
    let a = d.element("a").unwrap();
    assert_eq!(
        (a.x, a.y),
        (5.0, 5.0),
        "the element inside the claim did move"
    );
}

#[test]
fn score_counts_by_severity_and_code_with_weights_that_can_be_overridden() {
    let mut d = headless();
    value(
        &mut d,
        "canvas.shapes({shapes:[{id:'tiny', kind:'rect', at:[40,40], box:[160,30], label:'Quarterly results', font_size:40}]});",
    );
    let default = value(&mut d, "return canvas.score({});");
    assert!(default["score"].as_f64().unwrap() > 0.0, "{default}");
    assert_eq!(default["weights"]["blocking"], 10.0);
    let blocking = default["by_severity"]["blocking"].as_u64().unwrap();
    let only_blocking = value(
        &mut d,
        "return canvas.score({ weights: { blocking: 1, warning: 0, info: 0 } });",
    );
    assert_eq!(
        only_blocking["score"].as_f64().unwrap(),
        blocking as f64,
        "{only_blocking}"
    );
    let by_code = value(
        &mut d,
        "return canvas.score({ weights: { blocking: 0, warning: 0, info: 0, text_clipped: 7 } });",
    );
    let clipped = by_code["by_code"]["text_clipped"].as_u64().unwrap();
    assert_eq!(
        by_code["score"].as_f64().unwrap(),
        (7 * clipped) as f64,
        "{by_code}"
    );
}

#[test]
fn score_refuses_a_negative_or_non_numeric_weight() {
    let mut d = headless();
    let message = fails(&mut d, "canvas.score({ weights: { blocking: -1 } });");
    assert!(
        message.contains("must be a number, not negative"),
        "{message}"
    );
    let message = fails(&mut d, "canvas.score({ weights: [1, 2] });");
    assert!(message.contains("weights must be an object"), "{message}");
}

// --- checks ----------------------------------------------------------------------------------------

#[test]
fn expect_runs_each_check_kind_and_says_which_passed() {
    let mut d = headless();
    value(&mut d, TWO_BOXES);
    let out = value(
        &mut d,
        "const colour = canvas.element('a').style.stroke;
         return canvas.expect({ checks: [
           { check: 'ids_exist', ids: ['a', 'b'] },
           { check: 'ids_exist', ids: ['zz'], name: 'missing' },
           { check: 'arrow', from: 'a', to: 'b' },
           { check: 'arrow', from: 'b', to: 'a' },
           { check: 'inside', ids: ['a', 'b'], region: [-10, -10, 500, 100] },
           { check: 'inside', ids: ['a', 'b'], region: [0, 0, 100, 100] },
           { check: 'label_contains', id: 'a', text: 'start' },
           { check: 'label_contains', id: 'b', text: 'nope' },
           { check: 'colours_used', colours: [colour] },
           { check: 'colours_used', colours: ['#ff00ff'] },
           { check: 'no_codes', codes: ['text_clipped'] }
         ] });",
    );
    let checks = out["checks"].as_array().unwrap();
    let ok: Vec<bool> = checks.iter().map(|c| c["ok"].as_bool().unwrap()).collect();
    assert_eq!(
        ok,
        [
            true, false, true, false, true, false, true, false, true, false, true
        ],
        "{out}"
    );
    assert_eq!(out["passed"], false);
    assert_eq!(checks[1]["name"], "missing");
    assert!(checks[1]["detail"].as_str().unwrap().contains("zz"));
}

#[test]
fn expect_passes_when_every_check_holds() {
    let mut d = headless();
    value(&mut d, TWO_BOXES);
    let out = value(
        &mut d,
        "return canvas.expect({ checks: [{ check: 'arrow', from: 'a', to: 'b' }, { check: 'ids_exist', ids: ['a'] }] });",
    );
    assert_eq!(out["passed"], true, "{out}");
}

#[test]
fn an_unknown_check_kind_is_an_error_not_a_pass() {
    let mut d = headless();
    let message = fails(
        &mut d,
        "canvas.expect({ checks: [{ check: 'looks_nice' }] });",
    );
    assert!(message.contains("unknown check"), "{message}");
    assert!(message.contains("looks_nice"), "{message}");
    let message = fails(
        &mut d,
        "canvas.expect({ checks: [{ check: 'arrow', from: 'a' }] });",
    );
    assert!(message.contains("to must be text"), "{message}");
}

#[test]
fn the_checklist_is_saved_read_back_and_checked() {
    let mut d = headless();
    value(&mut d, TWO_BOXES);
    let saved = value(
        &mut d,
        "return canvas.spec.set({ checks: [{ check: 'arrow', from: 'a', to: 'b', name: 'flow' }] });",
    );
    assert_eq!(saved["saved"], true, "{saved}");
    let got = value(&mut d, "return canvas.spec.get();");
    assert_eq!(got["checks"][0]["name"], "flow", "{got}");
    let checked = value(&mut d, "return canvas.spec.check();");
    assert_eq!(checked["passed"], true, "{checked}");
    value(
        &mut d,
        "canvas.spec.set({ checks: [{ check: 'ids_exist', ids: ['nope'] }] });",
    );
    let failing = value(&mut d, "return canvas.spec.check();");
    assert_eq!(failing["passed"], false, "{failing}");
    value(&mut d, "canvas.spec.set(null);");
    assert_eq!(value(&mut d, "return canvas.spec.get();"), Value::Null);
}

#[test]
fn finish_refuses_while_the_checklist_fails_and_accepts_an_explicit_override() {
    use crate::canvas_api::call;
    let mut d = headless();
    value(&mut d, TWO_BOXES);
    value(
        &mut d,
        "canvas.spec.set({ checks: [{ check: 'ids_exist', ids: ['missing'] }] });",
    );
    let mut host = Recorder::default();
    let refused = call(&mut d, "finish", &json!({}), &mut host).value;
    assert_eq!(refused["finished"], false, "{refused}");
    assert!(
        refused["warnings"].to_string().contains("spec_failed"),
        "{refused}"
    );
    assert!(
        refused["warnings"].to_string().contains("missing: missing"),
        "{refused}"
    );
    let kept = call(
        &mut d,
        "finish",
        &json!({"accept": ["spec_failed"]}),
        &mut host,
    )
    .value;
    assert!(
        kept.get("accepted")
            .is_some_and(|a| a.to_string().contains("spec_failed")),
        "{kept}"
    );
    // Fixing the drawing (or the checklist) lets the gate pass.
    value(
        &mut d,
        "canvas.spec.set({ checks: [{ check: 'ids_exist', ids: ['a'] }] });",
    );
    let after = call(&mut d, "finish", &json!({}), &mut host).value;
    assert!(
        !after["warnings"].to_string().contains("spec_failed"),
        "{after}"
    );
}

// --- structure and text ----------------------------------------------------------------------------

#[test]
fn graph_reports_cycles_orphans_open_and_broken_connectors_and_components() {
    let mut doc = Document::default();
    for id in ["a", "b", "c", "lonely"] {
        let mut e = Element::new("rect", 0.0, 0.0);
        e.id = id.into();
        doc.elements.push(e);
    }
    let arrow = |id: &str, from: Option<&str>, to: Option<&str>| {
        let mut e = Element::new("arrow", 0.0, 0.0);
        e.id = id.into();
        e.bindings = Some(Bindings {
            start_id: from.map(str::to_owned),
            end_id: to.map(str::to_owned),
            ..Default::default()
        });
        e
    };
    doc.elements.push(arrow("ab", Some("a"), Some("b")));
    doc.elements.push(arrow("ba", Some("b"), Some("a")));
    doc.elements.push(arrow("bc", Some("b"), Some("c")));
    doc.elements
        .push(arrow("dangling", Some("c"), Some("gone")));
    doc.elements.push(arrow("open", None, None));
    let d = Draft::new(doc, 0, Profile::Headless, Mode::Diagram);
    let graph = graph(&d);
    assert_eq!(graph["orphans"], json!(["lonely"]), "{graph}");
    assert_eq!(graph["open"], json!(["open"]), "{graph}");
    assert_eq!(graph["broken"][0]["id"], "dangling", "{graph}");
    assert_eq!(graph["edges"].as_array().unwrap().len(), 3, "{graph}");
    assert_eq!(graph["cycles"], json!([["a", "b"]]), "{graph}");
    let components = graph["components"].as_array().unwrap();
    assert_eq!(components.len(), 2, "{graph}");
    assert_eq!(components[0], json!(["a", "b", "c"]), "{graph}");
    assert_eq!(components[1], json!(["lonely"]), "{graph}");
}

#[test]
fn strongly_connected_groups_a_loop_and_a_self_loop_apart_from_chains() {
    // 0 <-> 1 is a loop, 2 leads into 3, 3 loops on itself.
    let groups = strongly_connected(&[vec![1], vec![0], vec![3], vec![3]]);
    let mut sorted: Vec<Vec<usize>> = groups
        .into_iter()
        .map(|mut g| {
            g.sort_unstable();
            g
        })
        .collect();
    sorted.sort();
    assert_eq!(sorted, vec![vec![0, 1], vec![2], vec![3]]);
}

#[test]
fn texts_lists_every_label_with_its_id_and_box() {
    let mut d = headless();
    value(&mut d, TWO_BOXES);
    let out = value(&mut d, "return canvas.texts();");
    let texts: Vec<(&str, &str)> = out
        .as_array()
        .unwrap()
        .iter()
        .map(|t| (t["id"].as_str().unwrap(), t["text"].as_str().unwrap()))
        .collect();
    assert_eq!(texts, [("a", "Start"), ("b", "End")], "{out}");
    assert_eq!(out[0]["box"].as_array().unwrap().len(), 4);
}

// --- validation ------------------------------------------------------------------------------------

#[test]
fn validate_says_what_a_call_would_do_and_changes_nothing() {
    let mut d = headless();
    value(&mut d, TWO_BOXES);
    let before = Arc::clone(&d.document);
    let good = value(
        &mut d,
        "return canvas.validate('shapes', { shapes: [{ id: 'x', kind: 'rect', at: [0, 0], box: [50, 50] }] });",
    );
    assert_eq!(good["ok"], true, "{good}");
    let bad = value(
        &mut d,
        "return canvas.validate('shapes', { shapes: [{ id: 'x', kind: 'rect', at: 'nowhere' }] });",
    );
    assert_eq!(bad["ok"], false, "{bad}");
    assert!(
        !bad["problems"].as_array().unwrap().is_empty() || bad.get("error").is_some(),
        "{bad}"
    );
    // A service function is not a drawing tool; finish and generate_image have no dry run.
    let message = fails(&mut d, "return canvas.validate('open', {});");
    assert!(message.contains("not a drawing tool"), "{message}");
    let message = fails(&mut d, "return canvas.validate('finish', {});");
    assert!(message.contains("has no dry run"), "{message}");
    assert!(
        Arc::ptr_eq(&before, &d.document),
        "a dry run changed the drawing"
    );
    assert_eq!(boxes_of(&d), ["a", "b"]);
}

#[test]
fn help_lists_the_functions_and_describes_one_with_an_example() {
    let mut d = headless();
    let list = value(&mut d, "return canvas.help();");
    let names: Vec<&str> = list
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["name"].as_str().unwrap())
        .collect();
    for expected in [
        "shapes",
        "savepoint",
        "applyFixes",
        "spec.set",
        "handoff",
        "validate",
        "help",
        "erase",
    ] {
        assert!(names.contains(&expected), "help() lacks {expected}");
    }
    let one = value(&mut d, "return canvas.help('shapes');");
    assert_eq!(one["kind"], "tool", "{one}");
    assert!(
        one["example"]
            .as_str()
            .unwrap()
            .starts_with("canvas.shapes("),
        "{one}"
    );
    assert!(one["arguments"].is_object(), "{one}");
    let function = value(&mut d, "return canvas.help('applyFixes');");
    assert_eq!(function["kind"], "function", "{function}");
    let message = fails(&mut d, "canvas.help('nosuch');");
    assert!(
        message.contains("no canvas function named nosuch"),
        "{message}"
    );
}

#[test]
fn every_function_has_a_summary_and_a_program_example() {
    for function in registry::SCRIPT_FUNCTIONS {
        assert!(
            !function.summary.is_empty(),
            "{} has no summary",
            function.name
        );
        assert!(
            function.example.contains("canvas."),
            "{} has no canvas example",
            function.name
        );
    }
}

// --- handoff ---------------------------------------------------------------------------------------

#[test]
fn a_returned_handoff_ends_the_run_as_needs_decision_with_its_crop_pictures() {
    let mut d = headless();
    value(&mut d, TWO_BOXES);
    let out = run(
        &mut d,
        "return canvas.handoff({
           question: 'Shrink the labels or widen the page?',
           crops: [[0, 0, 200, 100], { x: 280, y: 0, w: 200, h: 100 }],
           findings: [{ code: 'text_clipped', ids: ['a'] }],
           tried: ['wrap at three lines']
         });",
    );
    assert!(out.ok, "{:?}", out.error);
    assert!(out.handoff.is_some());
    let answer = script::tool_result(&out, 7).value;
    assert_eq!(answer["status"], "needs_decision", "{answer}");
    assert_eq!(answer["question"], "Shrink the labels or widen the page?");
    assert_eq!(answer["crops"], 2, "{answer}");
    assert_eq!(answer["tried"][0], "wrap at three lines");
    assert_eq!(answer["findings"][0]["code"], "text_clipped");
    assert_eq!(script::tool_result(&out, 7).pictures.len(), 2);
    // The edits before the handoff are kept: the run ended well.
    assert_eq!(boxes_of(&d), ["a", "b"]);
}

#[test]
fn a_handoff_keeps_at_most_four_crops_and_counts_the_rest() {
    let mut d = headless();
    let out = run(
        &mut d,
        "const crops = [];
         for (let i = 0; i < 6; i++) crops.push([i * 10, 0, 10, 10]);
         return canvas.handoff({ question: 'Which one?', crops: crops });",
    );
    assert!(out.ok, "{:?}", out.error);
    let answer = script::tool_result(&out, 0).value;
    assert_eq!(answer["crops"], 4, "{answer}");
    assert_eq!(answer["crops_omitted"], 2, "{answer}");
}

#[test]
fn a_program_that_only_calls_handoff_is_not_a_decision() {
    let mut d = headless();
    let out = run(
        &mut d,
        "canvas.handoff({ question: 'Never returned' }); return 'went on';",
    );
    assert!(out.ok, "{:?}", out.error);
    assert!(out.handoff.is_none());
    assert_eq!(script::tool_result(&out, 0).value["status"], Value::Null);
}

// --- the bindings ----------------------------------------------------------------------------------

#[test]
fn the_validation_functions_are_bound_for_both_engines_and_the_registry_lists_them() {
    let names = registry::engine_tool_names();
    for flat in [
        "savepoint",
        "restore",
        "diff",
        "applyFixes",
        "score",
        "expect",
        "graph",
        "texts",
        "pixels",
        "handoff",
        "validate",
        "help",
    ] {
        assert!(names.contains(&flat), "canvas.{flat} is not bound");
    }
    assert!(
        !names.iter().any(|n| n.contains('.')),
        "nested names must not be flat bindings"
    );
    assert!(registry::script_callable("spec.set") && registry::script_callable("spec.check"));
    assert_eq!(positional("validate"), Some(&["tool", "args"][..]));
    assert_eq!(positional("applyFixes"), Some(&["findings", "options"][..]));
    assert_eq!(positional("spec.set"), Some(&["spec"][..]));
    assert_eq!(positional("savepoint"), None);
}

#[test]
fn spec_set_refuses_a_checklist_it_cannot_read_and_saves_nothing() {
    let mut d = headless();
    let message = fails(&mut d, "canvas.spec.set({ checks: [{ check: 'nope' }] });");
    assert!(message.contains("unknown check"), "{message}");
    assert!(d.spec.is_none());
    let big: String = (0..2_000)
        .map(|i| format!("{{check:'ids_exist', ids:['x{i}']}},"))
        .collect();
    let message = fails(&mut d, &format!("canvas.spec.set({{ checks: [{big}] }});"));
    assert!(
        message.contains("at most 200 checks") || message.contains("bytes"),
        "{message}"
    );
}

/// The examples of skills/crtalo/scripting.md marked "```js-example=<name>", as the guide gives them.
fn documented_examples() -> Vec<(String, String)> {
    let guide = include_str!("../../skills/crtalo/scripting.md");
    let mut found = Vec::new();
    let mut current: Option<(String, String)> = None;
    for line in guide.lines() {
        match current.as_mut() {
            None => {
                if let Some(name) = line.strip_prefix("```js-example=") {
                    current = Some((name.trim().to_owned(), String::new()));
                }
            }
            Some((name, code)) => {
                if line == "```" {
                    found.push((name.clone(), code.clone()));
                    current = None;
                } else {
                    code.push_str(line);
                    code.push('\n');
                }
            }
        }
    }
    found
}

#[test]
fn the_guides_toolkit_examples_run_as_written() {
    let examples = documented_examples();
    let names: Vec<&str> = examples.iter().map(|(n, _)| n.as_str()).collect();
    for expected in [
        "checks-try-fallback",
        "checks-repair-loop",
        "checks-checklist",
        "checks-handoff",
        "checks-reads",
    ] {
        assert!(
            names.contains(&expected),
            "scripting.md lacks the {expected} example"
        );
    }
    for (name, code) in &examples {
        let mut d = headless();
        if name == "checks-handoff" {
            // The handoff example asks about a clipped label, so the drawing has one.
            run(
                &mut d,
                "canvas.shapes({shapes:[{id:'tiny', kind:'rect', at:[40,40], box:[160,30], label:'Quarterly results', font_size:40}]});",
            );
        }
        let out = run(&mut d, code);
        assert!(out.ok, "{name}: {:?}", out.error);
        match name.as_str() {
            "checks-try-fallback" => {
                assert_eq!(out.value["fits"], true, "{name}: {}", out.value);
                assert_eq!(out.value["ids"], json!(["title"]), "{name}: {}", out.value);
            }
            "checks-repair-loop" => {
                assert_eq!(out.value["blocking_left"], 0, "{name}: {}", out.value);
                assert!(
                    out.value["passes"].as_u64().unwrap() >= 1,
                    "{name}: {}",
                    out.value
                );
            }
            "checks-checklist" => {
                assert_eq!(
                    out.value["passed"], false,
                    "{name}: the ids are missing: {}",
                    out.value
                );
                assert!(
                    d.spec.is_some(),
                    "{name}: the checklist is saved on the draft"
                );
            }
            "checks-handoff" => {
                assert!(out.handoff.is_some(), "{name}: the run stops to ask");
                assert!(
                    out.value.to_string().contains("__handoff"),
                    "{name}: {}",
                    out.value
                );
                let answer = script::tool_result(&out, 0).value;
                assert_eq!(answer["status"], "needs_decision", "{name}: {answer}");
            }
            "checks-reads" => {
                assert_eq!(out.value["dry_run_ok"], true, "{name}: {}", out.value);
                assert!(out.value["help"].is_string(), "{name}: {}", out.value);
            }
            _ => {}
        }
    }
}

#[test]
fn help_lists_and_describes_the_crtalo_service_functions() {
    // canvas.help must know crtalo.* (T1's service table) as well as the toolkit (T2's table).
    let mut d = headless();
    let list = value(&mut d, "return canvas.help();");
    let services: Vec<&str> = list
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["kind"] == "service")
        .filter_map(|e| e["name"].as_str())
        .collect();
    assert!(
        services.contains(&"crtalo.open") && services.contains(&"crtalo.preview.apply"),
        "{services:?}"
    );
    assert!(
        list.as_array()
            .unwrap()
            .iter()
            .any(|e| e["name"] == "spec.set"),
        "the toolkit is listed too"
    );
    let wait = value(&mut d, "return canvas.help('crtalo.wait');");
    assert_eq!(wait["kind"], "service", "{wait}");
    assert_eq!(wait["effect"], "read", "{wait}");
    assert!(
        wait["example"]
            .as_str()
            .unwrap()
            .starts_with("crtalo.wait("),
        "{wait}"
    );
    let open = value(&mut d, "return canvas.help('crtalo.open');");
    assert_eq!(open["effect"], "outside", "{open}");
    let missing = fails(&mut d, "return canvas.help('crtalo.nothing');");
    assert!(missing.contains("no crtalo function named"), "{missing}");
}
