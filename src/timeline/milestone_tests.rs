use super::*;
use crate::scene::{Dash, TimelineData};

fn element(text: &str, until: Option<f32>) -> Element {
    let mut e = Element::new("timeline", 100.0, 50.0);
    e.x = 100.0;
    e.y = 50.0;
    e.w = 700.0;
    e.h = 600.0;
    e.timeline = Some(TimelineData {
        text: text.into(),
        until,
    });
    e
}

fn milestones(tl: &Timeline) -> Vec<&Event> {
    tl.events
        .iter()
        .filter(|e| matches!(e.action, Action::Milestone { .. }))
        .collect()
}

fn ids_of(text: &str) -> Vec<String> {
    let tl = parse(text).expect("parses");
    milestones(&tl)
        .iter()
        .map(|e| e.id.clone().unwrap_or_default())
        .collect()
}

fn error_of(text: &str) -> String {
    parse(text).expect_err("refused")
}

#[test]
fn both_milestone_forms_read_their_track_id_and_label() {
    let tl = parse(MILESTONE_EXAMPLE).unwrap();
    let marks = milestones(&tl);
    assert_eq!(marks.len(), 3);
    assert_eq!(marks[0].action, Action::Milestone { track: Some(0) });
    assert_eq!(marks[0].id.as_deref(), Some("job"));
    assert_eq!(marks[0].label, "First job");
    assert_eq!(marks[2].action, Action::Milestone { track: None });
    assert_eq!(marks[2].id.as_deref(), Some("covid"));
    assert_eq!(marks[2].label, "Pandemic");
}

#[test]
fn implicit_ids_are_slugs_and_repeats_get_a_suffix() {
    let text = "timeline
lane home Home
track ana Ana
1 start ana home
2 milestone ana Job Two
3 milestone ana Job Two
4 milestone ana @job
5 milestone ana Job
6 milestone ana
";
    assert_eq!(ids_of(text), ["job-two", "job-two-2", "job", "job-2", "m5"]);
}

#[test]
fn a_repeated_explicit_id_is_an_error_naming_both_lines() {
    let text = "timeline
lane home Home
track ana Ana
1 start ana home
2 milestone ana @x
3 milestone ana @x
";
    let error = error_of(text);
    assert!(error.contains("line 6"), "{error}");
    assert!(error.contains("line 5"), "{error}");
}

#[test]
fn a_milestone_needs_a_live_track_and_a_valid_id() {
    let ended = "timeline
lane home Home
track ana Ana
1 start ana home
2 end ana
3 milestone ana @x
";
    assert!(error_of(ended).contains("line 6: track ana has ended"));
    let early = "timeline
track ana Ana
1 milestone ana @x
";
    assert!(error_of(early).contains("line 3: track ana has not started"));
    let bad = "timeline
lane home Home
track ana Ana
1 start ana home
2 milestone ana @
";
    assert!(error_of(bad).starts_with("line 5:"), "{}", error_of(bad));
}

#[test]
fn the_example_has_its_three_milestones_and_no_more() {
    assert_eq!(ids_of(MILESTONE_EXAMPLE), ["job", "lead", "covid"]);
}

#[test]
fn marks_carry_their_ids_and_points_in_the_chart() {
    let e = element(MILESTONE_EXAMPLE, None);
    let spots = marks(&e);
    let ids: Vec<&str> = spots.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(ids, ["job", "lead", "covid"]);
    assert!(spots.iter().all(|m| m.shown));
    let tl = parse(MILESTONE_EXAMPLE).unwrap();
    let lay = layout(&tl, e.w, e.h);
    let job = lay.milestones.iter().find(|m| m.id == "job").unwrap();
    assert_eq!(spots[0].point, [e.x + job.at[0], e.y + job.at[1]]);
    assert_eq!(mark_point(&e, "job"), Some(spots[0].point));
    assert_eq!(mark_point(&e, "nope"), None);
}

#[test]
fn a_mark_is_not_shown_before_the_replay_reaches_it() {
    let e = element(MILESTONE_EXAMPLE, Some(2010.0));
    assert!(mark_point(&e, "job").is_some());
    assert_eq!(mark_point(&e, "lead"), None, "2016 is after 2010");
    assert!(!marks(&e).iter().find(|m| m.id == "covid").unwrap().shown);
    let early = element(MILESTONE_EXAMPLE, Some(2007.0));
    assert_eq!(mark_point(&early, "job"), None);
}

#[test]
fn the_threads_style_moves_a_mark_with_the_scroll_of_its_replay() {
    let text = MILESTONE_EXAMPLE.replacen("timeline\n", "timeline\nstyle threads\n", 1);
    let e = element(&text, None);
    let tl = parse(&text).unwrap();
    let lay = layout(&tl, e.w, e.h);
    let job = lay.milestones.iter().find(|m| m.id == "job").unwrap();
    let still = mark_point(&e, "job").expect("shown when still");
    let wave = sway(&lay, &tl, 0, job.at[1]);
    assert!((still[0] - (e.x + job.at[0] + wave)).abs() < 1e-3);
    let moved = element(&text, Some(2025.0));
    let shift = follow(&lay, Some(2025.0));
    assert!(shift != 0.0, "the replay has scrolled by 2025");
    let spot = marks(&moved).into_iter().find(|m| m.id == "job").unwrap();
    assert!((spot.point[1] - (e.y + job.at[1] + shift)).abs() < 1e-3);
}

#[test]
fn nearest_mark_takes_the_closest_shown_mark_within_its_radius() {
    let e = element(MILESTONE_EXAMPLE, None);
    let p = mark_point(&e, "job").unwrap();
    assert_eq!(
        nearest_mark(&e, [p[0] + 3.0, p[1]], 14.0),
        Some("job".into())
    );
    assert_eq!(nearest_mark(&e, [e.x + 5.0, e.y + 5.0], 14.0), None);
    let early = element(MILESTONE_EXAMPLE, Some(2007.0));
    assert_eq!(
        nearest_mark(&early, p, 14.0),
        None,
        "unshown marks are never chosen"
    );
}

#[test]
fn a_drawing_wide_mark_points_at_the_right_end_of_its_line() {
    let e = element(MILESTONE_EXAMPLE, None);
    let tl = parse(MILESTONE_EXAMPLE).unwrap();
    let lay = layout(&tl, e.w, e.h);
    let point = mark_point(&e, "covid").unwrap();
    assert!((point[0] - (e.x + lay.plot[2])).abs() < 1e-3);
    assert!((point[1] - (e.y + lay.milestones[2].at[1])).abs() < 1e-3);
}

#[test]
fn the_expanded_chart_has_diamonds_a_dashed_line_and_every_label() {
    let e = element(MILESTONE_EXAMPLE, None);
    let parts = expand(&e, None);
    let diamonds = parts.iter().filter(|p| p.kind == "diamond").count();
    assert_eq!(diamonds, 2, "one per track milestone");
    let dashed: Vec<&Element> = parts
        .iter()
        .filter(|p| p.kind == "line" && p.style.dash == Dash::Dashed)
        .collect();
    assert_eq!(dashed.len(), 1, "one drawing-wide line");
    assert_eq!(dashed[0].style.stroke, WIDE_COLOUR);
    for label in ["First job", "Team lead", "Pandemic"] {
        assert!(
            parts.iter().any(|p| p.label.as_deref() == Some(label)),
            "no label {label}"
        );
    }
}

#[test]
fn threads_labels_stay_up_once_the_head_has_passed() {
    let text = MILESTONE_EXAMPLE.replacen("timeline\n", "timeline\nstyle threads\n", 1);
    let passed = expand(&element(&text, Some(2010.0)), Some(2010.0));
    let labels = |parts: &[Element]| -> Vec<String> {
        parts.iter().filter_map(|p| p.label.clone()).collect()
    };
    let seen = labels(&passed);
    assert!(seen.iter().any(|l| l == "First job"), "{seen:?}");
    assert!(!seen.iter().any(|l| l == "Team lead"), "{seen:?}");
}
