//! Automation panel behaviour: manual preview/apply, rollback, scopes, stale guard,
//! parameters, recipes and the explicit-opt-in gates. Runs go through the same worker
//! and install path as the background UI runs, synchronously (see automation.rs).

use super::*;
use crate::app::tests::{rect_at, state};
use crate::canvas_api::scoped_script;
use crate::scene::{Element, TableData};
use rune::TextEdit;

fn scripting_on() {
    crate::canvas_api::script::force_enabled(Some(true));
    scoped_script::force_scoped_on(Some(true));
}

fn scripting_off() {
    crate::canvas_api::script::force_enabled(None);
    scoped_script::force_scoped_on(None);
}

fn whole_state() -> AppState {
    let mut s = state();
    s.automation.scope = AutomationScope::Whole;
    s
}

fn has_id(s: &AppState, id: &str) -> bool {
    s.store.document.elements.iter().any(|e| e.id == id)
}

fn param_index(def: &RecipeDefinition, name: &str) -> usize {
    def.params.iter().position(|p| p.name == name).unwrap()
}

#[test]
fn opening_the_panel_runs_nothing() {
    let _guard = scoped_script::test_lock();
    scripting_on();
    let mut s = whole_state();
    s.store.document.elements.push(rect_at("a", 0.0, 0.0));
    let before = s.store.document.clone();
    s.open_automation_panel();
    assert!(s.automation.open);
    assert_eq!(s.store.document, before);
    assert!(s.automation.running.is_none());
    assert!(s.automation.proposal.is_none());
    assert!(s.claims.iter().next().is_none());
    assert!(
        s.automation.recipes.len() >= 11,
        "catalog holds the built-ins, got {}",
        s.automation.recipes.len()
    );
    scripting_off();
}

#[test]
fn manual_run_previews_on_the_canvas_then_applies_once_as_one_undo_step() {
    let _guard = scoped_script::test_lock();
    scripting_on();
    let mut s = whole_state();
    s.automation.script = TextEdit::new(
        "memory.set('n', 1); console.log('ran once'); \
         canvas.shapes({shapes:[{id:'auto1',kind:'rect',at:[300,200],box:[120,60]}]}); \
         return memory.get('n');",
    );
    assert!(s.run_automation_script_blocking_for_test());
    let proposal = s.automation.proposal.as_ref().expect("a preview proposal");
    assert_eq!(proposal.changed_count(), 1);
    assert!(
        !has_id(&s, "auto1"),
        "the real drawing is untouched before Apply"
    );
    assert!(
        s.drawn_document().elements.iter().any(|e| e.id == "auto1"),
        "the preview renders on the actual document"
    );
    assert!(
        s.automation.console.iter().any(|l| l.contains("ran once")),
        "console: {:?}",
        s.automation.console
    );
    assert_eq!(s.automation.memory_keys, vec!["n".to_string()]);
    assert!(
        s.claims.iter().next().is_some(),
        "the claim is held over the preview"
    );

    s.apply_automation_proposal();
    assert_eq!(
        s.store
            .document
            .elements
            .iter()
            .filter(|e| e.id == "auto1")
            .count(),
        1,
        "applied exactly once, with no second program execution"
    );
    assert!(s.automation.applied);
    assert!(s.preview.is_none());
    assert!(
        s.claims.iter().next().is_none(),
        "the claim is released on Apply"
    );
    assert!(s.store.can_undo(), "the apply is one history step");

    s.undo_automation_apply();
    assert!(!has_id(&s, "auto1"), "one undo removes the whole proposal");
    scripting_off();
}

#[test]
fn a_failing_script_rolls_back_and_reports_in_the_console() {
    let _guard = scoped_script::test_lock();
    scripting_on();
    let mut s = whole_state();
    s.store.document.elements.push(rect_at("a", 0.0, 0.0));
    let before = s.store.document.clone();
    s.automation.script = TextEdit::new(
        "memory.set('x', 1); console.log('before the throw'); \
         canvas.shapes({shapes:[{id:'nope',kind:'rect',at:[10,10],box:[20,20]}]}); \
         throw new Error('boom');",
    );
    assert!(
        s.run_automation_script_blocking_for_test(),
        "the run happened and failed"
    );
    assert!(s.automation.proposal.is_none());
    assert_eq!(
        s.store.document, before,
        "rollback leaves the drawing unchanged"
    );
    assert!(s.preview.is_none(), "no preview of a rolled-back run");
    assert!(
        s.memory_keys_empty(),
        "a rolled-back run saves no session memory"
    );
    let error = s
        .automation
        .last_error
        .clone()
        .expect("the failure is reported");
    assert!(error.contains("boom"), "error {error}");
    assert!(
        s.automation
            .console
            .iter()
            .any(|l| l.contains("before the throw")),
        "console keeps the lines from before the failure: {:?}",
        s.automation.console
    );
    assert!(
        s.claims.iter().next().is_none(),
        "the claim is released on failure"
    );
    scripting_off();
}

impl AppState {
    fn memory_keys_empty(&self) -> bool {
        self.automation.memory_keys.is_empty()
    }
}

#[test]
fn discard_restores_the_session_from_before_the_run() {
    let _guard = scoped_script::test_lock();
    scripting_on();
    let mut s = whole_state();
    s.automation.script = TextEdit::new(
        "memory.set('colour', '#ff0000'); \
         canvas.shapes({shapes:[{id:'auto2',kind:'rect',at:[10,10],box:[20,20]}]});",
    );
    assert!(s.run_automation_script_blocking_for_test());
    assert_eq!(s.automation.memory_keys, vec!["colour".to_string()]);
    s.discard_automation_proposal();
    assert!(s.automation.proposal.is_none());
    assert!(s.preview.is_none());
    assert!(
        s.memory_keys_empty(),
        "discarding forgets that run's memory"
    );
    assert!(s.claims.iter().next().is_none());
    scripting_off();
}

#[test]
fn selection_scope_cannot_touch_unselected_or_locked_elements() {
    let _guard = scoped_script::test_lock();
    scripting_on();
    let mut s = state();
    s.automation.scope = AutomationScope::Selection;
    s.store.document.elements.push(rect_at("a", 0.0, 0.0));
    s.store.document.elements.push(rect_at("b", 400.0, 0.0));
    let mut locked = rect_at("locked", 0.0, 300.0);
    locked.locked = true;
    s.store.document.elements.push(locked);
    s.selected = vec!["a".into(), "locked".into()];
    let before = s.store.document.clone();

    for (script, why) in [
        (
            "canvas.revise({move:[{ids:['b'],by:[10,0]}]})",
            "an unselected element",
        ),
        (
            "canvas.revise({move:[{ids:['locked'],by:[10,0]}]})",
            "a locked element",
        ),
    ] {
        s.automation.script = TextEdit::new(script);
        assert!(
            s.run_automation_script_blocking_for_test(),
            "{why} run happened"
        );
        assert!(s.automation.proposal.is_none(), "{why} must not preview");
        assert_eq!(s.store.document, before, "{why}");
        assert!(s.automation.last_error.is_some(), "{why} is reported");
    }

    s.automation.script = TextEdit::new("canvas.revise({move:[{ids:['a'],by:[15,0]}]})");
    assert!(s.run_automation_script_blocking_for_test());
    assert!(
        s.automation.proposal.is_some(),
        "the selected, unlocked element may move"
    );
    s.apply_automation_proposal();
    let a = s
        .store
        .document
        .elements
        .iter()
        .find(|e| e.id == "a")
        .unwrap();
    assert_eq!(a.x, 15.0);
    let b = s
        .store
        .document
        .elements
        .iter()
        .find(|e| e.id == "b")
        .unwrap();
    assert_eq!(b.x, 400.0);
    scripting_off();
}

#[test]
fn region_scope_confines_the_run_to_the_marked_region() {
    let _guard = scoped_script::test_lock();
    scripting_on();
    let mut s = state();
    s.automation.scope = AutomationScope::Region;
    s.store.document.elements.push(rect_at("a", 10.0, 10.0));
    s.region = Some([0.0, 0.0, 300.0, 300.0]);

    s.automation.script =
        TextEdit::new("canvas.shapes({shapes:[{id:'far',kind:'rect',at:[900,900],box:[40,40]}]})");
    assert!(s.run_automation_script_blocking_for_test());
    assert!(
        s.automation.proposal.is_none(),
        "outside the region is refused"
    );

    s.automation.script =
        TextEdit::new("canvas.shapes({shapes:[{id:'near',kind:'rect',at:[50,220],box:[40,40]}]})");
    assert!(s.run_automation_script_blocking_for_test());
    assert!(s.automation.proposal.is_some());
    s.apply_automation_proposal();
    assert!(has_id(&s, "near"));
    assert!(!has_id(&s, "far"));
    scripting_off();
}

#[test]
fn stale_proposals_refuse_apply_but_unrelated_edits_rebase() {
    let _guard = scoped_script::test_lock();
    scripting_on();
    let mut s = whole_state();
    s.store.document.elements.push(rect_at("a", 0.0, 0.0));
    s.store.document.elements.push(rect_at("b", 400.0, 0.0));

    // Move a in a preview, then edit a for real: the proposal is stale.
    s.automation.script = TextEdit::new("canvas.revise({move:[{ids:['a'],by:[20,0]}]})");
    assert!(s.run_automation_script_blocking_for_test());
    assert!(s.automation.proposal.is_some());
    let mut moved = s.store.document.clone();
    moved.elements.iter_mut().find(|e| e.id == "a").unwrap().x += 100.0;
    s.store.commit(moved).unwrap();
    s.apply_automation_proposal();
    assert!(
        s.automation.proposal.is_some(),
        "a stale proposal is kept for Discard"
    );
    let error = s.automation.last_error.clone().unwrap();
    assert!(error.contains("changed since"), "{error}");
    let a = s
        .store
        .document
        .elements
        .iter()
        .find(|e| e.id == "a")
        .unwrap();
    assert_eq!(
        a.x, 100.0,
        "the stale move was not applied over the real edit"
    );
    s.discard_automation_proposal();
    assert!(s.claims.iter().next().is_none());

    // Add something in a preview, then edit an untouched element: rebases fine.
    s.automation.script = TextEdit::new(
        "canvas.shapes({shapes:[{id:'added',kind:'rect',at:[600,100],box:[50,50]}]})",
    );
    assert!(s.run_automation_script_blocking_for_test());
    let mut edited = s.store.document.clone();
    edited.elements.iter_mut().find(|e| e.id == "b").unwrap().x += 5.0;
    s.store.commit(edited).unwrap();
    s.apply_automation_proposal();
    assert!(s.automation.proposal.is_none(), "the rebased apply landed");
    assert!(has_id(&s, "added"));
    let b = s
        .store
        .document
        .elements
        .iter()
        .find(|e| e.id == "b")
        .unwrap();
    assert_eq!(b.x, 405.0, "the unrelated edit is kept");
    scripting_off();
}

#[test]
fn running_the_text_selection_runs_only_the_selection() {
    let _guard = scoped_script::test_lock();
    scripting_on();
    let mut s = whole_state();
    let script = "throw new Error('nope');\n\
                  canvas.shapes({shapes:[{id:'sel1',kind:'rect',at:[100,100],box:[50,50]}]});";
    s.automation.script = TextEdit::new(script);
    let start = script.find("canvas.shapes").unwrap();
    s.automation.script.anchor = start;
    s.automation.script.focus = script.len();
    assert!(s.run_automation_selection_blocking_for_test());
    let proposal = s.automation.proposal.as_ref().expect("selection preview");
    assert!(
        proposal.preview.elements.iter().any(|e| e.id == "sel1"),
        "only the selected lines ran"
    );
    assert!(s.automation.last_error.is_none());
    scripting_off();
}

#[test]
fn a_busy_claim_refuses_the_run_with_the_blocker_named() {
    let _guard = scoped_script::test_lock();
    scripting_on();
    let mut s = whole_state();
    s.store.document.elements.push(rect_at("a", 0.0, 0.0));
    s.claims
        .request(
            &s.store.document.clone(),
            Holder::Run {
                session: "other".into(),
            },
            Area::Whole,
            "Other job",
            false,
        )
        .unwrap();
    s.automation.script =
        TextEdit::new("canvas.shapes({shapes:[{id:'n',kind:'rect',at:[0,0],box:[9,9]}]})");
    assert!(!s.run_automation_script_blocking_for_test());
    assert!(s.automation.running.is_none());
    let error = s.automation.last_error.clone().unwrap();
    assert!(error.contains("Other job"), "{error}");
    scripting_off();
}

#[test]
fn free_scripts_need_the_editor_opt_in_but_recipes_run_without_it() {
    let _guard = scoped_script::test_lock();
    crate::canvas_api::script::force_enabled(Some(false));
    scoped_script::force_scoped_on(Some(false));
    let mut s = whole_state();
    s.automation.script =
        TextEdit::new("canvas.shapes({shapes:[{id:'n',kind:'rect',at:[0,0],box:[9,9]}]})");
    assert!(!s.run_automation_script_blocking_for_test());
    let error = s.automation.last_error.clone().unwrap();
    assert!(error.contains("CRTALO_SCRIPT=1"), "{error}");
    assert!(
        s.claims.iter().next().is_none(),
        "a refused run takes no claim"
    );

    // Built-in recipes are explicit button presses in this window: no service, no env.
    s.refresh_recipes();
    s.select_recipe("slide-title");
    assert!(
        s.run_automation_recipe_blocking_for_test(),
        "console: {:?}",
        s.automation.console
    );
    assert!(s.automation.proposal.is_some());
    s.discard_automation_proposal();
    scripting_off();
}

#[test]
fn recipe_preview_apply_and_one_undo_with_custom_parameters() {
    let _guard = scoped_script::test_lock();
    scripting_on();
    let mut s = whole_state();
    s.refresh_recipes();
    s.select_recipe("slide-title");
    let def = s.automation.selected_recipe_def().unwrap();
    s.automation
        .form
        .as_mut()
        .unwrap()
        .set_text(&def, "title", "My Talk");
    assert!(
        s.run_automation_recipe_blocking_for_test(),
        "console: {:?}",
        s.automation.console
    );
    let proposal = s.automation.proposal.as_ref().unwrap();
    assert!(
        proposal
            .preview
            .elements
            .iter()
            .any(|e| e.label.as_deref() == Some("My Talk")),
        "the preview carries the typed title"
    );
    s.apply_automation_proposal();
    assert!(
        s.store
            .document
            .elements
            .iter()
            .any(|e| e.label.as_deref() == Some("My Talk")),
        "applied to the real drawing"
    );
    s.undo_automation_apply();
    assert!(
        !s.store
            .document
            .elements
            .iter()
            .any(|e| e.label.as_deref() == Some("My Talk")),
        "one undo removes the whole recipe"
    );
    scripting_off();
}

#[test]
fn invalid_recipe_parameters_are_reported_and_run_nothing() {
    let _guard = scoped_script::test_lock();
    scripting_on();
    let mut s = whole_state();
    s.refresh_recipes();
    s.select_recipe("slide-title");
    let def = s.automation.selected_recipe_def().unwrap();
    s.automation
        .form
        .as_mut()
        .unwrap()
        .set_text(&def, "slide_w", "-5");
    assert!(!s.run_automation_recipe_blocking_for_test());
    assert!(
        s.automation
            .form_errors
            .iter()
            .any(|e| e.contains("slide_w")),
        "per-field problems: {:?}",
        s.automation.form_errors
    );
    assert!(s.automation.proposal.is_none());
    assert!(
        s.claims.iter().next().is_none(),
        "validation takes no claim"
    );
    assert!(s.store.document.elements.is_empty());
    scripting_off();
}

#[test]
fn the_object_list_form_round_trips_typed_values() {
    let mut s = whole_state();
    s.refresh_recipes();
    s.select_recipe("metrics-dashboard");
    let def = s.automation.selected_recipe_def().unwrap();
    let metrics = param_index(&def, "metrics");
    let label_field = def.params[metrics]
        .item_fields
        .iter()
        .position(|f| f.name == "label")
        .unwrap();
    let value_field = def.params[metrics]
        .item_fields
        .iter()
        .position(|f| f.name == "value")
        .unwrap();
    s.recipe_object_text_mut(metrics, 0, label_field).text = "Revenue".into();
    s.recipe_object_text_mut(metrics, 0, value_field).text = "42".into();
    let chart_type = param_index(&def, "chart_type");
    s.set_recipe_choice(chart_type, "line".into());
    let value = s.automation.form.as_ref().unwrap().to_value(&def);
    assert_eq!(value["metrics"][0]["label"], serde_json::json!("Revenue"));
    assert_eq!(value["metrics"][0]["value"].as_f64(), Some(42.0));
    assert_eq!(value["chart_type"], serde_json::json!("line"));
    // Removing and adding items keeps the form aligned with the definition.
    s.remove_recipe_object_item(metrics, 0);
    s.add_recipe_object_item(metrics);
    let value = s.automation.form.as_ref().unwrap().to_value(&def);
    assert!(value["metrics"].as_array().is_some());
}

fn sales_table() -> Element {
    let mut el = Element::new("table", 40.0, 40.0);
    el.id = "sales".into();
    (el.x, el.y, el.w, el.h) = (40.0, 40.0, 360.0, 160.0);
    el.table = Some(TableData {
        rows: vec![
            vec!["Month".into(), "Sales".into(), "Returns".into()],
            vec!["Jan".into(), "10".into(), "2".into()],
            vec!["Feb".into(), "14".into(), "3".into()],
        ],
        header: true,
        row_ids: Vec::new(),
    });
    el
}

#[test]
fn the_linked_chart_recipe_prefills_the_selected_table_and_charts_it() {
    let _guard = scoped_script::test_lock();
    scripting_on();
    let mut s = whole_state();
    s.store.document.elements.push(sales_table());
    s.selected = vec!["sales".into()];
    s.refresh_recipes();
    s.select_recipe("selected-table-to-linked-chart");
    let def = s.automation.selected_recipe_def().unwrap();
    assert_eq!(
        s.automation
            .form
            .as_ref()
            .unwrap()
            .get_text(&def, "table_id")
            .as_deref(),
        Some("sales"),
        "the selected table is prefilled"
    );
    s.automation.scope = AutomationScope::Whole;
    assert!(
        s.run_automation_recipe_blocking_for_test(),
        "console: {:?}",
        s.automation.console
    );
    let proposal = s.automation.proposal.as_ref().unwrap();
    assert!(
        proposal.preview.elements.iter().any(|e| e.kind == "chart"),
        "a chart preview was made beside the table"
    );
    s.apply_automation_proposal();
    assert!(s.store.document.elements.iter().any(|e| e.kind == "chart"));
    scripting_off();
}

#[test]
fn saving_a_script_as_a_recipe_then_loading_and_deleting_it() {
    let dir = std::env::temp_dir().join(format!(
        "crtalo-automation-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let mut s = whole_state();
    s.automation.recipes_dir = Some(dir.clone());
    s.automation.script =
        TextEdit::new("canvas.shapes({shapes:[{id:'mine1',kind:'rect',at:[0,0],box:[10,10]}]});");
    s.automation.recipe_title = TextEdit::new("Mine Box");
    s.save_automation_script_as_recipe();
    assert!(
        dir.join("mine-box.recipe.json").exists(),
        "saved under its slug (error: {:?}, console: {:?})",
        s.automation.last_error,
        s.automation.console
    );
    assert!(s.automation.recipes.iter().any(|d| d.id == "mine-box"));

    s.select_recipe("mine-box");
    s.load_selected_recipe_into_editor();
    assert!(
        s.automation.script.text.contains("mine1"),
        "the loaded editor holds the resolved recipe code: {}",
        s.automation.script.text
    );
    assert_eq!(s.automation.tab, AutomationTab::Script);

    s.delete_selected_recipe();
    assert!(!dir.join("mine-box.recipe.json").exists());
    assert!(!s.automation.recipes.iter().any(|d| d.id == "mine-box"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn gallery_search_filters_by_title_category_and_description() {
    let mut s = whole_state();
    s.refresh_recipes();
    s.automation.recipe_search = TextEdit::new("slide");
    let ids = s.visible_recipe_ids();
    assert!(ids.contains(&"slide-title".to_string()), "{ids:?}");
    assert!(ids.contains(&"slide-comparison".to_string()), "{ids:?}");
    assert!(
        !ids.contains(&"three-tier-application".to_string()),
        "{ids:?}"
    );
    s.automation.recipe_search = TextEdit::new("no-such-recipe");
    assert!(s.visible_recipe_ids().is_empty());
}

#[test]
fn thumb_colours_come_from_the_svg_fills_in_order() {
    let colors = thumb_colors(
        "<svg><rect fill=\"#aabbcc\"/><text fill=\"#112233\">x</text>\
         <rect fill=\"#aabbcc\"/><circle fill=\"red\"/></svg>",
    );
    assert_eq!(colors, vec!["#aabbcc".to_string(), "#112233".to_string()]);
}

#[test]
fn a_script_recipe_saved_for_the_service_loads_in_the_panel_and_runs_there_with_its_defaults() {
    // The service keeps script recipes in the panel's folder, in the same format: the panel must list one with its
    // parameters, load its program, and run it with the defaults. The panel runs it without the scripting opt-in.
    let _guard = scoped_script::test_lock();
    scripting_on();
    let dir = std::env::temp_dir().join(format!(
        "crtalo-panel-script-recipe-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let mut s = whole_state();
    s.automation.recipes_dir = Some(dir.clone());
    let def = crate::recipes::program::definition(
        "Panel row",
        "for (let i = 0; i < params.count; i++) { canvas.shapes({shapes: [{id: 'pr' + i, kind: 'rect', at: [i * 100, 0], box: [80, 50]}]}); } return params.count",
        "Boxes in a row",
        &serde_json::json!({"count": {"type": "integer", "default": 2, "min": 1, "max": 5}}),
    )
    .unwrap();
    crate::recipes::save_user_recipe(&dir, &def).unwrap();

    s.refresh_recipes();
    let listed = s
        .automation
        .recipes
        .iter()
        .find(|d| d.id == "panel-row")
        .unwrap_or_else(|| panic!("listed: {:?}", s.automation.recipe_warnings));
    assert!(listed.program);
    assert_eq!(listed.params.len(), 1);

    s.select_recipe("panel-row");
    s.load_selected_recipe_into_editor();
    assert!(
        s.automation
            .script
            .text
            .starts_with("var params = {\"count\":2}; for"),
        "the loaded program declares its defaults: {}",
        s.automation.script.text
    );

    assert!(
        s.run_automation_recipe_blocking_for_test(),
        "console: {:?}",
        s.automation.console
    );
    let proposal = s.automation.proposal.as_ref().unwrap();
    for id in ["pr0", "pr1"] {
        assert!(
            proposal.preview.elements.iter().any(|e| e.id == id),
            "the default count of 2 draws {id}"
        );
    }
    assert!(!proposal.preview.elements.iter().any(|e| e.id == "pr2"));
    scripting_off();
    let _ = std::fs::remove_dir_all(&dir);
}
