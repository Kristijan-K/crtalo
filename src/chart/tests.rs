//! Unit tests for the chart source, its layout and its expansion into elements.
use super::layout::{self, Grow, Reveal, axis_scale, format_number, nice_ticks};
use super::*;
use crate::chart_source::{Op, apply};
use crate::scene::{ChartData, Hand};
use serde_json::json;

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
    assert_eq!(hit(&e, inside).map(|h| h.id).as_deref(), Some("Two"));
    assert_eq!(hit(&e, [-500.0, -500.0]), None);
}

#[test]
fn legend_hit_names_the_series_a_legend_entry_shows() {
    let chart = parse(EXAMPLE).unwrap();
    let (w, h) = (640.0, 420.0);
    let rect = layout::plan(&chart, w, h)
        .parts
        .into_iter()
        .find_map(|part| match part.shape {
            layout::Shape::Text { rect, text, .. } if text == "2026" => Some(rect),
            _ => None,
        })
        .expect("the legend draws the 2026 entry");
    let point = [(rect[0] + rect[2]) / 2.0, (rect[1] + rect[3]) / 2.0];
    assert_eq!(
        layout::legend_hit(&chart, w, h, point).as_deref(),
        Some("2026")
    );
    assert_eq!(layout::legend_hit(&chart, w, h, [-50.0, -50.0]), None);
    let pie = parse(
        "chart pie
data
A,1
B,2
",
    )
    .unwrap();
    assert_eq!(
        layout::legend_hit(&pie, w, h, point),
        None,
        "a pie's legend lists slices, not series"
    );
}

#[test]
fn axis_title_hit_names_the_axis_whose_title_text_a_point_lands_on() {
    let chart = parse(EXAMPLE).unwrap();
    let (w, h) = (640.0, 420.0);
    let rect = layout::plan(&chart, w, h)
        .parts
        .into_iter()
        .find_map(|part| match part.shape {
            layout::Shape::Text { rect, text, .. } if text == "Sales" => Some(rect),
            _ => None,
        })
        .expect("the y title draws as Sales");
    let point = [(rect[0] + rect[2]) / 2.0, (rect[1] + rect[3]) / 2.0];
    assert_eq!(
        layout::axis_title_hit(&chart, w, h, point),
        Some(("y_title", rect))
    );
    assert_eq!(
        layout::axis_title_hit(&chart, w, h, [-50.0, -50.0]),
        None,
        "off the title's own box"
    );

    let mut e = element(EXAMPLE);
    e.x = 50.0;
    e.y = 30.0;
    let world = [
        rect[0] + e.x + (rect[2] - rect[0]) / 2.0,
        rect[1] + e.y + (rect[3] - rect[1]) / 2.0,
    ];
    assert_eq!(
        axis_title_hit(&e, world).map(|(key, _)| key),
        Some("y_title"),
        "the element's own position offsets the hit"
    );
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
    let mut clean = element("chart bar\nlook clean\ndata\nQ,A\nq1,3\n");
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
    let resolved = linked(&e, &|id| (id == "t3").then_some(&table))
        .expect("the table resolves")
        .expect("the chart has a link");
    let text = &resolved.chart.as_ref().unwrap().text;
    assert!(text.contains("data\nQ,A\nq1,5"), "{text}");
    assert_eq!(marks(&resolved).len(), 1);
    let missing = linked(&e, &|_| None).unwrap_err();
    assert!(missing.contains("not an ordinary table"), "{missing}");
    assert!(expand(&e, None).iter().any(|c| {
        c.label
            .as_deref()
            .unwrap_or("")
            .contains("linked to table t3")
    }));
    table.table.as_mut().unwrap().row_ids = vec!["r1".into(), "r2".into()];
    let erd = linked(&e, &|id| (id == "t3").then_some(&table)).unwrap_err();
    assert!(erd.contains("ERD table"), "{erd}");
}

fn table_with(rows: Vec<Vec<&str>>) -> Element {
    let mut table = Element::new("table", 0.0, 0.0);
    table.id = "t3".into();
    table.table = Some(crate::scene::TableData {
        rows: rows
            .into_iter()
            .map(|r| r.into_iter().map(String::from).collect())
            .collect(),
        header: true,
        row_ids: Vec::new(),
    });
    table
}

#[test]
fn a_bad_row_of_a_linked_table_is_named_by_its_row_number() {
    let table = table_with(vec![vec!["Q", "A"], vec!["q1", "5"], vec!["q2", "x"]]);
    let e = element("chart bar\ndata_from t3\n");
    let message = linked(&e, &|id| (id == "t3").then_some(&table)).unwrap_err();
    assert!(message.starts_with("linked table t3, row 3:"), "{message}");
    assert!(message.contains("not a number"), "{message}");
}

#[test]
fn a_linked_chart_draws_its_link_error_in_a_card() {
    let e = element("chart bar\ndata_from t9\n");
    let children = expand_linked(&e, &|_| None, None);
    assert!(
        children.iter().any(|c| c
            .label
            .as_deref()
            .unwrap_or("")
            .contains("not an ordinary table")),
        "the error card names the link"
    );
}

#[test]
fn a_json_chart_refuses_data_from_with_categories_or_series() {
    let err = from_json(&json!({
        "type": "bar",
        "data_from": "t3",
        "categories": ["A"],
        "series": [{"name": "S", "values": [1]}]
    }))
    .unwrap_err();
    assert!(
        err.contains("data_from") && err.contains("categories"),
        "{err}"
    );
    assert!(from_json(&json!({"type": "bar", "data_from": "t3"})).is_ok());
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

/// The text of every label a plan draws.
fn labels(plan: &layout::Plan) -> Vec<String> {
    plan.parts
        .iter()
        .filter_map(|p| match &p.shape {
            layout::Shape::Text { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

/// The plan as text, so a NaN or infinite coordinate anywhere shows up.
fn is_finite_plan(plan: &layout::Plan) -> bool {
    let text = format!("{:?}", plan.parts);
    !text.contains("NaN") && !text.contains("inf")
}

#[test]
fn a_huge_plot_step_draws_no_ticks_and_does_not_panic() {
    let chart =
        parse("chart plot\nx x from 10000000000 to 10000000001 step 0.000000001\nfn x\n").unwrap();
    let plan = layout::plan(&chart, 640.0, 420.0);
    assert!(plan.parts.len() < 5_000);
    assert!(is_finite_plan(&plan));
    let ticks = nice_ticks(0.0, 1e300, 5);
    assert!(ticks.values.len() <= 1_001);
    assert!(ticks.values.iter().all(|v| v.is_finite()));
}

#[test]
fn nice_ticks_survive_a_denormal_or_huge_range() {
    let tiny = nice_ticks(0.0, 5e-324, 5);
    assert!(tiny.values.len() <= 10, "{:?}", tiny.values);
    assert!(tiny.values.iter().all(|v| v.is_finite()));
    let huge = nice_ticks(-f64::MAX / 2.0, f64::MAX / 2.0, 5);
    assert!(huge.values.len() <= 1_001);
    let far = nice_ticks(1e20, 1e20 + 1e4, 5);
    assert!(far.values.len() <= 1_001);
}

#[test]
fn a_log_axis_range_is_bounded() {
    let axis = Axis {
        log: true,
        ..Axis::default()
    };
    let (_, values, _) = axis_scale(
        &Axis {
            max: Some(1e308),
            ..axis.clone()
        },
        1.0,
        10.0,
    );
    assert!(values.len() <= 320);
    let (_, values, _) = axis_scale(
        &Axis {
            min: Some(1.8e307),
            ..axis
        },
        1.0,
        10.0,
    );
    assert!(values.len() <= 320);
}

#[test]
fn a_plot_y_axis_uses_its_from_and_to() {
    // The x labels here are 0.5 apart, so no x label reads 5 or -5.
    let chart =
        parse("chart plot\nx x from -1 to 1 step 0.5\ny y from -2 to 2\nfn 5*sin(x)\n").unwrap();
    let text = labels(&layout::plan(&chart, 640.0, 420.0));
    assert!(
        text.contains(&"-2".to_owned()) && text.contains(&"2".to_owned()),
        "{text:?}"
    );
    assert!(!text.iter().any(|t| t == "5" || t == "-5"), "{text:?}");
}

#[test]
fn a_log_axis_with_zeros_and_negatives_draws_only_finite_shapes() {
    for kind in ["bar", "line", "area"] {
        let chart = parse(&format!(
            "chart {kind}\ny log\ndata\nQ,A\nq1,0\nq2,10\nq3,100\nq4,-5\n"
        ))
        .unwrap();
        let plan = layout::plan(&chart, 640.0, 420.0);
        assert!(is_finite_plan(&plan), "{kind} has a non-finite shape");
        assert!(!plan.datums.is_empty(), "{kind} keeps the positive points");
    }
}

#[test]
fn huge_stacks_draw_only_finite_shapes() {
    let chart = parse("chart bar\nstack\ndata\nQ,A,B\nq1,1e308,1e308\nq2,1e308,-1e308\n").unwrap();
    assert!(is_finite_plan(&layout::plan(&chart, 640.0, 420.0)));
    let line = parse("chart line\ny log\ndata\nQ,A\nq1,1e308\nq2,1e-308\n").unwrap();
    assert!(is_finite_plan(&layout::plan(&line, 640.0, 420.0)));
}

#[test]
fn a_zero_height_or_tiny_box_draws_nothing() {
    let chart = parse(EXAMPLE).unwrap();
    assert!(layout::plan(&chart, 30.0, 30.0).parts.is_empty());
    assert!(layout::plan(&chart, 0.0, 0.0).parts.is_empty());
}

#[test]
fn a_line_break_in_a_header_value_is_refused_and_names_the_key() {
    let text = "chart bar\ndata\nQ,A\nq1,1\n";
    let err = apply(
        text,
        &[Op::SetOption {
            key: "title".into(),
            value: "x\nlabels values".into(),
        }],
    )
    .unwrap_err();
    assert!(err.contains("title"), "{err}");
    assert!(parse("chart bar\ntitle a\u{7}b\ndata\nQ,A\nq1,1\n").is_err());
    let json_err = from_json(&json!({
        "type": "bar",
        "title": "a\nlabels values",
        "categories": ["q1"],
        "series": [{"name": "A", "values": [1]}]
    }))
    .unwrap_err();
    assert!(json_err.contains("title"), "{json_err}");
    assert!(
        from_json(
            &json!({"type":"bar","categories":["q1"],"series":[{"name":"A\nB","values":[1]}]})
        )
        .is_err()
    );
}

#[test]
fn a_non_finite_or_misplaced_axis_option_is_refused() {
    let text = "chart bar\ndata\nQ,A\nq1,1\n";
    for value in ["NaN", "inf"] {
        let op = Op::SetOption {
            key: "x_min".into(),
            value: value.into(),
        };
        assert!(apply(text, &[op]).is_err(), "{value}");
    }
    let range = [
        Op::SetOption {
            key: "x_min".into(),
            value: "5".into(),
        },
        Op::SetOption {
            key: "x_max".into(),
            value: "2".into(),
        },
    ];
    assert!(apply(text, &range).is_err());
}

#[test]
fn a_linked_chart_refuses_set_data() {
    let linked = "chart bar\ndata_from t3\n";
    let op = Op::SetData {
        csv: "Q,A\nq1,1\n".into(),
    };
    let err = apply(linked, &[op]).unwrap_err();
    assert!(err.contains("t3"), "{err}");
}

#[test]
fn a_row_with_more_cells_than_the_header_is_refused_with_its_line() {
    let err = error_of("chart bar\ndata\nQ,A,B\nq1,1,2,3,4\n");
    assert!(err.contains("line 4"), "{err}");
    assert!(parse("chart bar\ndata\nQ,A,B\nq1,1,2,\n").is_ok());
}

#[test]
fn a_row_wider_than_the_header_is_an_error_not_a_cut() {
    let wide = vec!["1"; 161].join(",");
    let err = error_of(&format!("chart bar\ndata\nQ,A\nq1,{wide}\n"));
    assert!(
        err.contains("line 4") && err.contains("more cells"),
        "{err}"
    );
}

#[test]
fn a_series_with_values_and_no_categories_is_refused() {
    let err = from_json(&json!({"type": "bar", "series": [{"name": "A", "values": [1, 2, 3]}]}))
        .unwrap_err();
    assert!(err.contains("no categories"), "{err}");
    let err = from_json(&json!({"type": "bar", "categories": ["q1"], "series": [{"name": "A", "values": [1, 2, 3]}]}))
        .unwrap_err();
    assert!(err.contains("3 values"), "{err}");
}

#[test]
fn repeated_categories_get_their_own_ids() {
    let chart = parse("chart bar\ndata\nQ,A\na b,1\na-b,2\na b,3\n").unwrap();
    let plan = layout::plan(&chart, 640.0, 420.0);
    let ids: Vec<&str> = plan.datums.iter().map(|d| d.id.as_str()).collect();
    assert_eq!(ids, ["a-b", "a-b-2", "a-b-3"]);
}

#[test]
fn a_format_with_many_decimals_is_capped() {
    let pattern = format!("0.{}", "0".repeat(2000));
    assert!(format_number(1.0, Some(&pattern), 1.0).len() <= 20);
}

#[test]
fn a_scatter_line_percent_and_horizontal_bar_draw_their_points() {
    let scatter = parse("chart scatter\ndata\nX,Y\n1,2\n3,4\n").unwrap();
    let ids: Vec<String> = layout::plan(&scatter, 640.0, 420.0)
        .datums
        .into_iter()
        .map(|d| d.id)
        .collect();
    assert_eq!(ids, ["#1", "#2"]);
    let line = parse("chart line\nmarkers\ndata\nQ,A,B\nq1,1,2\nq2,3,4\nq3,5,6\n").unwrap();
    assert_eq!(layout::plan(&line, 640.0, 420.0).datums.len(), 6);
    let area = parse("chart area\ndata\nQ,A,B\nq1,1,2\nq2,3,4\n").unwrap();
    assert!(is_finite_plan(&layout::plan(&area, 640.0, 420.0)));
    let percent = parse("chart bar\nstack 100\nlabels percent\ndata\nQ,A,B\nq1,1,1\n").unwrap();
    assert!(labels(&layout::plan(&percent, 640.0, 420.0)).contains(&"50%".to_owned()));
    let horizontal = parse("chart bar\nhorizontal\ndata\nQ,A\nq1,4\n").unwrap();
    let ids: Vec<String> = layout::plan(&horizontal, 640.0, 420.0)
        .datums
        .into_iter()
        .map(|d| d.id)
        .collect();
    assert_eq!(ids, ["q1"]);
}

#[test]
fn a_user_bound_below_the_data_keeps_a_real_range() {
    // Data of 20 to 40 with a minimum of 50: the axis runs from 50 up, and nothing is drawn outside it.
    let chart = parse("chart bar\ny min 50\ndata\nQ,A\nq1,20\nq2,40\n").unwrap();
    let plan = layout::plan(&chart, 640.0, 420.0);
    assert!(is_finite_plan(&plan));
    let ticks = labels(&plan);
    assert!(
        ticks.contains(&"50".to_string()) && ticks.contains(&"55".to_string()),
        "{ticks:?}"
    );
    assert!(
        datum_ids(
            "chart bar\ny min 50\ndata\nQ,A\nq1,20\nq2,40\n",
            640.0,
            420.0
        )
        .is_empty()
    );
}

#[test]
fn a_user_bound_above_the_data_keeps_a_real_range() {
    let text = "chart line\ny max 5\ndata\nQ,A\nq1,10\nq2,20\n";
    let chart = parse(text).unwrap();
    let plan = layout::plan(&chart, 640.0, 420.0);
    assert!(is_finite_plan(&plan));
    assert!(labels(&plan).len() >= 2, "the axis keeps its tick labels");
    assert!(
        datum_ids(text, 640.0, 420.0).is_empty(),
        "points above the axis are not drawn"
    );
}

#[test]
fn points_outside_a_bound_are_left_out_and_the_rest_stay() {
    let text = "chart line\ny min 30\ndata\nQ,A\nq1,20\nq2,35\nq3,40\n";
    let ids = datum_ids(text, 640.0, 420.0);
    assert!(
        !ids.contains("q1") && ids.contains("q2") && ids.contains("q3"),
        "{ids:?}"
    );
}

#[test]
fn a_stacked_line_stays_inside_its_axis() {
    let text = "chart line\nstack\ndata\nQ,A,B\nq1,10,10\nq2,10,10\n";
    let chart = parse(text).unwrap();
    let plan = layout::plan(&chart, 640.0, 420.0);
    assert!(is_finite_plan(&plan));
    for id in datum_ids(text, 640.0, 420.0) {
        let p = plan.datums.iter().find(|d| d.id == id).unwrap().point;
        assert!(p[1] >= PAD_BOX && p[1] <= 420.0 - PAD_BOX, "{id} at {p:?}");
    }
}

/// The margin the layout keeps around a chart, for checks that points are in the box.
const PAD_BOX: f32 = layout::PAD;

#[test]
fn a_long_legend_in_a_small_box_draws_nothing() {
    let name = "a series name that is far too long for a box this small to hold beside its bars";
    let chart = parse(&format!("chart bar\nlegend right\ndata\nQ,{name}\nq1,1\n")).unwrap();
    let plan = layout::plan(&chart, 120.0, 120.0);
    assert!(plan.parts.is_empty(), "{} parts", plan.parts.len());
    assert!(plan.datums.is_empty());
}

#[test]
fn blank_lines_do_not_count_against_the_row_limit() {
    let mut text = String::from("chart bar\ndata\nQ,A\n");
    for i in 0..1500 {
        text.push_str(&format!("\nq{i},1\n\n"));
    }
    let chart = parse(&text).unwrap();
    assert_eq!(chart.categories.len(), 1500);
}

#[test]
fn too_many_rows_are_refused_not_cut() {
    let mut text = String::from("chart bar\ndata\nQ,A\n");
    for i in 0..=MAX_CATEGORIES {
        text.push_str(&format!("\nq{i},1\n"));
    }
    assert!(error_of(&text).contains("more than"), "{}", error_of(&text));
}

#[test]
fn a_hand_drawn_element_with_no_look_word_replays_with_the_pen() {
    use super::Replay;
    let mut sketch = element("chart bar\ndata\nQ,A\nq1,3\n");
    sketch.hand = Some(Hand::Sketch);
    assert!(matches!(replay_mode(&sketch), Some(Replay::Pen)));
    assert!(
        expand(&sketch, None)
            .iter()
            .any(|c| c.hand == Some(Hand::Sketch))
    );
    let mut clean_look = element("chart bar\nlook clean\ndata\nQ,A\nq1,3\n");
    clean_look.hand = Some(Hand::Sketch);
    assert!(matches!(replay_mode(&clean_look), Some(Replay::Grow)));
    assert!(expand(&clean_look, None).iter().all(|c| c.hand.is_none()));
    let mut plain = element("chart bar\ndata\nQ,A\nq1,3\n");
    plain.hand = Some(Hand::Clean);
    assert!(matches!(replay_mode(&plain), Some(Replay::Grow)));
    let mut replay_grow = element("chart bar\nreplay grow\ndata\nQ,A\nq1,3\n");
    replay_grow.hand = Some(Hand::Sketch);
    assert!(matches!(replay_mode(&replay_grow), Some(Replay::Grow)));
}

#[test]
fn markers_pop_as_the_trace_reaches_each_point() {
    // The categories are evenly spaced, but the values climb unevenly, so the pieces of the line differ in length.
    let chart = parse("chart line\nmarkers\ndata\nQ,A\nq1,0\nq2,100\nq3,110\nq4,300\n").unwrap();
    let plan = layout::plan(&chart, 640.0, 420.0);
    // The series is the traced line with one point per category; the axes are traced too.
    let trace = plan
        .parts
        .iter()
        .find(|p| {
            matches!(&p.shape, layout::Shape::Poly { points, .. } if points.len() == 4)
                && matches!(p.reveal, layout::Reveal::Trace)
        })
        .expect("the line is traced");
    let dots: Vec<(f32, crate::geometry::Point)> = plan
        .parts
        .iter()
        .filter_map(|p| match &p.shape {
            layout::Shape::Dot { centre, .. } => Some((p.start, *centre)),
            _ => None,
        })
        .collect();
    assert_eq!(dots.len(), 4);
    let starts: Vec<f32> = dots.iter().map(|d| d.0).collect();
    assert!(starts.windows(2).all(|w| w[0] <= w[1]), "{starts:?}");
    for (at, centre) in dots {
        let Some(layout::Shape::Poly { points, .. }) = super::reveal::shape_at(trace, at) else {
            panic!("the trace is drawn at {at}");
        };
        let head = points.last().copied().unwrap_or([f32::NAN, f32::NAN]);
        assert!(
            (head[0] - centre[0]).abs() < 0.01 && (head[1] - centre[1]).abs() < 0.01,
            "the head at {at} is {head:?}, not the point {centre:?}"
        );
    }
}

/// The direction each bar of a source grows in, in the order the plan draws them.
fn bar_grows(text: &str) -> Vec<Grow> {
    let chart = parse(text).expect("a bar chart");
    layout::plan(&chart, 640.0, 420.0)
        .parts
        .iter()
        .filter_map(|p| match p.reveal {
            Reveal::Rise(grow) => Some(grow),
            _ => None,
        })
        .collect()
}

#[test]
fn bars_grow_from_zero_up_or_down_and_right_or_left_by_their_sign() {
    assert_eq!(
        bar_grows("chart bar\ndata\nQ,A\nq1,-10\nq2,5\n"),
        [Grow::Down, Grow::Up]
    );
    assert_eq!(
        bar_grows("chart bar\nhorizontal\ndata\nQ,A\nq1,4\nq2,-3\n"),
        [Grow::Right, Grow::Left]
    );
}

#[test]
fn a_chart_summary_lists_at_most_200_data_points_and_says_how_many_there_are() {
    let mut text = String::from("chart bar\ndata\nQ,A\n");
    for k in 0..250 {
        text.push_str(&format!("c{k},{}\n", k + 1));
    }
    let e = element(&text);
    let value = summary(&parse(&text).expect("a bar chart"), &e);
    assert_eq!(value["datum_count"], 250);
    assert_eq!(value["datums"].as_array().map(Vec::len), Some(200));
    assert_eq!(value["datums_truncated"], true);
}

#[test]
fn axis_titles_with_setting_words_round_trip() {
    for title in [
        "Time to market",
        "Days from launch",
        "Sales (max) and min",
        "  spaced  out ",
    ] {
        let mut chart = parse("chart line\ndata\nQ,A\nq1,1\nq2,2\n").unwrap();
        chart.x.title = Some(title.into());
        chart.y.title = Some(title.into());
        let source = chart.to_source();
        let back = parse(&source).unwrap_or_else(|e| panic!("{source}: {e}"));
        assert_eq!(back.x.title.as_deref(), Some(title), "{source}");
        assert_eq!(back.y.title.as_deref(), Some(title), "{source}");
    }
    let text = "chart line\ndata\nQ,A\nq1,1\n";
    let set = |key: &str, value: &str| Op::SetOption {
        key: key.into(),
        value: value.into(),
    };
    let edited = apply(text, &[set("x_title", "Time to market")]).unwrap();
    assert_eq!(
        parse(&edited).unwrap().x.title.as_deref(),
        Some("Time to market")
    );
    let err = apply(text, &[set("x_title", "say \"hi\"")]).unwrap_err();
    assert!(err.contains("double quote"), "{err}");
    assert!(parse("chart line\nx \"Time to market\ndata\nQ,A\nq1,1\n").is_err());
    assert!(parse("chart line\nx \"Time\" to market\ndata\nQ,A\nq1,1\n").is_err());
}

#[test]
fn json_looks_are_checked_and_never_read_as_other_words() {
    let point = |extra: Value| {
        let mut p = json!({"x": 1, "y": 2});
        p.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        from_json(&json!({"type": "plot", "points": [p]}))
    };
    assert!(
        point(json!({"colour": "red"}))
            .unwrap_err()
            .contains("not a colour")
    );
    assert!(point(json!({"label": "dashed"})).is_ok());
    assert!(
        point(json!({"dash": "dotted"}))
            .unwrap_err()
            .contains("takes no dash")
    );
    assert!(point(json!({"label": "#1 seller"})).is_err());
    let source = point(json!({"colour": "#e03131", "label": "Peak value"})).unwrap();
    let spot = &parse(&source).unwrap().points[0];
    assert_eq!(spot.colour.as_deref(), Some("#e03131"));
    assert_eq!(spot.label.as_deref(), Some("Peak value"));
    let function = |extra: Value| {
        let mut f = json!({"expr": "sin(x)"});
        f.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        from_json(&json!({"type": "plot", "functions": [f]}))
    };
    assert!(
        function(json!({"dash": "wavy"}))
            .unwrap_err()
            .contains("wavy")
    );
    assert!(function(json!({"label": "dashed"})).is_err());
    let source = function(json!({"dash": "dashed", "label": "Wave"})).unwrap();
    let f = &parse(&source).unwrap().functions[0];
    assert_eq!(
        (f.dash, f.label.as_deref()),
        (Some(Dash::Dashed), Some("Wave"))
    );
    let series = |extra: Value| {
        let mut s = json!({"name": "A", "values": [1]});
        s.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        from_json(&json!({"type": "bar", "categories": ["q1"], "series": [s]}))
    };
    assert!(
        series(json!({"label": "Total"}))
            .unwrap_err()
            .contains("takes no label")
    );
    assert!(series(json!({"colour": "blue"})).is_err());
    assert!(series(json!({"colour": "#1971c2", "dash": "dotted"})).is_ok());
}

#[test]
fn a_json_chart_refuses_a_non_number_donut_and_a_quoted_series_name() {
    let err = from_json(&json!({
        "type": "donut",
        "donut": "wide",
        "categories": ["a"],
        "series": [{"name": "S", "values": [1]}]
    }))
    .unwrap_err();
    assert!(err.contains("donut"), "{err}");
    let err = from_json(&json!({
        "type": "bar",
        "categories": ["q1"],
        "series": [{"name": "a\"b", "values": [1], "colour": "#e03131"}]
    }))
    .unwrap_err();
    assert!(err.contains("double quote"), "{err}");
}

/// The text of each label the expansion draws, with its box's height.
fn text_boxes(children: &[Element]) -> Vec<(String, f32)> {
    children
        .iter()
        .filter(|c| c.kind == "text")
        .map(|c| (c.label.clone().unwrap_or_default(), c.h))
        .collect()
}

#[test]
fn value_labels_show_on_bars_lines_and_areas_and_fit_their_boxes() {
    // A text box shorter than one line of its text is dropped by the renderer, so every label box must hold one.
    // The values are not tick values of their axes, so only their value labels can match them.
    let line_height = 11.0 * 1.3;
    for (source, expected) in [
        (
            "chart bar\nlabels values\ndata\nQ,2025,2026\nQ1,1234,140.5\nQ2,135.25,160.75\n",
            ["1234", "140.5", "135.25", "160.75"],
        ),
        (
            "chart line\nlabels values\ndata\nQ,A\nq1,3.5\nq2,7.25\n",
            ["3.5", "7.25", "", ""],
        ),
        (
            "chart area\nlabels values\ndata\nQ,A,B\nq1,1.5,2.25\nq2,3.5,4.75\n",
            ["1.5", "2.25", "3.5", "4.75"],
        ),
        (
            "chart bar\nstack\nlabels values\ndata\nQ,A,B\nq1,37.5,61.25\n",
            ["37.5", "61.25", "", ""],
        ),
    ] {
        let children = expand(&element(source), None);
        let boxes = text_boxes(&children);
        for value in expected.iter().filter(|v| !v.is_empty()) {
            let found = boxes.iter().find(|(text, _)| text == value);
            let (_, h) = found.unwrap_or_else(|| panic!("{source}: no label {value} in {boxes:?}"));
            assert!(
                *h >= line_height,
                "{source}: the {value} label box is {h} tall"
            );
        }
    }
    // Labels on a line or area are written above each point, as percentages when asked.
    let percent = expand(
        &element("chart line\nlabels percent\ndata\nQ,A,B\nq1,1,3\n"),
        None,
    );
    assert!(text_boxes(&percent).iter().any(|(t, _)| t == "25%"));
    assert!(text_boxes(&percent).iter().any(|(t, _)| t == "75%"));
    // A stacked segment too short for its label writes none.
    let thin = expand(
        &element("chart bar\nstack\nlabels values\ndata\nQ,A,B\nq1,1234,1\n"),
        None,
    );
    let texts = text_boxes(&thin);
    assert!(texts.iter().any(|(t, _)| t == "1234"), "{texts:?}");
    assert!(!texts.iter().any(|(t, _)| t == "1"), "{texts:?}");
}

#[test]
fn automatic_series_colours_skip_the_colours_a_series_names() {
    // 2026 would take the palette's second colour, which Target names: it takes the next free one instead.
    let chart = parse(
        "chart bar\nseries Target #e03131 dashed\ndata\nQuarter,2025,2026,Target\nQ1,1,2,3\n",
    )
    .unwrap();
    let colours: Vec<String> = (0..chart.series.len())
        .map(|s| chart.series_colour(s))
        .collect();
    assert_eq!(colours[2], "#e03131");
    assert_eq!(colours[0], "#1971c2");
    assert_eq!(colours[1], "#2f9e44", "{colours:?}");
    // 2027 is the third series, so its place would give the palette's third colour, which 2026 names. Index-based
    // colours would share #2f9e44 between 2026 and 2027; the automatic colour moves on to a free one.
    let chart =
        parse("chart line\nseries 2026 #2f9e44\ndata\nQ,2025,2026,2027\nq1,1,2,3\n").unwrap();
    let colours: Vec<String> = (0..chart.series.len())
        .map(|s| chart.series_colour(s))
        .collect();
    assert_eq!(colours, ["#1971c2", "#2f9e44", "#f08c00"]);
    // The drawn bars carry those colours.
    let bars = expand(
        &element(
            "chart bar\nseries Target #e03131\ndata\nQuarter,2025,2026,Target\nQ1,120,140,130\n",
        ),
        None,
    );
    // The bars come first; the legend's swatches follow them.
    let fills: Vec<&str> = bars
        .iter()
        .filter(|c| c.kind == "rect")
        .map(|c| c.style.fill.as_str())
        .collect();
    assert_eq!(fills[..3], ["#1971c2", "#2f9e44", "#e03131"], "{fills:?}");
}

/// The plot's edges, from its two axis lines: left, right, top and bottom.
fn plot_edges(plan: &layout::Plan) -> (f32, f32, f32, f32) {
    let lines: Vec<&Vec<[f32; 2]>> = plan
        .parts
        .iter()
        .filter_map(|p| match &p.shape {
            layout::Shape::Poly { points, stroke, .. }
                if stroke == "#495057" && points.len() == 2 =>
            {
                Some(points)
            }
            _ => None,
        })
        .collect();
    let vertical = lines.iter().find(|p| p[0][0] == p[1][0]).expect("a y axis");
    let horizontal = lines
        .iter()
        .find(|p| p[0][1] == p[1][1])
        .expect("an x axis");
    let top = vertical[0][1].min(vertical[1][1]);
    let bottom = vertical[0][1].max(vertical[1][1]);
    let right = horizontal[0][0].max(horizontal[1][0]);
    (vertical[0][0], right, top, bottom)
}

/// The boxes and texts of a plan's labels, by text.
fn text_rects(plan: &layout::Plan) -> Vec<([f32; 4], String)> {
    plan.parts
        .iter()
        .filter_map(|p| match &p.shape {
            layout::Shape::Text { rect, text, .. } => Some((*rect, text.clone())),
            _ => None,
        })
        .collect()
}

#[test]
fn a_hand_drawn_bar_is_outlined_in_its_series_colour_and_a_clean_one_is_not() {
    let mut hand =
        element("chart bar\nlook hand\nseries A #1971c2 hatch\ndata\nTeam,A\nRed,3\nBlue,6\n");
    hand.hand = Some(Hand::Sketch);
    let bars: Vec<Element> = expand(&hand, None)
        .into_iter()
        .filter(|c| c.kind == "rect")
        .collect();
    assert_eq!(bars.len(), 2);
    for bar in &bars {
        assert_eq!(bar.style.stroke, "#1971c2");
        assert!(bar.style.stroke_width > 0.0);
        assert_eq!(bar.style.fill, "#1971c2");
    }
    let mut clean =
        element("chart bar\nlook clean\nseries A #1971c2 hatch\ndata\nTeam,A\nRed,3\nBlue,6\n");
    clean.hand = Some(Hand::Sketch);
    for bar in expand(&clean, None).iter().filter(|c| c.kind == "rect") {
        assert_eq!(bar.style.stroke, "transparent");
    }
}

#[test]
fn a_scatter_keeps_its_points_off_the_frame_unless_its_axis_is_bounded() {
    let chart = parse("chart scatter\ndata\nX,Y\n160,55\n185,84\n").unwrap();
    let plan = layout::plan(&chart, 640.0, 420.0);
    let (left, right, top, bottom) = plot_edges(&plan);
    let dots: Vec<[f32; 2]> = plan
        .parts
        .iter()
        .filter_map(|p| match &p.shape {
            layout::Shape::Dot { centre, .. } => Some(*centre),
            _ => None,
        })
        .collect();
    assert_eq!(dots.len(), 2);
    for d in &dots {
        assert!(
            d[0] > left + 1.0 && d[0] < right - 1.0 && d[1] > top + 1.0 && d[1] < bottom - 1.0,
            "{d:?} on the frame {left} {right} {top} {bottom}"
        );
    }
    // A bound the user sets is kept: the axis starts at 55, so the point at 55 sits on the bottom edge.
    let bounded = parse("chart scatter\ny min 55\ndata\nX,Y\n160,55\n185,84\n").unwrap();
    let plan = layout::plan(&bounded, 640.0, 420.0);
    let (_, _, _, bottom) = plot_edges(&plan);
    assert!(
        plan.parts.iter().any(|p| matches!(
            &p.shape,
            layout::Shape::Dot { centre, .. } if (centre[1] - bottom).abs() < 1e-3
        )),
        "the bounded axis keeps its bottom"
    );
}

#[test]
fn an_untitled_chart_gives_its_whole_box_to_the_plot_and_a_titled_one_keeps_a_band() {
    for source in [
        "chart bar\ndata\nTeam,A\nRed,8\nBlue,6\n",
        "chart line\ndata\nTeam,A\nRed,8\nBlue,6\n",
        "chart scatter\ndata\nX,Y\n1,2\n3,4\n",
    ] {
        let plan = layout::plan(&parse(source).unwrap(), 640.0, 420.0);
        let (_, _, top, _) = plot_edges(&plan);
        assert_eq!(top, layout::PAD, "{source}");
    }
    // A title takes its own line, and the band under it (one row) stays clear of the top tick label.
    let titled = layout::plan(
        &parse("chart bar\ntitle Sketch\ndata\nTeam,A\nRed,8\nBlue,6\n").unwrap(),
        640.0,
        420.0,
    );
    let (_, _, top, _) = plot_edges(&titled);
    assert!(
        top >= layout::PAD + 22.0 + layout::ROW_H,
        "the plot starts at {top}"
    );
}

#[test]
fn a_value_label_at_the_top_of_the_plot_stays_clear_of_the_axis_title() {
    // The leftmost bar is the highest, so it sits at the top of the scale, where its label would meet the title.
    let chart =
        parse("chart bar\nlabels values\ny Revenue\ndata\nQ,A,B\nQ1,250,120\nQ2,100,80\n").unwrap();
    let plan = layout::plan(&chart, 640.0, 420.0);
    let (left, _, top, _) = plot_edges(&plan);
    let texts = text_rects(&plan);
    let title = texts
        .iter()
        .find(|(_, t)| t == "Revenue")
        .expect("the y title")
        .0;
    // Two boxes read 250: the tick at the top of the scale, and the bar's value label inside the plot.
    let value = texts
        .iter()
        .find(|(r, t)| t == "250" && r[0] > left)
        .expect("the value label")
        .0;
    assert!(
        value[1] >= top - 1e-3,
        "the label {value:?} rises above the plot top {top}"
    );
    for (rect, text) in texts.iter().filter(|(r, t)| t == "250" && *r != title) {
        let overlap_x = title[2].min(rect[2]) - title[0].max(rect[0]);
        let overlap_y = title[3].min(rect[3]) - title[1].max(rect[1]);
        assert!(
            !(overlap_x > 0.5 && overlap_y > 0.5),
            "{text:?} {rect:?} meets the axis title {title:?}"
        );
    }
}

#[test]
// The -6.28 and 6.28 literals below are the chart's own input values, the range the chart is asked to draw.
// They are not TAU, but clippy's approx_constant lint reads them as one, so it is allowed for this test only.
#[allow(clippy::approx_constant)]
fn a_plot_x_axis_runs_exactly_from_to_and_its_ticks_sit_inside() {
    for source in [
        "chart plot\nx x from -6.28 to 6.28\nfn 0\npoint -6.28 0\npoint 6.28 0\n",
        "chart plot\nx x from -6.28 to 6.28 step pi/2\nfn 0\npoint -6.28 0\npoint 6.28 0\n",
    ] {
        let chart = parse(source).unwrap();
        let plan = layout::plan(&chart, 640.0, 420.0);
        // The constant function is sampled from one end of the x range to the other: those are the frame's sides.
        let curve = plan
            .parts
            .iter()
            .find_map(|p| match &p.shape {
                layout::Shape::Poly { points, width, .. } if *width == 2.0 => Some(points.clone()),
                _ => None,
            })
            .expect("the function is drawn");
        let (left, right) = (curve[0][0], curve[curve.len() - 1][0]);
        // The points at from and to sit on those sides.
        let dots: Vec<f32> = plan
            .parts
            .iter()
            .filter_map(|p| match &p.shape {
                layout::Shape::Dot { centre, .. } => Some(centre[0]),
                _ => None,
            })
            .collect();
        assert!(
            (dots[0] - left).abs() < 1e-3 && (dots[1] - right).abs() < 1e-3,
            "{dots:?} vs {left} {right}"
        );
        // The x tick values are inside from..to, and the axis draws no -10 or 10.
        let ticks: Vec<f64> = plan
            .parts
            .iter()
            .filter_map(|p| match &p.shape {
                layout::Shape::Text { text, rect, .. }
                    if (rect[0] + rect[2]) / 2.0 >= left - 0.5
                        && (rect[0] + rect[2]) / 2.0 <= right + 0.5 =>
                {
                    text.parse::<f64>().ok()
                }
                _ => None,
            })
            .collect();
        assert!(ticks.len() >= 2, "{source}: {ticks:?}");
        assert!(
            ticks
                .iter()
                .all(|t| *t >= -6.28 - 1e-9 && *t <= 6.28 + 1e-9),
            "{source}: {ticks:?}"
        );
    }
}

/// The top of the vertical axis lines in a plan: the highest point any axis reaches.
fn axis_top(plan: &layout::Plan) -> f32 {
    plan.parts
        .iter()
        .filter_map(|p| match &p.shape {
            layout::Shape::Poly { points, stroke, .. }
                if stroke == "#495057" && points.len() == 2 && points[0][0] == points[1][0] =>
            {
                Some(points[0][1].min(points[1][1]))
            }
            _ => None,
        })
        .fold(f32::MAX, f32::min)
}

#[test]
fn the_plot_keeps_a_gap_under_its_title_and_no_label_meets_the_title() {
    // Each source with the titles in it: the chart's, and an axis title when it has one.
    let cases: [(&str, &[&str]); 6] = [
        (
            "chart bar\ntitle Sketch\nstack\ndata\nTeam,A,B\nRed,3,5\nBlue,6,2\n",
            &["Sketch"],
        ),
        (
            "chart bar\ntitle Sketch\ny Revenue\ndata\nTeam,A\nRed,8\nBlue,6\n",
            &["Sketch", "Revenue"],
        ),
        (
            "chart bar\ntitle Sketch\nhorizontal\ndata\nTeam,A\nRed,8\nBlue,6\n",
            &["Sketch"],
        ),
        (
            "chart line\ntitle Sketch\ndata\nTeam,A\nRed,8\nBlue,6\n",
            &["Sketch"],
        ),
        (
            "chart scatter\ntitle Sketch\ny kg\ndata\ncm,kg\n160,55\n185,84\n",
            &["Sketch", "kg"],
        ),
        (
            "chart plot\ntitle Sketch\ny y from 0 to 8\nfn x\n",
            &["Sketch"],
        ),
    ];
    for (source, titles) in cases {
        let chart = parse(source).unwrap();
        let plan = layout::plan(&chart, 640.0, 420.0);
        let boxes: Vec<([f32; 4], String)> = plan
            .parts
            .iter()
            .filter_map(|p| match &p.shape {
                layout::Shape::Text { rect, text, .. } => Some((*rect, text.clone())),
                _ => None,
            })
            .collect();
        let title = boxes
            .iter()
            .find(|(_, t)| t == "Sketch")
            .expect("the title")
            .0;
        let top = axis_top(&plan);
        assert!(
            top >= title[3] + 8.0,
            "{source}: the plot starts at {top}, the title ends at {}",
            title[3]
        );
        // No label box overlaps a title box, whether the chart's or an axis title's.
        for (title_box, text) in boxes.iter().filter(|(_, t)| titles.contains(&t.as_str())) {
            for (other, other_text) in boxes.iter().filter(|(_, t)| t != text) {
                let overlap_x = title_box[2].min(other[2]) - title_box[0].max(other[0]);
                let overlap_y = title_box[3].min(other[3]) - title_box[1].max(other[1]);
                assert!(
                    !(overlap_x > 0.5 && overlap_y > 0.5),
                    "{source}: {text:?} {title_box:?} overlaps {other_text:?} {other:?}"
                );
            }
        }
    }
}

#[test]
fn a_right_axis_series_gets_its_own_scale_ticks_title_and_legend_mark() {
    let chart = parse(
        "chart bar\ny Revenue\ny2 Margin % max 40\nseries Margin axis right\ndata\nQ,Revenue,Margin\nQ1,100,10\nQ2,200,35\n",
    )
    .unwrap();
    let plan = layout::plan(&chart, 640.0, 420.0);
    // Two vertical axis lines: the usual left one, and a second for the right axis.
    let verticals: Vec<f32> = plan
        .parts
        .iter()
        .filter_map(|p| match &p.shape {
            layout::Shape::Poly { points, stroke, .. }
                if stroke == "#495057" && points.len() == 2 && points[0][0] == points[1][0] =>
            {
                Some(points[0][0])
            }
            _ => None,
        })
        .collect();
    assert_eq!(verticals.len(), 2, "{verticals:?}");
    assert_ne!(
        verticals[0], verticals[1],
        "the right axis is not the left one"
    );
    let texts = text_rects(&plan);
    // The right axis's own title, and a tick at its own max (40), which the left axis never reaches.
    assert!(texts.iter().any(|(_, t)| t == "Margin %"), "{texts:?}");
    assert!(texts.iter().any(|(_, t)| t == "40"), "{texts:?}");
    // The legend marks the right-axis series, so it is not read as sharing Revenue's scale.
    assert!(
        texts.iter().any(|(_, t)| t == "Margin (right)"),
        "{texts:?}"
    );
}

#[test]
fn a_right_axis_tick_label_gets_as_much_width_as_the_left_ones_so_it_is_never_cut() {
    // Both axes run 0..50 in steps of 10, so every tick label is the same text on either side:
    // whatever width budget the left axis gives "50", the right axis must give it too, or the
    // real (slightly wider than estimated) glyphs get cut with an ellipsis.
    let chart = parse(
        "chart bar\ny Revenue min 0 max 50\ny2 Share min 0 max 50\nseries Share axis right\ndata\nQ,Revenue,Share\nQ1,10,50\n",
    )
    .unwrap();
    let plan = layout::plan(&chart, 640.0, 420.0);
    let mut fifties: Vec<[f32; 4]> = text_rects(&plan)
        .into_iter()
        .filter(|(_, t)| t == "50")
        .map(|(r, _)| r)
        .collect();
    assert_eq!(
        fifties.len(),
        2,
        "one \"50\" tick on each axis: {fifties:?}"
    );
    fifties.sort_by(|a, b| a[0].partial_cmp(&b[0]).unwrap());
    let (left_w, right_w) = (fifties[0][2] - fifties[0][0], fifties[1][2] - fifties[1][0]);
    assert!(
        right_w >= left_w - 0.01,
        "the right axis's \"50\" got {right_w} wide, less than the left axis's {left_w}"
    );
}

#[test]
fn a_right_axis_datum_is_placed_by_its_own_scale_not_the_left_one() {
    // Share sits at 90% of its own axis (0..10, value 9), near the top of the plot. Read on Revenue's
    // axis instead (0..200), the same value would sit at the bottom, barely off the baseline: reading
    // the wrong scale would move it by most of the plot's height.
    let chart = parse(
        "chart bar\ny Revenue min 0 max 200\ny2 Share min 0 max 10\nseries Share axis right\ndata\nQ,Revenue,Share\nQ1,120,9\n",
    )
    .unwrap();
    let plan = layout::plan(&chart, 640.0, 420.0);
    let (_, _, top, bottom) = plot_edges(&plan);
    let share = plan
        .datums
        .iter()
        .find(|d| d.id == "Share/Q1")
        .expect("the right-axis datum")
        .point;
    let height = bottom - top;
    assert!(
        share[1] <= top + height * 0.3,
        "Share's bar reaches {:?}, which is not near the top of a 0..10 axis at 9 \
         (plot top {top}, bottom {bottom}); it looks like it read Revenue's 0..200 axis instead",
        share
    );
}

#[test]
fn a_series_trace_override_draws_a_different_shape_than_the_chart() {
    // In a bar chart, a series with `line` is drawn as a line centred on each category, not more bars.
    let bar_with_line =
        element("chart bar\nseries Target line\ndata\nQ,Sales,Target\nQ1,100,120\nQ2,150,120\n");
    let children = expand(&bar_with_line, None);
    // Exclude the legend's colour swatches, which are rects too but a fixed 10x10.
    let bars: Vec<&Element> = children
        .iter()
        .filter(|c| c.kind == "rect" && !(c.w == 10.0 && c.h == 10.0))
        .collect();
    assert_eq!(bars.len(), 2, "only Sales drew bars: {bars:?}");
    assert!(
        children.iter().any(|c| c.kind == "line"),
        "Target drew a line over the bars"
    );

    // In a line chart, a series with `bar` is drawn as bars over the lines.
    let line_with_bar =
        element("chart line\nseries Budget bar\ndata\nQ,Sales,Budget\nQ1,100,120\nQ2,150,120\n");
    let children = expand(&line_with_bar, None);
    assert!(
        children.iter().any(|c| c.kind == "rect"),
        "Budget drew bars over the lines"
    );
    assert!(
        children.iter().any(|c| c.kind == "line"),
        "Sales kept its line"
    );
}

#[test]
fn a_combo_overlay_grows_only_after_its_main_group_has_settled() {
    let e =
        element("chart bar\nseries Target line\ndata\nQ,Sales,Target\nQ1,100,120\nQ2,150,110\n");
    let chart = parse(&e.chart.as_ref().unwrap().text).unwrap();
    let plan = layout::plan(&chart, 640.0, 420.0);
    let last_bar = plan
        .parts
        .iter()
        .filter_map(|p| match (&p.reveal, &p.shape) {
            (Reveal::Rise(_), layout::Shape::Box { .. }) => Some(p.end),
            _ => None,
        })
        .fold(0.0_f32, f32::max);
    let first_line = plan
        .parts
        .iter()
        .filter_map(|p| match (&p.reveal, &p.shape) {
            (Reveal::Trace, layout::Shape::Poly { width, .. }) if *width == 2.5 => Some(p.start),
            _ => None,
        })
        .fold(f32::MAX, f32::min);
    assert!(
        last_bar > 0.0 && first_line < f32::MAX,
        "{last_bar} {first_line}"
    );
    assert!(
        first_line >= last_bar - 1e-4,
        "the bars end at {last_bar} but the overlaid line starts at {first_line}"
    );
}

#[test]
fn a_json_series_fill_trace_and_axis_are_accepted_and_a_bad_one_is_named() {
    let text = from_json(&json!({
        "type": "bar",
        "categories": ["q1"],
        "series": [{"name": "A", "values": [1], "fill": "hatch", "trace": "line", "axis": "right"}]
    }))
    .unwrap();
    assert!(text.contains("hatch"), "{text}");
    assert!(text.contains("line"), "{text}");
    assert!(text.contains("axis right"), "{text}");
    assert!(parse(&text).is_ok(), "{text}");

    let left = from_json(&json!({
        "type": "bar",
        "categories": ["q1"],
        "series": [{"name": "A", "values": [1], "axis": "left"}]
    }))
    .unwrap();
    assert!(!left.contains("axis"), "{left}");

    let bad_fill = from_json(&json!({
        "type": "bar", "categories": ["q1"],
        "series": [{"name": "A", "values": [1], "fill": "glitter"}]
    }))
    .unwrap_err();
    assert!(bad_fill.contains("fill"), "{bad_fill}");

    let bad_trace = from_json(&json!({
        "type": "bar", "categories": ["q1"],
        "series": [{"name": "A", "values": [1], "trace": "wiggle"}]
    }))
    .unwrap_err();
    assert!(bad_trace.contains("trace"), "{bad_trace}");

    let bad_axis = from_json(&json!({
        "type": "bar", "categories": ["q1"],
        "series": [{"name": "A", "values": [1], "axis": "up"}]
    }))
    .unwrap_err();
    assert!(bad_axis.contains("axis"), "{bad_axis}");
}

#[test]
fn a_trough_labels_below_and_a_peak_labels_above_clear_of_the_line() {
    let trough = element("chart line\nlabels values\ndata\nQ,A\nQ1,10\nQ2,1\nQ3,10\n");
    let children = expand(&trough, None);
    let label = children
        .iter()
        .filter(|c| c.kind == "text" && c.label.as_deref() == Some("1"))
        .max_by(|a, b| a.x.partial_cmp(&b.x).unwrap())
        .expect("the trough's label");
    let trough_y = marks(&trough)
        .into_iter()
        .map(|m| m.point[1])
        .fold(f32::MIN, f32::max);
    assert!(
        label.y > trough_y,
        "the trough's label sits at {} but its point is at {trough_y}: it should sit below, clear of the two segments that meet above it",
        label.y
    );

    let peak = element("chart line\nlabels values\ny y max 15\ndata\nQ,A\nQ1,1\nQ2,10\nQ3,1\n");
    let children = expand(&peak, None);
    let label = children
        .iter()
        .filter(|c| c.kind == "text" && c.label.as_deref() == Some("10"))
        .max_by(|a, b| a.x.partial_cmp(&b.x).unwrap())
        .expect("the peak's label");
    let peak_y = marks(&peak)
        .into_iter()
        .map(|m| m.point[1])
        .fold(f32::MAX, f32::min);
    assert!(
        label.y + label.h < peak_y,
        "the peak's label sits at {} but its point is at {peak_y}: it should sit above",
        label.y
    );
}

/// Whether a point lies strictly inside a rect [l, t, r, b].
fn inside_rect(p: [f32; 2], rect: [f32; 4]) -> bool {
    p[0] > rect[0] && p[0] < rect[2] && p[1] > rect[1] && p[1] < rect[3]
}

/// Whether the straight segment from `a` to `b` ever enters `rect`, sampled finely enough for a
/// label-sized box.
fn segment_enters(a: [f32; 2], b: [f32; 2], rect: [f32; 4]) -> bool {
    (0..=200).any(|i| {
        let t = i as f32 / 200.0;
        let p = [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
        inside_rect(p, rect)
    })
}

/// A line value keeps a readable, theme-aware surface immediately underneath its text. Other
/// series may be behind it (or be drawn later), so it must also be on top of all data geometry.
#[test]
fn line_value_labels_have_a_theme_aware_backing_above_the_data() {
    for source in [
        "chart line\nlabels values\nseries Rate #e03131\ndata\nQ,Rate\nQ1,1.25\nQ2,8.75\nQ3,2.25\n",
        "chart bar\nlabels values\ny2 Rate min 0 max 10\nseries Rate #e03131 line axis right\ndata\nQ,Sales,Rate\nQ1,120,1.25\nQ2,130,8.75\nQ3,140,2.25\n",
        "chart area\nlabels values\nseries Rate #e03131\ndata\nQ,Rate\nQ1,1.25\nQ2,8.75\nQ3,2.25\n",
    ] {
        let children = expand(&element(source), None);
        let line = children
            .iter()
            .rposition(|c| {
                matches!(c.kind.as_str(), "line" | "freehand") && c.style.stroke == "#e03131"
            })
            .expect("the series geometry");
        for value in ["1.25", "8.75", "2.25"] {
            let i = children
                .iter()
                .position(|c| c.kind == "text" && c.label.as_deref() == Some(value))
                .unwrap_or_else(|| panic!("missing {value} in {source}"));
            let label = &children[i];
            let backing = i
                .checked_sub(1)
                .and_then(|j| children.get(j))
                .expect("backing");
            assert!(i > line, "{source}: {value} is behind its line");
            assert_eq!(backing.kind, "rect", "{source}: {value} has no backing");
            assert_eq!(
                backing.style.fill, "auto",
                "{source}: backing must follow the theme"
            );
            assert_eq!(backing.style.fill_style, FillStyle::Solid);
            assert_eq!(
                (backing.x, backing.y, backing.w, backing.h),
                (label.x, label.y, label.w, label.h)
            );
            for dark in [false, true] {
                let theme = crate::render::Theme::on_paper(None, dark);
                let surface = theme.fill(backing).luminance();
                let ink = theme.label(label).luminance();
                let ratio = (surface.max(ink) + 0.05) / (surface.min(ink) + 0.05);
                assert!(
                    ratio >= 4.5,
                    "{source}: {value} has contrast {ratio} in dark={dark}"
                );
            }
        }
    }
}

#[test]
fn grow_replay_reveals_each_line_value_with_its_backing() {
    let chart = element("chart line\nlabels values\ndata\nQ,Rate\nQ1,1.25\nQ2,8.75\nQ3,2.25\n");
    for step in 0..=50 {
        let children = expand(&chart, Some(step as f32 / 50.0));
        for value in ["1.25", "8.75", "2.25"] {
            if let Some(i) = children
                .iter()
                .position(|c| c.kind == "text" && c.label.as_deref() == Some(value))
            {
                assert!(i > 0);
                let backing = &children[i - 1];
                assert_eq!(
                    (backing.kind.as_str(), backing.style.fill.as_str()),
                    ("rect", "auto")
                );
            }
        }
    }
}

#[test]
fn line_value_backings_are_painted_after_later_series() {
    let chart = element(
        "chart line\nlabels values\ndata\nQ,First,Second\nQ1,1.25,8\nQ2,8.75,2\nQ3,2.25,7\n",
    );
    let children = expand(&chart, None);
    let last_line = children
        .iter()
        .rposition(|c| c.kind == "freehand" && c.style.fill == "transparent")
        .expect("the final series line");
    for value in ["1.25", "8.75", "2.25"] {
        let label = children
            .iter()
            .position(|c| c.kind == "text" && c.label.as_deref() == Some(value))
            .expect("the first series' value");
        assert!(
            label - 1 > last_line,
            "{value}'s backing is below a later series"
        );
    }
}

/// Check the actual polyline, not just its two control points: smoothed curves can bend back into a
/// label even when the straight line between the original data points would not.
#[test]
fn line_value_labels_clear_steep_and_smoothed_segments() {
    for source in [
        "chart line\nlabels values\ny min 0 max 20\nseries Rate #e03131\ndata\nQ,Rate\nQ1,1.25\nQ2,17.75\nQ3,3.25\nQ4,16.75\nQ5,4.25\n",
        "chart line\nlabels values\nsmooth\ny min 0 max 20\nseries Rate #e03131\ndata\nQ,Rate\nQ1,1.25\nQ2,17.75\nQ3,3.25\nQ4,16.75\nQ5,4.25\n",
        "chart bar\nlabels values\ny2 Rate min 0 max 20\nseries Rate #e03131 line axis right\ndata\nQ,Sales,Rate\nQ1,100,1.25\nQ2,130,17.75\nQ3,120,3.25\nQ4,110,16.75\nQ5,140,4.25\n",
        "chart line\nlabels values\ny min 0 max 20\nseries Rate #e03131\ndata\nQ,Rate\nQ1,1.25\nQ2,2.25\nQ3,10.25\nQ4,16.75\nQ5,17.75\n",
    ] {
        let children = expand(&element(source), None);
        let line = children
            .iter()
            .find(|c| c.kind == "freehand" && c.style.stroke == "#e03131")
            .expect("the red series line");
        let points: Vec<_> = line
            .points
            .iter()
            .map(|p| [p[0] + line.x, p[1] + line.y])
            .collect();
        for value in if source.contains("Q2,2.25") {
            ["1.25", "2.25", "10.25", "16.75", "17.75"]
        } else {
            ["1.25", "17.75", "3.25", "16.75", "4.25"]
        } {
            let label = children
                .iter()
                .find(|c| c.kind == "text" && c.label.as_deref() == Some(value))
                .unwrap_or_else(|| panic!("missing {value} in {source}"));
            // A small margin matters too: otherwise a wide stroke can still touch the text box.
            let rect = [
                label.x - 2.0,
                label.y - 2.0,
                label.x + label.w + 2.0,
                label.y + label.h + 2.0,
            ];
            assert!(
                !points.windows(2).any(|p| segment_enters(p[0], p[1], rect)),
                "{source}: the line crosses value {value}'s box {rect:?}"
            );
        }
    }
}

#[test]
fn a_peak_at_the_axis_top_with_no_headroom_dodges_its_label_round_the_line() {
    // Q3's value equals the chart's auto-scaled max exactly, since no `y max` gives it headroom: the
    // point sits right on frame.t, so the usual "label above the peak" spot has no room at all, and
    // falling back to "below, centred" would run the label straight through both segments that meet
    // at the peak.
    let el = element("chart line\nlabels values\ndata\nQ,A\nQ1,10\nQ2,1\nQ3,10\nQ4,2\nQ5,9\n");
    let points: Vec<[f32; 2]> = marks(&el).into_iter().map(|m| m.point).collect();
    let (q2, q3, q4) = (points[1], points[2], points[3]);
    let children = expand(&el, None);
    let label = children
        .iter()
        .find(|c| {
            c.kind == "text" && c.label.as_deref() == Some("10") && (c.x - q3[0]).abs() < 80.0
        })
        .expect("the peak's own label");
    let rect = [label.x, label.y, label.x + label.w, label.y + label.h];
    assert!(
        !segment_enters(q2, q3, rect),
        "the peak's label {rect:?} crosses its segment from Q2 {q2:?}"
    );
    assert!(
        !segment_enters(q3, q4, rect),
        "the peak's label {rect:?} crosses its segment to Q4 {q4:?}"
    );
}

#[test]
fn a_trough_at_the_axis_bottom_with_no_headroom_dodges_its_label_round_the_line() {
    // Q3 sits exactly at the axis minimum, so "below the trough" has no room either: the symmetric
    // case to the peak above.
    let el = element(
        "chart line\nlabels values\ny min 0 max 10\ndata\nQ,A\nQ1,1\nQ2,9\nQ3,0\nQ4,8\nQ5,2\n",
    );
    let points: Vec<[f32; 2]> = marks(&el).into_iter().map(|m| m.point).collect();
    let (q2, q3, q4) = (points[1], points[2], points[3]);
    let children = expand(&el, None);
    let label = children
        .iter()
        .find(|c| c.kind == "text" && c.label.as_deref() == Some("0") && (c.x - q3[0]).abs() < 80.0)
        .expect("the trough's own label");
    let rect = [label.x, label.y, label.x + label.w, label.y + label.h];
    assert!(
        !segment_enters(q2, q3, rect),
        "the trough's label {rect:?} crosses its segment from Q2 {q2:?}"
    );
    assert!(
        !segment_enters(q3, q4, rect),
        "the trough's label {rect:?} crosses its segment to Q4 {q4:?}"
    );
}
