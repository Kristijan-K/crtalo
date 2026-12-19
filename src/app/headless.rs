//! Flags for rendering a document without a window.
use crate::geometry;
use crate::scene::{Document, Viewport, valid_color};
use crate::scene_frame::NarrationTiming;
use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;

const PADDING: f32 = 24.0;

#[derive(Clone, Debug, PartialEq)]
pub struct Headless {
    /// World rectangle `x, y, w, h` to show.
    pub view: Option<[f32; 4]>,
    /// Show all content with this padding in world units.
    pub fit: Option<f32>,
    pub paper: Option<String>,
    pub plain: bool,
    pub grid_overlay: bool,
    pub only: Option<HashSet<String>>,
    /// A single still moment of the replay, in seconds, instead of the live drawing.
    pub until: Option<f32>,
    /// The asset folder, when it is not beside the document.
    pub assets: Option<PathBuf>,
    /// Write the drawing to this file and exit. The format follows the extension.
    pub export: Option<PathBuf>,
    /// With `--replay`: the replay is blank before this many seconds. A video segment (see
    /// `canvas_api::segments`) starts here, and frames before its first are never written.
    pub replay_from: Option<f32>,
    /// With `--replay`: the camera follows the scenes (`--replay-camera scenes`) instead of one frame.
    pub replay_scenes: bool,
    /// With `--replay-captions`: each scene is named while it is on screen.
    pub replay_captions: bool,
    /// With `--replay-rest`: what happens to the elements that belong to no scene.
    pub replay_rest: crate::scene_plan::Rest,
    /// With `--replay-speed`: drawing speed relative to natural hand pace.
    pub replay_speed: Option<f32>,
    /// With `--replay-hold`: seconds that replace every scene's own hold (Draw) or slide time
    /// (Slides).
    pub replay_hold: Option<f32>,
    /// With `--replay-style`: whether the pen draws each scene (`draw`) or the finished drawing
    /// is shown on slides (`slides`).
    pub replay_style: crate::scene_plan::Style,
    /// The picture size in pixels for exports and pictures. 1200x800 when absent.
    pub size: Option<[f32; 2]>,
    /// The dark theme for exports and pictures.
    pub dark: bool,
    /// The person's own hand as JSON, for `Hand::Mine`, instead of the saved one.
    pub hand: Option<crate::ink::HandProfile>,
    /// Pixels per drawing unit for PNG exports: 1, 2 or 3.
    pub export_scale: Option<f32>,
    /// With `--pdf-pages scenes`: a PDF with one page per scene, each as presentation shows it.
    pub pdf_pages: bool,
    /// With `--pdf-scale`: pixels per unit for each page of a PDF with pages per scene. With
    /// `--size` as well, each scene is fitted into that size instead.
    pub pdf_scale: Option<f32>,
    /// With `--replay`: animate connector flow particles. Default on; `--replay-flow off` turns
    /// them off for a video export.
    pub replay_flow: bool,
    /// With `--replay-narration`: synthesized narration timing and caption cues, written by the
    /// parent export beside the render's part file.
    pub narration: Option<NarrationTiming>,
}

impl Default for Headless {
    fn default() -> Self {
        Self {
            view: None,
            fit: None,
            paper: None,
            plain: false,
            grid_overlay: false,
            only: None,
            until: None,
            assets: None,
            export: None,
            replay_from: None,
            replay_scenes: false,
            replay_captions: false,
            replay_rest: crate::scene_plan::Rest::default(),
            replay_speed: None,
            replay_hold: None,
            replay_style: crate::scene_plan::Style::default(),
            size: None,
            dark: false,
            hand: None,
            export_scale: None,
            pdf_pages: false,
            pdf_scale: None,
            replay_flow: true,
            narration: None,
        }
    }
}

impl Headless {
    /// The scene plan these flags describe, with any narration timing read from
    /// `--replay-narration`. The app's window and the video child build their plan through here,
    /// so both compute the same timing.
    pub fn scene_plan(
        &self,
        document: &Document,
        pace: crate::replay::ReplayPace,
        hold: Option<f32>,
        mine: Option<&crate::ink::HandProfile>,
        canvas: [f32; 2],
        dark: bool,
    ) -> Option<crate::scene_plan::ScenePlan> {
        let empty = BTreeMap::new();
        let narration = self.narration.as_ref().map_or(&empty, |n| &n.scenes);
        crate::scene_plan::ScenePlan::new(
            document,
            pace,
            hold,
            mine,
            dark,
            canvas[0] / canvas[1],
            canvas[0],
            self.replay_rest,
            self.replay_style,
            narration,
        )
    }

    pub fn parse(args: &[String]) -> Result<Self, String> {
        let mut out = Self::default();
        let mut i = 0;
        while i < args.len() {
            let next = args.get(i + 1);
            let needed = || {
                next.ok_or_else(|| format!("{} needs a value", args[i]))
                    .cloned()
            };
            match args[i].as_str() {
                "--view" => {
                    let text = needed()?;
                    let n: Vec<f32> = text
                        .split(',')
                        .map(|n| n.trim().parse::<f32>())
                        .collect::<Result<_, _>>()
                        .map_err(|_| format!("--view is X,Y,W,H: {text}"))?;
                    let ok = n.len() == 4
                        && n.iter().all(|n| n.is_finite() && n.abs() <= 1e7)
                        && n[2] > 0.0
                        && n[3] > 0.0;
                    if !ok {
                        return Err(format!("--view is X,Y,W,H with a size above 0: {text}"));
                    }
                    out.view = Some([n[0], n[1], n[2], n[3]]);
                    i += 1;
                }
                "--fit" => {
                    let padding = match next.filter(|n| !n.starts_with("--")) {
                        Some(value) => {
                            i += 1;
                            value
                                .parse::<f32>()
                                .map_err(|_| "--fit padding must be a number")?
                        }
                        None => PADDING,
                    };
                    if !(0.0..=100_000.0).contains(&padding) {
                        return Err("--fit padding must be 0 or more".into());
                    }
                    out.fit = Some(padding);
                }
                "--paper" => {
                    let text = needed()?;
                    let colour = if text == "none" {
                        "transparent".to_owned()
                    } else {
                        text.clone()
                    };
                    if !valid_color(&colour) {
                        return Err(format!("--paper is none, auto or #rrggbb: {text}"));
                    }
                    out.paper = Some(colour);
                    i += 1;
                }
                "--plain" => out.plain = true,
                "--grid-overlay" => out.grid_overlay = true,
                "--until" => {
                    let text = needed()?;
                    let seconds = text
                        .parse::<f32>()
                        .map_err(|_| format!("--until is a number of seconds: {text}"))?;
                    if !seconds.is_finite() || seconds < 0.0 {
                        return Err("--until must be 0 or more".into());
                    }
                    out.until = Some(seconds);
                    i += 1;
                }
                "--only" => {
                    let ids: HashSet<String> = needed()?
                        .split(',')
                        .map(str::trim)
                        .filter(|id| !id.is_empty())
                        .map(str::to_owned)
                        .collect();
                    if ids.is_empty() {
                        return Err("--only needs at least one element ID".into());
                    }
                    out.only = Some(ids);
                    i += 1;
                }
                "--assets" => {
                    out.assets = Some(needed()?.into());
                    i += 1;
                }
                "--export" => {
                    let path = needed()?;
                    if path.trim().is_empty() {
                        return Err("--export needs a file name, such as out.svg".into());
                    }
                    out.export = Some(path.into());
                    i += 1;
                }
                "--size" => {
                    let text = needed()?;
                    let n: Vec<f32> = text
                        .split('x')
                        .map(|n| n.trim().parse::<f32>())
                        .collect::<Result<_, _>>()
                        .map_err(|_| format!("--size is WxH in pixels: {text}"))?;
                    let ok = n.len() == 2
                        && n.iter()
                            .all(|n| n.is_finite() && (1.0..=8192.0).contains(n));
                    if !ok {
                        return Err(format!(
                            "--size is WxH with each side from 1 to 8192: {text}"
                        ));
                    }
                    out.size = Some([n[0], n[1]]);
                    i += 1;
                }
                "--pdf-pages" => {
                    let text = needed()?;
                    match text.as_str() {
                        "scenes" => out.pdf_pages = true,
                        "one" => out.pdf_pages = false,
                        _ => return Err(format!("--pdf-pages is one or scenes: {text}")),
                    }
                    i += 1;
                }
                "--pdf-scale" => {
                    let text = needed()?;
                    let scale = text
                        .parse::<f32>()
                        .ok()
                        .filter(|s| s.is_finite() && (0.05..=8.0).contains(s));
                    let Some(scale) = scale else {
                        return Err(format!("--pdf-scale is from 0.05 to 8: {text}"));
                    };
                    out.pdf_scale = Some(scale);
                    i += 1;
                }
                "--export-scale" => {
                    let text = needed()?;
                    let scale = text
                        .parse::<f32>()
                        .ok()
                        .filter(|s| [1.0, 2.0, 3.0].contains(s));
                    let Some(scale) = scale else {
                        return Err(format!("--export-scale is 1, 2 or 3: {text}"));
                    };
                    out.export_scale = Some(scale);
                    i += 1;
                }
                "--theme" => {
                    out.dark = needed()? == "dark";
                    i += 1;
                }
                "--replay-flow" => {
                    let text = needed()?;
                    out.replay_flow = match text.as_str() {
                        "on" => true,
                        "off" => false,
                        _ => return Err(format!("--replay-flow is on or off: {text}")),
                    };
                    i += 1;
                }
                "--replay-narration" => {
                    let text = needed()?;
                    let body = std::fs::read_to_string(&text)
                        .map_err(|e| format!("--replay-narration cannot read {text}: {e}"))?;
                    let timing: NarrationTiming = serde_json::from_str(&body).map_err(|e| {
                        format!("--replay-narration is not narration timing JSON: {e}")
                    })?;
                    out.narration = Some(timing);
                    i += 1;
                }
                "--replay-from" => {
                    let text = needed()?;
                    let seconds = text
                        .parse::<f32>()
                        .map_err(|_| format!("--replay-from is a number of seconds: {text}"))?;
                    if !seconds.is_finite() || seconds < 0.0 {
                        return Err("--replay-from must be 0 or more".into());
                    }
                    out.replay_from = Some(seconds);
                    i += 1;
                }
                "--replay-camera" => {
                    let text = needed()?;
                    out.replay_scenes = match text.as_str() {
                        "scenes" => true,
                        "fixed" => false,
                        _ => return Err(format!("--replay-camera is fixed or scenes: {text}")),
                    };
                    i += 1;
                }
                "--replay-captions" => out.replay_captions = true,
                "--replay-rest" => {
                    let text = needed()?;
                    out.replay_rest = crate::export::spec::rest(&text).ok_or_else(|| {
                        format!("--replay-rest is overview, first or skip: {text}")
                    })?;
                    i += 1;
                }
                "--replay-speed" => {
                    let text = needed()?;
                    let speed = text
                        .parse::<f32>()
                        .ok()
                        .filter(|s| s.is_finite() && (0.25..=10.0).contains(s));
                    let Some(speed) = speed else {
                        return Err(format!("--replay-speed is 0.25 to 10: {text}"));
                    };
                    out.replay_speed = Some(speed);
                    i += 1;
                }
                "--replay-style" => {
                    let text = needed()?;
                    out.replay_style = match text.as_str() {
                        "draw" => crate::scene_plan::Style::Draw,
                        "slides" => crate::scene_plan::Style::Slides,
                        _ => return Err(format!("--replay-style is draw or slides: {text}")),
                    };
                    i += 1;
                }
                "--replay-hold" => {
                    let text = needed()?;
                    // The range depends on the style, which may come later on the line, so it is
                    // checked once every flag has been read.
                    let hold = text.parse::<f32>().ok().filter(|h| {
                        h.is_finite() && (0.0..=crate::scenes::MAX_SHOW_FOR).contains(h)
                    });
                    let Some(hold) = hold else {
                        return Err(format!("--replay-hold is 0 to 120 seconds: {text}"));
                    };
                    out.replay_hold = Some(hold);
                    i += 1;
                }
                "--hand-json" => {
                    let text = needed()?;
                    let hand = serde_json::from_str(&text)
                        .map_err(|e| format!("--hand-json is a hand profile as JSON: {e}"))?;
                    out.hand = Some(hand);
                    i += 1;
                }
                _ => {}
            }
            i += 1;
        }
        if let Some(hold) = out.replay_hold {
            match out.replay_style {
                crate::scene_plan::Style::Draw if hold > crate::scenes::MAX_HOLD => {
                    return Err(format!(
                        "--replay-hold is 0 to {} seconds with --replay-style draw: {hold}",
                        crate::scenes::MAX_HOLD
                    ));
                }
                crate::scene_plan::Style::Slides if hold < crate::scenes::MIN_SHOW_FOR => {
                    return Err(format!(
                        "--replay-hold is {} to {} seconds with --replay-style slides: {hold}",
                        crate::scenes::MIN_SHOW_FOR,
                        crate::scenes::MAX_SHOW_FOR
                    ));
                }
                _ => {}
            }
        }
        Ok(out)
    }

    pub fn transparent(&self) -> bool {
        self.paper.as_deref() == Some("transparent")
    }

    /// The viewport to draw `document` with in a picture of `size`.
    pub fn viewport(&self, document: &Document, size: [f32; 2]) -> Viewport {
        let keep =
            |e: &crate::scene::Element| self.only.as_ref().is_none_or(|only| only.contains(&e.id));
        let world = match (self.view, self.fit) {
            (Some([x, y, w, h]), _) => Some([x, y, x + w, y + h]),
            (None, Some(pad)) => geometry::content_bounds(document, keep)
                .map(|b| [b[0] - pad, b[1] - pad, b[2] + pad, b[3] + pad]),
            (None, None) => None,
        };
        let most = if self.view.is_some() { f32::MAX } else { 8.0 };
        match world {
            Some(world) => fitted(world, size, most),
            None => document.viewport.clone(),
        }
    }
}

/// The viewport showing `[left, top, right, bottom]` centred and as large as fits.
pub fn fitted(world: [f32; 4], size: [f32; 2], most: f32) -> Viewport {
    let (w, h) = (
        (world[2] - world[0]).max(1e-6),
        (world[3] - world[1]).max(1e-6),
    );
    let zoom = (size[0] / w).min(size[1] / h).clamp(1e-9, most);
    Viewport {
        pan_x: size[0] / 2.0 - (world[0] + w / 2.0) * zoom,
        pan_y: size[1] / 2.0 - (world[1] + h / 2.0) * zoom,
        zoom,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::Element;
    use crate::scene_plan::{Rest, ScenePlan};

    fn parse(text: &str) -> Result<Headless, String> {
        Headless::parse(&text.split(' ').map(str::to_owned).collect::<Vec<_>>())
    }

    #[test]
    fn flags_parse_and_bad_values_are_refused() {
        let h = parse(
            "--snap out.png --view -20,0,400,300.5 --plain --grid-overlay --only a,b --paper none",
        )
        .unwrap();
        assert_eq!(h.view, Some([-20.0, 0.0, 400.0, 300.5]));
        assert!(h.plain && h.grid_overlay && h.transparent());
        assert_eq!(h.only.unwrap().len(), 2);
        assert_eq!(parse("--fit --plain").unwrap().fit, Some(PADDING));
        assert_eq!(parse("--fit 8").unwrap().fit, Some(8.0));
        assert_eq!(parse("--size 10x10").unwrap().size, Some([10.0, 10.0]));
        assert_eq!(
            parse("--export out.svg").unwrap().export,
            Some("out.svg".into())
        );
        assert!(parse("--theme dark").unwrap().dark);
        assert_eq!(parse("--export-scale 2").unwrap().export_scale, Some(2.0));
        assert!(parse("--export-scale 4").is_err());
        for bad in ["--size 0x10", "--size 10", "--size 10x10x10"] {
            assert!(parse(bad).is_err(), "{bad}");
        }
        for bad in [
            "--view 1,2,3",
            "--view 0,0,0,5",
            "--view a,b,c,d",
            "--paper red",
            "--fit -3",
            "--fit nonsense",
            "--only ,",
            "--view",
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_replay_camera_flags_are_scenes_or_fixed_with_a_rest_and_captions() {
        let scenes =
            parse("--replay --replay-camera scenes --replay-rest first --replay-captions").unwrap();
        assert!(scenes.replay_scenes && scenes.replay_captions);
        assert_eq!(scenes.replay_rest, crate::scene_plan::Rest::First);
        let fixed = parse("--replay --replay-camera fixed").unwrap();
        assert!(!fixed.replay_scenes && !fixed.replay_captions);
        assert_eq!(fixed.replay_rest, crate::scene_plan::Rest::Overview);
        assert!(parse("--replay --replay-camera zoom").is_err());
        assert!(parse("--replay --replay-rest last").is_err());
    }

    #[test]
    fn replay_speed_and_hold_parse_with_their_ranges() {
        let parsed = parse("--replay --replay-speed 2.5 --replay-hold 10").unwrap();
        assert_eq!(parsed.replay_speed, Some(2.5));
        assert_eq!(parsed.replay_hold, Some(10.0));
        assert_eq!(parse("--replay").unwrap().replay_speed, None);
        assert_eq!(
            parse("--replay-speed 0.25").unwrap().replay_speed,
            Some(0.25)
        );
        assert_eq!(parse("--replay-speed 10").unwrap().replay_speed, Some(10.0));
        assert_eq!(parse("--replay-hold 0").unwrap().replay_hold, Some(0.0));
        assert_eq!(parse("--replay-hold 30").unwrap().replay_hold, Some(30.0));
        for bad in [
            "--replay-speed",
            "--replay-speed 0.2",
            "--replay-speed 11",
            "--replay-speed fast",
            "--replay-speed inf",
            "--replay-hold",
            "--replay-hold -1",
            "--replay-hold 31",
            "--replay-hold nan",
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn replay_flow_is_on_by_default_and_off_when_asked() {
        assert!(parse("--replay").unwrap().replay_flow);
        assert!(!parse("--replay --replay-flow off").unwrap().replay_flow);
        assert!(parse("--replay --replay-flow on").unwrap().replay_flow);
        for bad in ["--replay-flow", "--replay-flow maybe", "--replay-flow 0"] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn replay_from_is_a_segment_start_in_seconds() {
        assert_eq!(
            parse("--replay --replay-from 2.5").unwrap().replay_from,
            Some(2.5)
        );
        assert_eq!(parse("--replay").unwrap().replay_from, None);
        for bad in [
            "--replay-from",
            "--replay-from -1",
            "--replay-from soon",
            "--replay-from inf",
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn views_and_fits_are_centred() {
        let mut document = Document::default();
        assert_eq!(
            Headless::default().viewport(&document, [800.0, 600.0]),
            document.viewport
        );
        let h = parse("--view 100,100,200,100").unwrap();
        let v = h.viewport(&document, [800.0, 800.0]);
        assert_eq!((v.zoom, v.pan_x, v.pan_y), (4.0, -400.0, -200.0));
        let tiny = parse("--view 0,0,1,1")
            .unwrap()
            .viewport(&document, [800.0, 800.0]);
        assert_eq!(tiny.zoom, 800.0);
        let huge = parse("--view 0,0,10000000,10000000")
            .unwrap()
            .viewport(&document, [100.0, 100.0]);
        assert!((huge.zoom - 0.00001).abs() < 1e-8);
        let mut a = Element::new("rect", 0.0, 0.0);
        (a.x, a.y, a.w, a.h) = (1_000.0, 1_000.0, 300.0, 100.0);
        let mut b = a.clone();
        b.id = "b".into();
        b.x = -4_000.0;
        document.elements = vec![a.clone(), b];
        let h = Headless {
            fit: Some(10.0),
            only: Some([a.id].into()),
            ..Headless::default()
        };
        let v = h.viewport(&document, [640.0, 480.0]);
        let left = 1_000.0 * v.zoom + v.pan_x;
        let right = 1_300.0 * v.zoom + v.pan_x;
        assert!(left > 0.0 && right < 640.0 && (left + right - 640.0).abs() < 0.1);
        assert_eq!(
            Headless {
                fit: Some(5.0),
                ..Headless::default()
            }
            .viewport(&Document::default(), [1.0, 1.0]),
            Viewport::default()
        );
    }
    #[test]
    fn the_replay_style_is_draw_or_slides_and_the_hold_range_follows_it() {
        assert_eq!(
            parse("--replay").unwrap().replay_style,
            crate::scene_plan::Style::Draw
        );
        let slides = parse("--replay --replay-camera scenes --replay-style slides").unwrap();
        assert_eq!(slides.replay_style, crate::scene_plan::Style::Slides);
        assert_eq!(
            parse("--replay-style draw").unwrap().replay_style,
            crate::scene_plan::Style::Draw
        );
        assert!(parse("--replay-style dance").is_err());
        // In slides the hold is the time on screen: 0.5 to 120 seconds.
        let long = parse("--replay-style slides --replay-hold 60").unwrap();
        assert_eq!(long.replay_hold, Some(60.0));
        // The style may come after the hold on the line; the range is checked once it is known.
        assert_eq!(
            parse("--replay-hold 4 --replay-style slides")
                .unwrap()
                .replay_hold,
            Some(4.0)
        );
        assert!(parse("--replay-style slides --replay-hold 0.2").is_err());
        assert!(parse("--replay-style slides --replay-hold 121").is_err());
        // In draw the hold is the pause after the pen, at most 30 seconds.
        assert!(parse("--replay-hold 60").is_err());
        assert!(parse("--replay-hold 60 --replay-style draw").is_err());
        assert!(parse("--replay-hold 30 --replay-style draw").is_ok());
    }

    #[test]
    fn replay_narration_reads_the_parents_timing_file() {
        let dir = crate::test_folders::visible_root("headless-narration")
            .join(format!("flag-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("narration-timing.json");
        std::fs::write(
            &path,
            r#"{"scenes":{"s1":4.5},"cues":[{"start":0.4,"end":2.0,"text":"Hello there."}],"burned":true}"#,
        )
        .unwrap();
        let flag = format!("--replay-narration {}", path.display());
        let parsed = parse(&flag).unwrap();
        let timing = parsed.narration.as_ref().expect("narration timing");
        assert_eq!(timing.scenes.get("s1"), Some(&4.5));
        assert_eq!(timing.cues.len(), 1);
        assert_eq!(timing.cues[0].text, "Hello there.");
        assert!(timing.burned);
        assert!(parse("--replay").unwrap().narration.is_none());
        assert!(parse("--replay-narration").is_err());
        let missing = format!("--replay-narration {}", dir.join("missing.json").display());
        assert!(parse(&missing).is_err());
        let bad = dir.join("bad.json");
        std::fs::write(&bad, "not json").unwrap();
        assert!(parse(&format!("--replay-narration {}", bad.display())).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn narrated_document() -> Document {
        let mut document = Document::default();
        for (index, id) in ["s1", "s2"].into_iter().enumerate() {
            let mut scene = Element::new("scene", index as f32 * 1000.0, 0.0);
            scene.id = id.into();
            (scene.w, scene.h) = (400.0, 300.0);
            scene.scene = Some(crate::scene::SceneSettings {
                order: index as u32 + 1,
                narration: Some(format!("Words for {id}.")),
                ..Default::default()
            });
            let mut boxed = Element::new("rect", index as f32 * 1000.0 + 60.0, 60.0);
            boxed.id = format!("b{index}");
            (boxed.w, boxed.h) = (100.0, 80.0);
            document.elements.push(scene);
            document.elements.push(boxed);
        }
        document.meta.narration = Some(crate::scene::NarrationSettings {
            lead_in: 0.4,
            ..Default::default()
        });
        document
    }

    #[test]
    fn the_child_plan_matches_the_parent_plan_with_narration() {
        let dir = crate::test_folders::visible_root("headless-narration")
            .join(format!("plan-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        let document = narrated_document();
        let map: BTreeMap<String, f32> = [("s1".to_owned(), 3.0), ("s2".to_owned(), 2.5)]
            .into_iter()
            .collect();
        let path = dir.join("narration-timing.json");
        let timing = NarrationTiming {
            scenes: map.clone(),
            cues: Vec::new(),
            burned: false,
        };
        std::fs::write(&path, serde_json::to_vec(&timing).unwrap()).unwrap();
        let canvas = [1280.0, 800.0];
        for (flags, style) in [
            (
                "--replay --replay-camera scenes --replay-rest overview --replay-style draw",
                crate::scene_plan::Style::Draw,
            ),
            (
                "--replay --replay-camera scenes --replay-rest overview --replay-style slides",
                crate::scene_plan::Style::Slides,
            ),
        ] {
            let parsed = parse(&format!("{flags} --replay-narration {}", path.display())).unwrap();
            // The parent computes the plan from its flags and the timing map directly, as the
            // export worker does; the child parses the CLI flags and reads the timing file.
            let parent = ScenePlan::new(
                &document,
                crate::replay::ReplayPace::Speed(1.0),
                None,
                None,
                false,
                canvas[0] / canvas[1],
                canvas[0],
                Rest::Overview,
                style,
                &map,
            )
            .expect("parent plan");
            let child = parsed
                .scene_plan(
                    &document,
                    crate::replay::ReplayPace::Speed(1.0),
                    None,
                    None,
                    canvas,
                    false,
                )
                .expect("child plan");
            assert!(
                (child.duration() - parent.duration()).abs() < 1e-4,
                "{flags}: child {} vs parent {}",
                child.duration(),
                parent.duration()
            );
            assert_eq!(child.scene_starts(), parent.scene_starts(), "{flags}");
            assert_eq!(
                child.narration_starts(),
                parent.narration_starts(),
                "{flags}"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod hand_flag_tests {
    use super::*;

    fn args(text: &str) -> Vec<String> {
        text.split(' ').map(str::to_owned).collect()
    }

    #[test]
    fn hand_json_is_the_person_hand_or_an_error() {
        let parsed = Headless::parse(&args("--hand-json {\"wobble\":2.5}")).expect("parses");
        assert_eq!(parsed.hand.map(|h| h.wobble), Some(2.5));
        assert_eq!(
            Headless::parse(&args("--plain")).expect("parses").hand,
            None
        );
        assert!(Headless::parse(&args("--hand-json {nope")).is_err());
        assert!(Headless::parse(&args("--hand-json")).is_err());
    }
}
