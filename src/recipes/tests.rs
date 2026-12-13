//! Recipe library tests: every built-in resolves, validates, and actually
//! runs on both script engines; parameters are data, never code; saved
//! recipes round-trip safely and load without ever running.

use super::cli::cli_text;
use super::*;
use crate::canvas_api::testing::Recorder;
use crate::canvas_api::{Draft, Mode, Profile, script};
use crate::scene::{Document, Element, TableData};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;

fn by_id(id: &str) -> RecipeDefinition {
    builtin_recipes()
        .into_iter()
        .find(|d| d.id == id)
        .unwrap_or_else(|| panic!("no built-in {id}"))
}

fn tempdir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "crtalo-recipes-{tag}-{}",
        uuid::Uuid::new_v4().simple()
    ));
    std::fs::create_dir_all(&dir).expect("temp dir");
    dir
}

fn with_overrides(def: &RecipeDefinition, patch: Value) -> Value {
    let mut base = defaults(def);
    if let (Some(base_map), Some(patch_map)) = (base.as_object_mut(), patch.as_object()) {
        for (k, v) in patch_map {
            base_map.insert(k.clone(), v.clone());
        }
    }
    base
}

fn empty_draft() -> Draft {
    Draft::new(Document::default(), 0, Profile::Headless, Mode::Draw)
}

fn table_element(id: &str, rows: Vec<Vec<String>>) -> Element {
    let mut el = Element::new("table", 0.0, 0.0);
    el.id = id.into();
    (el.x, el.y, el.w, el.h) = (40.0, 40.0, 360.0, 160.0);
    el.table = Some(TableData {
        rows,
        header: true,
        row_ids: Vec::new(),
    });
    el
}

fn doc_with_table(id: &str, rows: Vec<Vec<String>>) -> Document {
    Document {
        elements: vec![table_element(id, rows)],
        ..Default::default()
    }
}

fn sales_rows() -> Vec<Vec<String>> {
    vec![
        vec!["Month".into(), "Sales".into(), "Returns".into()],
        vec!["Jan".into(), "10".into(), "2".into()],
        vec!["Feb".into(), "14".into(), "3".into()],
    ]
}

fn insert_on(
    def: &RecipeDefinition,
    params: &Value,
    engine: &str,
    document: Document,
) -> (RecipeRun, Draft) {
    script::force_engine(Some(engine));
    script::force_enabled(Some(true));
    let mut draft = Draft::new(document, 0, Profile::Headless, Mode::Draw);
    let mut host = Recorder::default();
    let run = insert_recipe(&mut draft, def, params, Placement::default(), &mut host)
        .unwrap_or_else(|e| panic!("resolve {}: {e}", def.id));
    script::force_engine(None);
    script::force_enabled(None);
    (run, draft)
}

fn run_code(code: &str, engine: &str, mut draft: Draft) -> (script::ScriptOutcome, Draft) {
    script::force_engine(Some(engine));
    script::force_enabled(Some(true));
    let outcome = script::run_in(
        &mut draft,
        code,
        &script::Context::default(),
        &mut Recorder::default(),
    );
    script::force_engine(None);
    script::force_enabled(None);
    (outcome, draft)
}

fn kind_counts(draft: &Draft) -> HashMap<String, usize> {
    let mut counts: HashMap<String, usize> = HashMap::new();
    for e in &draft.document.elements {
        *counts.entry(e.kind.clone()).or_default() += 1;
    }
    counts
}

fn all_text(draft: &Draft) -> String {
    let mut out = String::new();
    for e in &draft.document.elements {
        if let Some(label) = &e.label {
            out.push_str(label);
            out.push('\n');
        }
        if let Some(chart) = &e.chart {
            out.push_str(&chart.text);
            out.push('\n');
        }
        if let Some(timeline) = &e.timeline {
            out.push_str(&timeline.text);
            out.push('\n');
        }
        if let Some(table) = &e.table {
            for row in &table.rows {
                out.push_str(&row.join(" | "));
                out.push('\n');
            }
        }
    }
    out
}

fn version_of(program: &str) -> Option<String> {
    let output = Command::new(program).arg("--version").output().ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).to_string())
}

fn ts_available() -> bool {
    let mut candidates: Vec<String> = vec!["bun".into(), "node".into()];
    if let Some(home) = std::env::var_os("HOME") {
        candidates.push(
            Path::new(&home)
                .join(".bun/bin/bun")
                .to_string_lossy()
                .into(),
        );
        candidates.push(
            Path::new(&home)
                .join(".local/bin/node")
                .to_string_lossy()
                .into(),
        );
    }
    for program in &candidates {
        let Some(v) = version_of(program) else {
            continue;
        };
        let v = v.trim().trim_start_matches('v');
        let nums: Vec<u32> = v.split('.').filter_map(|p| p.parse().ok()).collect();
        let ok = if program.contains("bun") {
            nums.first()
                .is_some_and(|m| *m > 1 || (*m == 1 && nums.get(1).is_some_and(|n| *n >= 4)))
        } else {
            nums.first().is_some_and(|m| *m >= 24)
        };
        if ok {
            return true;
        }
    }
    false
}

#[test]
fn the_catalog_has_the_eleven_recipes_with_real_thumbnails() {
    let all = builtin_recipes();
    let ids: Vec<&str> = all.iter().map(|d| d.id.as_str()).collect();
    assert_eq!(ids, builtin_recipe_ids());
    assert_eq!(all.len(), 11);
    let mut titles = HashSet::new();
    for def in &all {
        assert!(
            titles.insert(def.title.clone()),
            "duplicate title {}",
            def.title
        );
        validate_definition(def).unwrap_or_else(|e| panic!("{}: {e}", def.id));
        let svg = thumbnail_svg(def).unwrap_or_else(|| panic!("{} has no thumbnail", def.id));
        assert!(is_svg(svg), "{} thumbnail is not SVG", def.id);
        let first_word = def
            .params
            .iter()
            .find(|p| p.name == "title")
            .and_then(|p| p.default.as_str())
            .unwrap_or("");
        let needle: String = first_word
            .chars()
            .filter(|c| c.is_alphanumeric())
            .take(3)
            .collect();
        assert!(
            !needle.is_empty() && svg.contains(&needle),
            "{} thumbnail misses its title",
            def.id
        );
    }
}

#[test]
fn defaults_validate_and_resolve_cleanly_for_every_recipe() {
    for def in builtin_recipes() {
        let params = defaults(&def);
        let normalized =
            validate_params(&def, &params).unwrap_or_else(|e| panic!("{} defaults: {e}", def.id));
        assert_eq!(
            normalized.as_object().map(|m| m.len()),
            Some(def.params.len()),
            "{}",
            def.id
        );
        let code = resolve(&def, &params, Placement::at(12.0, 34.0)).expect("resolve");
        assert!(code.starts_with("(function ()"), "{}", def.id);
        assert!(code.contains("var P = {"), "{}", def.id);
        assert!(!code.contains("{{"), "{} left a placeholder", def.id);
        assert!(code.chars().count() <= script::MAX_SOURCE, "{}", def.id);
    }
}

#[test]
fn every_recipe_runs_on_both_engines_and_makes_its_elements() {
    let mut engines = vec!["rust"];
    if ts_available() {
        engines.push("ts");
    } else {
        eprintln!("skipped ts engine leg: no bun 1.4+ or node 24+ on this machine");
    }
    for def in builtin_recipes() {
        for engine in &engines {
            let document = if def.id == "selected-table-to-linked-chart" {
                doc_with_table("sales", sales_rows())
            } else {
                Document::default()
            };
            let before: HashSet<String> = document.elements.iter().map(|e| e.id.clone()).collect();
            let (run, draft) = insert_on(&def, &defaults(&def), engine, document);
            assert!(
                run.ok,
                "{} on {engine}: {}",
                def.id,
                run.error.clone().unwrap_or_default()
            );
            assert_eq!(run.engine, *engine, "{}", def.id);
            assert!(!run.added_ids.is_empty(), "{} added nothing", def.id);
            for id in &run.added_ids {
                assert!(!before.contains(id), "{} reused id {id}", def.id);
            }
            let counts = kind_counts(&draft);
            let text = all_text(&draft);
            let has = |kind: &str| counts.get(kind).copied().unwrap_or(0) > 0;
            match def.id.as_str() {
                "three-tier-application" => {
                    assert!(
                        has("database") && counts["rect"] >= 3 && counts["arrow"] >= 4,
                        "{counts:?}"
                    );
                    assert!(text.contains("Presentation"), "{text}");
                }
                "event-driven-architecture" => {
                    assert!(counts["rect"] >= 6 && counts["arrow"] >= 5, "{counts:?}");
                    assert!(text.contains("order.created"), "{text}");
                }
                "salesforce-integration" => {
                    assert!(
                        has("database") && has("sticky") && counts["rect"] >= 5,
                        "{counts:?}"
                    );
                    assert!(text.contains("Opportunity"), "{text}");
                }
                "deployment-diagram" => {
                    assert_eq!(counts["lane"], 2, "{counts:?}");
                    assert!(counts["rect"] >= 6, "{counts:?}");
                }
                "slide-title" => assert!(text.contains("Quarterly review"), "{text}"),
                "slide-comparison" => assert!(text.contains("Verdict: start with A"), "{text}"),
                "metrics-dashboard" => {
                    assert!(has("chart"), "{counts:?}");
                    assert!(text.contains("North America"), "{text}");
                    assert!(text.contains("Sales by region (EUR k)"), "{text}");
                }
                "process-walkthrough" => {
                    assert_eq!(counts["ellipse"], 4, "{counts:?}");
                    assert_eq!(counts["rect"], 4, "{counts:?}");
                }
                "csv-to-dashboard" => {
                    assert!(has("chart") && has("table"), "{counts:?}");
                    let chart = draft
                        .document
                        .elements
                        .iter()
                        .find(|e| e.kind == "chart")
                        .and_then(|e| e.chart.as_ref())
                        .map(|c| c.text.clone())
                        .unwrap_or_default();
                    assert!(chart.contains("2025") && chart.contains("Q1"), "{chart}");
                }
                "selected-table-to-linked-chart" => {
                    assert!(has("chart") && has("arrow"), "{counts:?}");
                    let chart = draft
                        .document
                        .elements
                        .iter()
                        .find(|e| e.kind == "chart")
                        .and_then(|e| e.chart.as_ref())
                        .map(|c| c.text.clone())
                        .unwrap_or_default();
                    assert!(chart.contains("data_from sales"), "{chart}");
                }
                "timeline-from-events" => {
                    assert!(has("timeline"), "{counts:?}");
                    let source = draft
                        .document
                        .elements
                        .iter()
                        .find(|e| e.kind == "timeline")
                        .and_then(|e| e.timeline.as_ref())
                        .map(|t| t.text.clone())
                        .unwrap_or_default();
                    assert!(crate::timeline::parse(&source).is_ok(), "{source}");
                    assert!(source.contains("lane home Home"), "{source}");
                }
                other => panic!("unexpected recipe {other}"),
            }
        }
    }
}

#[test]
fn inserting_twice_gives_fresh_ids() {
    let def = by_id("three-tier-application");
    script::force_engine(Some("rust"));
    script::force_enabled(Some(true));
    let mut draft = empty_draft();
    let mut host = Recorder::default();
    let first = insert_recipe(
        &mut draft,
        &def,
        &defaults(&def),
        Placement::default(),
        &mut host,
    )
    .expect("first");
    let second = insert_recipe(
        &mut draft,
        &def,
        &defaults(&def),
        Placement::at(900.0, 0.0),
        &mut host,
    )
    .expect("second");
    script::force_engine(None);
    script::force_enabled(None);
    assert!(
        first.ok && second.ok,
        "{:?} {:?}",
        first.error,
        second.error
    );
    let a: HashSet<&str> = first.added_ids.iter().map(String::as_str).collect();
    let b: HashSet<&str> = second.added_ids.iter().map(String::as_str).collect();
    assert!(
        a.is_disjoint(&b),
        "id collision between inserts: {a:?} {b:?}"
    );
    assert!(a.len() == b.len());
}

#[test]
fn parameters_are_data_never_code() {
    let payload = "x\"; throw new Error('pwned'); // </script> \u{2028}tail";
    let def = by_id("slide-title");
    let params = with_overrides(&def, json!({"title": payload}));
    let code = resolve(&def, &params, Placement::default()).expect("resolve");
    assert!(
        !code.contains(payload),
        "payload reached the code raw:\n{code}"
    );
    assert!(
        code.contains("\\\"; throw new Error('pwned')"),
        "payload quote not escaped:\n{code}"
    );
    let (run, draft) = insert_on(&def, &params, "rust", Document::default());
    assert!(run.ok, "{}", run.error.unwrap_or_default());
    assert!(
        all_text(&draft).contains(payload),
        "label changed:\n{}",
        all_text(&draft)
    );

    // A newline inside a multi-line parameter stays inside its JSON string.
    let walk = by_id("process-walkthrough");
    let body = "Step one\n\"); throw new Error('pwned2'); //";
    let params = with_overrides(
        &walk,
        json!({"steps": [{"title": "Only step", "body": body}]}),
    );
    let code = resolve(&walk, &params, Placement::default()).expect("resolve");
    assert!(
        code.contains("\\\"); throw new Error('pwned2')"),
        "newline payload quote not escaped:\n{code}"
    );
    let (run, draft) = insert_on(&walk, &params, "rust", Document::default());
    assert!(run.ok, "{}", run.error.unwrap_or_default());
    assert!(all_text(&draft).contains(body), "{}", all_text(&draft));
}

#[test]
fn bad_parameters_are_refused_with_the_problem_named() {
    let cases: Vec<(&str, Value, &str)> = vec![
        (
            "three-tier-application",
            json!({"bogus": 1}),
            "unknown parameter",
        ),
        (
            "three-tier-application",
            json!({"database_kind": "cloud"}),
            "not one of",
        ),
        (
            "three-tier-application",
            json!({"accent": "blue"}),
            "colour",
        ),
        ("slide-title", json!({"slide_w": 100}), "at least 480"),
        ("slide-title", json!({"slide_w": 960.5}), "whole number"),
        ("slide-title", json!({"title": "two\nlines"}), "one line"),
        (
            "event-driven-architecture",
            json!({"producers": ["a", "b", "c", "d", "e", "f", "g"]}),
            "at most 6",
        ),
        (
            "event-driven-architecture",
            json!({"producers": []}),
            "at least one",
        ),
        (
            "metrics-dashboard",
            json!({"metrics": [{"label": "Revenue"}]}),
            "metrics[0].value: is required",
        ),
        (
            "metrics-dashboard",
            json!({"metrics": [{"label": "R", "value": "120"}]}),
            "expected a number",
        ),
        (
            "metrics-dashboard",
            json!({"metrics": [
                {"label": "North", "value": 186, "unit": "k"},
                {"label": "Europe", "value": 154, "unit": "k"},
                {"label": "Churn", "value": 2.1, "unit": "%"}
            ]}),
            "metrics[2].unit",
        ),
        (
            "csv-to-dashboard",
            json!({"csv": "Quarter,Sales\n"}),
            "at least one data row",
        ),
        (
            "csv-to-dashboard",
            json!({"category_column": 9}),
            "outside the CSV",
        ),
        (
            "csv-to-dashboard",
            json!({"csv": "Name,City\nAna,Oslo\nIvo,Split\n"}),
            "nothing to chart",
        ),
        (
            "timeline-from-events",
            json!({"events": [{"time": 2000, "verb": "event", "track": "ghost", "lane": "", "label": "Hi"}]}),
            "track ghost is not declared",
        ),
        (
            "timeline-from-events",
            json!({"events": [{"time": 2000, "verb": "start", "track": "ana", "lane": "", "label": "Go"}]}),
            "needs a lane",
        ),
        (
            "timeline-from-events",
            json!({"events": [
                {"time": 2000, "verb": "end", "track": "ana", "lane": "", "label": "Stop"},
                {"time": 2001, "verb": "start", "track": "ana", "lane": "home", "label": "Again"}
            ]}),
            "does not read",
        ),
        (
            "selected-table-to-linked-chart",
            json!({"table_id": "has space"}),
            "no spaces",
        ),
        (
            "selected-table-to-linked-chart",
            json!({"chart_type": "scatter"}),
            "not one of",
        ),
    ];
    for (id, patch, needle) in cases {
        let def = by_id(id);
        let params = with_overrides(&def, patch);
        match validate_params(&def, &params) {
            Ok(v) => panic!("{id} accepted bad params: {v}"),
            Err(RecipeError::Invalid(list)) => {
                let joined = list.join("; ");
                assert!(joined.contains(needle), "{id}: {joined} (wanted {needle})");
            }
            Err(other) => panic!("{id}: wrong error {other}"),
        }
    }
}

#[test]
fn placement_and_placeholders_are_checked() {
    let def = by_id("slide-title");
    let err = resolve(
        &def,
        &defaults(&def),
        Placement {
            at: [f64::NAN, 0.0],
            prefix: None,
        },
    )
    .expect_err("NaN placement");
    assert!(err.to_string().contains("placement"), "{err}");
    let err = resolve(
        &def,
        &defaults(&def),
        Placement {
            at: [0.0, 0.0],
            prefix: Some("has space".into()),
        },
    )
    .expect_err("space prefix");
    assert!(err.to_string().contains("prefix"), "{err}");

    let mut user = as_user_recipe(&def, "Broken template");
    user.template = "canvas.shapes({ shapes: [{ id: 'x_root', kind: 'rect', at: P._at, box: [10, 10], label: {{nope}} }] });".into();
    let err = validate_definition(&user).expect_err("unknown placeholder must fail validation");
    assert!(err.to_string().contains("nope"), "{err}");
    let err = resolve(&user, &defaults(&user), Placement::default())
        .expect_err("resolve must refuse too");
    assert!(err.to_string().contains("nope"), "{err}");
}

#[test]
fn user_recipe_round_trips_and_bad_files_are_skipped_not_run() {
    let dir = tempdir("user");
    let base = by_id("three-tier-application");
    let mut mine = as_user_recipe(&base, "My shop tiers");
    mine.template = "canvas.shapes({ shapes: [{ id: 'u_root', kind: 'rect', at: P._at, box: [120, 60], label: {{title}} }] });".into();
    mine.title = "My shop tiers".into();
    let saved = save_user_recipe(&dir, &mine).expect("save");
    assert_eq!(saved, "my-shop-tiers");

    let (listed, warnings) = list_user_recipes(&dir);
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].title, "My shop tiers");
    assert_eq!(listed[0].source, RecipeSource::User);
    let loaded = load_user_recipe(&dir, &saved).expect("load");
    assert_eq!(loaded.params.len(), mine.params.len());

    let code = resolve_by_id(
        &saved,
        &json!({"title": "Shop \"front\""}),
        Placement::default(),
        Some(&dir),
    )
    .expect("resolve saved");
    let (outcome, draft) = run_code(&code, "rust", empty_draft());
    assert!(outcome.ok, "{:?}", outcome.error);
    assert!(
        all_text(&draft).contains("Shop \"front\""),
        "{}",
        all_text(&draft)
    );

    // A corrupt file beside it is skipped with a warning, never executed.
    std::fs::write(dir.join("zzz.recipe.json"), "{not json").expect("write corrupt");
    let (listed, warnings) = list_user_recipes(&dir);
    assert_eq!(listed.len(), 1);
    assert_eq!(warnings.len(), 1);
    assert!(warnings[0].contains("zzz.recipe.json"), "{}", warnings[0]);

    // Refusals: built-in source, built-in id, bad slug, missing on delete.
    assert!(
        save_user_recipe(&dir, &base).is_err(),
        "built-in source saved"
    );
    let mut clash = as_user_recipe(&base, "Slide title");
    clash.id = "slide-title".into();
    let err = save_user_recipe(&dir, &clash).expect_err("built-in id must be refused");
    assert!(err.to_string().contains("built-in"), "{err}");
    let mut bad_slug = as_user_recipe(&base, "Fine title");
    bad_slug.id = "Bad Slug".into();
    assert!(save_user_recipe(&dir, &bad_slug).is_err(), "bad slug saved");
    delete_user_recipe(&dir, &saved).expect("delete");
    assert!(load_user_recipe(&dir, &saved).is_err());
    assert!(
        delete_user_recipe(&dir, "slide-title").is_err(),
        "deleted a built-in"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn as_user_recipe_derives_a_slug_and_keeps_parameters() {
    let base = by_id("metrics-dashboard");
    let copy = as_user_recipe(&base, "  My KPIs! 2026 ");
    assert_eq!(copy.id, "my-kpis-2026");
    assert_eq!(copy.title, "My KPIs! 2026");
    assert_eq!(copy.source, RecipeSource::User);
    assert_eq!(copy.params, base.params);
    assert_eq!(copy.template, base.template);
    validate_definition(&copy).expect("copy validates");
}

#[test]
fn selected_table_resolution_pins_the_table_and_checks_the_data() {
    let def = by_id("selected-table-to-linked-chart");
    let document = doc_with_table("sales", sales_rows());

    let params = table_chart_params(&document, "sales", "bar", "Sales").expect("params");
    assert_eq!(params["table_id"], json!("sales"));
    assert_eq!(
        linked_chart_source("sales", "bar", "Sales"),
        "chart bar\ntitle Sales\nlabels values\ndata_from sales\n"
    );

    // Empty table_id with exactly one table in the document pins it.
    let code =
        resolve_for_document(&def, &json!({}), Placement::default(), Some(&document)).expect("pin");
    assert!(
        code.contains("\"table_id\":\"sales\""),
        "{}",
        &code[..200.min(code.len())]
    );
    let (outcome, draft) = run_code(
        &code,
        "rust",
        Draft::new(document.clone(), 0, Profile::Headless, Mode::Draw),
    );
    assert!(outcome.ok, "{:?}", outcome.error);
    let chart = draft
        .document
        .elements
        .iter()
        .find(|e| e.kind == "chart")
        .and_then(|e| e.chart.as_ref())
        .map(|c| c.text.clone())
        .unwrap_or_default();
    assert!(chart.contains("data_from sales"), "{chart}");

    // Two tables and no choice: refuse and name them.
    let mut two = document.clone();
    two.elements.push(table_element("other", sales_rows()));
    let err = resolve_for_document(&def, &json!({}), Placement::default(), Some(&two))
        .expect_err("must choose");
    assert!(
        err.to_string().contains("sales") && err.to_string().contains("other"),
        "{err}"
    );

    // No table at all.
    let err = resolve_for_document(
        &def,
        &json!({}),
        Placement::default(),
        Some(&Document::default()),
    )
    .expect_err("no table");
    assert!(err.to_string().contains("no ordinary table"), "{err}");

    // ERD and non-numeric tables are explained, not linked blindly.
    let mut erd = table_element("erd", sales_rows());
    erd.table.as_mut().expect("table").row_ids = vec!["t".into(), "a".into(), "b".into()];
    let erd_doc = Document {
        elements: vec![erd],
        ..Default::default()
    };
    let err = table_chart_params(&erd_doc, "erd", "bar", "X").expect_err("ERD must refuse");
    assert!(err.to_string().contains("ERD"), "{err}");

    let wordy = doc_with_table(
        "words",
        vec![
            vec!["Month".into(), "Sales".into()],
            vec!["Jan".into(), "lots".into()],
        ],
    );
    let err = table_chart_params(&wordy, "words", "bar", "X").expect_err("words must refuse");
    assert!(err.to_string().contains("not a number"), "{err}");

    assert!(matches!(
        table_chart_params(&document, "missing", "bar", "X"),
        Err(RecipeError::NotFound(_))
    ));
}

#[test]
fn linked_chart_finds_a_grouped_table_by_id_scan() {
    // Imported tables carry a group, so they never appear in the state
    // summary's element list; the template must find them by scanning ids.
    let def = by_id("selected-table-to-linked-chart");
    let mut table = table_element("sales", sales_rows());
    table.group = Some("group_abc".into());
    let document = Document {
        elements: vec![table],
        ..Default::default()
    };
    for engine in ["rust", "ts"] {
        if engine == "ts" && !ts_available() {
            continue;
        }
        let (run, draft) = insert_on(&def, &defaults(&def), engine, document.clone());
        assert!(
            run.ok,
            "{engine}: {}",
            run.error.clone().unwrap_or_default()
        );
        let chart = draft
            .document
            .elements
            .iter()
            .find(|e| e.kind == "chart")
            .and_then(|e| e.chart.as_ref())
            .map(|c| c.text.clone())
            .unwrap_or_default();
        assert!(chart.contains("data_from sales"), "{engine}: {chart}");
    }
}

#[test]
fn csv_parsing_handles_quotes_and_refuses_open_ones() {
    let rows =
        parse_csv_rows("Name,Note\nAna,\"said \"\"hi\"\", twice\"\nIvo,plain\n").expect("parse");
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[1][1], "said \"hi\", twice");
    assert!(parse_csv_rows("a,b\n\"open,2\n").is_err());
    assert_eq!(cell_number("$1,200"), Some(1200.0));
    assert_eq!(cell_number("12%"), Some(12.0));
    assert_eq!(cell_number("lots"), None);
    assert_eq!(cell_number(""), None);
}

#[test]
fn cli_lists_shows_resolves_exports_and_imports_without_running() {
    let dir = tempdir("cli-user");
    let out_dir = tempdir("cli-thumbs");

    let listed: Value = serde_json::from_str(
        &cli_text(&[
            "list".into(),
            "--json".into(),
            "--dir".into(),
            dir.to_string_lossy().into(),
        ])
        .expect("list"),
    )
    .expect("list json");
    assert_eq!(listed["recipes"].as_array().map(Vec::len), Some(11));

    let shown = cli_text(&[
        "show".into(),
        "slide-title".into(),
        "--json".into(),
        "--dir".into(),
        dir.to_string_lossy().into(),
    ])
    .expect("show");
    assert!(shown.contains("\"slide_w\""), "{shown}");

    let defs = cli_text(&[
        "defaults".into(),
        "metrics-dashboard".into(),
        "--dir".into(),
        dir.to_string_lossy().into(),
    ])
    .expect("defaults");
    let parsed: Value = serde_json::from_str(&defs).expect("defaults json");
    assert_eq!(parsed["metrics"].as_array().map(Vec::len), Some(4));

    let code = cli_text(&[
        "resolve".into(),
        "three-tier-application".into(),
        "--at".into(),
        "10,20".into(),
        "--dir".into(),
        dir.to_string_lossy().into(),
    ])
    .expect("resolve");
    assert!(
        code.contains("\"_at\":[10.0,20.0]"),
        "{}",
        &code[..160.min(code.len())]
    );

    let thumbs = cli_text(&[
        "thumbs".into(),
        out_dir.to_string_lossy().into(),
        "--dir".into(),
        dir.to_string_lossy().into(),
    ])
    .expect("thumbs");
    assert!(thumbs.contains("wrote 11"), "{thumbs}");
    let files: Vec<_> = std::fs::read_dir(&out_dir)
        .expect("read thumbs")
        .filter_map(Result::ok)
        .collect();
    assert_eq!(files.len(), 11);

    // Import a saved recipe file under a different name; it lands in --dir.
    let seed = tempdir("cli-seed");
    let mine = as_user_recipe(&by_id("slide-title"), "Imported deck");
    save_user_recipe(&seed, &mine).expect("seed save");
    let seed_file = seed.join("renamed-anywhere.json");
    std::fs::copy(seed.join("imported-deck.recipe.json"), &seed_file).expect("copy seed");
    let imported = cli_text(&[
        "import".into(),
        seed_file.to_string_lossy().into(),
        "--dir".into(),
        dir.to_string_lossy().into(),
    ])
    .expect("import");
    assert!(imported.contains("imported-deck"), "{imported}");
    let listed2 =
        cli_text(&["list".into(), "--dir".into(), dir.to_string_lossy().into()]).expect("list2");
    assert!(listed2.contains("imported-deck"), "{listed2}");

    // A broken import is refused and nothing is saved.
    let broken = seed.join("broken.json");
    std::fs::write(
        &broken,
        "{\"format\":\"crtalo-recipe/1\",\"id\":\"broken one\"}",
    )
    .expect("write broken");
    assert!(
        cli_text(&[
            "import".into(),
            broken.to_string_lossy().into(),
            "--dir".into(),
            dir.to_string_lossy().into()
        ])
        .is_err()
    );

    // validate prints normalized params and refuses bad ones.
    let params_file = seed.join("params.json");
    std::fs::write(&params_file, "{\"slide_w\": 100}").expect("write params");
    let err = cli_text(&[
        "validate".into(),
        "slide-title".into(),
        "--params".into(),
        params_file.to_string_lossy().into(),
        "--dir".into(),
        dir.to_string_lossy().into(),
    ])
    .expect_err("validate must refuse");
    assert!(err.contains("at least 480"), "{err}");

    assert!(
        run_cli(&["something-else".into()]).is_none(),
        "foreign command claimed"
    );
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&out_dir);
    let _ = std::fs::remove_dir_all(&seed);
}

/// Estimated rendered width of a line of sans text: the Rust mirror of the
/// __tw helper the templates size their gaps with.
fn est_text_width(s: &str, size: f32) -> f32 {
    let mut w = 0.0f32;
    for c in s.chars() {
        let f = match c {
            ' ' | 'i' | 'l' | 'j' | '.' | ',' | ':' | ';' | '\'' | '!' | '|' => 0.30,
            'm' | 'w' | 'M' | 'W' | '@' | '%' => 0.86,
            'A'..='Z' => 0.68,
            '0'..='9' => 0.60,
            '-' | '/' | '_' | '(' | ')' | '+' => 0.38,
            _ => 0.56,
        };
        w += f * size;
    }
    (w * 1.12).ceil()
}

/// Word-wrapped lines at an estimated width, mirroring __wrap.
fn est_wrap_lines(s: &str, max_w: f32, size: f32) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for para in s.split('\n') {
        let mut line = String::new();
        for word0 in para.split(' ') {
            if word0.is_empty() {
                continue;
            }
            let mut word = word0.to_string();
            while est_text_width(&word, size) > max_w && word.chars().count() > 1 {
                let count = word.chars().count();
                let mut cut = 1usize;
                while cut < count
                    && est_text_width(&word.chars().take(cut + 1).collect::<String>(), size)
                        <= max_w
                {
                    cut += 1;
                }
                let split = word
                    .char_indices()
                    .nth(cut)
                    .map(|(i, _)| i)
                    .unwrap_or(word.len());
                if !line.is_empty() {
                    out.push(std::mem::take(&mut line));
                }
                out.push(word[..split].to_string());
                word = word[split..].to_string();
            }
            if line.is_empty() {
                line = word;
            } else if est_text_width(&format!("{line} {word}"), size) <= max_w {
                line = format!("{line} {word}");
            } else {
                out.push(std::mem::take(&mut line));
                line = word;
            }
        }
        out.push(line);
    }
    out
}

fn e_rect(e: &Element) -> (f32, f32, f32, f32) {
    (e.x, e.y, e.w, e.h)
}

fn overlap_area(a: (f32, f32, f32, f32), b: (f32, f32, f32, f32)) -> f32 {
    let w = (a.0 + a.2).min(b.0 + b.2) - a.0.max(b.0);
    let h = (a.1 + a.3).min(b.1 + b.3) - a.1.max(b.1);
    if w > 0.0 && h > 0.0 { w * h } else { 0.0 }
}

fn contains_rect(outer: (f32, f32, f32, f32), inner: (f32, f32, f32, f32)) -> bool {
    inner.0 >= outer.0 - 1.0
        && inner.1 >= outer.1 - 1.0
        && inner.0 + inner.2 <= outer.0 + outer.2 + 1.0
        && inner.1 + inner.3 <= outer.1 + outer.3 + 1.0
}

/// Layout problems in one inserted recipe document: boxes overlapping boxes
/// (unless one contains the other, as a lane holds its services or a slide
/// holds its cards), text lines crossing a box they are not inside, text
/// lines crossing each other, multi-line titles where one line was asked
/// for, and connector labels whose estimated rendered rectangle touches any
/// box. Connector labels are drawn centred on the shaft midpoint, sized
/// 13px and wrapped at 180px wide, as the renderer sets them.
fn layout_problems(elements: &[Element], titles_one_line: bool) -> Vec<String> {
    const BOXES: [&str; 8] = [
        "rect", "database", "chart", "table", "timeline", "lane", "sticky", "ellipse",
    ];
    let mut problems = Vec::new();
    let boxes: Vec<&Element> = elements
        .iter()
        .filter(|e| BOXES.contains(&e.kind.as_str()))
        .collect();
    let texts: Vec<&Element> = elements.iter().filter(|e| e.kind == "text").collect();
    for (i, a) in boxes.iter().enumerate() {
        for b in &boxes[i + 1..] {
            let (ra, rb) = (e_rect(a), e_rect(b));
            if overlap_area(ra, rb) > 1.0 && !contains_rect(ra, rb) && !contains_rect(rb, ra) {
                problems.push(format!("boxes {} and {} overlap", a.id, b.id));
            }
        }
    }
    for t in &texts {
        let size = t.style.font_size.unwrap_or(14.0);
        let multi_line_body = t.label.as_deref().is_some_and(|s| s.contains('\n'));
        if titles_one_line && !multi_line_body && t.h > size * 2.0 + 1.0 {
            problems.push(format!(
                "text {} wrapped to more than one line (h={})",
                t.id, t.h
            ));
        }
        for b in &boxes {
            if overlap_area(e_rect(t), e_rect(b)) > 1.0 && !contains_rect(e_rect(b), e_rect(t)) {
                problems.push(format!("text {} crosses box {}", t.id, b.id));
            }
        }
    }
    for (i, a) in texts.iter().enumerate() {
        for b in &texts[i + 1..] {
            if overlap_area(e_rect(a), e_rect(b)) > 1.0 {
                problems.push(format!("texts {} and {} overlap", a.id, b.id));
            }
        }
    }
    for e in elements {
        if e.kind != "arrow" {
            continue;
        }
        let Some(label) = e.label.as_deref().filter(|s| !s.is_empty()) else {
            continue;
        };
        let mut lines = est_wrap_lines(label, 180.0, 13.0);
        lines.truncate(8);
        let lw = lines
            .iter()
            .map(|l| est_text_width(l, 13.0))
            .fold(1.0f32, f32::max);
        let lh = lines.len() as f32 * 13.0 * 1.4;
        let cx = e.x + e.w / 2.0;
        let cy = e.y + e.h / 2.0;
        let label_rect = (cx - lw / 2.0, cy - lh / 2.0, lw, lh);
        for b in &boxes {
            if overlap_area(label_rect, e_rect(b)) > 1.0 {
                problems.push(format!(
                    "label of {} ({label:?}) touches box {}",
                    e.id, b.id
                ));
            }
        }
    }
    problems
}

#[test]
fn default_recipe_layouts_keep_every_label_clear() {
    for def in builtin_recipes() {
        let document = if def.id == "selected-table-to-linked-chart" {
            doc_with_table("sales", sales_rows())
        } else {
            Document::default()
        };
        let (run, draft) = insert_on(&def, &defaults(&def), "rust", document);
        assert!(
            run.ok,
            "{} on rust: {}",
            def.id,
            run.error.clone().unwrap_or_default()
        );
        let problems = layout_problems(&draft.document.elements, true);
        assert!(
            problems.is_empty(),
            "{} default layout:\n{}",
            def.id,
            problems.join("\n")
        );
    }
}

#[test]
fn long_custom_labels_still_clear_their_neighbours() {
    // Longer connector labels and a two-line title: the gaps and the
    // title offset grow to fit, so nothing ends up touching.
    let def = by_id("three-tier-application");
    let params = with_overrides(
        &def,
        json!({
            "title": "A considerably longer three-tier application title that wraps",
            "client_link": "Secure HTTPS with client certificates",
            "frontend_link": "Synchronous JSON requests over the internal RPC bus",
            "backend_link": "Transactional SQL writes"
        }),
    );
    let (run, draft) = insert_on(&def, &params, "rust", Document::default());
    assert!(run.ok, "{}", run.error.clone().unwrap_or_default());
    let problems = layout_problems(&draft.document.elements, false);
    assert!(
        problems.is_empty(),
        "three-tier with long labels:\n{}",
        problems.join("\n")
    );

    // A long slide title and subtitle wrap inside the slide, stacked clear.
    let def = by_id("slide-title");
    let params = with_overrides(
        &def,
        json!({
            "title": "Quarterly review of results and the outlook for the coming year",
            "subtitle": "What shipped, what it cost, and what we are doing about the gaps in every region this year"
        }),
    );
    let (run, draft) = insert_on(&def, &params, "rust", Document::default());
    assert!(run.ok, "{}", run.error.clone().unwrap_or_default());
    let problems = layout_problems(&draft.document.elements, false);
    assert!(
        problems.is_empty(),
        "slide-title with long text:\n{}",
        problems.join("\n")
    );
    let slide = draft
        .document
        .elements
        .iter()
        .find(|e| e.id.ends_with("root"))
        .expect("slide root");
    for e in &draft.document.elements {
        if e.kind == "text" {
            assert!(
                e.x + e.w <= slide.x + slide.w + 1.0 && e.y + e.h <= slide.y + slide.h + 1.0,
                "text {} escapes the slide",
                e.id
            );
        }
    }

    // A long step body grows its card instead of being cut off.
    let def = by_id("process-walkthrough");
    let params = with_overrides(
        &def,
        json!({"steps": [
            {"title": "Plan", "body": "Write down the goal, the budget, the owners, and the date by which everyone needs to agree before any work starts in earnest, and then review the whole plan together with the team leads before committing to it"},
            {"title": "Build", "body": "Make the thing"},
            {"title": "Ship", "body": "Send it out"}
        ]}),
    );
    let (run, draft) = insert_on(&def, &params, "rust", Document::default());
    assert!(run.ok, "{}", run.error.clone().unwrap_or_default());
    let problems = layout_problems(&draft.document.elements, false);
    assert!(
        problems.is_empty(),
        "process-walkthrough with long body:\n{}",
        problems.join("\n")
    );
    let step = draft
        .document
        .elements
        .iter()
        .find(|e| e.kind == "rect")
        .expect("first step card");
    assert!(
        step.h > 176.0,
        "long body should grow the card, h={}",
        step.h
    );

    // Five services still sit inside their lanes below the lane band.
    let def = by_id("deployment-diagram");
    let params = with_overrides(
        &def,
        json!({"services": ["Web", "API", "Worker", "Queue", "Scheduler"]}),
    );
    let (run, draft) = insert_on(&def, &params, "rust", Document::default());
    assert!(run.ok, "{}", run.error.clone().unwrap_or_default());
    let problems = layout_problems(&draft.document.elements, false);
    assert!(
        problems.is_empty(),
        "deployment with five services:\n{}",
        problems.join("\n")
    );

    // The linked-chart gap fits its (fixed) label with clear space.
    let def = by_id("selected-table-to-linked-chart");
    let (run, draft) = insert_on(
        &def,
        &defaults(&def),
        "rust",
        doc_with_table("sales", sales_rows()),
    );
    assert!(run.ok, "{}", run.error.clone().unwrap_or_default());
    let chart = draft
        .document
        .elements
        .iter()
        .find(|e| e.kind == "chart")
        .expect("chart");
    assert!(
        chart.x >= 40.0 + 360.0 + 170.0,
        "chart starts at {} after a 360-wide table at 40",
        chart.x
    );
    let problems = layout_problems(&draft.document.elements, false);
    assert!(
        problems.is_empty(),
        "linked chart:\n{}",
        problems.join("\n")
    );
}

fn insert_at(
    def: &RecipeDefinition,
    params: &Value,
    engine: &str,
    at: [f64; 2],
) -> (RecipeRun, Draft) {
    script::force_engine(Some(engine));
    script::force_enabled(Some(true));
    let mut draft = Draft::new(Document::default(), 0, Profile::Headless, Mode::Draw);
    let mut host = Recorder::default();
    let run = insert_recipe(
        &mut draft,
        def,
        params,
        Placement::at(at[0], at[1]),
        &mut host,
    )
    .unwrap_or_else(|e| panic!("resolve {}: {e}", def.id));
    script::force_engine(None);
    script::force_enabled(None);
    (run, draft)
}

#[test]
fn csv_dashboard_at_40_40_fits_the_default_page_with_a_right_margin() {
    // The dashboard is laid out for a 1200-wide page: at the usual [40, 40]
    // placement nothing in the CSV dashboard may pass x=1160 (a 40-unit right
    // margin), and the table's right edge in particular must be on the page.
    let def = by_id("csv-to-dashboard");
    let (run, draft) = insert_at(&def, &defaults(&def), "rust", [40.0, 40.0]);
    assert!(run.ok, "{}", run.error.clone().unwrap_or_default());
    let mut rightmost = 0.0f32;
    for e in &draft.document.elements {
        assert!(
            e.x >= 40.0 - 1.0,
            "{} starts at {} left of the margin",
            e.id,
            e.x
        );
        let right = e.x + e.w;
        assert!(
            right <= 1160.0 + 1.0,
            "{} extends to {right}, past the 40-unit right margin on a 1200 page",
            e.id
        );
        rightmost = rightmost.max(right);
    }
    assert!(
        rightmost > 1100.0,
        "layout shrank unexpectedly: {rightmost}"
    );
    let table = draft
        .document
        .elements
        .iter()
        .find(|e| e.kind == "table")
        .expect("csv table");
    assert!(
        table.x + table.w <= 1160.0 + 1.0,
        "table right edge {} is off the default page",
        table.x + table.w
    );
    let problems = layout_problems(&draft.document.elements, true);
    assert!(
        problems.is_empty(),
        "csv at [40,40]:\n{}",
        problems.join("\n")
    );
}

#[test]
fn metrics_defaults_are_one_comparable_unit_and_mixed_units_are_refused() {
    let def = by_id("metrics-dashboard");
    let params = defaults(&def);
    // The defaults are a regional sales comparison in a single unit, not a
    // mix of thousands, percents and counts on one axis.
    assert_eq!(params["title"], json!("Regional sales"));
    assert_eq!(params["chart_title"], json!("Sales by region (EUR k)"));
    let metrics = params["metrics"].as_array().expect("metrics");
    let units: Vec<String> = metrics
        .iter()
        .map(|m| m["unit"].as_str().unwrap_or("").trim().to_lowercase())
        .collect();
    assert!(
        units.iter().all(|u| !u.is_empty() && u == &units[0]),
        "default metrics mix units: {units:?}"
    );
    let labels: Vec<&str> = metrics
        .iter()
        .map(|m| m["label"].as_str().unwrap_or(""))
        .collect();
    assert_eq!(
        labels,
        ["North America", "Europe", "Asia-Pacific", "Latin America"]
    );

    // Rendered at [40, 40] the chart names the regions, the EUR k title and
    // the shared unit on its axis.
    let (run, draft) = insert_at(&def, &params, "rust", [40.0, 40.0]);
    assert!(run.ok, "{}", run.error.clone().unwrap_or_default());
    let text = all_text(&draft);
    assert!(text.contains("Regional sales"), "{text}");
    assert!(text.contains("Sales by region (EUR k)"), "{text}");
    assert!(
        text.contains("North America") && text.contains("Latin America"),
        "{text}"
    );
    assert!(!text.contains("Monthly trend"), "{text}");
    assert!(!text.contains("Churn"), "{text}");
    let chart = draft
        .document
        .elements
        .iter()
        .find(|e| e.kind == "chart")
        .and_then(|e| e.chart.as_ref())
        .map(|c| c.text.clone())
        .unwrap_or_default();
    assert!(chart.contains("y k"), "chart axis unit missing:\n{chart}");

    // Custom mixed units: Rust validation refuses by index and unit...
    let mixed = with_overrides(
        &def,
        json!({"metrics": [
            {"label": "North", "value": 186, "unit": "k"},
            {"label": "Europe", "value": 154, "unit": "k"},
            {"label": "Churn", "value": 2.1, "unit": "%"}
        ]}),
    );
    let err = validate_params(&def, &mixed).expect_err("mixed units must refuse");
    let joined = err.to_string();
    assert!(joined.contains("metrics[2].unit"), "{joined}");
    assert!(joined.contains("same unit"), "{joined}");
    assert!(joined.contains("convert"), "{joined}");

    // ...and the template itself refuses too, so a user copy of the recipe
    // (whose id no longer matches the built-in) cannot plot mixed units.
    let user = as_user_recipe(&def, "Mixed KPIs copy");
    let code = resolve(&user, &mixed, Placement::default()).expect("user copy resolves");
    let (outcome, draft) = run_code(&code, "rust", empty_draft());
    assert!(!outcome.ok, "template accepted mixed units");
    let message = outcome
        .error
        .clone()
        .map(|e| e.to_string())
        .unwrap_or_default();
    assert!(message.contains("metrics[2].unit"), "{message}");
    assert!(message.contains("same unit"), "{message}");
    assert!(
        draft.document.elements.is_empty(),
        "refused insert left elements behind"
    );
}
