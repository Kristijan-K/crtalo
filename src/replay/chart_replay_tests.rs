use super::*;
use crate::chart;
use crate::scene::{Bindings, ChartData, Document};

const BARS: &str = "chart bar\ntitle Sales\ndata\nQuarter,Sales,Target\nQ1,120,130\nQ2,135,150\nQ3,128,165\nQ4,150,180\n";
const LINE: &str = "chart line\nmarkers\ndata\nDay,p50,p99\nMon,12,80\nTue,14,95\nWed,11,70\n";
const PIE: &str = "chart pie\ndata\nSource,Visits\nSearch,4200\nDirect,2100\nSocial,900\n";
const SCATTER: &str = "chart scatter\ndata\nX,Y\n1,2\n2,3\n3,5\n";
const AREA: &str = "chart area\nsmooth\ndata\nDay,p50,p99\nMon,12,80\nTue,14,95\nWed,11,70\n";
const PLOT: &str = "chart plot\nx x from -3 to 3 step 1\ny y from -2 to 2\ngrid\nfn sin(x) #1971c2 sin\npoint 0 0 Origin\n";

fn chart_doc(text: &str) -> Document {
    let mut e = Element::new("chart", 40.0, 40.0);
    e.id = "sales".into();
    (e.w, e.h) = (640.0, 420.0);
    e.chart = Some(ChartData {
        text: text.into(),
        reveal: None,
    });
    Document {
        elements: vec![e],
        ..Document::default()
    }
}

#[test]
fn pen_replay_uses_opaque_theme_panel_for_line_value_backings() {
    let mut doc = chart_doc("chart line\nlabels values\ndata\nQ,Rate\nQ1,1.25\nQ2,8.75\n");
    doc.elements[0].hand = Some(Hand::Sketch);
    let index = Index::new(&doc);
    for dark in [false, true] {
        let theme = Theme::on_paper(None, dark);
        let parts = chart_parts(&doc, &index, 0, None, &theme);
        let colour = theme.panel.hex();
        assert!(
            parts
                .iter()
                .any(|p| p.is_fill && p.colour == colour[..7] && p.brush == Brush::Ink),
            "the panel backing must be replayed as opaque ink in dark={dark}"
        );
    }
}

/// The reveal a frame shows its chart at: None while the chart is absent, 1 once it is whole.
fn reveal_of(frame: &Document) -> Option<f32> {
    frame
        .elements
        .iter()
        .find(|e| e.kind == "chart")
        .map(|e| e.chart.as_ref().and_then(|c| c.reveal).unwrap_or(1.0))
}

fn frames(duration: f32) -> impl Iterator<Item = f32> {
    (0..)
        .map(|k| k as f32 / 30.0)
        .take_while(move |t| *t < duration)
}

#[test]
fn a_chart_is_absent_before_its_clock_and_whole_at_the_end() {
    let doc = chart_doc(BARS);
    let plan = ReplayPlan::new(&doc, None, None);
    let (duration, _) = plan.schedule().expect("a replay");
    assert_eq!(reveal_of(&moment(&doc, 0.0, None, false)), None);
    assert_eq!(reveal_of(&moment(&doc, duration, None, false)), Some(1.0));
    let whole = moment(&doc, duration, None, false);
    assert!(whole.elements[0].chart.as_ref().unwrap().reveal.is_none());
}

#[test]
fn the_reveal_only_grows_and_each_moment_is_the_same_every_time() {
    for text in [BARS, LINE, AREA, PIE, SCATTER, PLOT] {
        let doc = chart_doc(text);
        let plan = ReplayPlan::new(&doc, None, None);
        let (duration, _) = plan.schedule().expect("a replay");
        let mut last = 0.0_f32;
        for t in frames(duration) {
            let frame = plan.moment(&doc, t, true);
            let reveal = reveal_of(&frame).unwrap_or(0.0);
            assert!(
                reveal + 1e-6 >= last,
                "reveal fell at {t}s: {last} -> {reveal}"
            );
            last = reveal;
            let again = ReplayPlan::new(&doc, None, None).moment(&doc, t, true);
            assert_eq!(
                serde_json::to_value(&frame).unwrap(),
                serde_json::to_value(&again).unwrap(),
                "a moment is deterministic at {t}s"
            );
        }
    }
}

#[test]
fn the_axes_data_and_labels_take_their_times() {
    let none = |_: &str| None::<&Element>;
    let bars = chart::timing(&chart_doc(BARS).elements[0], &none).expect("bars");
    assert_eq!(bars.seconds, 0.6 + 4.0 * 0.25 + 0.4);
    let pie = chart::timing(&chart_doc(PIE).elements[0], &none).expect("a pie");
    assert_eq!(pie.seconds, 3.0 * 0.25 + 0.4, "a pie has no axes");
    let scatter = chart::timing(&chart_doc(SCATTER).elements[0], &none).expect("a scatter");
    assert_eq!(scatter.seconds, 0.6 + 1.5 + 0.4);
}

#[test]
fn the_pen_is_on_the_growing_edge_in_every_frame() {
    for text in [BARS, LINE, AREA, PIE, SCATTER, PLOT] {
        let doc = chart_doc(text);
        super::tests::assert_nib_on_every_frame(&doc);
    }
}

/// A bar's stretch: the pen goes straight up from its baseline to its top.
fn rising(part: &Part) -> bool {
    match (part.stroke.samples.first(), part.stroke.samples.last()) {
        (Some(a), Some(b)) => (a.x - b.x).abs() < 1e-3 && a.y > b.y + 1.0,
        _ => false,
    }
}

#[test]
fn the_pen_tip_is_on_the_top_of_the_bar_that_is_rising() {
    let doc = chart_doc("chart bar\ndata\nQ,A\nq1,50\n");
    let plan = ReplayPlan::new(&doc, None, None);
    let (duration, _) = plan.schedule().expect("a replay");
    let mut checked = 0;
    for t in frames(duration) {
        let Some(current) = plan.line.at(t).current else {
            continue;
        };
        if !rising(&plan.parts[current.stroke]) {
            continue;
        }
        let frame = plan.moment(&doc, t, true);
        let Some(cursor) = frame
            .elements
            .iter()
            .find(|e| e.id == "crtalo-replay-tool-0")
        else {
            continue;
        };
        let nib = [
            cursor.x + cursor.points[0][0],
            cursor.y + cursor.points[0][1],
        ];
        // The frame holds the chart as it stands; its bars are what it expands to at that reveal.
        let drawn = frame
            .elements
            .iter()
            .find(|e| e.kind == "chart")
            .map(|chart| chart::expand(chart, chart.chart.as_ref().and_then(|c| c.reveal)))
            .unwrap_or_default();
        let on_top = drawn.iter().any(|e| {
            e.kind == "rect" && (e.x + e.w / 2.0 - nib[0]).abs() < 0.5 && (e.y - nib[1]).abs() < 0.5
        });
        assert!(on_top, "t={t}s: no bar top under the pen at {nib:?}");
        checked += 1;
    }
    assert!(
        checked > 5,
        "{checked} frames with a bar rising under the pen"
    );
}

#[test]
fn pen_mode_replays_the_expanded_children_as_ordinary_parts_tagged_with_the_chart() {
    let text = BARS.replacen("chart bar\n", "chart bar\nreplay pen\n", 1);
    let doc = chart_doc(&text);
    let plan = ReplayPlan::new(&doc, None, None);
    assert!(!plan.parts.is_empty());
    assert!(
        plan.parts
            .iter()
            .all(|p| p.source == 0 && p.clock.is_none())
    );
    // Pen mode is the ordinary element replay of each expanded child, category by category, with
    // each child's own runs of the same outline or fill joined into one gesture.
    let index = Index::new(&doc);
    let theme = Theme::on_paper(None, false);
    let find = |id: &str| index.get(id);
    let mut expected: Vec<Part> = Vec::new();
    for child in chart::expand_linked_pen_order(&doc.elements[0], &find) {
        let mut child_parts = element_parts_of(&child, &index, 0, None, &theme);
        shorten_jumps(&mut child_parts);
        expected.extend(chain_fill(child_parts));
    }
    assert_eq!(plan.by_source[0].len(), plan.parts.len());
    assert_eq!(plan.parts.len(), expected.len());
    let actual = chart_parts(&doc, &index, 0, None, &theme);
    assert_eq!(actual.len(), expected.len());
    for (got, want) in actual.iter().zip(&expected) {
        assert_eq!(
            (
                got.colour.as_str(),
                got.width,
                got.opacity,
                got.is_fill,
                got.brush
            ),
            (
                want.colour.as_str(),
                want.width,
                want.opacity,
                want.is_fill,
                want.brush
            ),
        );
    }
    let (duration, _) = plan.schedule().expect("a replay");
    let mid = moment(&doc, duration / 2.0, None, false);
    assert!(
        mid.elements.iter().any(|e| {
            e.source
                .as_ref()
                .is_some_and(|s| s.format == "crtalo-replay" && s.text == "sales")
        }),
        "the pen draws parts tagged with the chart"
    );
    assert_eq!(reveal_of(&moment(&doc, duration, None, false)), Some(1.0));
}

#[test]
fn none_mode_pops_the_chart_in_whole() {
    let text = BARS.replacen("chart bar\n", "chart bar\nreplay none\n", 1);
    let doc = chart_doc(&text);
    let plan = ReplayPlan::new(&doc, None, None);
    let (duration, _) = plan.schedule().expect("a replay");
    for t in frames(duration) {
        if let Some(reveal) = reveal_of(&plan.moment(&doc, t, false)) {
            assert_eq!(reveal, 1.0, "a pop-in chart is never partly drawn ({t}s)");
        }
    }
    assert!(reveal_of(&plan.moment(&doc, duration / 2.0, false)).is_some());
    assert!(
        moment(&doc, duration, None, false).elements[0]
            .chart
            .as_ref()
            .unwrap()
            .reveal
            .is_none()
    );
}

#[test]
fn a_chart_that_does_not_parse_is_shown_whole_at_once() {
    let doc = chart_doc("chart bar\nfn x");
    let frame = moment(&doc, 0.0, None, false);
    assert_eq!(frame.elements.len(), 1);
    assert_eq!(reveal_of(&frame), Some(1.0));
    assert!(ReplayPlan::new(&doc, None, None).schedule().is_none());
}

#[test]
fn a_data_point_is_a_mark_where_its_bar_top_is_and_it_moves_with_the_data() {
    let mut doc = chart_doc("chart bar\ndata\nQ,A\nq1,50\nq2,80\n");
    let top = |doc: &Document| {
        let chart = &doc.elements[0];
        let point = crate::geometry::anchor_point(chart, Some(Anchor::Mark("q2".into())), None)
            .expect("q2 is a mark");
        // Some bar has its top centre exactly on the mark.
        let on_a_bar = chart::expand(chart, None).iter().any(|bar| {
            bar.kind == "rect"
                && (bar.x + bar.w / 2.0 - point[0]).abs() < 0.01
                && (bar.y - point[1]).abs() < 0.01
        });
        assert!(on_a_bar, "{point:?} is on a bar's top");
        point
    };
    let before = top(&doc);
    // A taller neighbour rescales the axis, so the second bar's top, and its mark, move down the box.
    doc.elements[0].chart.as_mut().unwrap().text = "chart bar\ndata\nQ,A\nq1,100\nq2,80\n".into();
    let after = top(&doc);
    assert!(after[1] > before[1], "the mark moves with the data");
}

#[test]
fn a_pin_bound_to_a_data_point_replays_resolved_not_stale() {
    let mut doc = chart_doc("chart bar\ndata\nQ,A\nq1,50\nq2,80\n");
    let spot =
        crate::geometry::anchor_point(&doc.elements[0], Some(Anchor::Mark("q2".into())), None)
            .expect("q2 is a mark");
    let mut pin = crate::app::annotate::make_pin(spot, 1, "#e03131");
    pin.id = "pin".into();
    pin.parent = Some("sales".into());
    pin.bindings = Some(Bindings {
        start_id: Some("sales".into()),
        start_anchor: Some(Anchor::Mark("q2".into())),
        end_id: None,
        end_anchor: None,
        ..Bindings::default()
    });
    // A stale stored place, far from the data point it is bound to.
    (pin.x, pin.y) = (0.0, 0.0);
    doc.elements.push(pin);
    let bounds = painted_bounds(&doc, None, |e| e.id == "pin", false).expect("the pin draws");
    let centre = [(bounds[0] + bounds[2]) / 2.0, (bounds[1] + bounds[3]) / 2.0];
    assert!(
        (centre[0] - spot[0]).hypot(centre[1] - spot[1]) < 1.0,
        "{centre:?} is not on the data point {spot:?}"
    );
}

#[test]
fn a_linked_chart_grows_from_its_table_rows() {
    let mut table = Element::new("table", 0.0, 0.0);
    table.id = "t3".into();
    table.table = Some(crate::scene::TableData {
        rows: vec![
            vec!["Q".into(), "A".into()],
            vec!["q1".into(), "5".into()],
            vec!["q2".into(), "7".into()],
        ],
        header: true,
        row_ids: Vec::new(),
    });
    let mut chart_e = Element::new("chart", 0.0, 0.0);
    (chart_e.w, chart_e.h) = (640.0, 420.0);
    chart_e.chart = Some(ChartData {
        text: "chart bar\ndata_from t3\n".into(),
        reveal: None,
    });
    let doc = Document {
        elements: vec![table, chart_e],
        ..Document::default()
    };
    let plan = ReplayPlan::new(&doc, None, None);
    let (duration, _) = plan.schedule().expect("a replay");
    assert!(plan.parts.iter().any(|p| p.source == 1));
    assert_eq!(reveal_of(&moment(&doc, duration, None, false)), Some(1.0));
}

#[test]
fn a_hand_drawn_bar_is_outlined_and_filled_before_the_pen_moves_on_to_the_next() {
    // Pen mode draws each bar as its own parts: the outline in the series colour, then the hatch. A bar
    // that has finished is in the frame, and the bar after it is not started.
    let mut e = Element::new("chart", 40.0, 40.0);
    e.id = "sales".into();
    (e.w, e.h) = (640.0, 420.0);
    e.hand = Some(Hand::Sketch);
    e.chart = Some(ChartData {
        text: "chart bar\nseries A #1971c2 hatch\ndata\nTeam,A\nRed,3\nBlue,6\nGreen,4\n".into(),
        reveal: None,
    });
    let doc = Document {
        elements: vec![e],
        ..Document::default()
    };
    let plan = ReplayPlan::new(&doc, None, None);
    let index = Index::new(&doc);
    let theme = Theme::on_paper(None, false);
    let find = |id: &str| index.get(id);
    // The parts of each child, in order: the bars are the rectangles. A single series has only
    // one segment per category, so the pen order is the same as the series order here.
    let mut bars = Vec::new();
    let mut at = 0;
    for child in chart::expand_linked_pen_order(&doc.elements[0], &find) {
        let mut child_parts = element_parts_of(&child, &index, 0, None, &theme);
        shorten_jumps(&mut child_parts);
        let n = chain_fill(child_parts).len();
        if child.kind == "rect" {
            bars.push(at..at + n);
        }
        at += n;
    }
    assert_eq!(at, plan.parts.len());
    assert_eq!(bars.len(), 3);
    let (first, last) = (bars[0].clone(), bars[2].clone());
    assert!(!plan.parts[first.start].is_fill, "the outline comes first");
    assert_eq!(plan.parts[first.start].colour, "#1971c2");
    assert!(
        first.clone().any(|i| plan.parts[i].is_fill),
        "the bar has hatch"
    );
    // The moment the first bar's last part is done.
    let (duration, _) = plan.schedule().expect("a replay");
    let when = (0..=4000)
        .map(|k| duration * k as f32 / 4000.0)
        .find(|&t| plan.line.at(t).finished >= first.end)
        .expect("the first bar finishes");
    let frame = plan.moment(&doc, when, false);
    let drawn = |i: usize| {
        let id = format!("crtalo-replay-0-{i}");
        frame.elements.iter().find(|e| e.id == id)
    };
    // A variable-width outline is replayed as an ink shape in the series colour, otherwise as a stroke.
    let outline = drawn(first.start).expect("the first bar's outline is drawn");
    assert!(
        outline.style.fill == "#1971c2" || outline.style.stroke == "#1971c2",
        "the outline is in its series colour: {:?}",
        outline.style
    );
    assert!(
        first
            .clone()
            .filter(|&i| plan.parts[i].is_fill)
            .any(|i| drawn(i).is_some()),
        "the first bar's fill is in the frame"
    );
    assert!(
        last.clone().all(|i| drawn(i).is_none()),
        "the last bar's fill is not started"
    );
}

#[test]
fn a_hatched_hand_drawn_bar_chart_replays_well_under_fifteen_seconds() {
    // The chart from the sample drawing: two hatched, stacked series over three categories. Its
    // hatch alone used to take the hand's own pace for every line, well past a minute to replay.
    let text = "chart bar\ntitle Hand-drawn, hatched\nstack\nseries A #1971c2 hatch\nseries B #2f9e44 hatch\ndata\nTeam,A,B\nRed,3,5\nBlue,6,2\nGreen,4,4\n";
    let mut e = Element::new("chart", 0.0, 0.0);
    e.id = "sketch".into();
    (e.w, e.h) = (640.0, 400.0);
    e.hand = Some(Hand::Sketch);
    e.chart = Some(ChartData {
        text: text.into(),
        reveal: None,
    });
    let doc = Document {
        elements: vec![e],
        ..Document::default()
    };
    let plan = ReplayPlan::new(&doc, None, None);
    let (duration, _) = plan.schedule().expect("a replay");
    assert!(
        duration < 15.0,
        "a hatched bar chart should replay well under 15s, took {duration}s"
    );
}

#[test]
fn pen_order_is_category_major_bottom_to_top_axes_first_labels_last() {
    // Two stacked series over three categories: the pen should finish Red's bottom-to-top
    // segments before it starts Blue's, not draw every bar of series A before any of series B.
    let text = "chart bar\nstack\nseries A #1971c2\nseries B #2f9e44\ndata\nTeam,A,B\nRed,3,5\nBlue,6,2\nGreen,4,4\n";
    let doc = chart_doc(text);
    let ordered = chart::expand_pen_order(&doc.elements[0]);
    // A bar is tall; a legend swatch is a small fixed-size square, so size tells them apart.
    let is_bar = |c: &Element| c.kind == "rect" && c.h > 20.0;
    let rects: Vec<&Element> = ordered.iter().filter(|c| is_bar(c)).collect();
    assert_eq!(rects.len(), 6, "two segments for each of three categories");
    for pair in rects.chunks(2) {
        assert_eq!(
            pair[0].style.fill, "#1971c2",
            "series A sits at the bottom of its category and is traced first"
        );
        assert_eq!(
            pair[1].style.fill, "#2f9e44",
            "series B stacks on top and is traced right after it"
        );
    }
    let centres: Vec<f32> = rects
        .chunks(2)
        .map(|pair| pair[0].x + pair[0].w / 2.0)
        .collect();
    assert!(
        centres[0] < centres[1] && centres[1] < centres[2],
        "categories run left to right, Red then Blue then Green: {centres:?}"
    );
    // Axes first: something is drawn before the first bar.
    let first_bar = ordered.iter().position(is_bar).expect("a bar");
    assert!(first_bar > 0, "the axes are traced before any bar");
    assert_ne!(
        ordered[0].kind, "rect",
        "the very first part is an axis, not a bar"
    );
    // Labels and legend last: only text and legend swatches follow the last bar.
    let last_bar = ordered.iter().rposition(is_bar).expect("a bar");
    assert!(
        ordered[last_bar + 1..]
            .iter()
            .all(|c| c.kind == "text" || (c.kind == "rect" && c.h <= 20.0)),
        "only labels and the legend are traced after the last bar"
    );
}

#[test]
fn hand_drawn_pie_slices_are_outlined_in_their_own_colour_before_the_wash() {
    let mut hand = Element::new("chart", 0.0, 0.0);
    hand.id = "sales".into();
    (hand.w, hand.h) = (400.0, 400.0);
    hand.hand = Some(Hand::Sketch);
    hand.chart = Some(ChartData {
        text: PIE.into(),
        reveal: None,
    });
    let slices: Vec<Element> = chart::expand(&hand, None)
        .into_iter()
        .filter(|c| c.kind == "freehand" && c.closed)
        .collect();
    assert!(!slices.is_empty(), "a pie has slices");
    for slice in &slices {
        assert_eq!(
            slice.style.stroke, slice.style.fill,
            "a hand-drawn slice is outlined in its own colour, not the white separator"
        );
    }
    // Clean look keeps the white separator between slices.
    let mut clean = hand.clone();
    clean.hand = None;
    let clean_slices: Vec<Element> = chart::expand(&clean, None)
        .into_iter()
        .filter(|c| c.kind == "freehand" && c.closed)
        .collect();
    assert!(!clean_slices.is_empty());
    for slice in &clean_slices {
        assert_eq!(
            slice.style.stroke, "#ffffff",
            "the clean look is unchanged: a white separator"
        );
    }
    // Pen replay traces each slice's outline before its wash.
    let doc = Document {
        elements: vec![hand],
        ..Document::default()
    };
    let index = Index::new(&doc);
    let theme = Theme::on_paper(None, false);
    let find = |id: &str| index.get(id);
    let mut checked = 0;
    for child in chart::expand_linked_pen_order(&doc.elements[0], &find)
        .into_iter()
        .filter(|c| c.kind == "freehand" && c.closed)
    {
        let parts = element_parts_of(&child, &index, 0, None, &theme);
        assert!(!parts.is_empty());
        assert!(!parts[0].is_fill, "the slice's outline is traced first");
        assert!(
            parts.iter().skip(1).any(|p| p.is_fill),
            "then its wash follows"
        );
        checked += 1;
    }
    assert!(checked > 0, "at least one slice was checked");
}

fn a_stroke() -> Document {
    let mut e = Element::new("freehand", 100.0, 100.0);
    e.id = "stroke".into();
    e.points = vec![
        [0.0, 0.0],
        [120.0, 0.0],
        [120.0, 90.0],
        [0.0, 90.0],
        [0.0, 0.0],
    ];
    Document {
        elements: vec![e],
        ..Document::default()
    }
}

#[test]
fn a_speed_plays_the_same_drawing_in_less_time_and_keeps_its_proportions() {
    let doc = a_stroke();
    let natural = ReplayPlan::paced(&doc, ReplayPace::Speed(1.0), None, false);
    let fast = ReplayPlan::paced(&doc, ReplayPace::Speed(2.0), None, false);
    let slow = ReplayPlan::paced(&doc, ReplayPace::Speed(0.5), None, false);
    let (a, b, c) = (
        natural.ink_duration(),
        fast.ink_duration(),
        slow.ink_duration(),
    );
    assert!((b - a / 2.0).abs() < 1e-3, "{b} vs {a}");
    assert!((c - a * 2.0).abs() < 1e-3, "{c} vs {a}");
    // The first stroke's share of the whole timeline is unchanged: only the clock is scaled.
    let stroke = natural.line.stroke(0).expect("a stroke");
    let fast_stroke = fast.line.stroke(0).expect("a stroke");
    assert!((fast_stroke.1 - stroke.1 / 2.0).abs() < 1e-3);
    assert!((fast_stroke.0 / b - stroke.0 / a).abs() < 1e-3);
    // The schedule and the moment use the same clock.
    let schedule = fast.schedule().expect("a schedule");
    assert!((schedule.0 - b).abs() < 1e-3);
    assert_eq!(fast.moment(&doc, b, false), doc, "the end shows everything");
    let middle = (stroke.0 + stroke.1) / 2.0;
    let fast_middle = (fast_stroke.0 + fast_stroke.1) / 2.0;
    assert_eq!(
        fast.moment(&doc, fast_middle, false),
        natural.moment(&doc, middle, false)
    );
}

#[test]
fn a_speed_is_clamped_to_the_supported_range() {
    let doc = a_stroke();
    let slowest = ReplayPlan::paced(&doc, ReplayPace::Speed(0.01), None, false);
    let floor = ReplayPlan::paced(&doc, ReplayPace::Speed(0.25), None, false);
    assert!((slowest.ink_duration() - floor.ink_duration()).abs() < 1e-3);
    let fastest = ReplayPlan::paced(&doc, ReplayPace::Speed(100.0), None, false);
    let ceiling = ReplayPlan::paced(&doc, ReplayPace::Speed(10.0), None, false);
    assert!((fastest.ink_duration() - ceiling.ink_duration()).abs() < 1e-3);
}
