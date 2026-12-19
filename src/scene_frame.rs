//! One frame of a scene replay: the drawing at a moment, the camera on it, and a caption that names
//! the scene on screen. The replay in the app and the video export both draw their frames here, so
//! they show the same picture for the same time.
use crate::camera::viewport_for;
use crate::scene::{Document, Element};
use crate::scene_plan::ScenePlan;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// A scene replay as a headless child or the app draws it: the plan, and how captions look.
pub struct SceneReplay {
    pub plan: ScenePlan,
    /// Whether each scene is named while it is on screen.
    pub captions: bool,
    /// The theme the captions are drawn in.
    pub dark: bool,
}

/// One narration caption cue in video time, written beside a narrated video for its child render
/// and its subtitle files.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct NarrationCue {
    pub start: f32,
    pub end: f32,
    pub text: String,
}

/// The narration timings a video's child render reads from `narration-timing.json`.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct NarrationTiming {
    /// Scene id to the scene's full spoken span: lead-in + clip + tail, in seconds.
    #[serde(default)]
    pub scenes: BTreeMap<String, f32>,
    /// Caption cues in video time.
    #[serde(default)]
    pub cues: Vec<NarrationCue>,
    /// Whether the cues are burned into the picture.
    #[serde(default = "burned_default")]
    pub burned: bool,
}

fn burned_default() -> bool {
    true
}

/// The caption's text size on screen, in pixels.
const CAPTION_PX: f32 = 22.0;
/// The gap between the caption and the edge of the camera's frame, in pixels.
const CAPTION_GAP_PX: f32 = 24.0;
/// The narration caption's larger text size, as a multiple of the scene caption's.
const NARRATION_CAPTION_SCALE: f32 = 1.1;

/// The document to draw at `t` seconds of a scene replay, with its viewport set to the camera. The
/// viewport fits the camera's rectangle in `canvas`, so the output's size and aspect decide the
/// framing. With `captions`, a label naming the scene on screen is added, in the theme's colours.
pub fn frame(
    plan: &ScenePlan,
    document: &Document,
    t: f32,
    canvas: [f32; 2],
    show_tip: bool,
    captions: Option<bool>,
) -> Document {
    let shot = plan.at(t);
    let mut moment = plan.moment(document, t, show_tip);
    moment.viewport = viewport_for(shot.camera, canvas);
    let zoom = moment.viewport.zoom;
    let narration_cue = plan.narration_cue(t).cloned();
    if let Some(dark) = captions
        && let Some((scene, alpha)) = plan.caption(t)
        && alpha > 0.0
    {
        let text = caption_text(&plan.scenes()[scene].label, plan.scenes()[scene].order);
        moment.elements.push(caption(
            shot.camera,
            zoom,
            &text,
            alpha,
            dark,
            plan.has_burned_narration(),
        ));
    }
    if let Some(cue) = narration_cue {
        moment
            .elements
            .push(narration_caption(shot.camera, zoom, canvas, &cue.text));
    }
    moment
}

/// The words of a caption: the scene's number, then its label when it has one. A label that
/// already starts with the scene's number ("1. Hand-drawn") is shown alone, so the number is not
/// doubled.
pub fn caption_text(label: &Option<String>, order: u32) -> String {
    match label.as_deref().map(str::trim) {
        Some("") => order.to_string(),
        Some(label) if leads_with(label, order) => label.to_owned(),
        Some(label) => format!("{order} · {label}"),
        None => order.to_string(),
    }
}

/// True when the label's first run of digits is the number, as in "1", "1. x", "1 x", "1) x",
/// "1 - x" or "1: x". "10 x" does not lead with 1.
fn leads_with(label: &str, order: u32) -> bool {
    let digits: String = label.chars().take_while(char::is_ascii_digit).collect();
    !digits.is_empty() && digits.parse::<u32>().ok() == Some(order)
}

/// A caption at the lower left of the camera's rectangle, or the top left when narration captions
/// occupy the lower third, sized to stay the same on screen at `zoom` pixels per unit. Its colours
/// contrast with the paper of the theme.
fn caption(camera: [f32; 4], zoom: f32, text: &str, alpha: f32, dark: bool, top: bool) -> Element {
    let (fill, ink) = if dark {
        ("#1d1b26", "#f2f0ff")
    } else {
        ("#fbf8f1", "#1d1b26")
    };
    let px = |n: f32| n / zoom.max(f32::EPSILON);
    let font = px(CAPTION_PX);
    let width = px(CAPTION_PX * 0.62 * text.chars().count() as f32 + 2.0 * CAPTION_GAP_PX);
    let height = px(CAPTION_PX * 2.0);
    let mut e = Element::new("rect", 0.0, 0.0);
    e.id = "scene-caption".into();
    e.x = camera[0] + px(CAPTION_GAP_PX);
    e.y = if top {
        camera[1] + px(CAPTION_GAP_PX)
    } else {
        camera[3] - px(CAPTION_GAP_PX) - height
    };
    e.w = width;
    e.h = height;
    e.label = Some(text.to_owned());
    e.style.fill = fill.to_owned();
    e.style.stroke = fill.to_owned();
    e.style.opacity = alpha;
    e.style.font_size = Some(font);
    e.style.text_color = Some(ink.to_owned());
    e
}

/// A burned narration caption centred in the lower third: a dark 70% rounded backdrop, larger
/// text, and at most 80% of the frame's width.
fn narration_caption(camera: [f32; 4], zoom: f32, canvas: [f32; 2], text: &str) -> Element {
    let px = |n: f32| n / zoom.max(f32::EPSILON);
    let font = px(CAPTION_PX * NARRATION_CAPTION_SCALE);
    let pad = px(10.0);
    let lines = text.lines().count().max(1) as f32;
    let widest = text
        .lines()
        .map(|line| line.chars().count())
        .max()
        .unwrap_or(1) as f32;
    let max_width = px((canvas[0] * 0.8).max(1.0));
    let width = px(CAPTION_PX * NARRATION_CAPTION_SCALE * 0.62 * widest + 2.0 * 10.0)
        .clamp(px(40.0), max_width);
    let height = font * 1.25 * lines + 2.0 * pad;
    let mut e = Element::new("rect", 0.0, 0.0);
    e.id = "narration-caption".into();
    e.x = camera[0] + ((camera[2] - camera[0]) - width) / 2.0;
    e.y = camera[3] - px(CAPTION_GAP_PX * 2.0) - height;
    e.w = width;
    e.h = height;
    e.label = Some(text.to_owned());
    e.style.fill = "#000000b3".to_owned();
    e.style.stroke = "transparent".to_owned();
    e.style.corner_radius = px(8.0);
    e.style.font_size = Some(font);
    e.style.text_color = Some("#ffffff".to_owned());
    e
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera::frame_rect;
    use crate::canvas_api::segments::split;
    use crate::scene::{Document, Element, Flow, SceneSettings, Transition};
    use crate::scene_plan::Rest;

    const CANVAS: [f32; 2] = [640.0, 400.0];

    fn shape(id: &str, x: f32, y: f32) -> Element {
        let mut e = Element::new("rect", x, y);
        e.id = id.into();
        e.x = x;
        e.y = y;
        e.w = 100.0;
        e.h = 80.0;
        e
    }

    fn scene(id: &str, order: u32, x: f32) -> Element {
        let mut e = Element::new("scene", x, 0.0);
        e.id = id.into();
        e.x = x;
        e.y = 0.0;
        e.w = 400.0;
        e.h = 250.0;
        e.label = Some(format!("Part {order}"));
        e.scene = Some(SceneSettings {
            order,
            hold: None,
            speed: None,
            transition: Transition::Glide,
            show_for: None,
            notes: None,
            narration: None,
        });
        e
    }

    /// Three scenes side by side with a box in each.
    fn three_scenes() -> Document {
        Document {
            elements: vec![
                scene("s1", 1, 0.0),
                shape("a", 50.0, 50.0),
                scene("s2", 2, 1000.0),
                shape("b", 1050.0, 50.0),
                scene("s3", 3, 2000.0),
                shape("c", 2050.0, 50.0),
            ],
            ..Default::default()
        }
    }

    fn plan(d: &Document) -> ScenePlan {
        ScenePlan::new(
            d,
            crate::replay::ReplayPace::Duration(30.0),
            None,
            None,
            false,
            1.6,
            640.0,
            Rest::Overview,
            crate::scene_plan::Style::Draw,
            &Default::default(),
        )
        .expect("scenes")
    }

    fn middle_of_scene(plan: &ScenePlan, scene: usize) -> f32 {
        let start = plan
            .scene_starts()
            .iter()
            .find(|(s, _)| *s == scene)
            .expect("a start")
            .1;
        let next = plan
            .scene_starts()
            .iter()
            .find(|(s, _)| *s == scene + 1)
            .map_or(plan.duration(), |(_, t)| *t);
        (start + next) / 2.0
    }

    fn near(a: [f32; 4], b: [f32; 4]) -> bool {
        a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1.0)
    }

    #[test]
    fn mid_scene_frames_show_the_scene_rectangle_in_the_output() {
        let d = three_scenes();
        let p = plan(&d);
        // The camera's frame for a scene: its rectangle grown by the margin to the output's aspect.
        for (scene, rect) in [
            (0usize, [0.0, 0.0, 400.0, 250.0]),
            (2, [2000.0, 0.0, 2400.0, 250.0]),
        ] {
            let t = middle_of_scene(&p, scene);
            let expected = frame_rect(rect, 1.6, 0.06, 2.0, 640.0);
            let shown = p.at(t).camera;
            assert!(
                near(shown, expected),
                "scene {scene}: {shown:?} vs {expected:?}"
            );
            // The viewport that the frame is drawn with shows exactly that rectangle.
            let viewport = frame(&p, &d, t, CANVAS, false, None).viewport;
            let edges = [
                -viewport.pan_x / viewport.zoom,
                -viewport.pan_y / viewport.zoom,
                (CANVAS[0] - viewport.pan_x) / viewport.zoom,
                (CANVAS[1] - viewport.pan_y) / viewport.zoom,
            ];
            assert!(near(edges, expected), "{edges:?} vs {expected:?}");
        }
    }

    #[test]
    fn a_segment_starting_mid_replay_draws_the_frames_a_whole_run_draws() {
        let d = three_scenes();
        let p = plan(&d);
        let fps = 30.0f64;
        let frames = (p.duration() as f64 * fps).ceil() as usize;
        let whole: Vec<Document> = (0..frames)
            .map(|f| frame(&p, &d, (f as f64 / fps) as f32, CANVAS, false, Some(false)))
            .collect();
        for (first, count) in split(frames, 4) {
            let start = first as f64 / fps;
            for (f, expected) in whole.iter().enumerate().skip(first).take(count) {
                // A segment's clock reads the same time as the whole run's for each frame.
                let t = (start + (f - first) as f64 / fps) as f32;
                let seg = frame(&p, &d, t, CANVAS, false, Some(false));
                assert_eq!(seg.viewport, expected.viewport, "frame {f}");
                assert_eq!(seg.elements, expected.elements, "frame {f}");
            }
        }
    }

    #[test]
    fn captions_name_the_scene_and_only_when_asked() {
        let d = three_scenes();
        let p = plan(&d);
        let t = middle_of_scene(&p, 1);
        let plain = frame(&p, &d, t, CANVAS, false, None);
        assert!(plain.elements.iter().all(|e| e.id != "scene-caption"));
        let captioned = frame(&p, &d, t, CANVAS, false, Some(true));
        let caption = captioned
            .elements
            .iter()
            .find(|e| e.id == "scene-caption")
            .expect("a caption");
        assert_eq!(caption.label.as_deref(), Some("2 · Part 2"));
        assert!((caption.style.opacity - 1.0).abs() < 1e-6);
    }

    #[test]
    fn scene_flow_starts_gate_flow_to_its_scene_and_delay() {
        let d = three_scenes();
        let p = plan(&d);
        let starts = p.flow_starts();
        assert_eq!(starts.len(), 3);
        let ids: Vec<&str> = starts.iter().map(|(id, _, _)| id.as_str()).collect();
        assert_eq!(ids, ["s1", "s2", "s3"]);
        for entry in starts {
            assert!(
                entry.1 < entry.2,
                "scene {} has a positive span: {entry:?}",
                entry.0
            );
        }
        for pair in starts.windows(2) {
            assert!(
                pair[0].2 <= pair[1].1 + 1e-4,
                "scenes do not overlap: {pair:?}"
            );
        }
        let s2 = starts[1].1;
        let s3 = starts[2].1;
        let flow = Flow {
            scenes: vec!["s2".into()],
            delay: 0.5,
            ..Flow::default()
        };
        let clock = crate::flow::FlowClock::Scenes { starts };
        assert_eq!(
            crate::flow::flow_time_for("rel", &flow, &clock, (s2 - 0.1).max(0.0)),
            None
        );
        assert_eq!(
            crate::flow::flow_time_for("rel", &flow, &clock, s2 + 0.4),
            None
        );
        let local = crate::flow::flow_time_for("rel", &flow, &clock, s2 + 0.75)
            .expect("running in scene 2");
        assert!((local - 0.25).abs() < 1e-3);
        assert_eq!(
            crate::flow::flow_time_for("rel", &flow, &clock, s3 + 0.5),
            None,
            "the flow stops when its scene leaves the screen"
        );
    }

    #[test]
    fn a_caption_contrasts_with_the_paper_of_its_theme() {
        let light = caption([0.0, 0.0, 100.0, 100.0], 2.0, "1", 1.0, false, false);
        let dark = caption([0.0, 0.0, 100.0, 100.0], 2.0, "1", 1.0, true, false);
        assert_ne!(light.style.fill, dark.style.fill);
        assert_ne!(light.style.text_color, dark.style.text_color);
    }

    #[test]
    fn a_caption_has_no_label_when_the_scene_has_none() {
        assert_eq!(caption_text(&None, 3), "3");
        assert_eq!(caption_text(&Some("  ".into()), 3), "3");
        assert_eq!(caption_text(&Some("ERD".into()), 3), "3 · ERD");
    }

    #[test]
    fn a_label_that_already_starts_with_the_number_is_not_numbered_twice() {
        for label in ["1. Hand-drawn", "1 Hand", "1) x", "1 - x", "1: x", "1"] {
            assert_eq!(
                caption_text(&Some(label.into()), 1),
                label,
                "label {label:?}"
            );
        }
        // A different leading number, or a number inside the words, is still a label to number.
        assert_eq!(caption_text(&Some("10 Things".into()), 1), "1 · 10 Things");
        assert_eq!(caption_text(&Some("Step 1".into()), 1), "1 · Step 1");
        assert_eq!(caption_text(&Some("2. Next".into()), 1), "1 · 2. Next");
    }

    #[test]
    fn burned_narration_captions_show_the_active_cue_and_move_scene_captions_up() {
        let d = three_scenes();
        let map: std::collections::BTreeMap<String, f32> =
            [("s1".to_owned(), 4.0)].into_iter().collect();
        let mut p = ScenePlan::new(
            &d,
            crate::replay::ReplayPace::Duration(30.0),
            None,
            None,
            false,
            1.6,
            640.0,
            Rest::Overview,
            crate::scene_plan::Style::Draw,
            &map,
        )
        .expect("scenes");
        p.set_narration_captions(
            vec![NarrationCue {
                start: 0.5,
                end: 1.5,
                text: "Hello there\nGeneral Kenobi".into(),
            }],
            true,
        );
        let burned = frame(&p, &d, 1.0, CANVAS, false, Some(true));
        let cue = burned
            .elements
            .iter()
            .find(|e| e.id == "narration-caption")
            .expect("a burned narration caption");
        assert_eq!(cue.label.as_deref(), Some("Hello there\nGeneral Kenobi"));
        assert_eq!(cue.style.fill, "#000000b3");
        assert_eq!(cue.style.text_color.as_deref(), Some("#ffffff"));
        let zoom = burned.viewport.zoom;
        let expected_font = CAPTION_PX * NARRATION_CAPTION_SCALE / zoom;
        assert!((cue.style.font_size.unwrap() - expected_font).abs() < 1e-4);
        assert!(cue.w <= 0.8 * CANVAS[0] / zoom + 1e-3, "width {}", cue.w);
        assert!(cue.x >= 0.0);
        let scene_caption = burned
            .elements
            .iter()
            .find(|e| e.id == "scene-caption")
            .expect("the scene caption stays on");
        // With burned narration the scene caption moves to the top left, clear of the lower third.
        let camera = p.at(1.0).camera;
        assert!(scene_caption.y < camera[3] - (camera[3] - camera[1]) / 2.0);
        let plain = frame(&p, &d, 1.0, CANVAS, false, Some(true));
        // The same plan without burned captions draws neither the cue nor moves the scene caption.
        p.set_narration_captions(Vec::new(), false);
        let cleared = frame(&p, &d, 1.0, CANVAS, false, Some(true));
        assert!(cleared.elements.iter().all(|e| e.id != "narration-caption"));
        let lower = cleared
            .elements
            .iter()
            .find(|e| e.id == "scene-caption")
            .expect("a scene caption");
        assert!(lower.y > scene_caption.y);
        assert!(plain.elements.iter().any(|e| e.id == "scene-caption"));
        // Outside the cue's time no narration caption is drawn.
        p.set_narration_captions(
            vec![NarrationCue {
                start: 0.5,
                end: 1.5,
                text: "Hello".into(),
            }],
            true,
        );
        let outside = frame(&p, &d, 2.0, CANVAS, false, Some(true));
        assert!(outside.elements.iter().all(|e| e.id != "narration-caption"));
    }
}
