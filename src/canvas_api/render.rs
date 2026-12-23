//! Pictures and videos from a child process of this same program, so a renderer problem can never
//! take the editor or the service down.
use super::geometry;
use super::look::Frame;
use super::{Host, ImageSource, LookRequest, look};
use crate::export::spec::Motion;
use crate::scene::{Document, arrow_points, valid_asset};
use crate::scene_frame::{NarrationCue, NarrationTiming};
use crate::scene_plan::ScenePlan;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};
use uuid::Uuid;

pub mod chrome;

const PICTURE_TIMEOUT: Duration = Duration::from_secs(60);
pub(crate) const VIDEO_TIMEOUT: Duration = Duration::from_secs(900);
/// The mux and the narration track build after a video renders.
const MUX_TIMEOUT: Duration = Duration::from_secs(120);
/// Renders at once. Each one is a process with its own GPU device.
const SLOTS: usize = 2;
pub const FPS: u32 = 30;
/// Every normalized narration clip is 48 kHz mono signed 16-bit PCM.
const NARRATION_RATE: u32 = 48_000;

/// One synthesized scene narration clip: the normalized 48 kHz mono WAV and its spoken length.
#[derive(Clone, Debug, PartialEq)]
pub struct NarrationClip {
    /// The id of the scene the words belong to.
    pub scene: String,
    pub path: PathBuf,
    pub seconds: f32,
}

/// Narration and subtitle outputs for a video export. Clips are synthesized by the caller; this
/// module builds the silent-padded audio track, muxes it and writes caption files.
#[derive(Clone, Debug, PartialEq)]
pub struct Narration {
    pub clips: Vec<NarrationClip>,
    /// Silence before a scene's narration starts, seconds.
    pub lead_in: f32,
    /// Silence kept after it ends before the next scene moves, seconds.
    pub tail: f32,
    /// Burn the active caption into video frames.
    pub burn: bool,
    /// Add a `mov_text` subtitle track to the MP4.
    pub track: bool,
    /// Write `.srt` and `.vtt` files beside the MP4.
    pub files: bool,
}

impl Default for Narration {
    fn default() -> Self {
        Self {
            clips: Vec::new(),
            lead_in: 0.4,
            tail: 0.6,
            burn: false,
            track: false,
            files: false,
        }
    }
}

impl Narration {
    /// Scene id to `lead_in + clip seconds + tail`: the time the plan reserves for each scene.
    pub fn scene_durations(&self) -> BTreeMap<String, f32> {
        let mut out = BTreeMap::new();
        for clip in &self.clips {
            if clip.scene.is_empty() || !clip.seconds.is_finite() {
                continue;
            }
            out.insert(
                clip.scene.clone(),
                self.lead_in.max(0.0) + clip.seconds.max(0.0) + self.tail.max(0.0),
            );
        }
        out
    }
}

/// Narration timing written for the render child and kept for the mux after it returns.
struct PreparedNarration {
    timing_path: PathBuf,
    timing: NarrationTiming,
    /// `(start seconds, normalized clip)` in scene order.
    clips: Vec<(f32, PathBuf)>,
    duration: f32,
    files: bool,
    track: bool,
}

/// The renderer writes SVG and PDF through its --export flag (src/export/files.rs).
const SVG_EXPORT: bool = true;

static RUNNING: Mutex<usize> = Mutex::new(0);
static FREED: Condvar = Condvar::new();

struct Slot;
impl Slot {
    fn take(limit: Duration) -> Result<Self, String> {
        let start = Instant::now();
        let mut running = RUNNING.lock().map_err(|_| "Renderer unavailable")?;
        while *running >= SLOTS {
            let left = limit
                .checked_sub(start.elapsed())
                .ok_or("The renderer is busy; try again shortly")?;
            running = FREED
                .wait_timeout(running, left)
                .map_err(|_| "Renderer unavailable")?
                .0;
        }
        *running += 1;
        Ok(Slot)
    }
}
impl Drop for Slot {
    fn drop(&mut self) {
        if let Ok(mut running) = RUNNING.lock() {
            *running = running.saturating_sub(1);
        }
        FREED.notify_one();
    }
}

pub struct Shot<'a> {
    pub document: &'a Document,
    /// Folders to look for image assets in.
    pub assets: &'a [PathBuf],
    pub frame: Frame,
    pub dark: bool,
    /// A validated colour, or "none".
    pub paper: Option<&'a str>,
    /// Without the dot grid.
    pub plain: bool,
    pub grid: bool,
    pub only: &'a [String],
    /// The person's own hand, for `hand: "mine"`; the picture is drawn with it when given.
    pub mine: Option<&'a crate::ink::HandProfile>,
}

/// The document as it should be drawn. The frame is also put into the viewport, so the crop is right
/// even with a renderer that does not know --view.
fn staged(shot: &Shot) -> Document {
    let mut document = shot.document.clone();
    // The renderer reads this copy's images from the folder beside it (`Scene::write`), so it must
    // not say they are embedded: an embedding drawing's images would be looked up elsewhere.
    document.embed_assets = false;
    document.embedded_assets.clear();
    let f = shot.frame;
    document.viewport.zoom = f.scale.clamp(0.05, 10.0);
    document.viewport.pan_x = -f.world[0] * document.viewport.zoom;
    document.viewport.pan_y = -f.world[1] * document.viewport.zoom;
    if let Some(paper) = shot.paper.filter(|p| *p != "none") {
        document.meta.paper = Some(paper.to_owned());
    }
    if !shot.only.is_empty() {
        let routes: Vec<(String, Vec<[f32; 2]>)> = document
            .elements
            .iter()
            .filter(|e| e.kind == "arrow" && shot.only.contains(&e.id))
            .map(|e| (e.id.clone(), arrow_points(&document, e)))
            .collect();
        document.elements.retain(|e| shot.only.contains(&e.id));
        for e in &mut document.elements {
            e.parent = None;
            if let Some((_, points)) = routes.iter().find(|(id, _)| *id == e.id) {
                e.bindings = None;
                if let Some(b) = geometry::bounds(points) {
                    [e.x, e.y, e.w, e.h] = b;
                    e.points = points.iter().map(|p| [p[0] - b[0], p[1] - b[1]]).collect();
                }
            }
        }
    }
    document
}

/// A private copy of the scene and its images, removed when dropped.
struct Scene {
    path: PathBuf,
    assets: PathBuf,
}
impl Scene {
    fn write(shot: &Shot, directory: &Path) -> Result<Self, String> {
        let name = format!("render-{}", Uuid::new_v4().simple());
        let scene = Self {
            path: directory.join(format!("{name}.json")),
            assets: directory.join(format!("{name}.assets")),
        };
        let document = staged(shot);
        write_private(
            &scene.path,
            &serde_json::to_vec(&document).map_err(|e| e.to_string())?,
        )?;
        let names: Vec<&str> = document
            .elements
            .iter()
            .filter_map(|e| e.image.as_ref())
            .map(|i| i.asset.as_str())
            .filter(|a| valid_asset(a))
            .collect();
        if !names.is_empty() {
            private_directory(&scene.assets)?;
            for name in names {
                let to = scene.assets.join(name);
                if to.exists() {
                    continue;
                }
                if let Some(from) = shot
                    .assets
                    .iter()
                    .map(|d| d.join(name))
                    .find(|p| p.is_file())
                {
                    // The renderer refuses symlinks inside an asset folder.
                    fs::copy(&from, &to).map_err(|e| e.to_string())?;
                }
            }
        }
        Ok(scene)
    }
}
impl Drop for Scene {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
        let _ = fs::remove_dir_all(&self.assets);
    }
}

fn arguments(shot: &Shot, scene: &Path) -> Vec<OsString> {
    let f = shot.frame;
    let view = f.world.map(|n| n.to_string()).join(",");
    let mut args: Vec<OsString> =
        ["--headless-document".into(), scene.as_os_str().to_owned()].into();
    let mut add = |text: &str| args.push(text.into());
    add("--canvas-only");
    add("--view");
    add(&view);
    add("--size");
    add(&format!("{}x{}", f.px[0], f.px[1]));
    add("--scale");
    add("1");
    add("--theme");
    add(if shot.dark { "dark" } else { "light" });
    if let Some(paper) = shot.paper {
        add("--paper");
        add(paper);
    }
    if shot.plain {
        add("--plain");
    }
    if shot.grid {
        add("--grid-overlay");
    }
    if !shot.only.is_empty() {
        add("--only");
        add(&shot.only.join(","));
    }
    if let Some(hand) = shot.mine {
        add("--hand-json");
        add(&serde_json::to_string(hand).unwrap_or_default());
    }
    args
}

/// A short error for a renderer that failed or did not run. Its output can name local paths, so
/// the details go to the service's stderr and the caller gets only a generic message and a code.
pub fn render_error(what: &str, status: Option<i32>, stderr: &[u8]) -> String {
    let error = String::from_utf8_lossy(stderr);
    let tail: String = error
        .chars()
        .skip(error.chars().count().saturating_sub(500))
        .collect();
    eprintln!("crtalo: {what} failed (status {status:?}): {}", tail.trim());
    let code = status.map_or_else(|| "signal".to_owned(), |code| code.to_string());
    format!("{what} failed (code {code}). The details are in the service log.")
}

fn run(mut command: Command, out: &Path, timeout: Duration) -> Result<(), String> {
    command.env_remove("WAYLAND_DISPLAY").env_remove("DISPLAY");
    let result = crate::ai::output_with_timeout(&mut command, timeout).map_err(|e| {
        eprintln!("crtalo: rendering did not run: {e}");
        "Rendering did not run (code start). The details are in the service log.".to_owned()
    })?;
    if !result.status.success() || !out.is_file() {
        return Err(render_error(
            "Rendering",
            result.status.code(),
            &result.stderr,
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(out, fs::Permissions::from_mode(0o600)).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn program() -> Result<Command, String> {
    Ok(Command::new(
        crate::process::this_program().map_err(|e| e.to_string())?,
    ))
}

/// Writes one export request to `out`. Both the window and the headless service use this, so
/// a format, a crop or the app window is rendered by exactly one implementation.
pub fn export(
    shot: &Shot,
    request: &super::ExportRequest,
    out: &Path,
    directory: &Path,
) -> Result<(), String> {
    use super::ExportFormat;
    if request.chrome {
        return export_window(shot, request, out, directory);
    }
    match request.format {
        ExportFormat::Png => replace_private(out, &picture(shot, directory)?),
        ExportFormat::Svg => svg(shot, out, directory),
        ExportFormat::Pdf if request.pages.is_scenes() => pdf_pages(shot, request, out, directory),
        ExportFormat::Pdf => pdf(shot, out, directory),
        ExportFormat::Mp4 => video(
            shot,
            request.seconds,
            request.speed,
            request.show_tip,
            request.motion,
            out,
            directory,
            request.flow,
            request.narration.as_ref(),
        ),
        ExportFormat::Gif => gif(
            shot,
            request.seconds,
            request.speed,
            request.show_tip,
            request.motion,
            out,
            directory,
            request.flow,
            request.narration.as_ref(),
        ),
    }
}

/// The same formats around the whole app window. SVG and PDF are refused because the window is
/// drawn as pixels; the caller validates that before getting here.
fn export_window(
    shot: &Shot,
    request: &super::ExportRequest,
    out: &Path,
    directory: &Path,
) -> Result<(), String> {
    use super::ExportFormat;
    match request.format {
        ExportFormat::Png => {
            let events = &request.script;
            replace_private(out, &chrome::picture(shot, events, directory)?)
        }
        ExportFormat::Mp4 => chrome::video(
            shot,
            request.seconds,
            request.speed,
            request.show_tip,
            request.motion,
            request.flow,
            &request.script,
            out,
            directory,
            request.narration.as_ref(),
            true,
        ),
        ExportFormat::Gif => {
            let name = Uuid::new_v4().simple().to_string();
            let video = directory.join(format!("window-{name}.mp4"));
            let part = directory.join(format!("window-{name}.gif"));
            let result = chrome::video(
                shot,
                request.seconds,
                request.speed,
                request.show_tip,
                request.motion,
                request.flow,
                &request.script,
                &video,
                directory,
                request.narration.as_ref(),
                false,
            )
            .and_then(|()| mp4_to_gif(&video, &part, out));
            let _ = fs::remove_file(&video);
            let _ = fs::remove_file(&part);
            result
        }
        ExportFormat::Svg | ExportFormat::Pdf => {
            Err("The app window can be exported as PNG, MP4 or GIF, not SVG or PDF.".into())
        }
    }
}

/// PNG bytes of a frame.
pub fn picture(shot: &Shot, directory: &Path) -> Result<Vec<u8>, String> {
    let _slot = Slot::take(PICTURE_TIMEOUT)?;
    let scene = Scene::write(shot, directory)?;
    let out = scene.path.with_extension("png");
    let mut command = program()?;
    command
        .args(arguments(shot, &scene.path))
        .arg("--snap")
        .arg(&out)
        .args(["--frames", "1"]);
    let result = run(command, &out, PICTURE_TIMEOUT)
        .and_then(|()| fs::read(&out).map_err(|e| e.to_string()));
    let _ = fs::remove_file(&out);
    result
}

/// An H.264 replay with optional narration audio, a subtitle track and burned captions. With
/// `speed`, the drawing is paced by that multiplier and `seconds` is the exact length the caller
/// computed for it; otherwise `seconds` is a total length and its last half second holds the
/// finished drawing.
#[allow(clippy::too_many_arguments)]
pub fn video(
    shot: &Shot,
    seconds: f64,
    speed: Option<f32>,
    show_tip: bool,
    motion: Motion,
    out: &Path,
    directory: &Path,
    flow: bool,
    narration: Option<&Narration>,
) -> Result<(), String> {
    encode_video(
        shot, seconds, speed, show_tip, motion, out, directory, flow, narration, true,
    )
}

/// The shared video renderer. `with_audio` is false for a GIF's intermediate video: burned
/// captions still apply, but no audio track is built or muxed.
#[allow(clippy::too_many_arguments)]
fn encode_video(
    shot: &Shot,
    seconds: f64,
    speed: Option<f32>,
    show_tip: bool,
    motion: Motion,
    out: &Path,
    directory: &Path,
    flow: bool,
    narration: Option<&Narration>,
    with_audio: bool,
) -> Result<(), String> {
    let _slot = Slot::take(VIDEO_TIMEOUT)?;
    let scene = Scene::write(shot, directory)?;
    let part = scene.path.with_extension("mp4");
    let document = staged(shot);
    let (prepared, actual_seconds) =
        prepare_narration(shot, &document, motion, speed, seconds, narration, &part)?;
    let frames = (f64::from(actual_seconds) * f64::from(FPS)).ceil() as usize;
    let mut command = program()?;
    command.args(arguments(shot, &scene.path)).arg("--replay");
    match speed {
        Some(speed) => {
            command.args(["--replay-speed"]);
            command.arg(speed.to_string());
        }
        None => {
            command.args(["--replay-duration"]);
            // A scene plan already ends with its own hold; a fixed camera gets half a second on
            // the finished drawing instead.
            let duration = if motion.scenes {
                seconds
            } else {
                (seconds - 0.5).max(1.0)
            };
            command.arg(duration.to_string());
        }
    }
    command
        .arg("--video")
        .arg(&part)
        .args(["--fps", &FPS.to_string(), "--frames", &frames.to_string()])
        .args(motion.arguments());
    if let Some(prepared) = &prepared {
        command.arg("--replay-narration").arg(&prepared.timing_path);
    }
    if show_tip {
        command.arg("--replay-tip");
    }
    if !flow {
        command.args(["--replay-flow", "off"]);
    }
    // Long replays are drawn as segments by several processes; the join writes `part`.
    let jobs = super::segments::default_jobs();
    if jobs > 1 {
        command.args(["--video-jobs", &jobs.to_string()]);
    }
    let rendered = run(command, &part, VIDEO_TIMEOUT);
    let result = rendered.and_then(|()| {
        finish_narration(&part, out, prepared.as_ref(), with_audio)
            .and_then(|()| move_file(&part, out))
    });
    if let Some(prepared) = &prepared {
        let _ = fs::remove_file(&prepared.timing_path);
    }
    let _ = fs::remove_file(&part);
    result
}

/// The scene plan a narrated video is rendered from, when narration applies: a scene camera,
/// non-empty clips and a scene plan. Its duration is the video's length after narration stretches
/// the requested time to fit the speech.
#[allow(clippy::too_many_arguments)]
fn narrated_plan(
    document: &Document,
    motion: Motion,
    speed: Option<f32>,
    seconds: f64,
    frame: Frame,
    dark: bool,
    mine: Option<&crate::ink::HandProfile>,
    narration: &Narration,
) -> Option<ScenePlan> {
    if !motion.scenes {
        return None;
    }
    let durations = narration.scene_durations();
    if durations.is_empty() {
        return None;
    }
    let pace = match speed {
        Some(speed) => crate::replay::ReplayPace::Speed(speed),
        None => crate::replay::ReplayPace::Duration(seconds as f32),
    };
    let aspect =
        (frame.world[2] - frame.world[0]).max(1e-6) / (frame.world[3] - frame.world[1]).max(1e-6);
    ScenePlan::new(
        document,
        pace,
        motion.scene_hold,
        mine,
        dark,
        aspect,
        frame.px[0] as f32,
        motion.rest,
        motion.style,
        &durations,
    )
}

/// The length of a narrated video after its speech stretches the request, or None when narration
/// does not apply (no clips, no scene camera, or no scenes). Mirrors `prepare_narration`.
pub fn narrated_duration(
    shot: &Shot,
    motion: Motion,
    speed: Option<f32>,
    seconds: f64,
    narration: Option<&Narration>,
) -> Option<f32> {
    let narration = narration.filter(|n| !n.clips.is_empty())?;
    let document = staged(shot);
    narrated_plan(
        &document, motion, speed, seconds, shot.frame, shot.dark, shot.mine, narration,
    )
    .map(|plan| plan.duration())
}

/// Writes the child's narration timing file, and returns its clip placements and the video's
/// actual duration, which narration may have stretched past the requested length.
#[allow(clippy::too_many_arguments)]
fn prepare_narration(
    shot: &Shot,
    document: &Document,
    motion: Motion,
    speed: Option<f32>,
    seconds: f64,
    narration: Option<&Narration>,
    part: &Path,
) -> Result<(Option<PreparedNarration>, f32), String> {
    let Some(narration) = narration.filter(|n| !n.clips.is_empty()) else {
        return Ok((None, seconds as f32));
    };
    let Some(plan) = narrated_plan(
        document, motion, speed, seconds, shot.frame, shot.dark, shot.mine, narration,
    ) else {
        return Ok((None, seconds as f32));
    };
    let durations = narration.scene_durations();
    let scene_list = crate::scenes::scenes(document);
    let mut cues = Vec::new();
    for (scene_id, start) in plan.narration_starts() {
        let Some(clip) = narration.clips.iter().find(|c| c.scene == scene_id) else {
            continue;
        };
        let Some(text) = scene_list
            .iter()
            .find(|s| s.id == scene_id)
            .and_then(|s| s.narration.as_deref())
        else {
            continue;
        };
        for cue in crate::voice::cues(text, start, clip.seconds) {
            cues.push(NarrationCue {
                start: cue.start,
                end: cue.end,
                text: cue.text,
            });
        }
    }
    let timing = NarrationTiming {
        scenes: durations,
        cues,
        burned: narration.burn,
    };
    // Every export gets its own timing file: two narrated renders may share one directory.
    let timing_path = part.with_file_name(format!("narration-{}.json", Uuid::new_v4().simple()));
    replace_private(
        &timing_path,
        &serde_json::to_vec(&timing).map_err(|e| e.to_string())?,
    )?;
    let clips: Vec<(f32, PathBuf)> = plan
        .narration_starts()
        .into_iter()
        .filter_map(|(scene_id, start)| {
            narration
                .clips
                .iter()
                .find(|c| c.scene == scene_id)
                .map(|c| (start, c.path.clone()))
        })
        .collect();
    let duration = plan.duration();
    Ok((
        Some(PreparedNarration {
            timing_path,
            timing,
            clips,
            duration,
            files: narration.files,
            track: narration.track,
        }),
        duration,
    ))
}

/// Writes subtitle files, the narration track and the muxed MP4 over `part`.
fn finish_narration(
    part: &Path,
    out: &Path,
    prepared: Option<&PreparedNarration>,
    with_audio: bool,
) -> Result<(), String> {
    if !with_audio {
        return Ok(());
    }
    let Some(prepared) = prepared else {
        return Ok(());
    };
    if prepared.files {
        write_subtitle_files(out, &prepared.timing.cues)?;
    }
    if prepared.clips.is_empty() {
        return Ok(());
    }
    let wav = part.with_extension("narration.wav");
    build_audio_track(&wav, prepared.duration, &prepared.clips)?;
    let srt = if prepared.track && !prepared.timing.cues.is_empty() {
        let path = part.with_extension("cues.srt");
        write_subtitles(&path, &srt_text(&prepared.timing.cues))?;
        Some(path)
    } else {
        None
    };
    let muxed = part.with_extension("muxed.mp4");
    let result = (|| -> Result<(), String> {
        let program = crate::voice::normalize::ffmpeg().map_err(|e| e.to_string())?;
        let mut command = Command::new(program);
        command
            .args(["-v", "error", "-y", "-i"])
            .arg(part)
            .arg("-i")
            .arg(&wav);
        if let Some(srt) = &srt {
            command.arg("-i").arg(srt);
        }
        command.args(["-map", "0:v", "-map", "1:a"]);
        if srt.is_some() {
            command.args(["-map", "2:s"]);
        }
        command.args(["-c:v", "copy", "-c:a", "aac", "-b:a", "160k"]);
        if srt.is_some() {
            command.args(["-c:s", "mov_text", "-metadata:s:s:0", "language=und"]);
        }
        command
            .args(["-movflags", "+faststart", "-shortest"])
            .arg(&muxed);
        run(command, &muxed, MUX_TIMEOUT)?;
        fs::rename(&muxed, part).map_err(|e| e.to_string())
    })();
    let _ = fs::remove_file(&wav);
    if let Some(srt) = &srt {
        let _ = fs::remove_file(srt);
    }
    let _ = fs::remove_file(&muxed);
    result
}

/// Builds the silent-padded narration track: `duration` seconds of 48 kHz mono s16 silence with
/// each normalized clip copied in at its scene's speech start.
fn build_audio_track(path: &Path, duration: f32, clips: &[(f32, PathBuf)]) -> Result<(), String> {
    let total = (f64::from(duration.max(0.0)) * f64::from(NARRATION_RATE)).ceil() as usize;
    let mut samples = vec![0i16; total.max(1)];
    for (start, clip) in clips {
        let clip_samples = read_wav_mono_48k(clip)?;
        let offset = (start.max(0.0) * NARRATION_RATE as f32).round() as usize;
        for (i, sample) in clip_samples.into_iter().enumerate() {
            if let Some(slot) = offset.checked_add(i).and_then(|i| samples.get_mut(i)) {
                *slot = sample;
            }
        }
    }
    let mut bytes = Vec::with_capacity(44 + samples.len() * 2);
    let data_bytes = (samples.len() * 2) as u32;
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&NARRATION_RATE.to_le_bytes());
    bytes.extend_from_slice(&(NARRATION_RATE * 2).to_le_bytes());
    bytes.extend_from_slice(&2u16.to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&data_bytes.to_le_bytes());
    for sample in samples {
        bytes.extend_from_slice(&sample.to_le_bytes());
    }
    fs::write(path, bytes).map_err(|e| format!("Cannot write {}: {e}", path.display()))
}

/// Reads the PCM samples of a normalized 48 kHz mono 16-bit WAV.
fn read_wav_mono_48k(path: &Path) -> Result<Vec<i16>, String> {
    let bytes = fs::read(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(format!("{} is not a WAV file", path.display()));
    }
    let mut at = 12usize;
    let mut rate = 0u32;
    let mut channels = 0u16;
    let mut bits = 0u16;
    let mut data: Option<&[u8]> = None;
    while at + 8 <= bytes.len() {
        let id = &bytes[at..at + 4];
        let size = u32::from_le_bytes([bytes[at + 4], bytes[at + 5], bytes[at + 6], bytes[at + 7]])
            as usize;
        let body_start = at + 8;
        let body_end = body_start.saturating_add(size).min(bytes.len());
        let body = &bytes[body_start..body_end];
        if id == b"fmt " && body.len() >= 16 {
            channels = u16::from_le_bytes([body[2], body[3]]);
            rate = u32::from_le_bytes([body[4], body[5], body[6], body[7]]);
            bits = u16::from_le_bytes([body[14], body[15]]);
        } else if id == b"data" {
            data = Some(body);
            break;
        }
        at = body_start.saturating_add(size + (size % 2));
    }
    if rate != NARRATION_RATE || channels != 1 || bits != 16 {
        return Err(format!(
            "{} is not a normalized 48 kHz mono 16-bit WAV",
            path.display()
        ));
    }
    let data = data.ok_or_else(|| format!("{} has no WAV audio data", path.display()))?;
    Ok(data
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| i16::from_le_bytes(*pair))
        .collect())
}

fn srt_time(seconds: f32) -> String {
    let ms = (seconds.max(0.0) * 1000.0).round() as u64;
    let (h, m, s, ms) = (
        ms / 3_600_000,
        (ms / 60_000) % 60,
        (ms / 1000) % 60,
        ms % 1000,
    );
    format!("{h:02}:{m:02}:{s:02},{ms:03}")
}

fn srt_text(cues: &[NarrationCue]) -> String {
    let mut out = String::new();
    for (i, cue) in cues.iter().enumerate() {
        out.push_str(&format!(
            "{}\n{} --> {}\n{}\n\n",
            i + 1,
            srt_time(cue.start),
            srt_time(cue.end),
            cue.text
        ));
    }
    out
}

fn vtt_text(cues: &[NarrationCue]) -> String {
    let mut out = String::from("WEBVTT\n\n");
    for cue in cues {
        out.push_str(&format!(
            "{} --> {}\n{}\n\n",
            srt_time(cue.start).replace(',', "."),
            srt_time(cue.end).replace(',', "."),
            cue.text
        ));
    }
    out
}

fn write_subtitles(path: &Path, text: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    fs::write(path, text).map_err(|e| format!("Cannot write {}: {e}", path.display()))
}

/// Writes `<name>.srt` and `<name>.vtt` beside the MP4.
fn write_subtitle_files(out: &Path, cues: &[NarrationCue]) -> Result<(), String> {
    if cues.is_empty() {
        return Ok(());
    }
    write_subtitles(&out.with_extension("srt"), &srt_text(cues))?;
    write_subtitles(&out.with_extension("vtt"), &vtt_text(cues))
}

/// A replay as GIF, made from the video without an audio track.
#[allow(clippy::too_many_arguments)]
pub fn gif(
    shot: &Shot,
    seconds: f64,
    speed: Option<f32>,
    show_tip: bool,
    motion: Motion,
    out: &Path,
    directory: &Path,
    flow: bool,
    narration: Option<&Narration>,
) -> Result<(), String> {
    let name = Uuid::new_v4().simple().to_string();
    let video_path = directory.join(format!("render-{name}.mp4"));
    let part = directory.join(format!("render-{name}.gif"));
    let result = encode_video(
        shot,
        seconds,
        speed,
        show_tip,
        motion,
        &video_path,
        directory,
        flow,
        narration,
        false,
    )
    .and_then(|()| mp4_to_gif(&video_path, &part, out));
    let _ = fs::remove_file(&video_path);
    let _ = fs::remove_file(&part);
    result
}

/// Converts a finished video to a GIF at `part`, then moves it to `out`.
pub(crate) fn mp4_to_gif(video_path: &Path, part: &Path, out: &Path) -> Result<(), String> {
    let mut command = Command::new("ffmpeg");
    command
        .args(["-v", "error", "-y", "-i"])
        .arg(video_path)
        .args(["-vf", "fps=15,scale='min(800,iw)':-2:flags=lanczos,split[a][b];[a]palettegen=max_colors=128[p];[b][p]paletteuse=dither=bayer:bayer_scale=4"])
        .arg(part);
    run(command, part, VIDEO_TIMEOUT)?;
    move_file(part, out)
}

/// The single hook for SVG export, through the renderer's --export flag.
pub fn svg(shot: &Shot, out: &Path, directory: &Path) -> Result<(), String> {
    vector(shot, out, directory, "svg")
}

/// The same frame as `svg`, written as a PDF by the renderer's --export flag.
pub fn pdf(shot: &Shot, out: &Path, directory: &Path) -> Result<(), String> {
    vector(shot, out, directory, "pdf")
}

/// A PDF with one page per scene, written by one renderer process. Each page is what presentation
/// mode shows for its scene. A PDF takes longer with more pages, so the time allowed grows with them.
fn pdf_pages(
    shot: &Shot,
    request: &super::ExportRequest,
    out: &Path,
    directory: &Path,
) -> Result<(), String> {
    if !SVG_EXPORT {
        return Err(
            "Vector export is not available yet in this build. Export png, mp4 or gif.".into(),
        );
    }
    let pages = crate::export::pages::plan(shot.document, request.page_size, request.page_scale)?;
    let timeout = PICTURE_TIMEOUT * pages.len().max(1) as u32;
    let _slot = Slot::take(timeout)?;
    let scene = Scene::write(shot, directory)?;
    let part = scene.path.with_extension("pdf");
    let mut command = program()?;
    command
        .args(pages_arguments(shot, request, &scene.path))
        .arg("--export")
        .arg(&part);
    let result = run(command, &part, timeout).and_then(|()| move_file(&part, out));
    let _ = fs::remove_file(&part);
    result
}

/// The renderer's flags for a PDF with a page per scene. The frame's view and size are not passed:
/// each page has its own, and the request's size and scale apply to every page.
fn pages_arguments(shot: &Shot, request: &super::ExportRequest, scene: &Path) -> Vec<OsString> {
    let mut args: Vec<OsString> =
        ["--headless-document".into(), scene.as_os_str().to_owned()].into();
    let mut add = |text: &str| args.push(text.into());
    add("--theme");
    add(if shot.dark { "dark" } else { "light" });
    if let Some(paper) = shot.paper {
        add("--paper");
        add(paper);
    }
    add("--pdf-pages");
    add("scenes");
    if let Some([w, h]) = request.page_size {
        add("--size");
        add(&format!("{w}x{h}"));
    }
    if let Some(scale) = request.page_scale {
        add("--pdf-scale");
        add(&scale.to_string());
    }
    if let Some(hand) = shot.mine {
        add("--hand-json");
        add(&serde_json::to_string(hand).unwrap_or_default());
    }
    args
}

/// A vector file of the frame: the child process writes `extension` at `out`.
fn vector(shot: &Shot, out: &Path, directory: &Path, extension: &str) -> Result<(), String> {
    if !SVG_EXPORT {
        return Err(
            "Vector export is not available yet in this build. Export png, mp4 or gif.".into(),
        );
    }
    let _slot = Slot::take(PICTURE_TIMEOUT)?;
    let scene = Scene::write(shot, directory)?;
    let part = scene.path.with_extension(extension);
    let mut command = program()?;
    command
        .args(arguments(shot, &scene.path))
        .arg("--export")
        .arg(&part);
    let result = run(command, &part, PICTURE_TIMEOUT).and_then(|()| move_file(&part, out));
    let _ = fs::remove_file(&part);
    result
}

/// Stores image bytes under their hash and returns the asset name.
pub fn store_asset(directory: &Path, bytes: &[u8], extension: &str) -> Result<String, String> {
    let hash = Sha256::digest(bytes);
    let hex: String = hash.iter().map(|b| format!("{b:02x}")).collect();
    let name = format!("sha256-{hex}.{extension}");
    if !valid_asset(&name) {
        return Err("Unsupported image type".into());
    }
    private_directory(directory)?;
    let path = directory.join(&name);
    if path.is_file() {
        return Ok(name);
    }
    let temp = directory.join(format!(".{}.tmp", Uuid::new_v4().simple()));
    write_private(&temp, bytes)?;
    fs::rename(&temp, &path).map_err(|e| e.to_string())?;
    Ok(name)
}

pub fn read_asset(directories: &[PathBuf], name: &str) -> Result<Vec<u8>, String> {
    if !valid_asset(name) {
        return Err("Unknown image".into());
    }
    let path = directories
        .iter()
        .map(|d| d.join(name))
        .chain(std::iter::once(crate::assets::embedded_folder().join(name)))
        .find(|p| p.is_file())
        .ok_or("The image file is missing")?;
    read_limited(&path)
}

fn read_limited(path: &Path) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let mut bytes = Vec::new();
    fs::File::open(path)
        .map_err(|e| format!("Cannot read the image: {e}"))?
        .take(look::MAX_SOURCE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("Cannot read the image: {e}"))?;
    if bytes.len() > look::MAX_SOURCE_BYTES {
        return Err(format!(
            "The image is larger than {} MB",
            look::MAX_SOURCE_BYTES / 1_000_000
        ));
    }
    Ok(bytes)
}

/// Reads an image a chat pointed at. Only regular files that decode as images are returned, so this
/// cannot be used to read anything else.
pub fn read_image_file(path: &Path) -> Result<Vec<u8>, String> {
    if !path.is_absolute() {
        return Err("The image path must be absolute".into());
    }
    let link = fs::symlink_metadata(path).map_err(|_| "Cannot read that image".to_string())?;
    if !link.file_type().is_file() {
        return Err("That path is not a regular file".into());
    }
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(0o400000); // O_NOFOLLOW: do not follow a link swapped in after lstat.
    }
    let file = options
        .open(path)
        .map_err(|_| "Cannot read that image".to_string())?;
    let metadata = file
        .metadata()
        .map_err(|_| "Cannot read that image".to_string())?;
    if !metadata.is_file() {
        return Err("That path is not a regular file".into());
    }
    if metadata.len() > look::MAX_SOURCE_BYTES as u64 {
        return Err(format!(
            "The image is larger than {} MB",
            look::MAX_SOURCE_BYTES / 1_000_000
        ));
    }
    use std::io::Read;
    let mut bytes = Vec::new();
    file.take(look::MAX_SOURCE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("Cannot read the image: {e}"))?;
    if bytes.len() > look::MAX_SOURCE_BYTES {
        return Err("The image is too large".into());
    }
    look::decode(&bytes).map(|_| bytes)
}

const REFUSED: &str = "That image path is not allowed. Give an image file outside hidden folders and Crtalo's own folders, or send the image as base64.";

/// The place a model may name an image file, checked before anything is read. The path must be
/// absolute, must not have a hidden folder (a name starting with a dot) in it either as written or
/// after links are followed, and must not lie in one of Crtalo's private folders (`private`)
/// other than the drawing's own folder `own` and its project drawings folder `project`, when given. Errors never repeat the path.
pub fn allowed_image_path(
    path: &Path,
    own: &Path,
    project: Option<&Path>,
    private: &[PathBuf],
) -> Result<PathBuf, String> {
    if !path.is_absolute() {
        return Err("The image path must be absolute".into());
    }
    // The drawing's own folder is always allowed, even when it lives under a hidden folder
    // such as ~/.local/share, and so is the project's folder of drawings. Everything else under a
    // hidden folder is refused, and that is decided before the path is resolved, so a refusal says
    // nothing about what exists there.
    let own = fs::canonicalize(own).unwrap_or_else(|_| own.to_path_buf());
    let project =
        project.map(|folder| fs::canonicalize(folder).unwrap_or_else(|_| folder.to_path_buf()));
    let inside = |p: &Path| {
        p.starts_with(&own) || project.as_ref().is_some_and(|folder| p.starts_with(folder))
    };
    if hidden(path) && !inside(path) {
        return Err(REFUSED.into());
    }
    let resolved =
        fs::canonicalize(path).map_err(|_| "No image file is at that path".to_string())?;
    let in_own = inside(&resolved);
    if !in_own && (hidden(&resolved) || private.iter().any(|folder| resolved.starts_with(folder))) {
        return Err(REFUSED.into());
    }
    let metadata =
        fs::metadata(&resolved).map_err(|_| "No image file is at that path".to_string())?;
    if !metadata.is_file() {
        return Err("That path is not a regular file".into());
    }
    Ok(resolved)
}

/// Whether any folder in the path starts with a dot: `.ssh`, `.config`, `.local`.
fn hidden(path: &Path) -> bool {
    path.components().any(|c| {
        matches!(c, std::path::Component::Normal(name) if name.to_string_lossy().starts_with('.'))
    })
}

/// Crtalo's own config, state and job folders, and the account folders that hold other apps'
/// data on macOS and Windows, resolved as the app resolves them.
fn private_folders() -> Vec<PathBuf> {
    let dirs = crate::paths::current();
    let env = crate::paths::PathEnv::current();
    crate::paths::private_folders(&env, crate::paths::Platform::current(), &dirs)
        .into_iter()
        .map(|folder| fs::canonicalize(&folder).unwrap_or(folder))
        .collect()
}

pub fn private_directory(path: &Path) -> Result<(), String> {
    fs::create_dir_all(path).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Writes a new file only its owner can read.
pub fn write_private(path: &Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path).map_err(|e| e.to_string())?;
    file.write_all(bytes).map_err(|e| e.to_string())?;
    file.sync_all().map_err(|e| e.to_string())
}

/// Replaces a private file without ever leaving half of one.
pub fn replace_private(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = path.parent().ok_or("Missing directory")?;
    let temp = parent.join(format!(".{}.tmp", Uuid::new_v4().simple()));
    let result = write_private(&temp, bytes)
        .and_then(|()| fs::rename(&temp, path).map_err(|e| e.to_string()));
    let _ = fs::remove_file(&temp);
    result
}

/// Moves a rendered file to its destination, falling back to an atomic private copy when `from`
/// and `to` live on different filesystems (e.g. a tmpfs runtime directory and a user's folder).
pub(crate) fn move_file(from: &Path, to: &Path) -> Result<(), String> {
    match fs::rename(from, to) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::CrossesDevices => {
            let parent = to.parent().ok_or("Missing directory")?;
            let temp = parent.join(format!(".{}.tmp", Uuid::new_v4().simple()));
            let result = (|| -> Result<(), String> {
                let mut source = fs::File::open(from).map_err(|e| e.to_string())?;
                let mut options = fs::OpenOptions::new();
                options.write(true).create_new(true);
                #[cfg(unix)]
                {
                    use std::os::unix::fs::OpenOptionsExt;
                    options.mode(0o600);
                }
                let mut target = options.open(&temp).map_err(|e| e.to_string())?;
                std::io::copy(&mut source, &mut target).map_err(|e| e.to_string())?;
                target.sync_all().map_err(|e| e.to_string())?;
                drop(target);
                fs::rename(&temp, to).map_err(|e| e.to_string())
            })();
            if result.is_err() {
                let _ = fs::remove_file(&temp);
            } else {
                let _ = fs::remove_file(from);
            }
            result
        }
        Err(error) => Err(error.to_string()),
    }
}

/// The host used while a draft lives in this process: renders here, keeps new images in one folder
/// and collects what happened so it can be delivered after the call was accepted.
pub struct LocalHost {
    pub directory: PathBuf,
    /// Where new images go.
    pub assets: PathBuf,
    /// Whether a model may name image files on this computer.
    pub files: bool,
    pub readable: Vec<PathBuf>,
    /// The drawing's project folder of drawings (`<folder>/.crtalo/drawings`), when it has one.
    pub project: Option<PathBuf>,
    pub changes: Vec<super::Change>,
    pub looks: Vec<geometry::Rect>,
    /// The person's own hand, drawn for `hand: "mine"` in pictures for the model.
    pub mine: Option<crate::ink::HandProfile>,
    /// OpenCode settings, when image generation is enabled for this run.
    pub ai: Option<crate::ai::Settings>,
}

impl LocalHost {
    pub fn new(directory: PathBuf, assets: PathBuf, readable: &[PathBuf]) -> Self {
        Self {
            directory,
            assets,
            files: false,
            readable: readable.to_vec(),
            project: None,
            changes: Vec::new(),
            looks: Vec::new(),
            mine: crate::app::hand::saved(),
            ai: None,
        }
    }
}

impl Host for LocalHost {
    fn look(&mut self, request: &LookRequest) -> Result<Vec<u8>, String> {
        let mut assets = request.assets.to_vec();
        assets.push(self.assets.clone());
        picture(
            &Shot {
                document: request.document,
                assets: &assets,
                frame: request.frame,
                dark: request.dark,
                paper: request.paper.as_deref(),
                plain: true,
                grid: request.grid,
                only: &request.only,
                mine: self.mine.as_ref(),
            },
            &self.directory,
        )
    }
    fn read_image(&mut self, source: &ImageSource) -> Result<Vec<u8>, String> {
        match source {
            ImageSource::Bytes(bytes) => Ok(bytes.clone()),
            ImageSource::Asset(name) => {
                let mut folders = self.readable.clone();
                folders.push(self.assets.clone());
                read_asset(&folders, name)
            }
            ImageSource::Path(path) if self.files => {
                let allowed = allowed_image_path(
                    path,
                    &self.directory,
                    self.project.as_deref(),
                    &private_folders(),
                )?;
                read_image_file(&allowed)
            }
            ImageSource::Path(_) => Err("Files cannot be read here".into()),
        }
    }
    fn place_image(&mut self, bytes: &[u8], extension: &str) -> Result<String, String> {
        store_asset(&self.assets, bytes, extension)
    }
    fn strokes_added(&mut self, change: &super::Change) {
        self.changes.push(change.clone());
    }
    fn looked(&mut self, world: geometry::Rect) {
        self.looks.push(world);
    }
    fn generate_image(&mut self, request: &super::GenerateImageRequest) -> Result<Vec<u8>, String> {
        let settings = self
            .ai
            .as_ref()
            .ok_or("Image generation is not available here")?;
        crate::ai::generate_image(settings, Some(&self.directory), request)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{Bindings, Element};

    fn scratch(name: &str) -> PathBuf {
        // Hidden folders are refused, so the scratch folder must not be under one even when
        // TMPDIR points into ~/.cache.
        let base = std::env::temp_dir();
        let base = if hidden(&base) {
            PathBuf::from("/tmp")
        } else {
            base
        };
        let root = base.join(format!("crtalo-paths-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        root
    }

    #[cfg(unix)]
    fn png_at(path: &Path) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let bytes = super::super::look::encode(&image::RgbaImage::new(2, 2)).unwrap();
        fs::write(path, bytes).unwrap();
    }

    #[test]
    fn the_shared_export_refuses_a_vector_of_the_app_window_without_rendering() {
        let document = Document::default();
        let shot = Shot {
            document: &document,
            assets: &[],
            frame: Frame {
                world: [0.0, 0.0, 100.0, 100.0],
                px: [100, 100],
                scale: 1.0,
            },
            dark: false,
            paper: None,
            plain: true,
            grid: false,
            only: &[],
            mine: None,
        };
        let request = super::super::ExportRequest {
            format: super::super::ExportFormat::Svg,
            frame: shot.frame,
            dark: false,
            paper: None,
            seconds: 8.0,
            show_tip: false,
            chrome: true,
            script: Vec::new(),
            motion: Default::default(),
            speed: None,
            pages: Default::default(),
            page_size: None,
            page_scale: None,
            flow: true,
            narration: None,
        };
        let root = scratch("chrome-svg");
        let error = export(&shot, &request, &root.join("out.svg"), &root).unwrap_err();
        assert!(error.contains("PNG, MP4 or GIF"), "{error}");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn staging_an_export_keeps_redactions_and_sets_the_requested_frame() {
        let mut document = Document::default();
        let mut image = Element::new("image", 0.0, 0.0);
        image.image = Some(crate::scene::ImageData {
            asset: "sha256-test.png".into(),
            redact: vec![[0.0, 0.0, 0.5, 1.0]],
            ..crate::scene::ImageData::default()
        });
        document.elements.push(image);
        let frame = Frame {
            world: [10.0, 20.0, 400.0, 200.0],
            px: [800, 400],
            scale: 2.0,
        };
        let shot = Shot {
            document: &document,
            assets: &[],
            frame,
            dark: false,
            paper: Some("#ffffff"),
            plain: true,
            grid: false,
            only: &[],
            mine: None,
        };
        let staged = staged(&shot);
        assert_eq!(staged.viewport.zoom, 2.0);
        assert_eq!(staged.viewport.pan_x, -20.0);
        assert_eq!(staged.viewport.pan_y, -40.0);
        assert_eq!(
            staged.elements[0].image.as_ref().unwrap().redact,
            vec![[0.0, 0.0, 0.5, 1.0]],
            "the shared renderer must never drop a redaction"
        );
    }

    #[test]
    fn renderer_errors_keep_local_paths_out_of_the_reply() {
        let message = render_error(
            "Rendering",
            Some(3),
            b"thread 'main' panicked at /home/someone/.config/crtalo/x.rs:12",
        );
        assert_eq!(
            message,
            "Rendering failed (code 3). The details are in the service log."
        );
        assert!(!message.contains("/home"));
        assert!(render_error("Rendering", None, b"").contains("code signal"));
        let missing = scratch("errors").join("nothing.png");
        let error = read_image_file(&missing).unwrap_err();
        assert!(
            !error.contains("nothing.png") && !error.contains("/tmp"),
            "{error}"
        );
    }

    #[test]
    fn a_project_drawings_folder_is_readable_for_place_and_nothing_else_is() {
        let root = scratch("project-images");
        let own = root.join("jobs/this-drawing");
        let drawings = root.join("proj/.crtalo/drawings");
        png_at(&drawings.join("export/x.png"));
        png_at(&root.join("proj/.secret/x.png"));
        let folders: Vec<PathBuf> = Vec::new();
        assert!(
            allowed_image_path(
                &drawings.join("export/x.png"),
                &own,
                Some(&drawings),
                &folders
            )
            .is_ok(),
            "the project's own export"
        );
        assert!(
            allowed_image_path(
                &root.join("proj/.secret/x.png"),
                &own,
                Some(&drawings),
                &folders
            )
            .is_err(),
            "another hidden folder in the project"
        );
        assert!(
            allowed_image_path(&drawings.join("export/x.png"), &own, None, &folders).is_err(),
            "without a project folder, a hidden export is refused"
        );
        fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn image_paths_must_be_plain_absolute_files_outside_private_folders() {
        let root = scratch("paths");
        let own = root.join("jobs/this-drawing");
        let private = root.join("config/crtalo");
        png_at(&root.join("pics/fox.png"));
        png_at(&root.join(".ssh/key.png"));
        png_at(&root.join(".hidden/secret.png"));
        png_at(&private.join("other-job/a.png"));
        png_at(&own.join("own.png"));
        fs::create_dir_all(root.join("pics/folder")).unwrap();
        let folders = [private.clone()];
        let check = |p: &Path| allowed_image_path(p, &own, None, &folders);

        // Plain files outside hidden and private folders are fine.
        assert!(check(&root.join("pics/fox.png")).is_ok());
        assert!(
            check(&own.join("own.png")).is_ok(),
            "the drawing's own folder"
        );
        // Relative paths, hidden folders and directories are refused.
        assert!(check(Path::new("pics/fox.png")).is_err());
        assert!(check(&root.join(".ssh/key.png")).is_err());
        assert!(check(&root.join("pics/folder")).is_err());
        // Another job's or the config folder is refused, and the message keeps the path out.
        let refused = check(&private.join("other-job/a.png")).unwrap_err();
        assert!(
            !refused.contains(root.to_string_lossy().as_ref()),
            "{refused}"
        );
        assert!(check(&private.join("other-job/a.png")).is_err());
        // The drawing's own folder is allowed even under a hidden parent (~/.local/share).
        let hidden_own = root.join(".local/share/crtalo/jobs/mine");
        png_at(&hidden_own.join("own.png"));
        assert!(
            allowed_image_path(&hidden_own.join("own.png"), &hidden_own, None, &folders).is_ok(),
            "own folder under a hidden parent"
        );
        assert!(
            allowed_image_path(
                &root.join(".local/share/other.png"),
                &hidden_own,
                None,
                &folders
            )
            .is_err()
        );
        // A link that leads into a hidden folder is refused after it is followed.
        std::os::unix::fs::symlink(root.join(".hidden/secret.png"), root.join("pics/link.png"))
            .unwrap();
        assert!(check(&root.join("pics/link.png")).is_err());
        // Missing files say so without the path.
        assert!(
            check(&root.join("pics/missing.png"))
                .unwrap_err()
                .contains("No image")
        );
        // A file that is not an image is refused by the reader.
        fs::write(root.join("pics/notes.txt"), "not a picture").unwrap();
        let resolved = check(&root.join("pics/notes.txt")).unwrap();
        assert!(read_image_file(&resolved).is_err());
        let _ = fs::remove_dir_all(&root);
    }

    fn shot(document: &Document, frame: Frame) -> Shot<'_> {
        Shot {
            document,
            assets: &[],
            frame,
            dark: false,
            paper: Some("#fbf8f1"),
            plain: true,
            grid: true,
            only: &[],
            mine: None,
        }
    }

    #[test]
    fn renders_are_explicit_about_view_size_theme_and_paper() {
        let document = Document::default();
        let f = look::frame([-40.0, 20.0, 600.0, 400.0], Some(1.0), 1000);
        let args: Vec<String> = arguments(&shot(&document, f), Path::new("/x/doc.json"))
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        let line = args.join(" ");
        assert!(line.contains("--view -40,20,600,400 --size 600x400 --scale 1 --theme light --paper #fbf8f1 --plain --grid-overlay"), "{line}");
        assert!(args[0] == "--headless-document" && args[2] == "--canvas-only");
    }

    #[test]
    fn a_render_of_a_single_file_drawing_finds_the_images_written_beside_its_scene() {
        // Every saved drawing embeds its images now. The renderer is handed a scene file with the
        // images copied beside it, and must look there, not in the shared embedded-image folder.
        let dir = scratch("render-embedded");
        let source = dir.join("source");
        fs::create_dir_all(&source).unwrap();
        let bytes = super::super::look::encode(&image::RgbaImage::new(2, 2)).unwrap();
        let name = crate::assets::name_for(&bytes, "png");
        fs::write(source.join(&name), &bytes).unwrap();
        let mut document = Document {
            embed_assets: true,
            ..Document::default()
        };
        let mut picture = Element::new("image", 0.0, 0.0);
        picture.image = Some(crate::scene::ImageData {
            asset: name.clone(),
            natural: [2.0, 2.0],
            ..Default::default()
        });
        document.elements.push(picture);
        let folders = [source];
        let mut s = shot(&document, look::frame([0.0, 0.0, 100.0, 100.0], None, 1000));
        s.assets = &folders;
        let scene = Scene::write(&s, &dir).unwrap();
        let written: Document = serde_json::from_slice(&fs::read(&scene.path).unwrap()).unwrap();
        let home = crate::assets::home_folder(&scene.path, written.embed_assets);
        assert_eq!(home, scene.assets);
        assert_eq!(fs::read(home.join(&name)).unwrap(), bytes);
        drop(scene);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn path_preview_keeps_d_intact_without_changing_the_document() {
        let mut document = Document::default();
        let mut element = Element::new("freehand", 100.0, 100.0);
        element.d = Some("M0 50 Q50 -50 100 50".into());
        document.elements.push(element);
        let frame = look::frame([0.0, 0.0, 400.0, 300.0], None, 1000);
        let staged = staged(&shot(&document, frame));
        assert_eq!(staged.elements[0].d, document.elements[0].d);
        assert!(staged.elements[0].points.is_empty());
        assert!(document.elements[0].points.is_empty());
    }

    #[test]
    fn the_viewport_fallback_shows_the_same_rectangle() {
        let mut document = Document::default();
        for (id, x) in [("a", 100.0), ("b", 500.0)] {
            let mut e = Element::new("rect", x, 100.0);
            e.id = id.into();
            document.elements.push(e);
        }
        let mut arrow = Element::new("arrow", 0.0, 0.0);
        arrow.id = "ab".into();
        arrow.points = vec![[0.0, 0.0], [1.0, 1.0]];
        arrow.bindings = Some(Bindings {
            start_id: Some("a".into()),
            end_id: Some("b".into()),
            ..Bindings::default()
        });
        document.elements.push(arrow);
        let f = look::frame([300.0, 200.0, 300.0, 200.0], Some(2.0), 1000);
        let only = vec!["ab".to_owned()];
        let mut s = shot(&document, f);
        s.only = &only;
        let out = staged(&s);
        out.validate().unwrap();
        let v = &out.viewport;
        assert_eq!(
            [(0.0 - v.pan_x) / v.zoom, (0.0 - v.pan_y) / v.zoom],
            [f.world[0], f.world[1]]
        );
        assert_eq!(out.elements.len(), 1);
        assert_eq!(
            out.elements[0].points,
            [[0.0, 0.0], [240.0, 0.0]],
            "bound ends stay where they were drawn"
        );
        assert_eq!(document.elements.len(), 3);
    }

    #[test]
    fn image_files_are_checked_before_they_are_read() {
        let dir = std::env::temp_dir().join(format!("crtalo-assets-{}", Uuid::new_v4().simple()));
        private_directory(&dir).unwrap();
        let png = super::super::testing::png(4, 4);
        let file = dir.join("ok.png");
        fs::write(&file, &png).unwrap();
        assert_eq!(read_image_file(&file).unwrap(), png);
        #[cfg(unix)]
        {
            let symlink = dir.join("link.png");
            std::os::unix::fs::symlink(&file, &symlink).unwrap();
            assert!(read_image_file(&symlink).is_err());
        }
        let secret = dir.join("secret.png");
        fs::write(&secret, "password=1").unwrap();
        for bad in [
            secret.as_path(),
            dir.as_path(),
            Path::new("/dev/zero"),
            Path::new("relative.png"),
            Path::new("/nope.png"),
        ] {
            assert!(read_image_file(bad).is_err(), "{}", bad.display());
        }
        let name = store_asset(&dir.join("a.assets"), &png, "png").unwrap();
        assert_eq!(
            store_asset(&dir.join("a.assets"), &png, "png").unwrap(),
            name
        );
        assert_eq!(read_asset(&[dir.join("a.assets")], &name).unwrap(), png);
        assert!(read_asset(std::slice::from_ref(&dir), "../ok.png").is_err());
        assert!(store_asset(&dir, &png, "svgz/../x").is_err());
        fs::remove_dir_all(dir).unwrap();
    }
}

#[cfg(test)]
mod mine_tests {
    use super::*;
    use crate::ink::HandProfile;
    use crate::scene::Document;

    fn picture_args(mine: Option<&HandProfile>) -> Vec<String> {
        let document = Document::default();
        let shot = Shot {
            document: &document,
            assets: &[],
            frame: Frame {
                world: [0.0, 0.0, 100.0, 100.0],
                px: [100, 100],
                scale: 1.0,
            },
            dark: false,
            paper: None,
            plain: true,
            grid: false,
            only: &[],
            mine,
        };
        arguments(&shot, Path::new("scene.json"))
            .into_iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn pictures_for_the_model_carry_the_persons_hand() {
        let taught = HandProfile {
            wobble: 3.0,
            ..HandProfile::default()
        };
        let with = picture_args(Some(&taught));
        let at = with
            .iter()
            .position(|a| a == "--hand-json")
            .expect("flag passed");
        let parsed: HandProfile = serde_json::from_str(&with[at + 1]).expect("JSON profile");
        assert_eq!(parsed, taught);
        assert!(!picture_args(None).iter().any(|a| a == "--hand-json"));
    }
}

#[cfg(test)]
mod narration_tests {
    use super::*;

    fn scratch(label: &str) -> PathBuf {
        let dir = crate::test_folders::visible_root("render-narration")
            .join(format!("{label}-{}", Uuid::new_v4().simple()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_clip(path: &Path, samples: &[i16]) {
        let mut bytes = Vec::new();
        let data_bytes = (samples.len() * 2) as u32;
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&(36 + data_bytes).to_le_bytes());
        bytes.extend_from_slice(b"WAVEfmt ");
        bytes.extend_from_slice(&16u32.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&NARRATION_RATE.to_le_bytes());
        bytes.extend_from_slice(&(NARRATION_RATE * 2).to_le_bytes());
        bytes.extend_from_slice(&2u16.to_le_bytes());
        bytes.extend_from_slice(&16u16.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&data_bytes.to_le_bytes());
        for sample in samples {
            bytes.extend_from_slice(&sample.to_le_bytes());
        }
        fs::write(path, bytes).unwrap();
    }

    #[test]
    fn the_audio_track_places_each_clip_at_its_scene_start() {
        let dir = scratch("track");
        let clip = dir.join("clip.wav");
        write_clip(&clip, &vec![1234i16; 240]); // 5 ms
        let track = dir.join("track.wav");
        build_audio_track(&track, 0.5, &[(0.2, clip.clone())]).unwrap();
        let samples = read_wav_mono_48k(&track).unwrap();
        assert_eq!(samples.len(), 24_000);
        let offset = (0.2 * NARRATION_RATE as f32).round() as usize;
        assert!(samples[..offset].iter().all(|s| *s == 0));
        assert!(samples[offset..offset + 240].iter().all(|s| *s == 1234));
        assert!(samples[offset + 240..].iter().all(|s| *s == 0));
        // A clip running past the end is clamped, never panics.
        let late = dir.join("late.wav");
        build_audio_track(&late, 0.25, &[(0.24, clip)]).unwrap();
        let clamped = read_wav_mono_48k(&late).unwrap();
        assert_eq!(clamped.len(), 12_000);
        assert!(clamped[..11_520].iter().all(|s| *s == 0));
        assert!(clamped[11_520..11_760].iter().all(|s| *s == 1234));
        assert!(clamped[11_760..].iter().all(|s| *s == 0));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn subtitle_cues_write_srt_and_vtt_timestamps() {
        let cues = vec![
            NarrationCue {
                start: 0.4,
                end: 2.25,
                text: "First line.\nSecond line.".into(),
            },
            NarrationCue {
                start: 62.5,
                end: 65.0,
                text: "Later.".into(),
            },
        ];
        let srt = srt_text(&cues);
        assert!(
            srt.contains("1\n00:00:00,400 --> 00:00:02,250\nFirst line.\nSecond line."),
            "{srt}"
        );
        assert!(
            srt.contains("2\n00:01:02,500 --> 00:01:05,000\nLater."),
            "{srt}"
        );
        let vtt = vtt_text(&cues);
        assert!(vtt.starts_with("WEBVTT\n\n"));
        assert!(vtt.contains("00:00:00.400 --> 00:00:02.250"), "{vtt}");
        assert!(vtt.contains("00:01:02.500 --> 00:01:05.000"), "{vtt}");
    }

    #[test]
    fn narration_muxes_an_audio_and_subtitle_stream_and_writes_subtitle_files() {
        let dir = scratch("mux");
        let part = dir.join("part.mp4");
        let video = Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "color=c=blue:s=64x48:d=1:r=10",
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
            ])
            .arg(&part)
            .status()
            .expect("ffmpeg runs");
        assert!(video.success(), "a test video was made");
        let clip = dir.join("clip.wav");
        write_clip(&clip, &vec![9000i16; 4800]); // 0.1 s
        let out = dir.join("out.mp4");
        let prepared = PreparedNarration {
            timing_path: dir.join("unused.json"),
            timing: NarrationTiming {
                scenes: [("s1".to_owned(), 0.6)].into_iter().collect(),
                cues: vec![NarrationCue {
                    start: 0.2,
                    end: 0.4,
                    text: "Hello there.".into(),
                }],
                burned: false,
            },
            clips: vec![(0.2, clip)],
            duration: 1.0,
            files: true,
            track: true,
        };
        finish_narration(&part, &out, Some(&prepared), true).unwrap();
        assert_eq!(
            fs::read_to_string(out.with_extension("srt")).unwrap(),
            "1\n00:00:00,200 --> 00:00:00,400\nHello there.\n\n"
        );
        assert!(
            fs::read_to_string(out.with_extension("vtt"))
                .unwrap()
                .starts_with("WEBVTT")
        );
        let streams = Command::new("ffprobe")
            .args([
                "-v",
                "error",
                "-show_entries",
                "stream=codec_type,codec_name",
                "-of",
                "csv=p=0",
            ])
            .arg(&part)
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&streams.stdout);
        assert!(text.contains("h264"), "{text}");
        assert!(text.contains("aac"), "{text}");
        assert!(text.contains("mov_text"), "{text}");
        // Decode the audio and confirm the first non-silent sample is at the cue start, within
        // one video frame at 10 fps.
        let audio = Command::new("ffmpeg")
            .args(["-v", "error", "-i"])
            .arg(&part)
            .args(["-map", "0:a", "-f", "s16le", "-"])
            .output()
            .unwrap();
        assert!(
            audio.status.success(),
            "{}",
            String::from_utf8_lossy(&audio.stderr)
        );
        let samples: Vec<i16> = audio
            .stdout
            .as_chunks::<2>()
            .0
            .iter()
            .map(|p| i16::from_le_bytes(*p))
            .collect();
        let first = samples
            .iter()
            .position(|s| s.unsigned_abs() > 500)
            .expect("non-silent audio");
        let seconds = first as f32 / NARRATION_RATE as f32;
        assert!(
            (seconds - 0.2).abs() < 0.1,
            "first sound at {seconds}s, not within a frame of 0.2 s"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn concurrent_narrated_renders_in_one_directory_use_separate_timing_files() {
        let dir = scratch("shared-narration");
        let mut document = Document::default();
        let mut scene = crate::scene::Element::new("scene", 0.0, 0.0);
        scene.id = "s1".into();
        (scene.w, scene.h) = (400.0, 300.0);
        scene.scene = Some(crate::scene::SceneSettings {
            order: 1,
            narration: Some("Hello world. This is a test.".into()),
            ..Default::default()
        });
        document.elements.push(scene);
        let clip = dir.join("clip.wav");
        write_clip(&clip, &vec![100i16; 24_000]);
        let narration = Narration {
            clips: vec![NarrationClip {
                scene: "s1".into(),
                path: clip,
                seconds: 0.5,
            }],
            lead_in: 0.4,
            tail: 0.6,
            burn: false,
            track: false,
            files: false,
        };
        let shot = Shot {
            document: &document,
            assets: &[],
            frame: Frame {
                world: [0.0, 0.0, 400.0, 300.0],
                px: [320, 240],
                scale: 1.0,
            },
            dark: false,
            paper: None,
            plain: true,
            grid: false,
            only: &[],
            mine: None,
        };
        let staged_document = staged(&shot);
        let motion = Motion {
            scenes: true,
            ..Default::default()
        };
        let (one, _) = prepare_narration(
            &shot,
            &staged_document,
            motion,
            None,
            1.0,
            Some(&narration),
            &dir.join("render-one.mp4"),
        )
        .unwrap();
        let (two, _) = prepare_narration(
            &shot,
            &staged_document,
            motion,
            None,
            1.0,
            Some(&narration),
            &dir.join("render-two.mp4"),
        )
        .unwrap();
        let one = one.expect("first timing");
        let two = two.expect("second timing");
        assert_ne!(
            one.timing_path, two.timing_path,
            "two renders in one folder shared a timing file"
        );
        assert_eq!(one.timing_path.parent(), Some(dir.as_path()));
        assert_eq!(two.timing_path.parent(), Some(dir.as_path()));
        assert!(!dir.join("narration-timing.json").exists());
        assert!(one.timing_path.is_file() && two.timing_path.is_file());
        // Cleaning up one render's timing file leaves the other render's intact.
        fs::remove_file(&one.timing_path).unwrap();
        let timing: NarrationTiming =
            serde_json::from_str(&fs::read_to_string(&two.timing_path).unwrap()).unwrap();
        assert_eq!(timing.scenes.get("s1"), Some(&1.5));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn prepare_narration_writes_the_child_timing_and_stretches_the_plan() {
        let dir = scratch("prepare");
        let mut document = Document::default();
        for (index, id) in ["s1", "s2"].into_iter().enumerate() {
            let mut scene = crate::scene::Element::new("scene", index as f32 * 1000.0, 0.0);
            scene.id = id.into();
            (scene.w, scene.h) = (400.0, 300.0);
            scene.scene = Some(crate::scene::SceneSettings {
                order: index as u32 + 1,
                narration: Some("Hello world. This is a test.".into()),
                ..Default::default()
            });
            let mut boxed = crate::scene::Element::new("rect", index as f32 * 1000.0 + 50.0, 50.0);
            boxed.id = format!("b{index}");
            (boxed.w, boxed.h) = (100.0, 80.0);
            document.elements.push(scene);
            document.elements.push(boxed);
        }
        let clip = dir.join("clip.wav");
        write_clip(&clip, &vec![100i16; 48_000]);
        let narration = Narration {
            clips: vec![NarrationClip {
                scene: "s1".into(),
                path: clip.clone(),
                seconds: 1.0,
            }],
            lead_in: 0.4,
            tail: 0.6,
            burn: true,
            track: true,
            files: false,
        };
        let shot = Shot {
            document: &document,
            assets: &[],
            frame: Frame {
                world: [0.0, 0.0, 2000.0, 1000.0],
                px: [640, 320],
                scale: 1.0,
            },
            dark: false,
            paper: None,
            plain: true,
            grid: false,
            only: &[],
            mine: None,
        };
        let part = dir.join("part.mp4");
        let motion = Motion {
            scenes: true,
            ..Default::default()
        };
        let staged_document = staged(&shot);
        let (prepared, duration) = prepare_narration(
            &shot,
            &staged_document,
            motion,
            None,
            1.0,
            Some(&narration),
            &part,
        )
        .unwrap();
        let prepared = prepared.expect("narration timing");
        assert!(
            duration >= 2.0,
            "scene one needs lead + 1 s + tail: {duration}"
        );
        let timing: NarrationTiming =
            serde_json::from_str(&fs::read_to_string(&prepared.timing_path).unwrap()).unwrap();
        assert_eq!(timing.scenes.get("s1"), Some(&2.0));
        assert!(timing.burned);
        assert!(!timing.cues.is_empty());
        assert!(timing.cues[0].text.contains("Hello world"));
        assert!(
            (timing.cues[0].start - 0.4).abs() < 1e-4,
            "{:?}",
            timing.cues[0]
        );
    }

    #[test]
    fn move_file_moves_within_directory_and_across_filesystems() {
        let dir = std::env::temp_dir().join(format!("crtalo-move-test-{}", Uuid::new_v4().simple()));
        fs::create_dir_all(&dir).unwrap();
        let src = dir.join("from.svg");
        let dst = dir.join("to.svg");
        write_private(&src, b"<svg/>").unwrap();
        move_file(&src, &dst).unwrap();
        assert!(!src.exists());
        assert_eq!(fs::read(&dst).unwrap(), b"<svg/>");

        let other_dir = std::env::current_dir()
            .unwrap()
            .join("target")
            .join(format!("crtalo-move-test-{}", Uuid::new_v4().simple()));
        fs::create_dir_all(&other_dir).unwrap();
        let cross_src = crate::paths::runtime_base()
            .join(format!("crtalo-move-src-{}.svg", Uuid::new_v4().simple()));
        let cross_dst = other_dir.join("out.svg");
        write_private(&cross_src, b"<svg>cross</svg>").unwrap();
        move_file(&cross_src, &cross_dst).unwrap();
        assert!(!cross_src.exists());
        assert_eq!(fs::read(&cross_dst).unwrap(), b"<svg>cross</svg>");

        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&other_dir);
    }
}
