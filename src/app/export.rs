//! The Export dialog's state and the one worker every window export goes through.
//!
//! The dialog offers the same choices the headless `export` tool does (formats, crop, theme,
//! replay length, output size and the app window). The worker builds the same [ExportRequest] and
//! calls the same renderer, so a visible option is never silently ignored and redactions are
//! applied by the one shared rendering path.
use super::{AppState, Modal};
use crate::ai::{self, Event, VoiceEngine, VoiceSettings};
use crate::canvas_api::{ExportFormat, ExportRequest, plan, render};
use crate::export::pages;
use crate::export::spec::{self, Camera, Crop, ExportScope, Motion, Orientation, Pages, Theme};
use crate::replay::ReplayPace;
use crate::scene::Document;
use crate::scene_plan::{Rest, ScenePlan, Style};
use rune::{FileDialogOptions, TextEdit, Tx};
use std::path::{Path, PathBuf};

/// The reserved session id of export progress Events, which the status line shows.
pub(super) const EXPORT_PROGRESS_SESSION: &str = "crtalo-export";

/// Whether an export uses the drawing's own proportions or an exact output size.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ExportSizeMode {
    #[default]
    Auto,
    Fixed,
}

/// Whether a video is paced by a drawing speed or by a total length.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ExportPaceMode {
    /// A drawing speed multiplier; the length follows the drawing.
    #[default]
    Speed,
    /// A total length in seconds.
    Length,
    /// Slides only: each scene stays on screen for its own slide time, so the length follows the
    /// slides. Speed does not apply to a drawing that nothing is drawn in.
    Natural,
}

/// The video options the dialog's pace, style and time fields choose, as the renderer receives
/// them. A Slides video never has a speed: its length is the slides' or the length asked for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VideoTiming {
    pub motion: Motion,
    /// The drawing speed, for a Draw video paced by speed.
    pub speed: Option<f32>,
    /// The length in seconds: asked for when `seconds_explicit`, else only used by a fixed camera.
    pub seconds: f64,
    pub seconds_explicit: bool,
    /// The hold (Draw) or slide time (Slides) that replaces every scene's own.
    pub scene_hold: Option<f32>,
}

/// Everything the Export dialog remembers between openings.
#[derive(Clone)]
pub struct ExportState {
    pub format: ExportFormat,
    pub crop: Crop,
    /// Which elements the export includes: everything, scenes, one scene, or what lies outside.
    pub scope: ExportScope,
    pub theme: Theme,
    pub size: ExportSizeMode,
    pub width: TextEdit,
    pub height: TextEdit,
    pub seconds: TextEdit,
    /// Whether the video's time is set by a speed or by a length.
    pub pace: ExportPaceMode,
    /// The drawing speed multiplier, when pace is Speed.
    pub speed: TextEdit,
    /// A hold that replaces every scene's own, in seconds. Blank keeps per-scene defaults.
    pub scene_hold: TextEdit,
    pub show_tip: bool,
    pub chrome: bool,
    /// Whether a replay of a drawing with scenes moves the camera between them.
    pub camera: Camera,
    /// Whether the pen draws each scene, or the finished drawing is shown on slides. Only applies
    /// to a video that follows scenes.
    pub style: Style,
    /// Whether each scene is named while it is on screen.
    pub captions: bool,
    /// A PDF's pages: the whole drawing, or one page per scene.
    pub pages: Pages,
    /// The drawing shown by the replay bar, rather than the current editable document.
    pub from_replay: bool,
    /// Whether scene narration is spoken in this video. On by default when the drawing has
    /// narration and a voice engine is configured, off otherwise.
    pub narration: bool,
    /// Burn the active narration cue into the picture.
    pub narration_burned: bool,
    /// Add a mov_text subtitle track to the MP4.
    pub narration_track: bool,
    /// Write `.srt` and `.vtt` files beside the MP4.
    pub narration_files: bool,
    /// Why the last attempt did not start; shown in the dialog.
    pub error: Option<String>,
}

impl Default for ExportState {
    fn default() -> Self {
        Self::new(ExportFormat::Png, Theme::Light)
    }
}

impl ExportState {
    pub fn new(format: ExportFormat, theme: Theme) -> Self {
        Self {
            format,
            crop: Crop::Drawing,
            scope: ExportScope::Everything,
            theme,
            size: if format.is_video() {
                ExportSizeMode::Fixed
            } else {
                ExportSizeMode::Auto
            },
            width: TextEdit::new("1280"),
            height: TextEdit::new("800"),
            seconds: TextEdit::new(spec::DEFAULT_SECONDS.to_string()),
            pace: ExportPaceMode::Length,
            speed: TextEdit::new("1"),
            scene_hold: TextEdit::new(""),
            show_tip: true,
            chrome: false,
            camera: Camera::Scenes,
            style: Style::Draw,
            captions: false,
            pages: Pages::One,
            from_replay: false,
            narration: false,
            narration_burned: true,
            narration_track: false,
            narration_files: false,
            error: None,
        }
    }
}

fn parse_seconds(edit: &TextEdit) -> Option<f64> {
    let value = edit.text.trim().parse::<f64>().ok()?;
    value.is_finite().then_some(value)
}

fn parse_speed(edit: &TextEdit) -> Option<f32> {
    let value = edit.text.trim().parse::<f32>().ok()?;
    (value.is_finite() && (0.25..=10.0).contains(&value)).then_some(value)
}

/// A blank hold keeps each scene's own. Otherwise it is seconds after drawing (0 to 30) in Draw,
/// or seconds on screen (0.5 to 120) in Slides.
fn parse_hold(edit: &TextEdit, style: Style) -> Option<f32> {
    let text = edit.text.trim();
    if text.is_empty() {
        return None;
    }
    let value = text.parse::<f32>().ok()?;
    let (low, high) = match style {
        Style::Draw => (0.0, crate::scenes::MAX_HOLD),
        Style::Slides => (crate::scenes::MIN_SHOW_FOR, crate::scenes::MAX_SHOW_FOR),
    };
    (value.is_finite() && (low..=high).contains(&value)).then_some(value)
}

fn parse_side(edit: &TextEdit) -> Option<u32> {
    let value = edit.text.trim().parse::<u32>().ok()?;
    Some(value)
}

fn seconds_text(seconds: f64, longest: f64) -> String {
    let seconds = seconds.clamp(spec::MIN_SECONDS, longest);
    if (seconds - seconds.round()).abs() < 0.05 {
        format!("{:.0}", seconds)
    } else {
        format!("{seconds:.1}")
    }
}

fn document_has_narration(document: &Document) -> bool {
    crate::scenes::scenes(document)
        .iter()
        .any(|scene| scene.narration.is_some())
}

/// One narration action for the export worker: subtitle outputs and whether it is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct NarrationJob {
    burned: bool,
    track: bool,
    files: bool,
}

fn clock_text(seconds: f32) -> String {
    let total = seconds.max(0.0).round() as u32;
    format!("{}:{:02}", total / 60, total % 60)
}

impl AppState {
    /// Whether the drawing this export draws has any scene narration.
    pub fn export_has_narration(&self) -> bool {
        document_has_narration(self.export_document())
    }

    /// Whether the dialog offers narration: a video of a drawing with narrated scenes.
    pub fn export_offers_narration(&self) -> bool {
        self.export.format.is_video() && self.export_has_narration()
    }

    pub fn toggle_export_narration(&mut self) {
        self.export.narration = !self.export.narration;
        self.export.error = None;
    }

    pub fn toggle_export_narration_burned(&mut self) {
        self.export.narration_burned = !self.export.narration_burned;
        self.export.error = None;
    }

    pub fn toggle_export_narration_track(&mut self) {
        self.export.narration_track = !self.export.narration_track;
        self.export.error = None;
    }

    pub fn toggle_export_narration_files(&mut self) {
        self.export.narration_files = !self.export.narration_files;
        self.export.error = None;
    }

    /// Spoken seconds for each narrated scene: exact when its clip is cached, otherwise the
    /// 15 chars/s estimate. Returns `(scene count, total seconds, every clip cached)`.
    pub fn export_narration_stats(&self) -> Option<(usize, f32, bool)> {
        let document = self.export_document();
        let scenes = crate::scenes::scenes(document);
        let narrated: Vec<_> = scenes
            .into_iter()
            .filter(|scene| scene.narration.is_some())
            .collect();
        if narrated.is_empty() {
            return None;
        }
        let settings = &self.settings.voice;
        let engine = if settings.engine == VoiceEngine::None {
            None
        } else {
            crate::voice::engine(settings).ok()
        };
        let meta = document.meta.narration.clone().unwrap_or_default();
        let mut seconds = 0.0f32;
        let mut cached = true;
        for scene in &narrated {
            let text = scene.narration.clone().unwrap_or_default();
            let request = crate::voice::SpeechRequest {
                text: text.clone(),
                voice: meta.voice.clone(),
                rate: meta.rate,
            };
            match engine
                .as_ref()
                .and_then(|engine| crate::voice::cached_clip(&**engine, &request))
            {
                Some(clip) => seconds += clip.seconds,
                None => {
                    cached = false;
                    seconds += crate::voice::estimate_seconds(&text);
                }
            }
        }
        Some((narrated.len(), seconds, cached))
    }

    /// The dialog's narration status line: "Narration: 5 scenes · about 1:12" while clips are
    /// estimated, or "Narration: 5 scenes · 1:12" once they are cached.
    pub fn export_narration_summary(&self) -> Option<String> {
        let (count, seconds, cached) = self.export_narration_stats()?;
        let scenes = if count == 1 { "scene" } else { "scenes" };
        let about = if cached { "" } else { "about " };
        Some(format!(
            "Narration: {count} {scenes} · {about}{}",
            clock_text(seconds)
        ))
    }

    /// With a non-loopback speech server, the warning the dialog shows: narration text is sent
    /// to that host (after the person allows it in Settings > Voice).
    pub fn export_narration_warning(&self) -> Option<String> {
        let settings = &self.settings.voice;
        if settings.engine != VoiceEngine::Http {
            return None;
        }
        let (host, loopback) = crate::app::voice_ui::base_url_host(&settings.http.base_url)?;
        (!loopback).then(|| format!("Narration text is sent to {host}"))
    }

    /// Opens the Export dialog for the current drawing.
    pub fn open_export(&mut self, format: ExportFormat) {
        if self.gesture.is_some() || self.working_jobs() > 0 {
            return;
        }
        let from_replay = self.modal == Modal::Replay && self.replay_bar.is_some();
        if self.modal != Modal::None && !from_replay {
            return;
        }
        if !from_replay {
            self.settle_text();
        }
        let theme = Theme::from_dark(self.dark.get());
        let mut state = ExportState::new(format, theme);
        state.from_replay = from_replay;
        if let Some(bar) = self.replay_bar.as_ref().filter(|_| from_replay) {
            let longest = if bar.scene_plan.is_some() {
                spec::MAX_SCENE_SECONDS
            } else {
                spec::MAX_SECONDS
            };
            state.style = bar.style;
            state.show_tip = bar.show_tip;
            state.pace = match bar.style {
                Style::Draw => ExportPaceMode::Speed,
                Style::Slides => ExportPaceMode::Natural,
            };
            state.speed = TextEdit::new(format!("{}", bar.speed.multiplier()));
            state.seconds = TextEdit::new(seconds_text(bar.duration as f64, longest));
            if let Some(hold) = bar.scene_hold {
                state.scene_hold = TextEdit::new(format!("{hold:.1}"));
            }
            state.size = ExportSizeMode::Fixed;
            state.width = TextEdit::new("1280");
            state.height = TextEdit::new("800");
        }
        let engine_configured = self.settings.voice.engine != VoiceEngine::None;
        let has_narration = if from_replay {
            self.replay_bar
                .as_ref()
                .is_some_and(|bar| document_has_narration(&bar.document))
        } else {
            document_has_narration(&self.store.document)
        };
        state.narration = has_narration && engine_configured;
        self.export = state;
        self.modal = Modal::Export;
    }

    /// Opens the Export dialog from the replay bar, with the replay's own length and document.
    pub fn open_replay_export(&mut self) {
        if self.modal == Modal::Replay {
            self.open_export(ExportFormat::Mp4);
        }
    }

    pub fn close_export(&mut self) {
        if self.modal != Modal::Export {
            return;
        }
        self.export.error = None;
        self.modal = if self.export.from_replay && self.replay_bar.is_some() {
            Modal::Replay
        } else {
            Modal::None
        };
    }

    /// Chooses one page or a page per scene. A page per scene draws the whole drawing, one scene at a
    /// time, so the scope and crop go back to the whole drawing.
    pub fn set_export_pages(&mut self, pages: Pages) {
        self.export.pages = pages;
        if pages.is_scenes() {
            self.export.scope = ExportScope::Everything;
            self.export.crop = Crop::Drawing;
        }
        self.export.error = None;
    }

    /// Whether the dialog offers one page per scene: a PDF of a drawing with scenes or frames.
    pub fn export_offers_pages(&self) -> bool {
        self.export.format == ExportFormat::Pdf
            && !self.export.from_replay
            && self.export_has_scenes()
    }

    pub fn set_export_format(&mut self, format: ExportFormat) {
        self.export.format = format;
        if !format.supports_chrome() {
            self.export.chrome = false;
        }
        self.export.error = None;
    }

    pub fn set_export_crop(&mut self, crop: Crop) {
        self.export.crop = crop;
        // A selection is the whole subject of its own export; a content scope would only narrow it.
        if crop == Crop::Selection {
            self.export.scope = ExportScope::Everything;
        }
        self.export.error = None;
    }

    /// Changes which elements the export includes. Scenes must exist for the scene scopes; a
    /// selection crop drops back to the drawing when something narrower is chosen.
    pub fn set_export_scope(&mut self, scope: ExportScope) {
        if scope.needs_scenes() && self.export_scene_choices().is_empty() {
            return;
        }
        if scope != ExportScope::Everything && self.export.crop == Crop::Selection {
            self.export.crop = Crop::Drawing;
        }
        self.export.scope = scope;
        self.export.error = None;
    }

    /// The document an export would draw: the replay's own copy while the replay is open, else the
    /// drawing being edited.
    pub fn export_document(&self) -> &Document {
        if self.export.from_replay
            && let Some(bar) = self.replay_bar.as_ref()
        {
            return &bar.document;
        }
        &self.store.document
    }

    /// The scenes a content scope can choose from, in replay order, with the elements each holds:
    /// id, number, label and member count. Frames stand in when the drawing has no scene elements.
    pub fn export_scene_choices(&self) -> Vec<(String, u32, String, usize)> {
        let document = self.export_document();
        let scenes = crate::scenes::scenes(document);
        if scenes.is_empty() {
            return Vec::new();
        }
        let assigned = crate::scenes::assign(document, &scenes);
        let mut members = vec![0usize; scenes.len()];
        for (e, at) in document.elements.iter().zip(&assigned) {
            if e.kind != "scene"
                && let Some(index) = at
            {
                members[*index] += 1;
            }
        }
        scenes
            .into_iter()
            .enumerate()
            .map(|(i, scene)| {
                (
                    scene.id,
                    scene.order,
                    scene.label.unwrap_or_default(),
                    members[i],
                )
            })
            .collect()
    }

    pub fn set_export_theme(&mut self, theme: Theme) {
        self.export.theme = theme;
        self.export.error = None;
    }

    /// Uses the drawing's own proportions.
    pub fn use_auto_export_size(&mut self) {
        self.export.size = ExportSizeMode::Auto;
        self.export.error = None;
    }

    /// Uses the exact size fields, turned to `orientation`; fills sensible sides when they are
    /// missing or invalid.
    pub fn use_export_orientation(&mut self, orientation: Orientation) {
        let width = parse_side(&self.export.width).unwrap_or(1280);
        let height = parse_side(&self.export.height).unwrap_or(800);
        let [width, height] = orientation.normalize([width, height]);
        self.export.width = TextEdit::new(width.to_string());
        self.export.height = TextEdit::new(height.to_string());
        self.export.size = ExportSizeMode::Fixed;
        self.export.error = None;
    }

    /// Whether the drawing this export draws has scenes or frames for the camera to follow. A
    /// replay of one slide has none, so its camera is fixed.
    pub fn export_has_scenes(&self) -> bool {
        if self.export.from_replay {
            return self
                .replay_bar
                .as_ref()
                .is_some_and(|bar| bar.scene_plan.is_some());
        }
        !crate::scenes::scenes(&self.store.document).is_empty()
    }

    /// Whether the dialog offers the camera and caption choices: an MP4 or GIF that draws whole
    /// scenes. One scene or the world outside them has no scene camera to follow.
    pub fn export_offers_scenes(&self) -> bool {
        self.export.format.is_video()
            && self.export_has_scenes()
            && matches!(
                self.export.scope,
                ExportScope::Everything | ExportScope::Scenes
            )
    }

    /// The style the video will use. Draw unless the camera follows scenes: a Slides video needs
    /// the camera on the scenes, so the choice is kept but not used otherwise.
    pub fn export_style(&self) -> Style {
        if self.export_offers_scenes() && self.export.camera == Camera::Scenes {
            self.export.style
        } else {
            Style::Draw
        }
    }

    /// The pace the video will use, for the style it has: Speed becomes Natural in Slides, and
    /// Natural becomes Speed in Draw, since the two differ only by the style.
    pub fn export_pace(&self) -> ExportPaceMode {
        match (self.export_style(), self.export.pace) {
            (Style::Slides, ExportPaceMode::Speed) => ExportPaceMode::Natural,
            (Style::Draw, ExportPaceMode::Natural) => ExportPaceMode::Speed,
            (_, pace) => pace,
        }
    }

    /// The video options the dialog's fields choose: the style, speed or length, and the hold or
    /// slide time. Both the export and the duration preview read these, so they agree.
    pub fn video_timing(&self) -> Result<VideoTiming, String> {
        let format = self.export.format;
        let pace = self.export_pace();
        let video = format.is_video();
        let speed = if video && pace == ExportPaceMode::Speed {
            let Some(speed) = parse_speed(&self.export.speed) else {
                return Err("Drawing speed must be 0.25 to 10.".into());
            };
            Some(speed)
        } else {
            None
        };
        let seconds_explicit = video && pace == ExportPaceMode::Length;
        let seconds = if seconds_explicit {
            parse_seconds(&self.export.seconds)
                .ok_or_else(|| "Replay length must be a number of seconds.".to_string())?
        } else {
            spec::DEFAULT_SECONDS
        };
        let scenes = video && self.export_offers_scenes() && self.export.camera == Camera::Scenes;
        let style = if scenes {
            self.export_style()
        } else {
            Style::Draw
        };
        let scene_hold = if scenes && !self.export.scene_hold.text.trim().is_empty() {
            let Some(hold) = parse_hold(&self.export.scene_hold, style) else {
                return Err(match style {
                    Style::Draw => "Scene hold must be 0 to 30 seconds.".into(),
                    Style::Slides => "Slide time must be 0.5 to 120 seconds.".into(),
                });
            };
            Some(hold)
        } else {
            None
        };
        Ok(VideoTiming {
            motion: Motion {
                scenes,
                captions: scenes && self.export.captions,
                rest: Rest::Overview,
                scene_hold,
                style,
            },
            speed,
            seconds,
            seconds_explicit,
            scene_hold,
        })
    }

    /// The exact length the video would have, for the dialog's preview: a Draw video's speed or a
    /// Slides video's own slide times. None when the length is typed in, or a field is not valid.
    pub fn export_preview_seconds(&self) -> Option<f64> {
        if !self.export.format.is_video() {
            return None;
        }
        let timing = self.video_timing().ok()?;
        if timing.seconds_explicit {
            return None;
        }
        let speed = timing.speed.unwrap_or(1.0);
        let document = if self.export.from_replay {
            &self.replay_bar.as_ref()?.document
        } else {
            &self.store.document
        };
        let crop = if self.export.chrome {
            Crop::Drawing
        } else {
            self.export.crop
        };
        let size = match self.export.size {
            ExportSizeMode::Auto => None,
            ExportSizeMode::Fixed => {
                let width = parse_side(&self.export.width)?;
                let height = parse_side(&self.export.height)?;
                Some([width, height])
            }
        };
        let selection = if crop == Crop::Selection {
            self.selected.clone()
        } else {
            Vec::new()
        };
        let scope = if self.export.chrome {
            ExportScope::Everything
        } else {
            self.export.scope.clone()
        };
        let frame = Shot {
            document,
            scope: &scope,
            crop,
            selection: &selection,
            size,
            format: self.export.format,
            chrome: self.export.chrome,
            show_tip: self.export.show_tip,
            mine: self.mine_hand.as_ref(),
        }
        .frame();
        Some(crate::canvas_api::speed_duration(
            document,
            timing.motion,
            speed,
            frame,
            self.export.theme.is_dark(),
            self.mine_hand.as_ref(),
        ))
    }

    /// Chooses Draw or Slides. Slides shows the finished drawing and holds on each scene.
    pub fn set_export_style(&mut self, style: Style) {
        self.export.style = style;
        self.export.error = None;
    }

    /// The longest replay the dialog accepts: longer when the camera moves between scenes.
    pub fn export_longest(&self) -> f64 {
        if self.export_offers_scenes() && self.export.camera == Camera::Scenes {
            spec::MAX_SCENE_SECONDS
        } else {
            spec::MAX_SECONDS
        }
    }

    pub fn set_export_camera(&mut self, camera: Camera) {
        self.export.camera = camera;
        self.export.error = None;
    }

    /// Switches the video between a drawing speed and a total length.
    pub fn set_export_pace(&mut self, pace: ExportPaceMode) {
        self.export.pace = pace;
        self.export.error = None;
    }

    /// Sets the speed field from a preset chip.
    pub fn set_export_speed(&mut self, speed: f32) {
        self.export.speed = TextEdit::new(format!("{speed}"));
        self.export.pace = ExportPaceMode::Speed;
        self.export.error = None;
    }

    pub fn toggle_export_captions(&mut self) {
        self.export.captions = !self.export.captions;
        self.export.error = None;
    }

    pub fn toggle_export_tip(&mut self) {
        self.export.show_tip = !self.export.show_tip;
    }

    /// The app window is a rendered picture of the window around the drawing, not a screen
    /// recording: it shows the drawing, toolbar and panels, with no pointer activity of its own.
    pub fn toggle_export_chrome(&mut self) {
        if self.export.format.supports_chrome() {
            self.export.chrome = !self.export.chrome;
        }
        self.export.error = None;
    }

    /// Checks the dialog, asks where to save, then renders in the background.
    pub fn start_export(&mut self, tx: &mut Tx) {
        if self.modal != Modal::Export {
            return;
        }
        self.export.error = None;
        let format = self.export.format;
        let crop = if self.export.chrome {
            // The app window always shows the whole drawing in its own 1280×800 frame.
            Crop::Drawing
        } else {
            self.export.crop
        };
        // The app window draws the whole drawing, so content scopes apply to the canvas alone.
        let scope = if self.export.chrome {
            ExportScope::Everything
        } else {
            self.export.scope.clone()
        };
        let size = if self.export.chrome {
            None
        } else {
            match self.export.size {
                ExportSizeMode::Auto => None,
                ExportSizeMode::Fixed => {
                    let (Some(width), Some(height)) = (
                        parse_side(&self.export.width),
                        parse_side(&self.export.height),
                    ) else {
                        self.export.error =
                            Some("Output width and height must be whole pixels.".into());
                        return;
                    };
                    Some([width, height])
                }
            }
        };
        let timing = match self.video_timing() {
            Ok(timing) => timing,
            Err(message) => {
                self.export.error = Some(message);
                return;
            }
        };
        // The camera and captions apply only where the dialog offers them.
        let camera = if self.export_offers_scenes() {
            self.export.camera
        } else {
            Camera::Fixed
        };
        let motion = timing.motion;
        let pages = if self.export_offers_pages() {
            self.export.pages
        } else {
            Pages::One
        };
        let checks = spec::Checks {
            format,
            size,
            scale: None,
            seconds: timing.seconds,
            chrome: self.export.chrome,
            camera,
            has_scenes: self.export_has_scenes(),
            captions: motion.captions,
            speed: timing.speed,
            scene_hold: timing.scene_hold,
            seconds_explicit: timing.seconds_explicit,
            style: motion.style,
            pages,
            whole: scope == ExportScope::Everything && crop == Crop::Drawing,
        };
        if let Err(problem) = spec::validate(&checks) {
            self.export.error = Some(problem.message);
            return;
        }
        if crop == Crop::Selection && self.selected.is_empty() {
            self.export.error = Some("Select something to export, or choose Drawing.".into());
            return;
        }
        let (document, from_replay) = if self.export.from_replay {
            let Some(bar) = self.replay_bar.as_ref() else {
                self.export.error = Some("The replay is no longer open.".into());
                return;
            };
            (bar.document.clone(), true)
        } else {
            (self.store.document.clone(), false)
        };
        let narration_active =
            format.is_video() && self.export.narration && document_has_narration(&document);
        if narration_active {
            if let Err(error) = crate::voice::engine(&self.settings.voice) {
                self.export.error = Some(error.to_string());
                return;
            }
            if let Some(error) = crate::app::voice_ui::consent_error(&self.settings.voice) {
                self.export.error = Some(error);
                return;
            }
            if !motion.scenes {
                self.export.error =
                    Some("Narration needs the camera on the scenes. Choose camera Scenes.".into());
                return;
            }
        }
        let selection = if crop == Crop::Selection {
            self.selected.clone()
        } else {
            Vec::new()
        };
        if crop == Crop::Selection
            && crate::canvas_api::look::ink_selection(&document, |e| selection.contains(&e.id))
                .is_none()
        {
            self.export.error = Some("The selection is not part of this drawing.".into());
            return;
        }
        if let ExportScope::Scene(id) = &scope
            && !crate::scenes::scenes(&document)
                .iter()
                .any(|scene| &scene.id == id)
        {
            self.export.error =
                Some("That scene is no longer in the drawing. Choose another.".into());
            return;
        }
        // A content scope becomes the ids the renderer draws. An empty list would mean "no
        // filter" to the renderer, so an empty scope is a clear error rather than a whole export.
        let mut only = match plan::scope_ids(&document, &scope) {
            None => Vec::new(),
            Some(ids) => {
                if ids.is_empty() {
                    self.export.error = Some(match &scope {
                        ExportScope::Scenes => "The scenes hold no elements to export.".into(),
                        ExportScope::Scene(id) => {
                            let named = self
                                .export_scene_choices()
                                .into_iter()
                                .find(|(scene, ..)| scene == id)
                                .map(|(_, order, label, _)| {
                                    if label.trim().is_empty() {
                                        format!("Scene {order}")
                                    } else {
                                        format!("Scene {order} ({label})")
                                    }
                                })
                                .unwrap_or_else(|| "That scene".into());
                            format!("{named} holds no elements to export.")
                        }
                        ExportScope::Outside => {
                            "Every element is inside a scene; there is nothing outside them.".into()
                        }
                        ExportScope::Everything => "There is nothing to export.".into(),
                    });
                    return;
                }
                ids
            }
        };
        // A scene camera still needs its (invisible) scene elements inside the filtered shot.
        if !only.is_empty() && motion.scenes {
            only.extend(
                crate::scenes::scenes(&document)
                    .into_iter()
                    .map(|scene| scene.id),
            );
        }
        // Elements no page draws are named when the export finishes, so the person sees them.
        let unplaced = if pages.is_scenes() {
            pages::unplaced(&document)
        } else {
            0
        };
        let folder = self.assets.folder().to_path_buf();
        let mine = self.mine_hand;
        let dark = self.export.theme.is_dark();
        let show_tip = self.export.show_tip;
        let chrome = self.export.chrome;
        let job = ExportJob {
            document,
            folder,
            mine,
            format,
            crop,
            scope,
            only,
            selection,
            size,
            dark,
            seconds: timing.seconds,
            seconds_explicit: timing.seconds_explicit,
            speed: timing.speed,
            show_tip,
            chrome,
            motion,
            pages,
            voice: (*self.settings.voice).clone(),
            narration: narration_active.then_some(NarrationJob {
                burned: self.export.narration_burned,
                track: self.export.narration_track,
                files: self.export.narration_files,
            }),
        };
        // A Slides length must leave room for every slide's glide and its least time on screen.
        if job.seconds_explicit
            && let Some(plan) = job.slides_plan()
            && let Err(why) = plan.check_seconds(job.seconds as f32)
        {
            self.export.error = Some(why);
            return;
        }
        // Exports go beside the drawing in an Exports folder, made when the export starts.
        let directory = super::files::exports_folder(self.file.as_deref())
            .filter(|dir| std::fs::create_dir_all(dir).is_ok());
        let title = if from_replay {
            "Export replay"
        } else {
            format.title()
        };
        let file_name = if from_replay {
            format!("drawing-replay.{}", format.extension())
        } else {
            format!("drawing.{}", format.extension())
        };
        tx.save_file(
            FileDialogOptions {
                title: title.into(),
                directory,
                file_name: Some(file_name),
                ..Default::default()
            }
            .filter(format.filter(), &[format.extension()]),
            move |s: &mut AppState, result, _| match result {
                Ok(Some(mut path)) => {
                    if path.extension().is_none() {
                        path.set_extension(format.extension());
                    }
                    if path.exists() {
                        s.export.error = Some(format!(
                            "Choose a new {} file to avoid overwriting an existing file.",
                            format.extension().to_uppercase()
                        ));
                        return;
                    }
                    let mut notes: Vec<String> = pages::unplaced_note(unplaced).into_iter().collect();
                    if format == ExportFormat::Gif && job.narration.is_some() {
                        notes.push(
                            "GIF has no sound; narration is shown as captions only if captions are burned."
                                .into(),
                        );
                    }
                    let note = (!notes.is_empty()).then(|| notes.join(" "));
                    let tx = s.tx.clone();
                    let waker = s.waker.clone();
                    s.close_export();
                    s.status = format!("Exporting {}…", format.extension().to_uppercase());
                    std::thread::spawn(move || {
                        let result = {
                            let mut progress = |scene: usize, total: usize| {
                                let _ = tx.send(Event::Progress {
                                    session_id: EXPORT_PROGRESS_SESSION.into(),
                                    message: format!("Speaking scene {scene} of {total}…"),
                                });
                                ai::wake(&waker);
                            };
                            export_worker(job, path, &mut progress)
                        };
                        let _ = tx.send(Event::Exported(result, note));
                        ai::wake(&waker);
                    });
                }
                Ok(None) => {}
                Err(e) => s.export.error = Some(e.to_string()),
            },
        );
    }
}

/// One export, moved to the worker thread.
struct ExportJob {
    document: Document,
    folder: PathBuf,
    mine: Option<crate::ink::HandProfile>,
    format: ExportFormat,
    crop: Crop,
    scope: ExportScope,
    /// The ids the scope draws; empty when the scope is everything.
    only: Vec<String>,
    selection: Vec<String>,
    size: Option<[u32; 2]>,
    dark: bool,
    seconds: f64,
    /// Whether `seconds` was asked for, rather than left to the drawing.
    seconds_explicit: bool,
    speed: Option<f32>,
    show_tip: bool,
    chrome: bool,
    motion: Motion,
    pages: Pages,
    /// The narration engine settings the worker uses; a drawing never chooses its program.
    voice: VoiceSettings,
    /// Whether scene narration is spoken in this export, and which subtitles it writes.
    narration: Option<NarrationJob>,
}

impl ExportJob {
    /// The Slides plan this video is made from, for a video that follows scenes in Slides. A
    /// length asked for scales the slides; otherwise each slide keeps its own time.
    fn slides_plan(&self) -> Option<ScenePlan> {
        if !(self.motion.scenes && self.motion.style == Style::Slides) {
            return None;
        }
        let pace = if self.seconds_explicit {
            ReplayPace::Duration(self.seconds as f32)
        } else {
            ReplayPace::Speed(1.0)
        };
        let frame = self.frame();
        let aspect = (frame.world[2] - frame.world[0]).max(1e-6)
            / (frame.world[3] - frame.world[1]).max(1e-6);
        ScenePlan::new(
            &self.document,
            pace,
            self.motion.scene_hold,
            self.mine.as_ref(),
            self.dark,
            aspect,
            frame.px[0] as f32,
            Rest::Overview,
            Style::Slides,
            &Default::default(),
        )
    }

    fn request(
        &self,
        frame: crate::canvas_api::look::Frame,
        narration: Option<render::Narration>,
    ) -> ExportRequest {
        let seconds = match self.speed {
            Some(speed) => crate::canvas_api::speed_duration(
                &self.document,
                self.motion,
                speed,
                frame,
                self.dark,
                self.mine.as_ref(),
            ),
            // A Slides video without a length asked for lasts as long as its slides.
            None if !self.seconds_explicit && self.motion.style == Style::Slides => self
                .slides_plan()
                .map_or(self.seconds, |plan| f64::from(plan.duration())),
            None => self.seconds,
        };
        ExportRequest {
            format: self.format,
            frame,
            dark: self.dark,
            paper: self.document.meta.paper.clone(),
            seconds,
            show_tip: self.show_tip,
            chrome: self.chrome,
            script: Vec::new(),
            motion: self.motion,
            speed: self.speed,
            pages: self.pages,
            page_size: self.size,
            page_scale: None,
            flow: true,
            narration,
        }
    }

    fn frame(&self) -> crate::canvas_api::look::Frame {
        Shot {
            document: &self.document,
            scope: &self.scope,
            crop: self.crop,
            selection: &self.selection,
            size: self.size,
            format: self.format,
            chrome: self.chrome,
            show_tip: self.show_tip,
            mine: self.mine.as_ref(),
        }
        .frame()
    }
}

/// What an export draws, borrowed so the dialog's preview can frame it without copying the
/// drawing. The preview, the render job and the Slides plan all frame through here, so the length
/// shown is the length rendered.
#[derive(Clone, Copy)]
struct Shot<'a> {
    document: &'a Document,
    scope: &'a ExportScope,
    crop: Crop,
    selection: &'a [String],
    size: Option<[u32; 2]>,
    format: ExportFormat,
    chrome: bool,
    show_tip: bool,
    mine: Option<&'a crate::ink::HandProfile>,
}

impl Shot<'_> {
    fn frame(self) -> crate::canvas_api::look::Frame {
        if self.chrome {
            return render::chrome::frame(self.document, render::chrome::WINDOW);
        }
        let target = plan::scope_target(
            self.document,
            self.scope,
            self.crop,
            self.selection,
            spec::default_page(),
        );
        let target = if self.format.is_video() {
            plan::scope_video_target(
                self.document,
                self.scope,
                self.crop,
                target,
                self.selection,
                self.show_tip,
                self.mine,
            )
        } else {
            target
        };
        plan::frame(target, self.size, None, 1600)
    }
}

/// Renders to a hidden file beside the destination, then hard-links it into place. The link refuses
/// to replace a file created after the dialog closed, and the temporary file never outlives this
/// call.
fn export_worker(
    job: ExportJob,
    out: PathBuf,
    progress: &mut dyn FnMut(usize, usize),
) -> Result<PathBuf, String> {
    let parent = out.parent().ok_or("The file has no parent directory")?;
    let temporary = parent.join(format!(
        ".crtalo-export-{}.{}",
        uuid::Uuid::new_v4().simple(),
        job.format.extension()
    ));
    let directory = crate::paths::runtime_base().join("crtalo-export");
    render::private_directory(&directory)?;
    let assets = [job.folder.clone()];
    let frame = job.frame();
    let narration = match &job.narration {
        Some(spec) => speak_narration(&job.document, &job.voice, spec, &mut *progress)?,
        None => None,
    };
    let request = job.request(frame, narration);
    let shot = render::Shot {
        document: &job.document,
        assets: &assets,
        frame,
        dark: job.dark,
        paper: job.document.meta.paper.as_deref(),
        plain: true,
        grid: false,
        only: &job.only,
        mine: job.mine.as_ref(),
    };
    let made = render::export(&shot, &request, &temporary, &directory);
    let result = made.and_then(|()| {
        std::fs::hard_link(&temporary, &out)
            .map_err(|e| {
                if out.exists() {
                    format!(
                        "Choose a new {} file to avoid overwriting an existing file.",
                        job.format.extension().to_uppercase()
                    )
                } else {
                    format!(
                        "Cannot save the {}: {e}",
                        job.format.extension().to_uppercase()
                    )
                }
            })
            .and_then(|()| {
                publish_subtitles(&temporary, &out).inspect_err(|_| {
                    let _ = std::fs::remove_file(&out);
                })
            })
    });
    for path in [
        temporary.clone(),
        temporary.with_extension("srt"),
        temporary.with_extension("vtt"),
    ] {
        let _ = std::fs::remove_file(path);
    }
    result?;
    Ok(out)
}

/// Moves the `.srt` and `.vtt` files the renderer wrote beside the hidden part file to sit
/// beside the chosen MP4.
fn publish_subtitles(temporary: &Path, out: &Path) -> Result<(), String> {
    for extension in ["srt", "vtt"] {
        let from = temporary.with_extension(extension);
        if !from.is_file() {
            continue;
        }
        let to = out.with_extension(extension);
        if to.exists() {
            return Err(format!(
                "Choose a new {} file to avoid overwriting an existing file.",
                extension.to_uppercase()
            ));
        }
        std::fs::rename(&from, &to).map_err(|error| {
            format!("Cannot save the {} file: {error}", extension.to_uppercase())
        })?;
    }
    Ok(())
}

/// Synthesizes each narrated scene with the configured engine and builds the renderer's
/// narration track. Runs in the export worker before the render starts.
fn speak_narration(
    document: &Document,
    settings: &VoiceSettings,
    spec: &NarrationJob,
    mut progress: impl FnMut(usize, usize),
) -> Result<Option<render::Narration>, String> {
    let scenes = crate::scenes::scenes(document);
    let narrated: Vec<_> = scenes
        .into_iter()
        .filter(|scene| scene.narration.is_some())
        .collect();
    if narrated.is_empty() {
        return Ok(None);
    }
    if let Some(error) = crate::app::voice_ui::consent_error(settings) {
        return Err(error);
    }
    let engine = crate::voice::engine(settings).map_err(|e| e.to_string())?;
    let meta = document.meta.narration.clone().unwrap_or_default();
    let total = narrated.len();
    let mut clips = Vec::with_capacity(total);
    for (index, scene) in narrated.into_iter().enumerate() {
        progress(index + 1, total);
        let request = crate::voice::SpeechRequest {
            text: scene.narration.unwrap_or_default(),
            voice: meta.voice.clone(),
            rate: meta.rate,
        };
        let clip = crate::voice::speak(&*engine, &request).map_err(|e| e.to_string())?;
        clips.push(render::NarrationClip {
            scene: scene.id,
            path: clip.path,
            seconds: clip.seconds,
        });
    }
    Ok(Some(render::Narration {
        clips,
        lead_in: meta.lead_in,
        tail: meta.tail,
        burn: spec.burned,
        track: spec.track,
        files: spec.files,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::state;

    #[test]
    fn one_page_per_scene_is_offered_for_a_pdf_of_a_drawing_with_scenes_and_covers_the_whole_drawing()
     {
        let mut s = state();
        s.open_export(ExportFormat::Pdf);
        assert!(!s.export_offers_pages(), "no scenes or frames yet");
        let mut frame = crate::scene::Element::new("frame", 0.0, 0.0);
        (frame.w, frame.h) = (200.0, 100.0);
        frame.id = "f1".into();
        s.store.document.elements.push(frame);
        assert!(s.export_offers_pages());
        s.set_export_scope(ExportScope::Scenes);
        s.set_export_pages(Pages::Scenes);
        assert!(s.export.pages.is_scenes());
        assert_eq!(
            s.export.scope,
            ExportScope::Everything,
            "a page per scene is the whole drawing"
        );
        assert_eq!(s.export.crop, Crop::Drawing);
        // Only PDF offers it: a picture of the same drawing has no pages.
        s.set_export_format(ExportFormat::Png);
        assert!(!s.export_offers_pages());
    }

    #[test]
    fn a_new_dialog_starts_with_the_current_theme_and_a_sensible_format() {
        let mut s = state();
        s.open_export(ExportFormat::Png);
        assert_eq!(s.modal, Modal::Export);
        assert_eq!(s.export.format, ExportFormat::Png);
        assert_eq!(s.export.theme, Theme::Light);
        assert_eq!(s.export.size, ExportSizeMode::Auto);
        assert!(!s.export.chrome && !s.export.from_replay);

        s.close_export();
        assert_eq!(s.modal, Modal::None);
    }

    #[test]
    fn format_changes_drop_an_app_window_that_the_format_cannot_draw() {
        let mut s = state();
        s.open_export(ExportFormat::Mp4);
        s.toggle_export_chrome();
        assert!(s.export.chrome);
        s.set_export_format(ExportFormat::Svg);
        assert!(!s.export.chrome);
        s.set_export_format(ExportFormat::Gif);
        assert!(s.export.format.supports_chrome());
    }

    #[test]
    fn portrait_and_landscape_swap_the_exact_output_sides() {
        let mut s = state();
        s.open_export(ExportFormat::Png);
        s.use_export_orientation(Orientation::Landscape);
        assert_eq!(s.export.size, ExportSizeMode::Fixed);
        assert_eq!(
            (s.export.width.text.as_str(), s.export.height.text.as_str()),
            ("1280", "800")
        );
        s.use_export_orientation(Orientation::Portrait);
        assert_eq!(
            (s.export.width.text.as_str(), s.export.height.text.as_str()),
            ("800", "1280")
        );
        s.use_auto_export_size();
        assert_eq!(s.export.size, ExportSizeMode::Auto);
    }

    #[test]
    fn an_invalid_replay_length_is_reported_without_starting_the_dialog() {
        let mut s = state();
        s.open_export(ExportFormat::Mp4);
        s.export.seconds = TextEdit::new("1");
        s.start_export(&mut Tx::default());
        assert_eq!(
            s.modal,
            Modal::Export,
            "the dialog stays so it can be fixed"
        );
        assert_eq!(
            s.export.error.as_deref(),
            Some("Replay length must be 2 to 300 seconds.")
        );
        assert!(s.error.is_none());
    }

    /// A drawing with one frame, which the camera follows as a scene.
    fn framed() -> crate::scene::Document {
        let mut frame = crate::scene::Element::new("frame", 0.0, 0.0);
        frame.id = "f".into();
        frame.w = 300.0;
        frame.h = 200.0;
        crate::scene::Document {
            elements: vec![frame],
            ..Default::default()
        }
    }

    #[test]
    fn camera_controls_are_offered_only_for_video_with_scenes() {
        let mut s = state();
        s.open_export(ExportFormat::Mp4);
        assert!(!s.export_offers_scenes(), "no scenes");
        s.store.document = framed();
        assert!(s.export_offers_scenes());
        s.set_export_format(ExportFormat::Png);
        assert!(!s.export_offers_scenes(), "a picture has no camera");
    }

    #[test]
    fn a_five_minute_replay_is_accepted_and_a_longer_one_is_not() {
        let mut s = state();
        s.open_export(ExportFormat::Mp4);
        assert_eq!(s.export_longest(), spec::MAX_SECONDS);
        s.export.seconds = TextEdit::new("300");
        s.start_export(&mut Tx::default());
        assert_eq!(s.export.error, None);
        s.export.seconds = TextEdit::new("301");
        s.start_export(&mut Tx::default());
        assert_eq!(
            s.export.error.as_deref(),
            Some("Replay length must be 2 to 300 seconds.")
        );
        // A scene tour keeps the same ceiling.
        s.store.document = framed();
        s.export.seconds = TextEdit::new("300");
        s.start_export(&mut Tx::default());
        assert_eq!(s.export.error, None);
        assert_eq!(s.export_longest(), spec::MAX_SCENE_SECONDS);
    }

    #[test]
    fn the_dialog_starts_in_length_mode_and_offers_a_speed_mode() {
        let mut s = state();
        s.open_export(ExportFormat::Mp4);
        assert_eq!(s.export.pace, ExportPaceMode::Length);
        assert_eq!(s.export.speed.text, "1");
        assert_eq!(s.export.scene_hold.text, "");
        s.set_export_pace(ExportPaceMode::Speed);
        s.set_export_speed(2.0);
        assert_eq!(s.export.pace, ExportPaceMode::Speed);
        assert_eq!(s.export.speed.text, "2");
        assert!(s.export_preview_seconds().is_some());
        s.export.speed = TextEdit::new("nonsense");
        assert!(s.export_preview_seconds().is_none());
    }

    #[test]
    fn an_invalid_speed_is_reported_and_a_valid_one_skips_the_length_check() {
        let mut s = state();
        s.open_export(ExportFormat::Mp4);
        s.set_export_pace(ExportPaceMode::Speed);
        s.export.speed = TextEdit::new("0.1");
        s.start_export(&mut Tx::default());
        assert_eq!(
            s.export.error.as_deref(),
            Some("Drawing speed must be 0.25 to 10.")
        );
        // A length outside the old minimum is irrelevant in speed mode.
        s.export.speed = TextEdit::new("2");
        s.export.seconds = TextEdit::new("0.1");
        s.start_export(&mut Tx::default());
        assert_eq!(s.export.error, None);
        s.set_export_format(ExportFormat::Png);
        s.start_export(&mut Tx::default());
        assert_eq!(s.export.error, None, "a picture ignores the speed fields");
    }

    #[test]
    fn a_scene_hold_is_checked_and_only_sent_with_scenes() {
        let mut s = state();
        s.store.document = framed();
        s.open_export(ExportFormat::Mp4);
        s.export.scene_hold = TextEdit::new("31");
        s.start_export(&mut Tx::default());
        assert_eq!(
            s.export.error.as_deref(),
            Some("Scene hold must be 0 to 30 seconds.")
        );
        s.export.scene_hold = TextEdit::new("2.5");
        s.start_export(&mut Tx::default());
        assert_eq!(s.export.error, None);
        s.set_export_camera(Camera::Fixed);
        s.export.scene_hold = TextEdit::new("31");
        s.start_export(&mut Tx::default());
        assert_eq!(
            s.export.error, None,
            "a fixed camera does not read the scene hold"
        );
    }

    #[test]
    fn an_invalid_dimension_is_reported_before_any_file_dialog() {
        let mut s = state();
        s.open_export(ExportFormat::Png);
        s.use_export_orientation(Orientation::Landscape);
        s.export.width = TextEdit::new("10");
        s.start_export(&mut Tx::default());
        assert_eq!(s.modal, Modal::Export);
        assert!(s.export.error.as_deref().unwrap().contains("16 to 4096"));
    }

    #[test]
    fn replay_export_uses_the_replay_frame_and_length() {
        let mut s = state();
        s.store
            .document
            .elements
            .push(crate::scene::Element::new("rect", 100.0, 100.0));
        s.open_replay();
        assert_eq!(s.modal, Modal::Replay);
        s.open_replay_export();
        assert_eq!(s.modal, Modal::Export);
        assert!(s.export.from_replay);
        assert_eq!(s.export.format, ExportFormat::Mp4);
        assert_eq!(s.export.size, ExportSizeMode::Fixed);
        let seconds = parse_seconds(&s.export.seconds).unwrap();
        assert!((spec::MIN_SECONDS..=spec::MAX_SECONDS).contains(&seconds));
        s.close_export();
        assert_eq!(s.modal, Modal::Replay, "closing returns to the replay");
        s.close_replay();
        assert_eq!(s.modal, Modal::None);
    }

    /// One box inside scene "s" and one box outside it.
    fn scoped() -> crate::scene::Document {
        let mut inside = crate::scene::Element::new("rect", 100.0, 100.0);
        inside.id = "a".into();
        let mut outside = crate::scene::Element::new("rect", 500.0, 300.0);
        outside.id = "b".into();
        let mut scene = crate::scene::Element::new("scene", 0.0, 0.0);
        scene.id = "s".into();
        (scene.w, scene.h) = (400.0, 250.0);
        scene.label = Some("Ink".into());
        scene.scene = Some(crate::scene::SceneSettings {
            order: 1,
            ..Default::default()
        });
        crate::scene::Document {
            elements: vec![inside, outside, scene],
            ..Default::default()
        }
    }

    #[test]
    fn the_content_scope_lists_scenes_with_their_members() {
        let mut s = state();
        s.store.document = scoped();
        s.open_export(ExportFormat::Png);
        assert_eq!(
            s.export_scene_choices(),
            vec![("s".into(), 1, "Ink".into(), 1)]
        );
        s.set_export_scope(ExportScope::Scenes);
        assert_eq!(s.export.scope, ExportScope::Scenes);
        s.set_export_crop(Crop::Selection);
        assert_eq!(s.export.scope, ExportScope::Everything);
    }

    #[test]
    fn a_scoped_export_frames_only_its_elements() {
        let document = scoped();
        let job = |scope: ExportScope, only: Vec<String>| ExportJob {
            document: document.clone(),
            folder: PathBuf::new(),
            mine: None,
            format: ExportFormat::Png,
            crop: Crop::Drawing,
            scope,
            only,
            selection: Vec::new(),
            size: None,
            dark: false,
            seconds: spec::DEFAULT_SECONDS,
            seconds_explicit: false,
            speed: None,
            show_tip: false,
            chrome: false,
            motion: Motion::default(),
            pages: Pages::One,
            voice: VoiceSettings::default(),
            narration: None,
        };
        let all = job(ExportScope::Everything, Vec::new()).frame();
        assert!(all.world[0] < 100.0 && all.world[0] + all.world[2] > 500.0);
        // The scenes hold only "a"; the frame is its ink, not the outside element.
        let scenes = job(ExportScope::Scenes, vec!["a".into()]).frame();
        assert!(scenes.world[0] > all.world[0]);
        assert!(scenes.world[0] + scenes.world[2] < 400.0);
        // One scene keeps its own rectangle, exactly, rather than the ink inside it: the scene is
        // 400 by 250 wide, so its world is that size (not its corner, which was the old bug).
        let one = job(ExportScope::Scene("s".into()), vec!["a".into()]).frame();
        assert_eq!(one.world, [-80.0, -50.0, 400.0, 250.0]);
        // Outside every scene is the other element.
        let outside = job(ExportScope::Outside, vec!["b".into()]).frame();
        assert!(outside.world[0] > 400.0);
    }

    #[test]
    fn an_empty_content_scope_is_reported_before_any_file_dialog() {
        let mut s = state();
        s.store.document = scoped();
        s.open_export(ExportFormat::Png);
        s.set_export_scope(ExportScope::Scene("s".into()));
        // The scene holds "a", so this one is fine.
        s.start_export(&mut Tx::default());
        assert_eq!(s.export.error, None);
        s.set_export_scope(ExportScope::Scene("ghost".into()));
        s.start_export(&mut Tx::default());
        assert_eq!(s.export.scope, ExportScope::Scene("ghost".into()));
        assert_eq!(
            s.export.error.as_deref(),
            Some("That scene is no longer in the drawing. Choose another.")
        );
        // A scene that holds nothing gets its own sentence.
        s.close_export();
        let mut empty = crate::scene::Element::new("scene", 0.0, 0.0);
        empty.id = "e".into();
        (empty.x, empty.y, empty.w, empty.h) = (0.0, 0.0, 300.0, 200.0);
        empty.scene = Some(crate::scene::SceneSettings {
            order: 1,
            ..Default::default()
        });
        s.store.document = Document {
            elements: vec![empty],
            ..Default::default()
        };
        s.open_export(ExportFormat::Png);
        s.set_export_scope(ExportScope::Scene("e".into()));
        s.start_export(&mut Tx::default());
        assert_eq!(
            s.export.error.as_deref(),
            Some("Scene 1 holds no elements to export.")
        );
    }
}

#[cfg(test)]
mod slides_tests {
    use super::*;
    use crate::app::tests::{slide_deck, state};
    use crate::scene::Store;

    /// The dialog on the slide deck, as an MP4 that follows its scenes.
    fn dialog() -> AppState {
        let mut s = state();
        s.store = Store::new(slide_deck()).unwrap();
        s.open_export(ExportFormat::Mp4);
        s
    }

    /// The render job the dialog would start, built from its own timing.
    fn job_of(s: &AppState) -> ExportJob {
        let timing = s.video_timing().expect("valid options");
        ExportJob {
            document: s.store.document.clone(),
            folder: PathBuf::new(),
            mine: None,
            format: s.export.format,
            crop: Crop::Drawing,
            scope: ExportScope::Everything,
            only: Vec::new(),
            selection: Vec::new(),
            size: Some([1280, 800]),
            dark: false,
            seconds: timing.seconds,
            seconds_explicit: timing.seconds_explicit,
            speed: timing.speed,
            show_tip: s.export.show_tip,
            chrome: false,
            motion: timing.motion,
            pages: Pages::One,
            voice: VoiceSettings::default(),
            narration: None,
        }
    }

    #[test]
    fn a_slides_video_passes_its_style_and_never_a_speed() {
        let mut s = dialog();
        s.set_export_pace(ExportPaceMode::Speed);
        let draw = s.video_timing().unwrap();
        assert_eq!(draw.motion.style, Style::Draw);
        assert!(draw.speed.is_some(), "Draw is paced by speed");

        s.set_export_style(Style::Slides);
        // A speed picked before the style change is not sent to a Slides video.
        s.set_export_pace(ExportPaceMode::Speed);
        let timing = s.video_timing().unwrap();
        assert_eq!(timing.motion.style, Style::Slides);
        assert_eq!(timing.speed, None);
        assert!(!timing.seconds_explicit);
        assert!(
            timing
                .motion
                .arguments()
                .windows(2)
                .any(|pair| pair == ["--replay-style", "slides"]),
            "the child renderer is told to show slides"
        );
        let checks = spec::Checks {
            format: ExportFormat::Mp4,
            size: Some([1280, 800]),
            scale: None,
            seconds: timing.seconds,
            chrome: false,
            camera: Camera::Scenes,
            has_scenes: true,
            captions: false,
            speed: timing.speed,
            scene_hold: timing.scene_hold,
            seconds_explicit: timing.seconds_explicit,
            style: timing.motion.style,
            pages: Pages::One,
            whole: true,
        };
        assert!(spec::validate(&checks).is_ok());

        // A length keeps the length asked for, still with no speed.
        s.set_export_pace(ExportPaceMode::Length);
        s.export.seconds = TextEdit::new("20");
        let timed = s.video_timing().unwrap();
        assert!(timed.seconds_explicit && timed.speed.is_none());
        assert_eq!(timed.seconds, 20.0);
    }

    #[test]
    fn slide_time_is_checked_in_slides_range_and_passed_as_the_scene_hold() {
        let mut s = dialog();
        s.set_export_style(Style::Slides);
        s.export.scene_hold = TextEdit::new("2.5");
        assert_eq!(s.video_timing().unwrap().scene_hold, Some(2.5));
        assert_eq!(s.video_timing().unwrap().motion.scene_hold, Some(2.5));
        // Below half a second and above two minutes are refused, unlike a Draw hold.
        s.export.scene_hold = TextEdit::new("0.2");
        assert!(s.video_timing().unwrap_err().contains("Slide time"));
        s.export.scene_hold = TextEdit::new("121");
        assert!(s.video_timing().is_err());
        s.export.scene_hold = TextEdit::new("");
        assert_eq!(
            s.video_timing().unwrap().scene_hold,
            None,
            "blank: each scene's own"
        );
    }

    #[test]
    fn a_fixed_camera_makes_a_draw_video_whatever_style_was_chosen() {
        let mut s = dialog();
        s.set_export_style(Style::Slides);
        s.set_export_camera(Camera::Fixed);
        assert_eq!(s.export_style(), Style::Draw);
        assert_eq!(s.video_timing().unwrap().motion.style, Style::Draw);
    }

    #[test]
    fn the_slides_duration_preview_is_the_length_the_render_makes() {
        let mut s = dialog();
        s.set_export_style(Style::Slides);
        s.set_export_pace(ExportPaceMode::Natural);
        let preview = s.export_preview_seconds().expect("a Slides preview");
        let job = job_of(&s);
        let rendered = job.request(job.frame(), None).seconds;
        assert!((preview - rendered).abs() < 1e-3, "{preview} vs {rendered}");
        // With a length asked for, the preview is not offered: the typed length is the length.
        s.set_export_pace(ExportPaceMode::Length);
        assert_eq!(s.export_preview_seconds(), None);
    }

    #[test]
    fn a_slides_length_too_short_for_its_glides_and_slides_is_refused() {
        let mut s = dialog();
        s.set_export_style(Style::Slides);
        s.set_export_pace(ExportPaceMode::Length);
        s.export.seconds = TextEdit::new("2");
        let job = job_of(&s);
        let plan = job.slides_plan().expect("a Slides plan");
        let why = plan.check_seconds(job.seconds as f32).unwrap_err();
        assert!(why.contains("need at least"), "{why}");
        // Without a length asked for, the video lasts as long as its slides, so there is no check.
        s.set_export_pace(ExportPaceMode::Natural);
        let natural = job_of(&s);
        assert!(!natural.seconds_explicit);
        let own = natural.slides_plan().unwrap().duration();
        assert!(own > 0.0);
    }

    #[test]
    fn the_replay_bar_style_and_slide_time_carry_into_the_export_dialog() {
        let mut s = state();
        s.store = Store::new(slide_deck()).unwrap();
        s.canvas_size = [640.0, 400.0];
        s.open_replay();
        s.set_replay_style(Style::Slides);
        s.set_replay_hold(Some(3.0));
        s.open_replay_export();
        assert_eq!(s.export.style, Style::Slides);
        assert_eq!(s.export.pace, ExportPaceMode::Natural);
        assert_eq!(s.export.scene_hold.text, "3.0");
        assert_eq!(s.video_timing().unwrap().scene_hold, Some(3.0));
    }

    #[test]
    fn the_hold_field_is_read_in_the_range_of_its_style() {
        assert_eq!(parse_hold(&TextEdit::new("3"), Style::Slides), Some(3.0));
        assert_eq!(parse_hold(&TextEdit::new("3"), Style::Draw), Some(3.0));
        assert_eq!(parse_hold(&TextEdit::new("45"), Style::Draw), None);
        assert_eq!(parse_hold(&TextEdit::new("45"), Style::Slides), Some(45.0));
        assert_eq!(parse_hold(&TextEdit::new("0.2"), Style::Slides), None);
    }

    fn narrated_scenes(count: usize, chars_each: usize) -> Document {
        let mut document = Document::default();
        for index in 0..count {
            let mut scene = crate::scene::Element::new("scene", index as f32 * 500.0, 0.0);
            scene.id = format!("s{index}");
            (scene.w, scene.h) = (400.0, 300.0);
            scene.label = Some(format!("Part {}", index + 1));
            scene.scene = Some(crate::scene::SceneSettings {
                order: index as u32 + 1,
                narration: Some("a".repeat(chars_each)),
                ..Default::default()
            });
            document.elements.push(scene);
        }
        document
    }

    #[test]
    fn a_narrated_video_offers_narration_on_by_default_only_with_an_engine() {
        let mut s = state();
        s.store.document = narrated_scenes(2, 30);
        s.settings.voice.engine = VoiceEngine::Command;
        s.open_export(ExportFormat::Mp4);
        assert!(s.export_offers_narration());
        assert!(s.export.narration, "a configured engine turns narration on");
        assert!(s.export.narration_burned);
        assert!(!s.export.narration_track && !s.export.narration_files);
        assert!(
            s.export_narration_summary()
                .is_some_and(|summary| summary.starts_with("Narration: 2 scenes · about ")),
            "{:?}",
            s.export_narration_summary()
        );
        // A still has no narration row; one scene or a silent drawing has none either.
        s.set_export_format(ExportFormat::Png);
        assert!(!s.export_offers_narration());
        s.set_export_format(ExportFormat::Mp4);
        assert!(s.export_offers_narration());
        s.settings.voice.engine = VoiceEngine::None;
        s.close_export();
        s.open_export(ExportFormat::Mp4);
        assert!(!s.export.narration, "no engine: narration starts off");
        assert!(s.export_offers_narration(), "the row is still offered");
        s.close_export();
        s.store.document = Document::default();
        s.open_export(ExportFormat::Mp4);
        assert!(!s.export_offers_narration());
        s.export.narration = true;
        assert!(s.export.narration);
    }

    #[test]
    fn narration_estimate_turns_characters_into_minutes_and_toggles_subtitles() {
        let mut s = state();
        s.store.document = narrated_scenes(5, 216);
        s.settings.voice.engine = VoiceEngine::Command;
        s.open_export(ExportFormat::Mp4);
        assert_eq!(
            s.export_narration_summary().as_deref(),
            Some("Narration: 5 scenes · about 1:12")
        );
        let (count, seconds, cached) = s.export_narration_stats().unwrap();
        assert_eq!(count, 5);
        assert!((seconds - 72.0).abs() < 0.01, "{seconds}");
        assert!(!cached);
        s.toggle_export_narration_burned();
        s.toggle_export_narration_track();
        s.toggle_export_narration_files();
        assert!(!s.export.narration_burned);
        assert!(s.export.narration_track);
        assert!(s.export.narration_files);
        s.toggle_export_narration();
        assert!(!s.export.narration);
        s.toggle_export_narration();
        assert!(s.export.narration);
    }

    #[test]
    fn a_remote_speech_server_shows_where_narration_text_is_sent_and_needs_consent() {
        let mut s = state();
        s.store.document = narrated_scenes(1, 30);
        s.settings.voice.engine = VoiceEngine::Http;
        s.settings.voice.http = crate::ai::HttpVoice {
            base_url: "https://api.openai.com/v1".into(),
            model: "gpt-4o-mini-tts".into(),
            ..Default::default()
        };
        s.open_export(ExportFormat::Mp4);
        assert_eq!(
            s.export_narration_warning().as_deref(),
            Some("Narration text is sent to api.openai.com")
        );
        assert!(s.export.narration);
        s.start_export(&mut Tx::default());
        assert_eq!(s.modal, Modal::Export);
        let error = s.export.error.clone().unwrap_or_default();
        assert!(error.contains("api.openai.com"), "{error}");
        assert!(error.contains("not allowed"), "{error}");
        // A loopback server needs no consent and shows no warning.
        s.settings.voice.http.base_url = "http://127.0.0.1:8880/v1".into();
        assert_eq!(s.export_narration_warning(), None);
        s.settings.voice.engine = VoiceEngine::None;
        s.export.error = None;
        s.start_export(&mut Tx::default());
        let error = s.export.error.clone().unwrap_or_default();
        assert!(error.contains("Voice is off"), "{error}");
    }

    #[test]
    fn narration_needs_the_scene_camera_and_writes_its_choice_into_the_request() {
        let mut s = state();
        s.store.document = narrated_scenes(1, 30);
        s.settings.voice.engine = VoiceEngine::Command;
        s.settings.voice.command.program = "ffmpeg".into();
        s.open_export(ExportFormat::Mp4);
        s.set_export_camera(Camera::Fixed);
        s.start_export(&mut Tx::default());
        assert!(
            s.export
                .error
                .as_deref()
                .is_some_and(|error| error.contains("camera")),
            "{:?}",
            s.export.error
        );
        s.set_export_camera(Camera::Scenes);
        s.export.narration = true;
        s.toggle_export_narration_files();
        let timing = s.video_timing().unwrap();
        let job = ExportJob {
            document: s.store.document.clone(),
            folder: PathBuf::new(),
            mine: None,
            format: ExportFormat::Mp4,
            crop: Crop::Drawing,
            scope: ExportScope::Everything,
            only: Vec::new(),
            selection: Vec::new(),
            size: Some([1280, 800]),
            dark: false,
            seconds: timing.seconds,
            seconds_explicit: timing.seconds_explicit,
            speed: timing.speed,
            show_tip: false,
            chrome: false,
            motion: timing.motion,
            pages: Pages::One,
            voice: (*s.settings.voice).clone(),
            narration: Some(NarrationJob {
                burned: s.export.narration_burned,
                track: s.export.narration_track,
                files: s.export.narration_files,
            }),
        };
        let track = render::Narration {
            clips: Vec::new(),
            lead_in: 0.4,
            tail: 0.6,
            burn: true,
            track: false,
            files: true,
        };
        let request = job.request(job.frame(), Some(track.clone()));
        assert_eq!(request.narration, Some(track));
    }
}
