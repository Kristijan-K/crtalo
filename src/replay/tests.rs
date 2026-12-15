use super::*;

/// How far, in pixels, the drawn nib is from the point the pen is on at `seconds`, measured in
/// the viewports the headless renderer uses (fitted, and cropped at 2x). None while the pen is up.
fn nib_error_px(doc: &Document, prepared: &ReplayPlan, seconds: f32) -> Option<f32> {
    let pose = prepared.line.at(seconds);
    let current = pose.current?;
    let head = prepared.parts[current.stroke].stroke.at(current.time)?;
    let frame = prepared.moment(doc, seconds, true);
    // The wood cone is the pencil's first part, and its first point is the point.
    let nib = frame
        .elements
        .iter()
        .find(|e| e.id == "crtalo-replay-tool-0")?;
    let nib = [nib.x + nib.points[0][0], nib.y + nib.points[0][1]];
    let head = [head.x, head.y];
    let mut worst = 0.0_f32;
    for (headless, size, scale) in [
        (
            crate::app::headless::Headless {
                fit: Some(24.0),
                ..Default::default()
            },
            [1200.0, 800.0],
            1.0,
        ),
        (
            crate::app::headless::Headless {
                view: Some([80.0, 70.0, 400.0, 270.0]),
                ..Default::default()
            },
            [800.0, 600.0],
            2.0,
        ),
    ] {
        let v = headless.viewport(doc, size);
        let pixel = |p: Point| {
            [
                (p[0] * v.zoom + v.pan_x) * scale,
                (p[1] * v.zoom + v.pan_y) * scale,
            ]
        };
        let (a, b) = (pixel(nib), pixel(head));
        worst = worst.max((a[0] - b[0]).hypot(a[1] - b[1]));
    }
    Some(worst)
}

/// Every frame of a replay with the pen down must put the nib on the head being drawn, and the
/// pen must travel between strokes without drawing.
pub(super) fn assert_nib_on_every_frame(doc: &Document) {
    let prepared = ReplayPlan::new(doc, Some(10.0), None);
    let (mut drawing, mut lifted) = (0, 0);
    let mut t = 0.0_f32;
    while t < prepared.line.duration {
        match nib_error_px(doc, &prepared, t) {
            Some(error) => {
                assert!(error < 0.05, "t={t:.3}s: nib {error:.3}px from the head");
                drawing += 1;
            }
            None => lifted += 1,
        }
        t += 1.0 / 30.0;
    }
    assert!(drawing >= 40, "{drawing} frames with the pen down");
    assert!(lifted > 0, "the pen travels between strokes");
}

#[test]
fn every_frame_of_a_legacy_plan_puts_the_nib_on_the_head_being_drawn() {
    // The same path create_drawing takes: plan deserialisation, defaults, then the document.
    let plan: crate::service::Plan = serde_json::from_value(serde_json::json!({"elements":[
            {"id":"s_body","kind":"ellipse","x":120,"y":200,"w":300,"h":160,"style":{"stroke":"#a0aec0","stroke_width":2}},
            {"id":"s_head","kind":"ellipse","x":330,"y":220,"w":120,"h":90,"style":{"stroke":"#a0aec0","stroke_width":2}},
            {"id":"contour","kind":"freehand","x":100,"y":100,"w":200,"h":120,"points":[[0,100],[40,20],[120,90],[200,10]],"style":{"stroke":"#1a1a1a","stroke_width":2.5}},
            {"id":"zig","kind":"freehand","x":120,"y":300,"w":100,"h":40,"points":[[0,0],[20,30],[40,0],[60,30],[80,0]],"style":{"stroke":"#1a1a1a","stroke_width":2.5}},
            {"id":"curve","kind":"freehand","x":300,"y":60,"w":160,"h":90,"d":"M0 0 C30 60 70 -30 120 40 M10 70 L90 70","style":{"stroke":"#1a1a1a","stroke_width":2.5}},
            {"id":"body_colour","kind":"ellipse","x":130,"y":210,"w":280,"h":140,"style":{"fill":"#e9772c"}},
            {"id":"cheek","kind":"rect","x":380,"y":260,"w":40,"h":24,"style":{"stroke":"#1a1a1a","fill":"#fab1a0"}}
        ]})).unwrap();
    assert_nib_on_every_frame(&crate::service::document(&plan).unwrap());
}

#[test]
fn every_frame_of_a_staged_drawing_puts_the_nib_on_the_head_being_drawn() {
    // Staged strokes carry their stage, brush and hand; a solid wash is coloured after its contour.
    let mut doc = Document::default();
    let mut construct = Element::new("ellipse", 120.0, 200.0);
    (construct.w, construct.h) = (300.0, 160.0);
    construct.id = "construct".into();
    construct.stage = Some(Stage::Construct);
    construct.brush = Some(Brush::Pencil);
    construct.hand = Some(Hand::Sketch);
    construct.style.stroke = "#a0aec0".into();
    construct.style.fill = "transparent".into();
    let mut contour = Element::new("freehand", 100.0, 100.0);
    contour.id = "contour".into();
    contour.d = Some("M0 60 C40 0 120 0 160 60 S200 120 120 110".into());
    contour.stage = Some(Stage::Contour);
    contour.brush = Some(Brush::Ink);
    contour.hand = Some(Hand::Sketch);
    contour.style.stroke = "#2a1810".into();
    contour.style.stroke_width = 3.0;
    contour.style.fill = "transparent".into();
    let mut letter = Element::new("freehand", 320.0, 80.0);
    letter.id = "letter".into();
    letter.d = Some("M0 0 L0 30 M10 0 L30 30 M30 0 L30 30".into());
    letter.stage = Some(Stage::Finish);
    letter.brush = Some(Brush::Ink);
    letter.hand = Some(Hand::Sketch);
    letter.style.stroke = "#2a1810".into();
    letter.style.fill = "transparent".into();
    let mut wash = Element::new("freehand", 130.0, 210.0);
    wash.id = "wash".into();
    wash.points = vec![[0.0, 0.0], [240.0, 0.0], [240.0, 120.0], [0.0, 120.0]];
    wash.closed = true;
    wash.stage = Some(Stage::Colour);
    wash.hand = Some(Hand::Sketch);
    wash.style.stroke = "transparent".into();
    wash.style.stroke_width = 0.0;
    wash.style.fill = "#e8833a".into();
    wash.style.fill_style = FillStyle::Solid;
    doc.elements = vec![construct, contour, letter, wash];
    assert_nib_on_every_frame(&doc);
}

#[test]
fn a_solid_fill_too_intricate_to_reveal_fades_in_whole_and_ends_as_its_region() {
    // Teeth spanning the full height: the clipping budget cannot hold the reveal of this fill.
    let mut doc = Document::default();
    let mut e = Element::new("freehand", 0.0, 0.0);
    e.id = "comb".into();
    let mut points: Vec<Point> = (0..=1_600)
        .map(|i| [i as f32 * 0.5, (i % 2) as f32 * 100.0])
        .collect();
    points.push([800.0, 200.0]);
    points.push([0.0, 200.0]);
    e.points = points;
    e.closed = true;
    e.hand = Some(Hand::Sketch);
    e.style.stroke = "transparent".into();
    e.style.fill = "#e9772c".into();
    e.style.fill_style = FillStyle::Solid;
    doc.elements.push(e);
    let plan = ReplayPlan::new(&doc, Some(4.0), None);
    assert!(plan.solid[0].as_ref().is_some_and(|s| s.whole));
    let (start, end) = plan.by_source[0]
        .iter()
        .map(|&i| plan.line.stroke(i).unwrap())
        .fold((f32::MAX, 0.0_f32), |(lo, hi), (a, b)| {
            (lo.min(a), hi.max(b))
        });
    let opacity_at = |t: f32| -> Vec<f32> {
        plan.moment(&doc, t, false)
            .elements
            .iter()
            .filter(|e| e.id.starts_with("crtalo-replay-0-whole-"))
            .map(|e| e.style.opacity)
            .collect()
    };
    let early = opacity_at(start + (end - start) * 0.25);
    let late = opacity_at(start + (end - start) * 0.75);
    assert!(!early.is_empty() && !late.is_empty());
    assert!(early[0] < late[0] && late[0] < 1.0, "{early:?} {late:?}");
    // Once written it is the region itself.
    let finished = plan.moment(&doc, end + 1e-3, false);
    assert!(finished.elements.iter().any(|e| e.id == "comb"));
    assert!(
        !finished
            .elements
            .iter()
            .any(|e| e.id.starts_with("crtalo-replay-0-"))
    );
}

#[test]
fn a_text_label_is_written_inside_its_box_and_never_outlined() {
    // The still draws a text element as its label alone, so a replay writes the label within
    // its box and never outlines the box.
    let mut doc = Document::default();
    let mut label = Element::new("text", 0.0, 0.0);
    label.id = "label".into();
    (label.x, label.y, label.w, label.h) = (100.0, 100.0, 160.0, 36.0);
    label.label = Some("Z z z".into());
    label.style.stroke = "#5541bf".into();
    label.style.stroke_width = 2.0;
    doc.elements.push(label);
    let parts = plan(&doc, None, None, &Theme::on_paper(None, false));
    assert!(!parts.is_empty());
    for part in &parts {
        assert!(part.writing.is_some(), "a label part is writing, not a box");
        for s in &part.stroke.samples {
            assert!(
                (100.0..=260.0).contains(&s.x) && (100.0..=136.0).contains(&s.y),
                "pen at {},{} outside the label box",
                s.x,
                s.y
            );
        }
    }
}

#[test]
fn a_clean_label_is_written_one_character_at_a_time_and_ends_as_the_label() {
    let mut doc = Document::default();
    let mut label = Element::new("text", 0.0, 0.0);
    label.id = "label".into();
    (label.x, label.y, label.w, label.h) = (100.0, 100.0, 160.0, 36.0);
    label.label = Some("Step one".into());
    label.style.stroke = "#5541bf".into();
    doc.elements.push(label.clone());
    let plan = ReplayPlan::new(&doc, Some(4.0), None);
    let (start, end) = plan.line.stroke(0).unwrap();
    let mut written = Vec::new();
    let mut t = start;
    while t < end {
        let frame = plan.moment(&doc, t, false);
        let shown: Vec<String> = frame
            .elements
            .iter()
            .filter(|e| e.id.starts_with("crtalo-replay-0-text-"))
            .filter_map(|e| e.label.clone())
            .collect();
        assert!(shown.len() <= 1, "{shown:?}");
        written.push(shown.first().cloned().unwrap_or_default());
        t += 1.0 / 30.0;
    }
    // Each frame shows the same characters as before, or one more, in order.
    assert!(written.windows(2).all(|w| w[1].len() >= w[0].len()));
    assert!(written.iter().any(|w| !w.is_empty() && w != "Step one"));
    assert!(written.iter().all(|w| "Step one".starts_with(w.as_str())));
    // Once the label is written it is the label itself, with its own box.
    let finished = plan.moment(&doc, end + 1e-3, false);
    assert!(
        finished
            .elements
            .iter()
            .any(|e| e.id == "label" && e.label == label.label),
        "{:?}",
        finished
            .elements
            .iter()
            .map(|e| (e.id.clone(), e.label.clone()))
            .collect::<Vec<_>>()
    );
    assert!(
        !finished
            .elements
            .iter()
            .any(|e| e.id.starts_with("crtalo-replay-0-text-"))
    );
}

/// The replay seconds covering every written line of one source element.
fn writing_span(plan: &ReplayPlan, source: usize) -> Option<(f32, f32)> {
    plan.parts
        .iter()
        .enumerate()
        .filter(|(_, part)| part.source == source && part.writing.is_some())
        .map(|(i, _)| plan.line.stroke(i).unwrap())
        .reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))
}

/// What the replay shows as written label text for one source element, in painting order.
fn written_labels(frame: &Document, source: usize) -> Vec<String> {
    frame
        .elements
        .iter()
        .filter(|e| e.id.starts_with(&format!("crtalo-replay-{source}-text-")))
        .filter_map(|e| e.label.clone())
        .collect()
}

#[test]
fn a_wrapped_multiline_label_is_written_line_by_line_and_ends_as_the_label() {
    let mut doc = Document::default();
    let mut label = Element::new("text", 0.0, 0.0);
    label.id = "paragraph".into();
    (label.x, label.y, label.w, label.h) = (100.0, 100.0, 190.0, 120.0);
    label.label = Some("The quick brown fox jumps over the lazy dog".into());
    label.style.stroke = "#3a241a".into();
    doc.elements.push(label.clone());
    let placed = crate::render::text::place(&label).expect("the label wraps");
    assert!(placed.lines.len() > 1, "{:?}", placed.lines);
    let plan = ReplayPlan::new(&doc, Some(4.0), None);
    let lines: Vec<(f32, f32)> = plan
        .parts
        .iter()
        .enumerate()
        .filter(|(_, part)| part.source == 0 && part.writing.is_some())
        .map(|(i, _)| plan.line.stroke(i).unwrap())
        .collect();
    assert_eq!(
        lines.len(),
        placed.lines.iter().filter(|line| !line.is_empty()).count()
    );
    // While the second line is being written the first is complete and the second is a
    // prefix, so the label reads as one piece of writing rather than a pop-in.
    let (start, end) = lines[1];
    let frame = plan.moment(&doc, (start + end) / 2.0, false);
    let shown = written_labels(&frame, 0);
    assert_eq!(shown.len(), 2, "{shown:?}");
    assert_eq!(shown[0], placed.lines[0]);
    assert!(shown[1].chars().count() < placed.lines[1].chars().count());
    assert!(placed.lines[1].starts_with(&shown[1]));
    assert!(
        !frame.elements.iter().any(|e| e.id == "paragraph"),
        "the finished label must wait for its last line"
    );
    assert_eq!(plan.moment(&doc, plan.line.duration, false), doc);
}

#[test]
fn a_sticky_note_and_a_pin_are_written_after_their_boxes_and_finish_as_the_document() {
    let mut doc = Document::default();
    let mut note = Element::new("sticky", 0.0, 0.0);
    note.id = "note".into();
    (note.x, note.y, note.w, note.h) = (100.0, 100.0, 180.0, 140.0);
    note.label = Some("Ship it".into());
    note.style.fill = "#ffe99a".into();
    let mut pin = crate::app::annotate::make_pin([420.0, 180.0], 12, "#e03131");
    pin.id = "pin2".into();
    doc.elements = vec![note.clone(), pin.clone()];
    let plan = ReplayPlan::new(&doc, Some(4.0), None);
    for (source, expected) in [(0, "Ship it"), (1, "12")] {
        let (start, end) = writing_span(&plan, source).expect("the label is written");
        assert!(end > start);
        let frame = plan.moment(&doc, start + (end - start) * 0.5, false);
        let shown = written_labels(&frame, source);
        assert_eq!(shown.len(), 1, "source {source}: {shown:?}");
        assert!(expected.starts_with(&shown[0]), "{shown:?}");
        assert!(!shown[0].is_empty());
        assert!(
            !frame
                .elements
                .iter()
                .any(|e| e.id == doc.elements[source].id),
            "source {source} is still being written"
        );
    }
    assert_eq!(plan.moment(&doc, plan.line.duration, false), doc);
}

#[test]
fn code_markdown_and_table_cards_keep_their_text_for_the_finished_card() {
    let mut doc = Document::default();
    let mut code = Element::new("code", 0.0, 0.0);
    code.id = "code".into();
    code.code.as_mut().unwrap().text = "fn main() {}\n    println!();".into();
    let mut table = Element::new("table", 0.0, 0.0);
    table.id = "table".into();
    table.table.as_mut().unwrap().rows = vec![
        vec!["Name".into(), "Value".into()],
        vec!["a".into(), "1".into()],
    ];
    let mut markdown = Element::new("markdown", 0.0, 0.0);
    markdown.id = "notes".into();
    markdown.markdown.as_mut().unwrap().text = "# Notes\n\nA paragraph.".into();
    doc.elements = vec![code, table, markdown];
    let plan = ReplayPlan::new(&doc, Some(4.0), None);
    assert!(
        plan.parts.iter().all(|part| part.writing.is_none()),
        "card bodies are not typed yet"
    );
    let (duration, _) = plan.schedule().unwrap();
    assert_eq!(plan.moment(&doc, duration, false), doc);
}

#[test]
fn a_rotated_label_is_written_along_its_turned_line() {
    let mut doc = Document::default();
    let mut label = Element::new("text", 0.0, 0.0);
    label.id = "turned".into();
    (label.x, label.y, label.w, label.h) = (180.0, 120.0, 220.0, 44.0);
    label.rotation = 32.0;
    label.label = Some("Turned label".into());
    label.style.stroke = "#123456".into();
    doc.elements.push(label.clone());
    let plan = ReplayPlan::new(&doc, Some(3.0), None);
    let (start, end) = writing_span(&plan, 0).unwrap();
    let frame = plan.moment(&doc, (start + end) / 2.0, false);
    let overlay = frame
        .elements
        .iter()
        .find(|e| e.id.starts_with("crtalo-replay-0-text-"))
        .expect("a written overlay");
    assert!((overlay.rotation - label.rotation).abs() < 1e-4);
    let placed = crate::render::text::place(&label).unwrap();
    let used = crate::render::text::advance(&placed.lines[0], placed.look);
    let left = placed.at[0]
        + match placed.align {
            Align::Left => 0.0,
            Align::Center => (placed.width - used) / 2.0,
            Align::Right => placed.width - used,
        };
    let top = placed.at[1];
    let height = placed.look.size * crate::render::text::LINE * 1.02;
    let expected = geometry::rotate(
        [
            label.x + left + (used + 1.0) / 2.0,
            label.y + top + height / 2.0,
        ],
        geometry::centre(&label),
        label.rotation,
    );
    let centre = [overlay.x + overlay.w / 2.0, overlay.y + overlay.h / 2.0];
    assert!(
        (centre[0] - expected[0]).abs() < 1.5 && (centre[1] - expected[1]).abs() < 1.5,
        "{centre:?} is not {expected:?}"
    );
    // The pen follows the same turned line: every sample is on it.
    let part = plan
        .parts
        .iter()
        .find(|part| part.source == 0 && part.writing.is_some())
        .unwrap();
    let (from, to) = (
        part.stroke.samples.first().unwrap(),
        part.stroke.samples.last().unwrap(),
    );
    for sample in &part.stroke.samples {
        let along = (sample.x - from.x) * (to.x - from.x) + (sample.y - from.y) * (to.y - from.y);
        let cross = (sample.x - from.x) * (to.y - from.y) - (sample.y - from.y) * (to.x - from.x);
        let length = (to.x - from.x).hypot(to.y - from.y).max(1e-6);
        assert!(along >= -1e-3 && along <= length * length + 1e-3);
        assert!(cross.abs() / length < 0.05, "pen is off the turned line");
    }
    assert_eq!(plan.moment(&doc, plan.line.duration, false), doc);
}

#[test]
fn replay_tool_is_anchored_at_its_pose_not_the_default_element_centre() {
    let pose = Pose {
        finished: 0,
        current: None,
        x: 20.0,
        y: 30.0,
        lift: 0.0,
        angle: 0.0,
        brush: Brush::Ink,
        colour: 0,
        stage: Stage::Contour,
    };
    let parts = cursor(&pose, "#000000");
    let doc = Document {
        elements: parts,
        ..Document::default()
    };
    let index = Index::new(&doc);
    let min_x = doc
        .elements
        .iter()
        .flat_map(|e| geometry::paths(&index, e))
        .flatten()
        .map(|p| p[0])
        .fold(f32::INFINITY, f32::min);
    assert!(
        (min_x - pose.x).abs() < 0.01,
        "tip x {min_x}, pose {}",
        pose.x
    );
}

#[test]
fn a_replaying_marker_fill_does_not_draw_outside_its_region() {
    let mut doc = Document::default();
    let mut e = Element::new("freehand", 0.0, 0.0);
    (e.x, e.y, e.w, e.h) = (100.0, 100.0, 120.0, 120.0);
    e.id = "filled-region".into();
    e.points = vec![
        [0.0, 0.0],
        [120.0, 0.0],
        [120.0, 120.0],
        [0.0, 120.0],
        [0.0, 0.0],
    ];
    e.closed = true;
    e.hand = Some(Hand::Clean);
    e.brush = Some(Brush::Marker);
    e.style.stroke = "transparent".into();
    e.style.stroke_width = 12.0;
    e.style.fill = "#ef7f27".into();
    e.style.fill_style = FillStyle::Marker;
    doc.elements.push(e);
    let mut partials = 0;
    for i in 1..30 {
        let frame = moment(&doc, i as f32 * 0.1, Some(3.0), false);
        for e in frame
            .elements
            .iter()
            .filter(|e| e.id.starts_with("crtalo-replay-"))
        {
            partials += 1;
            let radius = if e.style.stroke == "transparent" {
                0.0
            } else {
                e.style.stroke_width / 2.0
            };
            for p in &e.points {
                let q = [e.x + p[0], e.y + p[1]];
                assert!(
                    q[0] - radius >= 99.95
                        && q[0] + radius <= 220.05
                        && q[1] - radius >= 99.95
                        && q[1] + radius <= 220.05,
                    "partial marker leaked at {q:?} with radius {radius}"
                );
            }
        }
    }
    assert!(
        partials > 0,
        "examined at least one intermediate marker frame"
    );
}

#[test]
fn replay_uses_the_connectors_scaled_arrowhead() {
    let mut arrow = Element::new("arrow", 0.0, 0.0);
    (arrow.x, arrow.y, arrow.w, arrow.h) = (10.0, 10.0, 100.0, 0.0);
    arrow.points = vec![[0.0, 0.0], [100.0, 0.0]];
    arrow.style.arrow_size = Some(20.0);
    let expected = geometry::element_head(
        &arrow,
        crate::scene::Arrowhead::Arrow,
        &[[10.0, 10.0], [110.0, 10.0]],
    );
    let mut doc = Document::default();
    doc.elements.push(arrow);
    let parts = plan(&doc, None, None, &Theme::on_paper(None, false));
    assert_eq!(parts.len(), 2);
    for (sample, point) in parts[1].stroke.samples.iter().zip(&expected.strokes[0]) {
        assert!((sample.x - point[0]).abs() < 0.001 && (sample.y - point[1]).abs() < 0.001);
    }
}

#[test]
fn replay_keeps_optional_cardinality_circle_hollow() {
    use crate::scene::Arrowhead;
    let mut arrow = Element::new("arrow", 0.0, 0.0);
    (arrow.x, arrow.y, arrow.w, arrow.h) = (10.0, 10.0, 100.0, 0.0);
    arrow.points = vec![[0.0, 0.0], [100.0, 0.0]];
    arrow.style.arrow_end = Some(Arrowhead::ZeroOrOne);
    let path = [[10.0, 10.0], [110.0, 10.0]];
    let h = geometry::element_head(&arrow, Arrowhead::ZeroOrOne, &path);
    let mut doc = Document::default();
    doc.elements.push(arrow);
    let parts = plan(&doc, None, None, &Theme::on_paper(None, false));
    let last = parts[0].stroke.samples.last().unwrap();
    assert!((last.x - (110.0 - h.trim)).abs() < 0.01);
    assert!(
        parts.len() >= 4,
        "shaft, inner stem, bar and ring replay separately"
    );
}

#[test]
fn only_replays_selected_sources() {
    let mut doc = Document::default();
    let mut hidden = Element::new("freehand", 100.0, 100.0);
    hidden.id = "not-selected".into();
    hidden.points = vec![[0.0, 0.0], [100.0, 100.0]];
    let mut selected = hidden.clone();
    selected.id = "selected".into();
    selected.x += 200.0;
    doc.elements = vec![hidden, selected];
    let only = ["selected".to_owned()].into();
    let plan = ReplayPlan::only(&doc, Some(4.0), None, Some(&only));
    assert!(plan.parts.iter().all(|part| part.source == 1));
    assert_eq!(plan.parts.len(), 1);
}

#[test]
fn progressive_ink_keeps_the_engines_variable_width_outline() {
    let mut doc = Document::default();
    let mut e = Element::new("freehand", 100.0, 100.0);
    e.id = "pressure".into();
    e.points = vec![[0.0, 0.0], [60.0, 90.0], [180.0, 20.0]];
    e.style.stroke = "#123456".into();
    e.style.fill = "transparent".into();
    e.style.stroke_width = 5.0;
    e.brush = Some(Brush::Ink);
    e.hand = Some(Hand::Sketch);
    doc.elements.push(e);
    let plan = ReplayPlan::new(&doc, Some(8.0), None);
    let (start, end) = plan.line.stroke(0).unwrap();
    let t = (start + end) / 2.0;
    let local = plan.line.at(t).current.unwrap().time;
    let expected = plan.parts[0].stroke.slice(local).outline_polygon();
    let frame = plan.moment(&doc, t, false);
    let actual = &frame.elements[0];
    assert!(actual.closed);
    assert_eq!(actual.style.fill, "#123456");
    assert_eq!(actual.points.len(), expected.len());
    for (a, b) in actual.points.iter().zip(expected) {
        assert!((a[0] + actual.x - b[0]).abs() < 0.001);
        assert!((a[1] + actual.y - b[1]).abs() < 0.001);
    }
}

#[test]
fn frame_nib_and_progressive_head_agree_across_kinds_and_crops() {
    use crate::app::headless::Headless;
    let mut cases = Vec::new();
    for kind in ["ellipse", "rect", "diamond", "arrow", "freehand"] {
        let mut e = Element::new(kind, 150.0, 130.0);
        e.id = format!("case-{kind}");
        (e.w, e.h) = (180.0, 110.0);
        e.rotation = 17.0;
        e.style.fill = "transparent".into();
        if matches!(kind, "arrow" | "freehand") {
            e.points = vec![[0.0, 10.0], [60.0, 80.0], [180.0, 30.0]];
        }
        if kind != "arrow" {
            e.hand = Some(Hand::Sketch);
        }
        cases.push(e);
    }
    let mut letter = Element::new("freehand", 160.0, 140.0);
    letter.id = "letter".into();
    letter.d = Some("M0 80 C20 0 50 0 70 80 M12 52 L58 52".into());
    letter.brush = Some(Brush::Ink);
    letter.hand = Some(Hand::Sketch);
    letter.style.fill = "transparent".into();
    (letter.w, letter.h) = (70.0, 80.0);
    cases.push(letter);
    let mut fill = Element::new("freehand", 160.0, 140.0);
    fill.id = "fill".into();
    fill.points = vec![[0.0, 0.0], [160.0, 0.0], [160.0, 100.0], [0.0, 100.0]];
    fill.closed = true;
    fill.hand = Some(Hand::Sketch);
    fill.style.stroke = "transparent".into();
    fill.style.fill = "#e9772c".into();
    fill.style.fill_style = FillStyle::Marker;
    (fill.w, fill.h) = (160.0, 100.0);
    cases.push(fill);
    for e in cases {
        let mut doc = Document::default();
        doc.elements.push(e.clone());
        let prepared = ReplayPlan::new(&doc, Some(12.0), None);
        let mut checked = 0;
        for i in 0..prepared.parts.len() {
            let (start, end) = prepared.line.stroke(i).unwrap();
            if end - start < 0.001 {
                continue;
            }
            let seconds = (start + end) / 2.0;
            let pose = prepared.line.at(seconds);
            let current = pose.current.unwrap();
            let frame = prepared.moment(&doc, seconds, true);
            let partial = frame
                .elements
                .iter()
                .find(|e| e.id == format!("crtalo-replay-0-{i}"))
                .unwrap();
            let expected = prepared.parts[i].stroke.at(current.time).unwrap();
            let head = if partial.closed {
                // A variable-width outline surrounds the centreline; its cap must reach
                // the sampled head even though the last polygon vertex is on the other side.
                let nearest = partial
                    .points
                    .iter()
                    .map(|p| (p[0] + partial.x - expected.x).hypot(p[1] + partial.y - expected.y))
                    .fold(f32::INFINITY, f32::min);
                assert!(nearest <= expected.width + 0.1, "{} cap {nearest}", e.id);
                [expected.x, expected.y]
            } else {
                partial
                    .points
                    .last()
                    .map(|p| [p[0] + partial.x, p[1] + partial.y])
                    .unwrap()
            };
            let nib_id = if pose.brush == Brush::Pencil {
                "crtalo-replay-tool-2"
            } else {
                "crtalo-replay-tool-1"
            };
            let nib = frame.elements.iter().find(|e| e.id == nib_id).unwrap();
            let nib = [nib.x + nib.points[0][0], nib.y + nib.points[0][1]];
            for (headless, size, scale) in [
                (
                    Headless {
                        fit: Some(24.0),
                        ..Headless::default()
                    },
                    [1200.0, 800.0],
                    1.0,
                ),
                (
                    Headless {
                        view: Some([80.0, 70.0, 400.0, 270.0]),
                        ..Headless::default()
                    },
                    [800.0, 600.0],
                    2.0,
                ),
            ] {
                let v = headless.viewport(&doc, size);
                let pixel = |p: Point| {
                    [
                        (p[0] * v.zoom + v.pan_x) * scale,
                        (p[1] * v.zoom + v.pan_y) * scale,
                    ]
                };
                let distance = |a: Point, b: Point| (a[0] - b[0]).hypot(a[1] - b[1]);
                assert!(
                    distance(pixel(head), pixel([expected.x, expected.y])) < 0.05,
                    "{} part {i}",
                    e.id
                );
                assert!(
                    distance(pixel(nib), pixel(head)) < 0.05,
                    "{} part {i}, nib={nib:?}, head={head:?}, pose=({},{}) scale={} zoom={}",
                    e.id,
                    pose.x,
                    pose.y,
                    scale,
                    v.zoom
                );
            }
            checked += 1;
        }
        assert!(checked > 0, "{}", e.id);
        if e.id == "letter" {
            assert!(checked >= 2);
        }
        if prepared.parts.len() > 1 {
            let end = prepared.line.stroke(0).unwrap().1;
            let start = prepared.line.stroke(1).unwrap().0;
            let travel = prepared.line.at((start + end) / 2.0);
            assert!(
                travel.current.is_none() && travel.lift > 0.0,
                "{} pen-up",
                e.id
            );
        }
    }
}

#[test]
fn staged_washes_replay_after_contours_despite_visual_stacking() {
    let mut doc = Document::default();
    let mut wash = Element::new("freehand", 0.0, 0.0);
    wash.id = "wash".into();
    wash.closed = true;
    wash.points = vec![[0.0, 0.0], [100.0, 0.0], [100.0, 80.0], [0.0, 80.0]];
    wash.style.stroke = "transparent".into();
    wash.style.fill = "#e9772c".into();
    wash.stage = Some(Stage::Colour);
    let mut contour = Element::new("freehand", 0.0, 0.0);
    contour.id = "contour".into();
    contour.points = vec![[0.0, 0.0], [100.0, 80.0]];
    contour.style.fill = "transparent".into();
    contour.stage = Some(Stage::Contour);
    doc.elements = vec![wash, contour];
    let parts = plan(&doc, None, None, &Theme::on_paper(None, false));
    assert_eq!(parts[0].source, 1);
    assert!(
        parts
            .iter()
            .any(|p| p.source == 0 && p.brush == Brush::Marker)
    );
}

#[test]
fn replay_colors_a_filled_region_with_real_marker_passes() {
    let mut doc = Document::default();
    let mut e = Element::new("ellipse", 100.0, 100.0);
    e.id = "coloured".into();
    e.hand = Some(Hand::Sketch);
    e.style.fill = "#e9772c".into();
    e.style.fill_style = FillStyle::Marker;
    doc.elements.push(e);
    let parts = plan(&doc, None, None, &Theme::on_paper(None, false));
    assert!(
        parts
            .iter()
            .any(|p| p.brush == Brush::Marker && p.colour == "#e9772c")
    );
    assert!(parts.iter().position(|p| p.brush == Brush::Marker).unwrap() > 0);
}

#[test]
fn replay_uses_the_same_curve_as_a_staged_svg_stroke() {
    let mut doc = Document::default();
    let mut e = Element::new("freehand", 200.0, 150.0);
    e.id = "curved".into();
    e.d = Some("M0 10 C40 120 90 -40 180 80".into());
    e.brush = Some(Brush::Ink);
    e.hand = Some(Hand::Sketch);
    e.style.fill = "transparent".into();
    let expected = ink::ink(&StrokeInput {
        points: &e.points,
        d: e.d.as_deref(),
        closed: false,
        brush: Brush::Ink,
        hand: &ink::profile(Hand::Sketch),
        size: e.style.stroke_width,
        pressure: &[],
        tilt: &[],
        time_ms: &[],
        seed: &e.id,
        natural: false,
        smooth: true,
    });
    doc.elements.push(e.clone());
    let actual = &plan(&doc, None, None, &Theme::on_paper(None, false))[0].stroke;
    assert_eq!(actual.samples.len(), expected.samples.len());
    for (a, b) in actual.samples.iter().zip(&expected.samples) {
        assert!((a.x - b.x - e.x).abs() < 0.02 && (a.y - b.y - e.y).abs() < 0.02);
    }
}
#[test]
fn a_pressured_pencil_stroke_replays_darker_when_pressed_harder() {
    // The canvas and exports scale a recorded Pencil stroke's opacity by its pressure; the
    // replay must too, or a replayed drawing differs from the one on the canvas.
    let mut light = Element::new("freehand", 0.0, 0.0);
    light.points = vec![[0.0, 0.0], [50.0, 0.0], [100.0, 0.0]];
    light.time_ms = vec![0, 16, 32];
    light.brush = Some(Brush::Pencil);
    light.style.stroke_width = 8.0;
    light.pressure = vec![0.1, 0.1, 0.1];
    let mut heavy = light.clone();
    heavy.pressure = vec![0.95, 0.95, 0.95];
    let theme = Theme::on_paper(None, false);
    let opacity_of = |e: Element| {
        let mut doc = Document::default();
        doc.elements.push(e);
        plan(&doc, None, None, &theme)[0].opacity
    };
    let (soft, firm) = (opacity_of(light), opacity_of(heavy));
    assert!(
        firm > soft,
        "a firm press replays darker than a light one ({soft} vs {firm})"
    );
}

/// Pixel centres of a `w`x`h` grid with its corner at `origin` (one unit a pixel) that lie
/// inside any of `polygons`, each painted nonzero.
fn raster(polygons: &[Vec<Point>], origin: Point, w: usize, h: usize) -> Vec<bool> {
    let mut bits = vec![false; w * h];
    for polygon in polygons {
        for row in 0..h {
            let y = origin[1] + row as f32 + 0.5;
            let mut crossings: Vec<(f32, i32)> = Vec::new();
            for k in 0..polygon.len() {
                let (a, b) = (polygon[k], polygon[(k + 1) % polygon.len()]);
                if (a[1] <= y) != (b[1] <= y) {
                    let x = a[0] + (y - a[1]) / (b[1] - a[1]) * (b[0] - a[0]);
                    crossings.push((x, if b[1] > a[1] { 1 } else { -1 }));
                }
            }
            crossings.sort_by(|p, q| p.0.total_cmp(&q.0));
            let mut winding = 0;
            for pair in crossings.windows(2) {
                winding += pair[0].1;
                if winding == 0 {
                    continue;
                }
                for col in 0..w {
                    let x = origin[0] + col as f32 + 0.5;
                    if x >= pair[0].0 && x < pair[1].0 {
                        bits[row * w + col] = true;
                    }
                }
            }
        }
    }
    bits
}

/// What one frame paints as solid colour, in document coordinates: the flat pieces a replay
/// draws, or a finished solid fill's region.
fn painted(frame: &Document) -> Vec<Vec<Point>> {
    frame
        .elements
        .iter()
        .filter(|e| e.closed && e.style.fill != "transparent")
        .flat_map(|e| {
            if e.id.starts_with("crtalo-replay-") {
                vec![e.points.iter().map(|p| [e.x + p[0], e.y + p[1]]).collect()]
            } else {
                crate::ink::fill::solid_loops(&world_region(e))
            }
        })
        .collect()
}

#[test]
fn a_solid_fill_is_revealed_as_its_passes_cover_it_and_finishes_without_a_jump() {
    // A closed blob of solid colour with no outline, so only its fill is measured.
    let mut doc = Document::default();
    let mut e = Element::new("freehand", 100.0, 100.0);
    e.id = "blob".into();
    e.points = (0..24)
        .map(|i| {
            let a = i as f32 * std::f32::consts::TAU / 24.0;
            [90.0 + 80.0 * a.cos(), 60.0 + 50.0 * a.sin()]
        })
        .collect();
    e.closed = true;
    e.hand = Some(Hand::Sketch);
    e.style.stroke = "transparent".into();
    e.style.fill = "#e9772c".into();
    e.style.fill_style = FillStyle::Solid;
    doc.elements.push(e);
    let plan = ReplayPlan::new(&doc, Some(3.0), None);
    let (start, end) = plan.by_source[0]
        .iter()
        .map(|&i| plan.line.stroke(i).unwrap())
        .fold((f32::MAX, 0.0_f32), |(lo, hi), (a, b)| {
            (lo.min(a), hi.max(b))
        });
    let origin = [60.0, 40.0];
    let (w, h) = (200, 150);
    let finished = raster(
        &painted(&plan.moment(&doc, end + 1e-3, false)),
        origin,
        w,
        h,
    );
    let before = raster(
        &painted(&plan.moment(&doc, end - 1.0 / 60.0, false)),
        origin,
        w,
        h,
    );
    let area = |bits: &[bool]| bits.iter().filter(|&&b| b).count();
    let whole = area(&finished);
    assert!(whole > 5_000, "{whole} pixels in the finished fill");
    let missing = before
        .iter()
        .zip(&finished)
        .filter(|(b, f)| **f && !**b)
        .count();
    let stray = before
        .iter()
        .zip(&finished)
        .filter(|(b, f)| **b && !**f)
        .count();
    let share_before = area(&before) as f32 / whole as f32;
    // The colour never leaves the region (a seam where two pieces overlap may show a pixel
    // beyond it), and mid-replay it is partly there, growing with the passes.
    assert!(
        stray * 1000 <= whole,
        "{stray} pixels of colour outside the region"
    );
    let middle = raster(
        &painted(&plan.moment(&doc, (start + end) / 2.0, false)),
        origin,
        w,
        h,
    );
    let share_middle = area(&middle) as f32 / whole as f32;
    assert!((0.2..0.8).contains(&share_middle), "{share_middle}");
    assert!(
        share_before > share_middle,
        "{share_before} <= {share_middle}"
    );
    // The last frame before completion differs from the first finished one by a sliver.
    let differ = missing as f32 / whole as f32;
    assert!(
        differ < 0.005,
        "{missing} of {whole} pixels ({differ:.4}) change at completion"
    );
}

#[test]
fn stroke_is_progressive_and_final_is_original() {
    let mut doc = Document::default();
    let mut e = Element::new("freehand", 100.0, 100.0);
    e.points = vec![[0.0, 0.0], [100.0, 0.0], [100.0, 100.0]];
    doc.elements.push(e);
    let a = moment(&doc, 0.5, Some(1.0), false);
    let b = moment(&doc, 0.85, Some(1.0), false);
    let length = |d: &Document| -> f32 {
        d.elements
            .first()
            .map(|e| geometry::path_length(&e.points))
            .unwrap_or(0.0)
    };
    assert!(length(&a) < length(&b));
    assert_eq!(moment(&doc, 1.0, Some(1.0), true), doc);
}

#[test]
fn the_tool_in_hand_is_drawn_mid_replay_and_not_on_the_still() {
    let mut doc = Document::default();
    let mut e = Element::new("freehand", 100.0, 100.0);
    e.points = vec![[0.0, 0.0], [100.0, 0.0], [100.0, 100.0]];
    e.brush = Some(Brush::Marker);
    e.style.stroke = "#e9772c".into();
    doc.elements.push(e);
    let mid = moment(&doc, 0.5, Some(1.0), true);
    let tool = mid
        .elements
        .iter()
        .filter(|e| e.id.starts_with("crtalo-replay-tool"))
        .count();
    assert!(tool >= 3, "{tool} tool parts");
    assert!(
        mid.elements
            .iter()
            .any(|e| e.id.starts_with("crtalo-replay-shadow"))
    );
    assert_eq!(moment(&doc, 1.0, Some(1.0), true), doc);
}

#[test]
fn three_pins_replay_in_document_order_and_end_as_the_document() {
    let mut doc = Document::default();
    for (i, at) in [[100.0, 100.0], [200.0, 100.0], [300.0, 100.0]]
        .into_iter()
        .enumerate()
    {
        let mut pin = crate::app::annotate::make_pin(at, i as u32 + 1, "#e03131");
        pin.id = format!("pin{}", i + 1);
        doc.elements.push(pin);
    }
    let plan = ReplayPlan::new(&doc, Some(1.0), None);
    let sources: Vec<usize> = plan.parts.iter().map(|part| part.source).collect();
    assert!(!sources.is_empty());
    assert!(sources.windows(2).all(|w| w[0] <= w[1]), "{sources:?}");
    assert!(
        (0..3).all(|i| sources.contains(&i)),
        "every pin is drawn: {sources:?}"
    );
    assert_eq!(moment(&doc, 1.0, Some(1.0), true), doc);
}
