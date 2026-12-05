//! The replay bar: plays the drawing back as a hand would have made it. While it is open the
//! canvas shows the replay and editing is off (Modal::Replay).
use super::{AppState, Modal};
use crate::ink::timeline::StageRange;
use crate::replay;
use crate::scene::Document;
use rune::{FileDialogOptions, Tx};
use std::path::{Path, PathBuf};
use std::time::Instant;

/// The pace a replay is drawn at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Speed {
    /// The hand's own unhurried pace.
    Natural,
    /// The usual replay length, 8 seconds.
    One,
    /// Half that.
    Two,
}

impl Speed {
    pub const ALL: [Speed; 3] = [Speed::Natural, Speed::One, Speed::Two];

    /// The wanted length in seconds; None for the hand's own pace.
    pub fn target(self) -> Option<f32> {
        match self {
            Speed::Natural => None,
            Speed::One => Some(8.0),
            Speed::Two => Some(4.0),
        }
    }
}

/// The replay being shown. The document is a copy taken when it was opened.
pub struct ReplayBar {
    pub document: Document,
    /// Seconds into the replay.
    pub position: f32,
    pub duration: f32,
    pub playing: bool,
    pub speed: Speed,
    pub stages: Vec<StageRange>,
    /// The moment at `position`, shown on the canvas.
    pub frame: Document,
    /// Whether the exported MP4 draws the app window around the replay, with its toolbar and
    /// panels, instead of the drawing alone. This is a drawn frame around a reconstructed replay,
    /// not a screen recording. Off unless the person turns it on; for demos.
    pub with_ui: bool,
    last: Option<Instant>,
    prepared: replay::ReplayPlan,
    mine: Option<crate::ink::HandProfile>,
    dark: bool,
}

impl ReplayBar {
    fn new(
        document: Document,
        speed: Speed,
        mine: Option<crate::ink::HandProfile>,
        dark: bool,
    ) -> Self {
        let prepared =
            replay::ReplayPlan::only_themed(&document, speed.target(), mine.as_ref(), None, dark);
        let (duration, stages) = prepared.schedule().unwrap_or_default();
        let frame = prepared.moment(&document, 0.0, true);
        Self {
            document,
            position: 0.0,
            duration,
            playing: false,
            speed,
            stages,
            frame,
            with_ui: false,
            last: None,
            prepared,
            mine,
            dark,
        }
    }

    /// Moves to `seconds` and redraws the frame there.
    pub fn seek(&mut self, seconds: f32) {
        self.position = seconds.clamp(0.0, self.duration);
        self.frame = self.prepared.moment(&self.document, self.position, true);
    }

    /// Advances the replay by `dt` seconds while it plays; stops at the end.
    pub fn advance(&mut self, dt: f32) {
        if !self.playing {
            return;
        }
        let next = self.position + dt.max(0.0);
        if next >= self.duration {
            self.playing = false;
            self.seek(self.duration);
        } else {
            self.seek(next);
        }
    }

    /// Changes the pace and keeps the same place in the drawing.
    pub fn set_speed(&mut self, speed: Speed) {
        let fraction = if self.duration > 0.0 {
            self.position / self.duration
        } else {
            0.0
        };
        let fresh = ReplayBar::new(self.document.clone(), speed, self.mine, self.dark);
        self.speed = speed;
        self.duration = fresh.duration;
        self.stages = fresh.stages;
        self.prepared = fresh.prepared;
        self.seek(fraction * self.duration);
    }
}

impl AppState {
    /// Opens the replay of `document` (a part of the drawing), playing from the start.
    pub(super) fn open_replay_document(&mut self, document: Document) {
        let mut bar = ReplayBar::new(document, Speed::One, self.mine_hand, self.dark.get());
        bar.playing = true;
        bar.last = Some(Instant::now());
        self.replay_bar = Some(bar);
        self.modal = Modal::Replay;
        self.status = "Replaying the slide".into();
    }

    /// Opens the replay of the current drawing, playing from the start.
    pub fn open_replay(&mut self) {
        if self.gesture.is_some() || self.active_session.is_some() || self.modal != Modal::None {
            return;
        }
        let mut bar = ReplayBar::new(
            self.store.document.clone(),
            Speed::One,
            self.mine_hand,
            self.dark.get(),
        );
        bar.playing = true;
        bar.last = Some(Instant::now());
        self.replay_bar = Some(bar);
        self.modal = Modal::Replay;
        self.status = "Replaying the drawing".into();
    }

    pub fn close_replay(&mut self) {
        if self.replay_bar.take().is_some() {
            self.modal = Modal::None;
            self.status = "Replay closed".into();
        }
    }

    pub fn toggle_replay(&mut self) {
        let Some(bar) = self.replay_bar.as_mut() else {
            return;
        };
        if !bar.playing && bar.position >= bar.duration {
            bar.seek(0.0);
        }
        bar.playing = !bar.playing;
        bar.last = Some(Instant::now());
    }

    pub fn seek_replay(&mut self, seconds: f32) {
        if let Some(bar) = self.replay_bar.as_mut() {
            bar.seek(seconds);
        }
    }

    /// Turns the drawn app window on or off in the exported MP4.
    pub fn toggle_replay_ui(&mut self) {
        if let Some(bar) = self.replay_bar.as_mut() {
            bar.with_ui = !bar.with_ui;
            self.status = if bar.with_ui {
                "MP4 window frame on: a drawn frame, not a screen recording".into()
            } else {
                "MP4 shows the drawing alone".into()
            };
        }
    }

    pub fn set_replay_speed(&mut self, speed: Speed) {
        if let Some(bar) = self.replay_bar.as_mut() {
            bar.set_speed(speed);
        }
    }

    /// Moves the replay on by the time since the last frame, while it plays.
    pub(super) fn tick_replay(&mut self) -> bool {
        let Some(bar) = self.replay_bar.as_mut() else {
            return false;
        };
        if !bar.playing {
            return false;
        }
        let now = Instant::now();
        let dt = bar
            .last
            .map_or(0.0, |last| now.duration_since(last).as_secs_f32());
        bar.last = Some(now);
        bar.advance(dt);
        true
    }

    /// Asks where to save the replay as an MP4, then renders it in a child process.
    pub fn export_replay_mp4(&mut self, tx: &mut Tx) {
        let Some(bar) = self.replay_bar.as_ref() else {
            return;
        };
        let document = bar.document.clone();
        let with_ui = bar.with_ui;
        let seconds = bar.speed.target().unwrap_or(bar.duration).max(2.0);
        tx.save_file(
            FileDialogOptions {
                title: "Export replay".into(),
                file_name: Some("drawing-replay.mp4".into()),
                ..Default::default()
            }
            .filter("MP4 video", &["mp4"]),
            move |s: &mut AppState, result, _| match result {
                Ok(Some(path)) => {
                    if path.exists() {
                        s.error = Some(
                            "Choose a new MP4 file to avoid overwriting an existing file.".into(),
                        );
                        return;
                    }
                    let tx = s.tx.clone();
                    let waker = s.waker.clone();
                    s.status = "Rendering reconstructed replay…".into();
                    let document = document.clone();
                    std::thread::spawn(move || {
                        let result = render_mp4(&document, seconds, with_ui, &path);
                        let _ = tx.send(crate::ai::Event::Exported(result));
                        crate::ai::wake(&waker);
                    });
                }
                Ok(None) => {}
                Err(e) => s.error = Some(e.to_string()),
            },
        );
    }
}

/// Renders the replay with the app itself, as the MCP renderer does: a child process writes the
/// video and the result is moved into place.
fn render_mp4(
    document: &Document,
    seconds: f32,
    with_ui: bool,
    out: &Path,
) -> Result<PathBuf, String> {
    let directory = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("opendraw-export");
    std::fs::create_dir_all(&directory).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o700))
            .map_err(|e| e.to_string())?;
    }
    let id = uuid::Uuid::new_v4().simple().to_string();
    let scene = directory.join(format!("{id}.json"));
    let part = directory.join(format!("{id}.mp4"));
    let mut staged = document.clone();
    if with_ui {
        // The window draws the drawing under its toolbar, so the view is fitted to what is free.
        let frame = crate::canvas_api::render::chrome::frame(
            document,
            crate::canvas_api::render::chrome::WINDOW,
        );
        staged.viewport.zoom = frame.scale;
        staged.viewport.pan_x = -frame.world[0] * frame.scale;
        staged.viewport.pan_y = -frame.world[1] * frame.scale;
    }
    std::fs::write(
        &scene,
        serde_json::to_vec(&staged).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    let frames = (seconds * 30.0).ceil() as usize;
    let mut command =
        std::process::Command::new(std::env::current_exe().map_err(|e| e.to_string())?);
    command
        .arg("--headless-document")
        .arg(&scene)
        .args(["--replay", "--replay-duration"])
        .arg((seconds - 0.5).max(1.0).to_string())
        .arg("--replay-tip")
        .arg("--video")
        .arg(&part)
        .args(["--fps", "30", "--frames"])
        .arg(frames.to_string())
        .args(["--size", "1280x800", "--scale", "1", "--theme", "light"]);
    if !with_ui {
        // The drawing alone, fitted. The window around it is an option.
        command.args(["--canvas-only", "--fit", "--plain"]);
    }
    let jobs = crate::canvas_api::segments::default_jobs();
    if jobs > 1 && !with_ui {
        command.args(["--video-jobs", &jobs.to_string()]);
    }
    let status = command.status();
    let _ = std::fs::remove_file(&scene);
    let ok = status.map_err(|e| e.to_string())?.success();
    if !ok {
        let _ = std::fs::remove_file(&part);
        return Err("The replay could not be rendered as a video.".into());
    }
    std::fs::rename(&part, out)
        .or_else(|_| {
            std::fs::copy(&part, out)
                .map(|_| ())
                .and_then(|()| std::fs::remove_file(&part))
        })
        .map_err(|e| e.to_string())?;
    Ok(out.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::Element;

    fn stroked() -> Document {
        let mut doc = Document::default();
        let mut e = Element::new("freehand", 100.0, 100.0);
        e.points = vec![[0.0, 0.0], [100.0, 0.0], [100.0, 100.0], [0.0, 100.0]];
        doc.elements.push(e);
        doc
    }

    #[test]
    fn playing_advances_to_the_end_then_stops() {
        let mut bar = ReplayBar::new(stroked(), Speed::One, None, false);
        assert!(bar.duration > 0.0);
        bar.playing = true;
        bar.advance(bar.duration / 2.0);
        assert!((bar.position - bar.duration / 2.0).abs() < 1e-3);
        bar.advance(bar.duration);
        assert_eq!(bar.position, bar.duration);
        assert!(!bar.playing);
    }

    #[test]
    fn the_frame_is_the_moment_at_the_position_and_the_last_is_the_drawing() {
        let doc = stroked();
        let mut bar = ReplayBar::new(doc.clone(), Speed::One, None, false);
        bar.seek(bar.duration * 0.5);
        assert_eq!(
            bar.frame,
            replay::moment(&doc, bar.position, Speed::One.target(), true)
        );
        bar.seek(bar.duration);
        assert_eq!(bar.frame, doc);
    }

    #[test]
    fn a_faster_pace_is_shorter_and_keeps_the_place_in_the_drawing() {
        let mut bar = ReplayBar::new(stroked(), Speed::One, None, false);
        bar.seek(bar.duration / 2.0);
        bar.set_speed(Speed::Two);
        assert!(bar.duration < 8.0);
        assert!((bar.position / bar.duration - 0.5).abs() < 1e-3);
    }

    #[test]
    fn calibrated_hand_is_used_for_replay_and_survives_speed_changes() {
        let mut doc = stroked();
        doc.elements[0].hand = Some(crate::scene::Hand::Mine);
        let taught = crate::ink::HandProfile {
            wobble: 3.2,
            ..crate::ink::profile(crate::scene::Hand::Sketch)
        };
        let mut bar = ReplayBar::new(doc.clone(), Speed::One, Some(taught), false);
        bar.seek(3.0);
        assert_eq!(
            bar.frame,
            replay::moment_with(&doc, 3.0, Speed::One.target(), true, Some(&taught))
        );
        bar.set_speed(Speed::Two);
        assert_eq!(
            bar.frame,
            replay::moment_with(&doc, bar.position, Speed::Two.target(), true, Some(&taught))
        );
    }
}
