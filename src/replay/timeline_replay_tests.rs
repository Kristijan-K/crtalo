use super::*;
use crate::scene::TimelineData;

#[test]
fn a_linked_chart_replays_its_table_not_an_error_card() {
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
    let mut chart = Element::new("chart", 0.0, 0.0);
    (chart.w, chart.h) = (640.0, 420.0);
    chart.chart = Some(crate::scene::ChartData {
        text: "chart bar\ndata_from t3\n".into(),
        reveal: None,
    });
    let theme = Theme::on_paper(None, false);
    let linked_doc = Document {
        elements: vec![table, chart.clone()],
        ..Document::default()
    };
    let unlinked_doc = Document {
        elements: vec![chart],
        ..Document::default()
    };
    let chart_parts = |doc: &Document, source: usize| {
        plan(doc, None, None, &theme)
            .iter()
            .filter(|p| p.source == source)
            .count()
    };
    let linked = chart_parts(&linked_doc, 1);
    let error_card = chart_parts(&unlinked_doc, 0);
    assert!(
        linked > error_card,
        "the linked chart draws its bars and axes ({linked} parts), not an error card ({error_card} parts)"
    );
}

#[test]
fn a_chart_replays_its_expanded_parts_not_just_its_box() {
    // Pen replay draws each expanded element as its own part; grow draws the chart's stretches instead.
    let mut chart = Element::new("chart", 0.0, 0.0);
    (chart.w, chart.h) = (640.0, 420.0);
    chart.chart = Some(crate::scene::ChartData {
        text: crate::chart::EXAMPLE.replacen("chart bar\n", "chart bar\nreplay pen\n", 1),
        reveal: None,
    });
    let mut boxed = Element::new("rect", 0.0, 0.0);
    (boxed.w, boxed.h) = (640.0, 420.0);
    let theme = Theme::on_paper(None, false);
    let whole_doc = Document {
        elements: vec![chart],
        ..Document::default()
    };
    let outline_doc = Document {
        elements: vec![boxed],
        ..Document::default()
    };
    let whole = plan(&whole_doc, None, None, &theme);
    let outline = plan(&outline_doc, None, None, &theme);
    assert!(
        whole.len() > outline.len(),
        "{} vs {}",
        whole.len(),
        outline.len()
    );
    assert!(whole.iter().all(|p| p.source == 0));
}

fn timeline_document(text: &str) -> Document {
    let mut e = Element::new("timeline", 380.0, 260.0);
    e.id = "life".into();
    e.timeline = Some(TimelineData {
        text: text.into(),
        until: None,
    });
    Document {
        embed_assets: false,
        embedded_assets: Default::default(),
        requires: Default::default(),
        components: Vec::new(),
        tokens: Vec::new(),
        named_styles: Vec::new(),
        version: crate::scene::VERSION,
        meta: crate::scene::Meta {
            lineage: None,
            stamp: None,
            title: "clock".into(),
            grid_size: 16.0,
            paper: None,
            palette: Vec::new(),
            slides: None,
            narration: None,
        },
        viewport: crate::scene::Viewport::default(),
        elements: vec![e],
    }
}

fn timeline_of(frame: &Document) -> Option<Option<f32>> {
    frame
        .elements
        .iter()
        .find(|e| e.kind == "timeline")
        .map(|e| e.timeline.as_ref().and_then(|t| t.until))
}

#[test]
fn a_timeline_is_absent_before_its_clock_starts_and_whole_at_the_end() {
    let doc = timeline_document(crate::timeline::EXAMPLE);
    let plan = ReplayPlan::new(&doc, None, None);
    let (duration, _) = plan.schedule().expect("a clock");
    assert!(moment(&doc, 0.0, None, false).elements.is_empty());
    assert_eq!(plan.moment(&doc, duration, false), doc);
    assert_eq!(plan.moment(&doc, duration + 5.0, false), doc);
}

#[test]
fn at_the_middle_of_the_clock_the_timeline_stands_at_the_middle_of_its_times() {
    let doc = timeline_document(crate::timeline::EXAMPLE);
    let plan = ReplayPlan::new(&doc, None, None);
    let (start, end) = plan.line.stroke(0).expect("the clock is the first stroke");
    let frame = plan.moment(&doc, (start + end) / 2.0, false);
    let until = timeline_of(&frame)
        .expect("the timeline is drawn")
        .expect("cut at a time");
    assert!((until - 2007.5).abs() < 0.2, "{until}");
}

#[test]
fn the_clock_moves_the_cut_forward_and_each_moment_is_deterministic() {
    let doc = timeline_document(crate::timeline::EXAMPLE);
    let plan = ReplayPlan::new(&doc, None, None);
    let (start, end) = plan.line.stroke(0).expect("the clock is the first stroke");
    let mut last = f32::MIN;
    for k in 1..10 {
        let seconds = start + (end - start) * k as f32 / 10.0;
        let frame = plan.moment(&doc, seconds, false);
        let until = timeline_of(&frame).flatten().expect("a cut time");
        assert!(until > last, "{until} does not follow {last}");
        last = until;
        assert_eq!(frame, plan.moment(&doc, seconds, false));
        assert_eq!(frame, moment(&doc, seconds, None, false));
    }
}

#[test]
fn a_timeline_paints_its_whole_box_during_the_replay() {
    let doc = timeline_document(crate::timeline::EXAMPLE);
    let e = &doc.elements[0];
    let [l, t, r, b] = painted_bounds(&doc, None, |_| true, false).expect("bounds");
    assert!(
        l <= e.x && t <= e.y && r >= e.x + e.w && b >= e.y + e.h,
        "{:?}",
        [l, t, r, b]
    );
}

#[test]
fn a_written_label_does_not_disturb_the_clock_or_the_last_frame() {
    let mut doc = timeline_document(crate::timeline::EXAMPLE);
    let mut label = Element::new("text", 0.0, 0.0);
    label.id = "caption".into();
    (label.x, label.y, label.w, label.h) = (80.0, 760.0, 260.0, 40.0);
    label.label = Some("A written caption".into());
    doc.elements.push(label);
    let plan = ReplayPlan::new(&doc, None, None);
    let (start, end) = plan.line.stroke(0).expect("the clock is the first stroke");
    let mid = plan.moment(&doc, (start + end) / 2.0, false);
    let until = timeline_of(&mid)
        .expect("the timeline is drawn")
        .expect("the clock is cut at its middle");
    assert!((until - 2007.5).abs() < 0.2, "{until}");
    let caption = plan
        .parts
        .iter()
        .enumerate()
        .filter(|(_, part)| part.source == 1 && part.writing.is_some())
        .map(|(i, _)| plan.line.stroke(i).unwrap())
        .reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))
        .expect("the caption is written");
    let frame = plan.moment(&doc, (caption.0 + caption.1) / 2.0, false);
    assert!(
        frame
            .elements
            .iter()
            .any(|e| e.id.starts_with("crtalo-replay-1-text-") && e.label.is_some())
    );
    let (duration, _) = plan.schedule().unwrap();
    assert_eq!(plan.moment(&doc, duration, false), doc);
}

#[test]
fn a_timeline_that_does_not_parse_is_shown_at_once_as_its_error() {
    let doc = timeline_document("lane a A\nnonsense");
    let frame = moment(&doc, 0.0, None, false);
    assert_eq!(frame.elements.len(), 1);
    assert_eq!(timeline_of(&frame), Some(None));
}
