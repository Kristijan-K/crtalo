//! Unit tests for the chart source, its layout and its expansion into elements.
use super::layout::{format_number, nice_ticks};
use super::*;
use crate::scene::{ChartData, Hand};

fn element(text: &str) -> Element {
    let mut e = Element::new("chart", 0.0, 0.0);
    e.chart = Some(ChartData {
        text: text.into(),
        reveal: None,
    });
    (e.w, e.h) = (640.0, 420.0);
    e
}

fn error_of(text: &str) -> String {
    parse(text).unwrap_err()
}

#[test]
fn nice_ticks_round_to_one_two_five_steps() {
    let ticks = nice_ticks(0.0, 173.0, 5);
    assert_eq!(ticks.step, 50.0);
    assert_eq!(ticks.values, vec![0.0, 50.0, 100.0, 150.0, 200.0]);
    let small = nice_ticks(0.0, 0.8, 5);
    assert_eq!(small.step, 0.2);
    assert!(
        nice_ticks(3.0, 3.0, 5).values.len() > 1,
        "a flat range still gets ticks"
    );
    let negative = nice_ticks(-30.0, 12.0, 5);
    assert!(
        negative.values.contains(&-30.0) && negative.values.contains(&10.0),
        "{negative:?}"
    );
}

#[test]
fn numbers_are_formatted_by_pattern_or_step() {
    assert_eq!(format_number(120.0, Some("0k"), 50.0), "120k");
    assert_eq!(format_number(1234567.0, Some("#,##0"), 1.0), "1,234,567");
    assert_eq!(format_number(50.0, Some("0%"), 20.0), "50%");
    assert_eq!(format_number(2.5, Some("0.0"), 0.5), "2.5");
    assert_eq!(format_number(0.25, None, 0.05), "0.25");
    assert_eq!(
        format_number(-0.0, None, 1.0),
        "0",
        "a minus sign is not written for zero"
    );
    assert_eq!(format_number(1200.0, Some("€#,##0"), 1.0), "€1,200");
}

#[test]
fn errors_name_their_line() {
    assert!(error_of("chart bar\ntitle a\nseries\n").starts_with("line 3:"));
    assert!(error_of("title no type\n").starts_with("line 1:"));
    assert!(error_of("chart ring\n").contains("unknown chart type ring"));
    assert!(error_of("chart bar\ndata\nQ,A\nq1,xx\n").starts_with("line 4:"));
    assert!(error_of("chart bar\nwobble 3\n").contains("unknown word wobble"));
    assert!(error_of("chart bar\nseries Ghost\ndata\nQ,A\nq,1\n").starts_with("line 2:"));
    assert!(error_of("chart plot\ndata\nQ,A\n").contains("plot takes fn and point"));
    assert!(error_of("chart bar\nx a min 5 max 1\n").contains("min must be less than max"));
    assert!(error_of("chart bar\ndata_from t1\ndata\nA,B\n").contains("not both"));
}

#[test]
fn csv_quoting_and_gaps_are_read_as_the_table_reads_them() {
    let chart = parse("chart bar\ndata\nQuarter,2026\n\"Q1, early\",12\nQ2,\n").unwrap();
    assert_eq!(chart.categories, vec!["Q1, early", "Q2"]);
    assert_eq!(chart.series[0].values, vec![Some(12.0), None]);
}

#[test]
fn the_limits_refuse_too_many_categories() {
    let mut text = String::from("chart bar\ndata\nQ,A\n");
    for i in 0..=MAX_CATEGORIES {
        text.push_str(&format!("c{i},1\n"));
    }
    assert!(error_of(&text).contains("more than 2000"));
}

#[test]
fn a_pie_uses_slug_ids_and_a_donut_has_a_hole() {
    let chart = parse("chart donut\ndata\nSource,Visits\nSearch,4200\nDirect,2100\n").unwrap();
    assert_eq!(chart.kind, Kind::Donut);
    assert_eq!(chart.hole, 0.5);
    let ids = datum_ids(
        &element("chart pie\ndonut 0.55\ndata\nSource,Visits\nSearch,4200\nDirect,2100\n")
            .chart
            .unwrap()
            .text,
        640.0,
        420.0,
    );
    assert!(ids.contains("Search") && ids.contains("Direct"), "{ids:?}");
}

#[test]
fn bar_ids_are_categories_or_series_and_category() {
    let one = element("chart bar\ndata\nQ,A\nQ1,1\n");
    let ids: Vec<String> = marks(&one).into_iter().map(|m| m.id).collect();
    assert_eq!(ids, vec!["Q1".to_owned()]);
    let two = element(EXAMPLE);
    let ids: Vec<String> = marks(&two).into_iter().map(|m| m.id).collect();
    assert!(
        ids.contains(&"2025/Q1".to_owned()) && ids.contains(&"2026/Q4".to_owned()),
        "{ids:?}"
    );
}

#[test]
fn a_hit_on_a_bar_names_the_bar() {
    let e = element("chart bar\ndata\nQ,A\nOne,10\nTwo,20\n");
    let spot = marks(&e).into_iter().find(|m| m.id == "Two").unwrap();
    let inside = [spot.point[0], spot.point[1] + 4.0];
    assert_eq!(hit(&e, inside).as_deref(), Some("Two"));
    assert_eq!(hit(&e, [-500.0, -500.0]), None);
}

#[test]
fn a_plot_draws_its_functions_and_names_its_points() {
    let e = element(
        "chart plot\nx x from -6.28 to 6.28 step pi/2\ny y from -2 to 2\ngrid\nfn sin(x) #1971c2 sin\nfn 0.25*x^2 - 1 #e03131 dashed\npoint 0 0 Origin\n",
    );
    let children = expand(&e, None);
    assert!(
        children
            .iter()
            .any(|c| c.kind == "freehand" && c.style.stroke == "#1971c2")
    );
    assert!(
        children
            .iter()
            .any(|c| c.kind == "freehand" && c.style.dash == crate::scene::Dash::Dashed)
    );
    assert!(marks(&e).iter().any(|m| m.id == "Origin"));
    assert!(marks(&e).iter().any(|m| m.id == "fn2"));
}

#[test]
fn an_error_draws_a_card_and_keeps_the_source() {
    let e = element("chart ring\n");
    let children = expand(&e, None);
    assert_eq!(children.len(), 2);
    assert!(
        children[1]
            .label
            .as_deref()
            .unwrap()
            .starts_with("Chart error: line 1")
    );
}

#[test]
fn a_replay_draws_fewer_parts_than_the_whole_chart() {
    let e = element(EXAMPLE);
    let whole = expand(&e, None).len();
    let start = expand(&e, Some(0.0)).len();
    assert!(start < whole, "{start} should be fewer than {whole}");
    assert_eq!(expand(&e, Some(1.0)).len(), whole);
}

#[test]
fn look_hand_passes_the_element_hand_and_clean_does_not() {
    let mut hand = element("chart bar\nlook hand\ndata\nQ,A\nq1,3\n");
    hand.hand = Some(Hand::Sketch);
    assert!(
        expand(&hand, None)
            .iter()
            .any(|c| c.hand == Some(Hand::Sketch))
    );
    let mut clean = element("chart bar\ndata\nQ,A\nq1,3\n");
    clean.hand = Some(Hand::Sketch);
    assert!(expand(&clean, None).iter().all(|c| c.hand.is_none()));
}

#[test]
fn a_linked_table_supplies_the_data_and_an_erd_table_is_refused() {
    let mut table = Element::new("table", 0.0, 0.0);
    table.id = "t3".into();
    table.table = Some(crate::scene::TableData {
        rows: vec![vec!["Q".into(), "A".into()], vec!["q1".into(), "5".into()]],
        header: true,
        row_ids: Vec::new(),
    });
    let linked_text = "chart bar\ndata_from t3\n";
    let e = element(linked_text);
    let resolved = linked(&e, &|id| (id == "t3").then_some(&table)).expect("the table is found");
    let text = &resolved.chart.as_ref().unwrap().text;
    assert!(text.contains("data\nQ,A\nq1,5"), "{text}");
    assert_eq!(marks(&resolved).len(), 1);
    assert!(
        linked(&e, &|_| None).is_none(),
        "a missing table is not resolved"
    );
    assert!(expand(&e, None).iter().any(|c| {
        c.label
            .as_deref()
            .unwrap_or("")
            .contains("linked to table t3")
    }));
    table.table.as_mut().unwrap().row_ids = vec!["r1".into(), "r2".into()];
    assert!(linked(&e, &|id| (id == "t3").then_some(&table)).is_none());
}

#[test]
fn the_summary_reports_series_and_points() {
    let chart = parse(EXAMPLE).unwrap();
    let e = element(EXAMPLE);
    let value = summary(&chart, &e);
    assert_eq!(value["type"], "bar");
    assert_eq!(value["series"][0]["name"], "2025");
    assert_eq!(value["series"][0]["max"], 150.0);
    assert_eq!(value["categories"][0], "Q1");
}

#[test]
fn a_source_writes_back_to_itself() {
    let chart = parse("chart line\ntitle Latency\nx Day\ny ms min 0\nsmooth\nmarkers\nseries p99 #e03131 dashed\ndata\nDay,p50,p99\nMon,12,80\nTue,14,\n").unwrap();
    assert_eq!(parse(&chart.to_source()).unwrap(), chart);
}
