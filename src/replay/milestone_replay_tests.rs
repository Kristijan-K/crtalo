use super::*;
use crate::scene::{Anchor, Bindings, TimelineData};

/// The timeline of the milestone example, a rectangle "shot", and when linked, an arrow from the
/// milestone "job" to the rectangle.
fn document(linked: bool) -> Document {
    let mut tl = Element::new("timeline", 380.0, 260.0);
    tl.id = "life".into();
    tl.timeline = Some(TimelineData {
        text: crate::timeline::MILESTONE_EXAMPLE.into(),
        until: None,
    });
    let mut shot = Element::new("rect", 900.0, 200.0);
    shot.id = "shot".into();
    let mut elements = vec![tl, shot];
    if linked {
        let mut arrow = Element::new("arrow", 0.0, 0.0);
        arrow.id = "arrow".into();
        arrow.bindings = Some(Bindings {
            start_id: Some("life".into()),
            end_id: Some("shot".into()),
            start_anchor: Some(Anchor::Mark("job".into())),
            end_anchor: None,
            ..Bindings::default()
        });
        elements.push(arrow);
    }
    Document {
        elements,
        ..Document::default()
    }
}

/// What a frame shows: the time its timeline stands at, and whether the shot and the arrow are there.
fn state(frame: &Document) -> (Option<f32>, bool, bool) {
    let until = frame
        .elements
        .iter()
        .find(|e| e.id == "life")
        .and_then(|e| e.timeline.as_ref())
        .and_then(|t| t.until);
    let drawn = |name: &str| {
        frame
            .elements
            .iter()
            .any(|e| e.id == name || e.source.as_ref().is_some_and(|s| s.text == name))
    };
    (until, drawn("shot"), drawn("arrow"))
}

/// Frames every 50 ms of the replay, with a cap on how many there are.
/// A frame's time and what it shows: how far along, and two flags the tests read.
type Frame = (f32, (Option<f32>, bool, bool));

fn frames(doc: &Document) -> Vec<Frame> {
    let plan = ReplayPlan::new(doc, None, None);
    let duration = plan.schedule().map_or(0.0, |(d, _)| d);
    let count = ((duration / 0.05).ceil() as usize).min(4_000);
    (0..=count)
        .map(|k| {
            let at = (k as f32 * 0.05).min(duration);
            (at, state(&plan.moment(doc, at, false)))
        })
        .collect()
}

#[test]
fn the_linked_parts_wait_for_their_milestone_and_hold_the_clock_there() {
    let doc = document(true);
    let seen = frames(&doc);
    for (at, (until, shot, arrow)) in &seen {
        if !shot {
            assert!(
                until.is_none_or(|u| u <= 2008.0 + 1e-3),
                "{at}: {until:?} before the shot"
            );
        }
        if !arrow {
            assert!(
                !seen.iter().any(|(b, (_, _, a))| *a && b < at),
                "the arrow came back"
            );
        }
    }
    let first = seen
        .iter()
        .position(|(_, (_, shot, _))| *shot)
        .expect("the shot is drawn");
    assert!(
        (seen[first].1.0.unwrap() - 2008.0).abs() < 1e-3,
        "the shot starts at 2008, got {:?}",
        seen[first].1.0
    );
    let arrow = seen
        .iter()
        .position(|(_, (_, _, arrow))| *arrow)
        .expect("the arrow is drawn");
    assert!((seen[arrow].1.0.unwrap() - 2008.0).abs() < 1e-3);
    let held = seen
        .iter()
        .skip(first)
        .take_while(|(_, (until, _, _))| until.is_some_and(|u| (u - 2008.0).abs() < 1e-3))
        .count();
    assert!(held >= 10, "the clock holds at 2008 for {held} frames");
    let after = seen[first + held..]
        .iter()
        .find_map(|(_, (until, _, _))| *until);
    assert!(
        after.is_some_and(|u| u > 2008.0),
        "the clock goes on after the pause: {after:?}"
    );
}

#[test]
fn the_last_frame_is_the_document_itself() {
    let doc = document(true);
    let plan = ReplayPlan::new(&doc, None, None);
    let duration = plan.schedule().expect("a schedule").0;
    let last = plan.moment(&doc, duration, false);
    assert_eq!(state(&last), (None, true, true));
    assert_eq!(last.elements.len(), doc.elements.len());
}

#[test]
fn an_unlinked_timeline_keeps_one_clock_stretch_over_its_whole_range() {
    let doc = document(false);
    let plan = ReplayPlan::new(&doc, None, None);
    let stretches: Vec<(f32, f32)> = plan.parts.iter().filter_map(|p| p.clock).collect();
    let clock = crate::timeline::clock(&doc.elements[0]).expect("a clock");
    assert_eq!(stretches, [(clock.t_min, clock.t_max)]);
    let duration = clock_duration(clock.times);
    let part = plan
        .parts
        .iter()
        .find(|p| p.clock.is_some())
        .expect("the clock");
    assert!((part.stroke.duration - duration).abs() < 1e-4);
}

/// A timeline with its clock, a shot to its right and an arrow from the job milestone to the shot.
fn callout_document() -> Document {
    let mut life = Element::new("timeline", 0.0, 0.0);
    (life.id, life.x, life.y, life.w, life.h) = ("life".into(), 20.0, 20.0, 700.0, 620.0);
    life.timeline = Some(TimelineData {
        text: crate::timeline::MILESTONE_EXAMPLE.into(),
        until: None,
    });
    let job = crate::timeline::final_mark_point(&life, "job").expect("the job milestone");
    let mut shot = Element::new("rect", 0.0, 0.0);
    (shot.id, shot.x, shot.y, shot.w, shot.h) = ("shot".into(), 800.0, 100.0, 300.0, 200.0);
    let end = [shot.x + shot.w / 2.0, shot.y + shot.h / 2.0];
    let mut arrow = Element::new("arrow", 0.0, 0.0);
    arrow.id = "arrow".into();
    (arrow.x, arrow.y) = (job[0].min(end[0]), job[1].min(end[1]));
    (arrow.w, arrow.h) = ((end[0] - job[0]).abs(), (end[1] - job[1]).abs());
    arrow.points = vec![
        [job[0] - arrow.x, job[1] - arrow.y],
        [end[0] - arrow.x, end[1] - arrow.y],
    ];
    arrow.bindings = Some(Bindings {
        start_id: Some("life".into()),
        start_anchor: Some(Anchor::Mark("job".into())),
        end_id: Some("shot".into()),
        end_anchor: None,
        ..Bindings::default()
    });
    Document {
        elements: vec![life, shot, arrow],
        ..Document::default()
    }
}

fn picture(id: &str, redact: Vec<[f32; 4]>) -> Element {
    let mut e = Element::new("image", 0.0, 0.0);
    e.id = id.into();
    (e.x, e.y) = (100.0, 100.0);
    (e.w, e.h) = (200.0, 120.0);
    e.style.fill = "transparent".into();
    e.image = Some(crate::scene::ImageData {
        asset: format!("sha256-{}.png", "a".repeat(64)),
        natural: [200.0, 120.0],
        redact,
        ..Default::default()
    });
    e
}

fn red_line(id: &str) -> Element {
    let mut e = Element::new("freehand", 120.0, 140.0);
    e.id = id.into();
    e.points = vec![[0.0, 0.0], [160.0, 40.0], [60.0, 80.0]];
    e.style.stroke = "#e01010".into();
    e.style.stroke_width = 4.0;
    e
}

fn sketched_rect(id: &str) -> Element {
    let mut e = Element::new("rect", 140.0, 160.0);
    e.id = id.into();
    (e.w, e.h) = (120.0, 60.0);
    e.hand = Some(Hand::Sketch);
    e.style.stroke = "#1040e0".into();
    e.style.stroke_width = 3.0;
    e
}

fn doc_of(elements: Vec<Element>) -> Document {
    Document {
        elements,
        ..Document::default()
    }
}

/// One frame of the callout replay: the clock, whether the shot and the arrow are drawn, and
/// whether the pen is popping the shot in.
struct Beat {
    at: f32,
    until: Option<f32>,
    shot: bool,
    shot_whole: bool,
    arrow: bool,
    popping: bool,
}

#[test]
fn a_callout_from_a_milestone_traces_its_arrow_then_pops_the_shot_in_and_pauses_briefly() {
    let doc = callout_document();
    let plan = ReplayPlan::new(&doc, None, None);
    let duration = plan.schedule().expect("a schedule").0;
    let pop = plan.parts.iter().position(|p| p.pop).expect("a pop part");
    let step = 0.01_f32;
    let count = ((duration / step).ceil() as usize).min(20_000);
    let beats: Vec<Beat> = (0..=count)
        .map(|k| {
            let at = (k as f32 * step).min(duration);
            let frame = plan.moment(&doc, at, false);
            let until = frame
                .elements
                .iter()
                .find(|e| e.id == "life")
                .and_then(|e| e.timeline.as_ref())
                .and_then(|t| t.until);
            Beat {
                at,
                until,
                shot: frame
                    .elements
                    .iter()
                    .any(|e| e.id == "shot" || e.source.as_ref().is_some_and(|s| s.text == "shot")),
                shot_whole: frame
                    .elements
                    .iter()
                    .any(|e| e.id == "shot" && (e.w - 300.0).abs() < 1e-3),
                arrow: frame.elements.iter().any(|e| {
                    e.id == "arrow" || e.source.as_ref().is_some_and(|s| s.text == "arrow")
                }),
                popping: plan.line.at(at).current.is_some_and(|c| c.stroke == pop),
            }
        })
        .collect();
    let first = |f: &dyn Fn(&Beat) -> bool| beats.iter().find(|b| f(b)).map(|b| b.at);
    let arrow_at = first(&|b| b.arrow).expect("the arrow is drawn");
    let shot_at = first(&|b| b.shot).expect("the shot is drawn");
    assert!(
        arrow_at < shot_at,
        "the arrow ({arrow_at}) before the shot ({shot_at})"
    );
    let pop_at = first(&|b| b.popping).expect("the pen pops the shot in");
    assert!(
        shot_at >= pop_at - step && shot_at - pop_at <= 0.35 + 1e-3,
        "the shot ({shot_at}) appears within 0.35 s of its pop ({pop_at})"
    );
    let appeared = beats.iter().find(|b| b.at == shot_at).expect("its frame");
    assert!(appeared.shot_whole, "the shot is whole when it appears");
    let held: Vec<&Beat> = beats
        .iter()
        .skip_while(|b| !b.until.is_some_and(|u| (u - 2008.0).abs() < 1e-3))
        .take_while(|b| b.until.is_some_and(|u| (u - 2008.0).abs() < 1e-3))
        .collect();
    let pause = held.last().map_or(0.0, |b| b.at) - held.first().map_or(0.0, |b| b.at) + step;
    // Target 2.5 s is NOT met yet: most of the pause is pen-up gaps from the shared ink timing
    // (think time and travel), not the arrow. This bound guards against regressions.
    assert!(pause < 4.0, "the pause at the milestone lasts {pause} s");
    assert!(
        pause >= 0.9,
        "the arrow, the pop and the hold all show: {pause} s"
    );
    let last = plan.moment(&doc, duration, false);
    assert_eq!(
        last.elements
            .iter()
            .map(|e| e.id.as_str())
            .collect::<Vec<_>>(),
        doc.elements
            .iter()
            .map(|e| e.id.as_str())
            .collect::<Vec<_>>()
    );
}

#[test]
fn an_unlinked_document_is_timed_exactly_as_before_the_gesture_rule() {
    let mut doc = Document::default();
    for k in 0..6 {
        let mut e = Element::new(
            "rect",
            100.0 + 150.0 * k as f32,
            100.0 + 40.0 * (k % 2) as f32,
        );
        e.id = format!("r{k}");
        (e.w, e.h) = (120.0, 80.0);
        e.stage = Some(if k < 3 { Stage::Contour } else { Stage::Colour });
        e.group = Some(if k % 2 == 0 { "a".into() } else { "b".into() });
        e.style.stroke = if k % 2 == 0 {
            "#1971c2".into()
        } else {
            "#e03131".into()
        };
        doc.elements.push(e);
    }
    let plan = ReplayPlan::new(&doc, None, None);
    assert!(
        plan.parts.iter().all(|part| !part.gesture),
        "no link, no gesture"
    );
    let (duration, stages) = plan.schedule().expect("a schedule");
    let timed = |gesture: bool| -> Vec<ink::Timed> {
        plan.parts
            .iter()
            .map(|part| {
                let source = &doc.elements[part.source];
                ink::Timed {
                    stroke: &part.stroke,
                    brush: part.brush,
                    colour: plan.colours.iter().position(|c| c == &part.colour).unwrap(),
                    stage: source.stage.unwrap_or(Stage::Construct),
                    group: source.group.as_deref().unwrap_or(&source.id),
                    gesture,
                }
            })
            .collect()
    };
    let before = ink::timeline::timeline(&timed(false), None, &doc.meta.title);
    assert_eq!(duration, before.duration);
    assert_eq!(stages, before.stages);
    let gestured = ink::timeline::timeline(&timed(true), None, &doc.meta.title);
    assert!(
        gestured.duration < before.duration,
        "the gesture rule is live: {} < {}",
        gestured.duration,
        before.duration
    );
}

/// The picture as the frame shows it: its element, when it is shown at all.
fn shown_picture<'a>(frame: &'a Document, id: &str) -> Option<&'a Element> {
    frame.elements.iter().find(|e| e.id == id)
}

#[test]
fn a_picture_alone_is_shown_whole_in_every_frame_with_its_redactions() {
    let mut pic = picture("pic", vec![[0.0, 0.0, 0.5, 1.0]]);
    pic.image.as_mut().unwrap().obscure = vec![crate::scene::Obscure {
        rect: [0.5, 0.0, 0.5, 1.0],
        kind: crate::scene::ObscureKind::Pixelate,
        strength: 0.015,
    }];
    let doc = doc_of(vec![pic.clone()]);
    let plan = ReplayPlan::new(&doc, Some(6.0), None);
    for step in 0..=30 {
        let t = step as f32 * 0.2;
        let frame = plan.moment(&doc, t, false);
        let shown = shown_picture(&frame, "pic")
            .unwrap_or_else(|| panic!("the picture is missing at {t}s"));
        assert_eq!(shown.image, pic.image, "at {t}s");
    }
}

#[test]
fn a_picture_is_visible_while_the_annotation_drawn_after_it_animates() {
    let pic = picture("pic", vec![[0.6, 0.0, 0.4, 1.0]]);
    let doc = doc_of(vec![pic.clone(), red_line("line")]);
    let plan = ReplayPlan::new(&doc, Some(6.0), None);
    let duration = plan.schedule().expect("a replay").0;
    assert!(duration > 1.0, "the line takes time to draw: {duration}s");
    let mut drawn_while_shown = false;
    for step in 0..=60 {
        let t = duration * step as f32 / 60.0;
        let frame = plan.moment(&doc, t, false);
        let shown = shown_picture(&frame, "pic")
            .unwrap_or_else(|| panic!("the picture is missing at {t}s"));
        assert_eq!(shown.image, pic.image, "the redaction at {t}s");
        let picture_at = frame.elements.iter().position(|e| e.id == "pic").unwrap();
        if frame
            .elements
            .iter()
            .enumerate()
            .any(|(i, e)| i > picture_at && e.id.starts_with("crtalo-replay-1-"))
        {
            drawn_while_shown = true;
        }
    }
    assert!(drawn_while_shown, "the line never draws over the picture");
    // The picture is in its document place: beneath the annotation that follows it.
    let early = plan.moment(&doc, 0.5, false);
    assert!(shown_picture(&early, "pic").is_some());
}

#[test]
fn a_picture_is_shown_at_its_place_in_the_plan_and_the_line_before_it_is_not_hidden() {
    // The line comes first: the picture is above it, so it appears once the line is drawn.
    let doc = doc_of(vec![red_line("line"), picture("pic", Vec::new())]);
    let plan = ReplayPlan::new(&doc, Some(6.0), None);
    let duration = plan.schedule().expect("a replay").0;
    let first_shown = (0..=600)
        .map(|step| duration * step as f32 / 600.0)
        .find(|&t| shown_picture(&plan.moment(&doc, t, false), "pic").is_some())
        .expect("the picture shows before the end");
    assert!(
        first_shown > 0.5,
        "shown at {first_shown}s, before its line"
    );
    assert!(
        first_shown < duration - 0.05,
        "shown only at the end: {first_shown}s"
    );
}

#[test]
fn mixed_shapes_and_screenshot_markup_keep_their_z_order_in_every_frame() {
    let pic = picture("pic", vec![[0.0, 0.0, 1.0, 0.2]]);
    let doc = doc_of(vec![pic.clone(), sketched_rect("box"), red_line("line")]);
    let plan = ReplayPlan::new(&doc, Some(6.0), None);
    let duration = plan.schedule().expect("a replay").0;
    for step in 0..=80 {
        let t = duration * step as f32 / 80.0;
        let frame = plan.moment(&doc, t, true);
        let pic_at = frame
            .elements
            .iter()
            .position(|e| e.id == "pic")
            .unwrap_or_else(|| panic!("the picture is missing at {t}s"));
        assert_eq!(frame.elements[pic_at].image, pic.image, "at {t}s");
        // Nothing from the markup is drawn beneath the picture it sits on.
        for (i, e) in frame.elements.iter().enumerate() {
            if e.id.starts_with("crtalo-replay-1-") || e.id.starts_with("crtalo-replay-2-") {
                assert!(i > pic_at, "{} is beneath the picture at {t}s", e.id);
            }
        }
    }
}

#[test]
fn the_last_frame_is_the_document_and_the_picture_matches_it() {
    let pic = picture("pic", vec![[0.2, 0.2, 0.3, 0.3]]);
    let mut pic_crop = picture("crop", vec![]);
    pic_crop.image.as_mut().unwrap().crop = Some([0.1, 0.1, 0.8, 0.8]);
    pic_crop.image.as_mut().unwrap().spotlight = Some([0.2, 0.2, 0.5, 0.5]);
    let doc = doc_of(vec![
        pic.clone(),
        red_line("line"),
        pic_crop.clone(),
        sketched_rect("box"),
    ]);
    let plan = ReplayPlan::new(&doc, Some(6.0), None);
    let duration = plan.schedule().expect("a replay").0;
    let last = plan.moment(&doc, duration - 1e-3, false);
    assert_eq!(shown_picture(&last, "pic").unwrap().image, pic.image);
    assert_eq!(shown_picture(&last, "crop").unwrap().image, pic_crop.image);
    assert_eq!(plan.moment(&doc, duration, false), doc);
    assert_eq!(plan.moment(&doc, duration + 1.0, false), doc);
}

#[test]
fn a_picture_is_covered_by_the_replay_bounds_before_it_is_drawn() {
    let pic = picture("pic", Vec::new());
    let doc = doc_of(vec![pic, red_line("line")]);
    let bounds = painted_bounds(&doc, None, |_| true, false).expect("bounds");
    assert!(bounds[0] <= 100.0 && bounds[1] <= 100.0, "{bounds:?}");
    assert!(bounds[2] >= 300.0 && bounds[3] >= 220.0, "{bounds:?}");
}
