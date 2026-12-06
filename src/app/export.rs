//! The Export dialog's state and the one worker every window export goes through.
//!
//! The dialog offers the same choices the headless `export` tool does (formats, crop, theme,
//! replay length, output size and the app window). The worker builds the same [ExportRequest] and
//! calls the same renderer, so a visible option is never silently ignored and redactions are
//! applied by the one shared rendering path.
use super::{AppState, Modal};
use crate::ai::{self, Event};
use crate::canvas_api::{ExportFormat, ExportRequest, plan, render};
use crate::export::spec::{self, Camera, Crop, Motion, Orientation, Theme};
use crate::scene::Document;
use crate::scene_plan::Rest;
use rune::{FileDialogOptions, TextEdit, Tx};
use std::path::PathBuf;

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
}

/// Everything the Export dialog remembers between openings.
#[derive(Clone)]
pub struct ExportState {
    pub format: ExportFormat,
    pub crop: Crop,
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
    /// Whether each scene is named while it is on screen.
    pub captions: bool,
    /// The drawing shown by the replay bar, rather than the current editable document.
    pub from_replay: bool,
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
            captions: false,
            from_replay: false,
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

/// A blank hold keeps each scene's own; otherwise it is seconds from 0 to 30.
fn parse_hold(edit: &TextEdit) -> Option<f32> {
    let text = edit.text.trim();
    if text.is_empty() {
        return None;
    }
    let value = text.parse::<f32>().ok()?;
    (value.is_finite() && (0.0..=30.0).contains(&value)).then_some(value)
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

impl AppState {
    /// Opens the Export dialog for the current drawing.
    pub fn open_export(&mut self, format: ExportFormat) {
        if self.gesture.is_some() || self.active_session.is_some() {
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
            state.pace = ExportPaceMode::Speed;
            state.speed = TextEdit::new(format!("{}", bar.speed.multiplier()));
            state.seconds = TextEdit::new(seconds_text(bar.duration as f64, longest));
            if let Some(hold) = bar.scene_hold {
                state.scene_hold = TextEdit::new(format!("{hold:.1}"));
            }
            state.size = ExportSizeMode::Fixed;
            state.width = TextEdit::new("1280");
            state.height = TextEdit::new("800");
        }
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

    pub fn set_export_format(&mut self, format: ExportFormat) {
        self.export.format = format;
        if !format.supports_chrome() {
            self.export.chrome = false;
        }
        self.export.error = None;
    }

    pub fn set_export_crop(&mut self, crop: Crop) {
        self.export.crop = crop;
        self.export.error = None;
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

    /// Whether the dialog offers the camera and caption choices: an MP4 or GIF of scenes.
    pub fn export_offers_scenes(&self) -> bool {
        self.export.format.is_video() && self.export_has_scenes()
    }

    /// The exact length the current speed-driven video would have, for the dialog's preview.
    /// None when the dialog is not in speed mode or the field is not a valid speed.
    pub fn export_speed_seconds(&self) -> Option<f64> {
        if !self.export.format.is_video() || self.export.pace != ExportPaceMode::Speed {
            return None;
        }
        let speed = parse_speed(&self.export.speed)?;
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
        let target = plan::content_target(document, crop, &selection, spec::PAGE);
        let frame = if self.export.chrome {
            render::chrome::frame(document, render::chrome::WINDOW)
        } else {
            plan::frame(target, size, None, 1600)
        };
        let offered = self.export_offers_scenes();
        let scenes = offered && self.export.camera == Camera::Scenes;
        let scene_hold = if scenes {
            parse_hold(&self.export.scene_hold)
        } else {
            None
        };
        let motion = Motion {
            scenes,
            captions: scenes && self.export.captions,
            rest: Rest::Overview,
            scene_hold,
        };
        Some(crate::canvas_api::speed_duration(
            document,
            motion,
            speed,
            frame,
            self.export.theme.is_dark(),
            self.mine_hand.as_ref(),
        ))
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
        let speed_mode = format.is_video() && self.export.pace == ExportPaceMode::Speed;
        let speed = if speed_mode {
            let Some(speed) = parse_speed(&self.export.speed) else {
                self.export.error = Some("Drawing speed must be 0.25 to 10.".into());
                return;
            };
            Some(speed)
        } else {
            None
        };
        let seconds = if format.is_video() && !speed_mode {
            let Some(seconds) = parse_seconds(&self.export.seconds) else {
                self.export.error = Some("Replay length must be a number of seconds.".into());
                return;
            };
            seconds
        } else {
            spec::DEFAULT_SECONDS
        };
        let seconds_explicit = format.is_video() && !speed_mode;
        // The camera and captions apply only where the dialog offers them.
        let offered = self.export_offers_scenes();
        let camera = if offered {
            self.export.camera
        } else {
            Camera::Fixed
        };
        let scenes = offered && camera == Camera::Scenes;
        let scene_hold = if scenes {
            let text = self.export.scene_hold.text.trim();
            if text.is_empty() {
                None
            } else {
                let Some(hold) = parse_hold(&self.export.scene_hold) else {
                    self.export.error = Some("Scene hold must be 0 to 30 seconds.".into());
                    return;
                };
                Some(hold)
            }
        } else {
            None
        };
        let motion = Motion {
            scenes,
            captions: scenes && self.export.captions,
            rest: Rest::Overview,
            scene_hold,
        };
        let checks = spec::Checks {
            format,
            size,
            scale: None,
            seconds,
            chrome: self.export.chrome,
            camera,
            has_scenes: self.export_has_scenes(),
            captions: motion.captions,
            speed,
            scene_hold,
            seconds_explicit,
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
        let folder = self.assets.folder().to_path_buf();
        let mine = self.mine_hand;
        let dark = self.export.theme.is_dark();
        let show_tip = self.export.show_tip;
        let chrome = self.export.chrome;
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
                    let job = ExportJob {
                        document,
                        folder,
                        mine,
                        format,
                        crop,
                        selection,
                        size,
                        dark,
                        seconds,
                        speed,
                        show_tip,
                        chrome,
                        motion,
                    };
                    let tx = s.tx.clone();
                    let waker = s.waker.clone();
                    s.close_export();
                    s.status = format!("Exporting {}…", format.extension().to_uppercase());
                    std::thread::spawn(move || {
                        let result = export_worker(job, path);
                        let _ = tx.send(Event::Exported(result));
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
    selection: Vec<String>,
    size: Option<[u32; 2]>,
    dark: bool,
    seconds: f64,
    speed: Option<f32>,
    show_tip: bool,
    chrome: bool,
    motion: Motion,
}

impl ExportJob {
    fn request(&self, frame: crate::canvas_api::look::Frame) -> ExportRequest {
        let seconds = match self.speed {
            Some(speed) => crate::canvas_api::speed_duration(
                &self.document,
                self.motion,
                speed,
                frame,
                self.dark,
                self.mine.as_ref(),
            ),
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
        }
    }

    fn frame(&self) -> crate::canvas_api::look::Frame {
        if self.chrome {
            return render::chrome::frame(&self.document, render::chrome::WINDOW);
        }
        let target = plan::content_target(&self.document, self.crop, &self.selection, spec::PAGE);
        let target = if self.format.is_video() {
            plan::video_target(
                &self.document,
                self.crop,
                target,
                (self.crop == Crop::Selection).then_some(self.selection.as_slice()),
                self.show_tip,
                self.mine.as_ref(),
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
fn export_worker(job: ExportJob, out: PathBuf) -> Result<PathBuf, String> {
    let parent = out.parent().ok_or("The file has no parent directory")?;
    let temporary = parent.join(format!(
        ".opendraw-export-{}.{}",
        uuid::Uuid::new_v4().simple(),
        job.format.extension()
    ));
    let directory = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("opendraw-export");
    render::private_directory(&directory)?;
    let assets = [job.folder.clone()];
    let frame = job.frame();
    let request = job.request(frame);
    let shot = render::Shot {
        document: &job.document,
        assets: &assets,
        frame,
        dark: job.dark,
        paper: job.document.meta.paper.as_deref(),
        plain: true,
        grid: false,
        only: &[],
        mine: job.mine.as_ref(),
    };
    let made = render::export(&shot, &request, &temporary, &directory);
    let result = made.and_then(|()| {
        std::fs::hard_link(&temporary, &out).map_err(|e| {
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
    });
    let _ = std::fs::remove_file(&temporary);
    result?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::state;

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
            Some("Replay length must be 2 to 60 seconds.")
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
    fn a_scene_replay_of_three_minutes_is_accepted_and_a_plain_one_is_not() {
        let mut s = state();
        s.store.document = framed();
        s.open_export(ExportFormat::Mp4);
        assert_eq!(s.export_longest(), spec::MAX_SCENE_SECONDS);
        s.export.seconds = TextEdit::new("180");
        s.start_export(&mut Tx::default());
        assert_eq!(s.export.error, None);
        s.set_export_camera(Camera::Fixed);
        assert_eq!(s.export_longest(), spec::MAX_SECONDS);
        s.start_export(&mut Tx::default());
        assert_eq!(
            s.export.error.as_deref(),
            Some("Replay length must be 2 to 60 seconds.")
        );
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
        assert!(s.export_speed_seconds().is_some());
        s.export.speed = TextEdit::new("nonsense");
        assert!(s.export_speed_seconds().is_none());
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
}
