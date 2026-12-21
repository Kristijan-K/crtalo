//! Export orchestration: turning one drawing at one revision into PNG, SVG, PDF, MP4
//! or GIF files. Still exports run under the drawing lock; a video export hands its
//! rendering to a worker thread (the job reads running meanwhile, so edits wait) and
//! re-acquires the drawing lock only to publish the finished job record.

use super::super::{Service, read_job, write_job};
use super::persistence::{
    asset_dir, checked, dir, document_path, drawing_host, export_dir, failure, load, location,
};
use crate::canvas_api::{
    self, ExportFormat, ExportRequest, Host, ImageSource, LookRequest, ToolResult,
    args::{Object, Problems},
    colour, look, plan, project, render,
};
use crate::export::spec;
use crate::scene::Document;
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::atomic::Ordering,
};
pub(super) struct ServiceHost {
    pub(super) local: render::LocalHost,
    pub(super) dir: PathBuf,
    /// Where exports go: the project's export folder, or the job folder.
    pub(super) exports: PathBuf,
    /// The project location of the drawing, when it has one.
    pub(super) location: Option<project::Location>,
    /// The crop the export was asked for; it names the file.
    pub(super) crop: String,
    /// The content scope, which names the file when it is not everything.
    pub(super) scope: String,
    /// The ids the scope draws; empty when the scope is everything.
    pub(super) only: Vec<String>,
}

impl ServiceHost {
    /// The new file for one export: in the project's export folder when the drawing has a location,
    /// else in the job folder. Never an existing file.
    pub(super) fn export_path(&self, label: &str, extension: &str) -> PathBuf {
        match &self.location {
            Some(location) => project::export_file(&self.exports, &location.name, label, extension),
            None => export_file(&self.dir, label, extension),
        }
    }
    pub(super) fn image_folders(&self) -> Vec<PathBuf> {
        let mut folders = self.local.readable.clone();
        folders.push(asset_dir(&self.dir));
        folders
    }
}

/// A replay longer than this is noted when its length came from its pace rather than from
/// `seconds`: a long paced video is easy to start without meaning to.
const LONG_REPLAY_SECONDS: f64 = 60.0;

/// How a narration request chooses its voice.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) enum VoiceChoice {
    /// Omitted / null / "": inherit drawing's voice, else machine default_voice, else engine default.
    #[default]
    Inherit,
    /// "default" (case-insensitive): explicitly use machine default_voice (or engine default), ignoring drawing's voice.
    Default,
    /// Explicit voice id overriding both drawing and machine default.
    Specific(String),
}

impl VoiceChoice {
    pub(super) fn parse(raw: Option<&str>) -> Self {
        let Some(trimmed) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
            return Self::Inherit;
        };
        if trimmed.eq_ignore_ascii_case("default") {
            Self::Default
        } else {
            Self::Specific(trimmed.to_owned())
        }
    }

    pub(super) fn resolve(
        &self,
        drawing_voice: Option<&str>,
        machine_default: Option<&str>,
    ) -> Option<String> {
        match self {
            Self::Inherit => drawing_voice.or(machine_default).map(str::to_owned),
            Self::Default => machine_default.map(str::to_owned),
            Self::Specific(voice) => Some(voice.clone()),
        }
    }
}

/// The narration choices for one export, after argument defaults are applied.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct NarrationRequest {
    pub voice: VoiceChoice,
    pub burn: bool,
    pub track: bool,
    pub files: bool,
}

/// The summary of one narration synthesis, reported by `crtalo.export` / `crtalo.wait`.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct NarrationInfo {
    pub scenes: usize,
    pub seconds: f32,
    pub engine: &'static str,
    pub voice: Option<String>,
    pub leaves_machine: Option<String>,
}

impl NarrationInfo {
    pub(super) fn to_json(&self) -> Value {
        json!({
            "scenes": self.scenes,
            "seconds": self.seconds,
            "engine": self.engine,
            "voice": self.voice,
            "leaves_machine": self.leaves_machine,
        })
    }
}

/// A synthesized narration track and the summary of what was spoken.
pub(super) struct BuiltNarration {
    pub track: render::Narration,
    pub info: NarrationInfo,
}

/// The configured engine's name for answers and settings.
pub(super) fn engine_name(engine: crate::ai::VoiceEngine) -> &'static str {
    match engine {
        crate::ai::VoiceEngine::None => "none",
        crate::ai::VoiceEngine::Command => "command",
        crate::ai::VoiceEngine::Http => "http",
    }
}

/// Synthesizes each narrated scene and builds the renderer's narration track.
#[cfg(test)]
pub(super) fn build_narration(
    document: &Document,
    settings: &crate::ai::VoiceSettings,
    spec: &NarrationRequest,
) -> Result<Option<render::Narration>, String> {
    build_narration_with(document, settings, spec, |_, _| {})
        .map(|built| built.map(|built| built.track))
}

/// As [`build_narration`], reporting `(1-based scene, scene count)` before each scene is spoken.
pub(super) fn build_narration_with(
    document: &Document,
    settings: &crate::ai::VoiceSettings,
    spec: &NarrationRequest,
    mut progress: impl FnMut(usize, usize),
) -> Result<Option<BuiltNarration>, String> {
    let scenes = crate::scenes::scenes(document);
    let narrated: Vec<_> = scenes
        .into_iter()
        .filter(|scene| scene.narration.is_some())
        .collect();
    if narrated.is_empty() {
        return Ok(None);
    }
    let engine = crate::voice::engine(settings).map_err(|e| e.to_string())?;
    let leaves_machine = engine.leaves_machine();
    let meta = document.meta.narration.clone().unwrap_or_default();
    let resolved_voice = spec
        .voice
        .resolve(meta.voice.as_deref(), settings.default_voice.as_deref());
    let total = narrated.len();
    let mut clips = Vec::with_capacity(total);
    let mut seconds = 0.0f32;
    for (index, scene) in narrated.into_iter().enumerate() {
        progress(index + 1, total);
        let request = crate::voice::SpeechRequest {
            text: scene.narration.unwrap_or_default(),
            voice: resolved_voice.clone(),
            rate: meta.rate,
        };
        let clip = crate::voice::speak(&*engine, &request).map_err(|e| e.to_string())?;
        seconds += clip.seconds;
        clips.push(render::NarrationClip {
            scene: scene.id,
            path: clip.path,
            seconds: clip.seconds,
        });
    }
    let info = NarrationInfo {
        scenes: clips.len(),
        seconds,
        engine: engine_name(settings.engine),
        voice: resolved_voice,
        leaves_machine,
    };
    Ok(Some(BuiltNarration {
        track: render::Narration {
            clips,
            lead_in: meta.lead_in,
            tail: meta.tail,
            burn: spec.burn,
            track: spec.track,
            files: spec.files,
        },
        info,
    }))
}

/// `crtalo.voices()`: the configured narration engine, its voices and the remote host it sends
/// narration text to (None for local engines and loopback servers). Refuses an unallowed host
/// before any voice-list request.
pub(super) fn voices(_s: &Service, args: &Value) -> Result<Value, Value> {
    let no_args = args.is_null() || args.as_object().is_some_and(serde_json::Map::is_empty);
    if !no_args {
        return Err(failure("crtalo.voices takes no arguments"));
    }
    let settings = crate::ai::Settings::load();
    let engine_kind = engine_name(settings.voice.engine);
    if settings.voice.engine == crate::ai::VoiceEngine::None {
        return Ok(ToolResult::ok(json!({
            "engine": engine_kind,
            "default_voice": settings.voice.default_voice,
            "voices": [],
            "leaves_machine": null,
        }))
        .to_mcp());
    }
    let engine = crate::voice::engine(&settings.voice).map_err(|e| failure(e.to_string()))?;
    let leaves_machine = engine.leaves_machine();
    let list = engine.voices().map_err(|e| failure(e.to_string()))?;
    Ok(ToolResult::ok(json!({
        "engine": engine_kind,
        "default_voice": settings.voice.default_voice,
        "voices": list,
        "leaves_machine": leaves_machine,
    }))
    .to_mcp())
}

/// `crtalo.narration_plan({id, voice?})`: per narrated scene text length, spoken seconds (exact when the
/// clip is cached, otherwise estimated at 15 chars/s) and its start in the natural Draw plan, plus
/// the totals. Read-only; speaks nothing and sends nothing.
pub(super) fn narration_plan(s: &Service, args: &Value) -> Result<Value, Value> {
    let mut p = Problems::default();
    let a = Object::read(args, "", &[("id", &[]), ("voice", &[])], &mut p);
    let id = a.text("id", 128, &mut p).unwrap_or_default();
    if id.is_empty() {
        p.add("id", "required");
    }
    let voice = VoiceChoice::parse(a.text("voice", 200, &mut p).as_deref());
    checked(p)?;
    let lock = s.drawing_lock(&id).map_err(failure)?;
    let _guard = lock.lock().map_err(|_| failure("Drawing unavailable"))?;
    let dir = dir(s, &id).map_err(failure)?;
    let _file_lock = crate::persistence::lock_document(&document_path(&dir)).map_err(failure)?;
    let (draft, _, _, _) = load(s, &id).map_err(|e| e.to_mcp())?;
    Ok(ToolResult::ok(plan_json(&draft.document, draft.canvas, draft.dark, &voice)).to_mcp())
}

fn plan_json(document: &Document, canvas: [f32; 4], dark: bool, voice: &VoiceChoice) -> Value {
    let settings = crate::ai::Settings::load();
    let engine_kind = engine_name(settings.voice.engine);
    let built = if settings.voice.engine == crate::ai::VoiceEngine::None {
        Ok(None)
    } else {
        crate::voice::engine(&settings.voice).map(Some)
    };
    let (engine, engine_error) = match built {
        Ok(engine) => (engine, None),
        Err(error) => (None, Some(error.to_string())),
    };
    let leaves_machine = engine.as_ref().and_then(|engine| engine.leaves_machine());
    let meta = document.meta.narration.clone().unwrap_or_default();
    let resolved_voice = voice.resolve(
        meta.voice.as_deref(),
        settings.voice.default_voice.as_deref(),
    );
    let scenes = crate::scenes::scenes(document);
    let mut entries = Vec::new();
    let mut durations = std::collections::BTreeMap::new();
    let mut total_chars = 0usize;
    let mut total_seconds = 0.0f32;
    let mut all_cached = true;
    for scene in scenes {
        let Some(text) = scene.narration.clone() else {
            continue;
        };
        let chars = text.chars().count();
        let request = crate::voice::SpeechRequest {
            text: text.clone(),
            voice: resolved_voice.clone(),
            rate: meta.rate,
        };
        let cached = engine
            .as_ref()
            .and_then(|engine| crate::voice::cached_clip(&**engine, &request));
        let (seconds, is_cached) = match cached {
            Some(clip) => (clip.seconds, true),
            None => (crate::voice::estimate_seconds(&text), false),
        };
        total_chars += chars;
        total_seconds += seconds;
        all_cached &= is_cached;
        durations.insert(
            scene.id.clone(),
            meta.lead_in.max(0.0) + seconds + meta.tail.max(0.0),
        );
        entries.push((scene, chars, seconds, is_cached));
    }
    let aspect = (canvas[2] / canvas[3].max(1.0)).max(1e-3);
    let hand = crate::app::hand::saved();
    let plan = crate::scene_plan::ScenePlan::new(
        document,
        crate::replay::ReplayPace::Speed(1.0),
        None,
        hand.as_ref(),
        dark,
        aspect,
        1280.0,
        crate::scene_plan::Rest::Overview,
        crate::scene_plan::Style::Draw,
        &durations,
    );
    let mut starts = serde_json::Map::new();
    let mut duration = 0.0f32;
    if let Some(plan) = &plan {
        duration = plan.duration();
        for (scene_id, start) in plan.narration_starts() {
            starts.insert(scene_id, json!(start));
        }
    }
    let count = entries.len();
    let scenes: Vec<Value> = entries
        .into_iter()
        .map(|(scene, chars, seconds, cached)| {
            let start = starts.get(&scene.id).and_then(Value::as_f64).unwrap_or(0.0);
            json!({
                "id": scene.id,
                "order": scene.order,
                "label": scene.label.unwrap_or_default(),
                "chars": chars,
                "seconds": seconds,
                "cached": cached,
                "start": start,
            })
        })
        .collect();
    let mut answer = json!({
        "engine": engine_kind,
        "voice": resolved_voice,
        "default_voice": settings.voice.default_voice,
        "leaves_machine": leaves_machine,
        "scenes": scenes,
        "count": count,
        "chars": total_chars,
        "seconds": total_seconds,
        "cached": all_cached && count > 0,
        "duration": duration,
        "starts": Value::Object(starts),
    });
    if let Some(error) = engine_error {
        answer["engine_error"] = json!(error);
    }
    answer
}

/// The note for a video whose length was worked out from its pace (speed, or a slideshow's slides)
/// and runs past LONG_REPLAY_SECONDS. None for stills, for a length the caller asked for, and for
/// a short replay.
pub(super) fn long_replay_note(
    format: Option<ExportFormat>,
    seconds_explicit: bool,
    seconds: f64,
    speed: Option<f32>,
) -> Option<String> {
    if !format.is_some_and(ExportFormat::is_video)
        || seconds_explicit
        || seconds <= LONG_REPLAY_SECONDS
    {
        return None;
    }
    Some(match speed {
        Some(speed) => format!(
            "At speed {speed} this replay lasts {seconds:.0} s; pass seconds for a fixed length."
        ),
        None => format!("This replay lasts {seconds:.0} s; pass seconds for a fixed length."),
    })
}

/// Seconds a scene plan lasts for a paced video, using the motion's own style (Draw or Slides).
#[allow(clippy::too_many_arguments)]
pub(super) fn paced_plan_seconds(
    document: &Document,
    motion: spec::Motion,
    pace: crate::replay::ReplayPace,
    hold: Option<f32>,
    frame: &look::Frame,
    dark: bool,
    rest: crate::scene_plan::Rest,
) -> Option<f64> {
    let aspect =
        (frame.world[2] - frame.world[0]).max(1e-6) / (frame.world[3] - frame.world[1]).max(1e-6);
    let hand = crate::app::hand::saved();
    crate::scene_plan::ScenePlan::new(
        document,
        pace,
        hold,
        hand.as_ref(),
        dark,
        aspect,
        frame.px[0] as f32,
        rest,
        motion.style,
        &Default::default(),
    )
    .map(|plan| plan.duration() as f64)
}

/// What an export's file name says about it: its crop, and its scope when the scope is not the
/// whole drawing. Every format, video included, is named this way.
pub(super) fn export_label(crop: &str, scope: &str) -> String {
    if scope == "everything" {
        crop.to_owned()
    } else {
        format!("{crop}-{scope}")
    }
}

/// A new file in the drawing's folder for one export, named by crop and format with a counter,
/// so an earlier export is never overwritten.
pub(super) fn export_file(dir: &Path, crop: &str, extension: &str) -> PathBuf {
    let mut label: String = crop
        .chars()
        .filter_map(|c| match c {
            'a'..='z' | '0'..='9' => Some(c),
            'A'..='Z' => Some(c.to_ascii_lowercase()),
            '-' | '_' | ' ' => Some('-'),
            _ => None,
        })
        .take(32)
        .collect();
    if label.is_empty() {
        label = "drawing".into();
    }
    let mut n = 1;
    loop {
        let path = dir.join(format!("export-{label}-{n:03}.{extension}"));
        if !path.exists() {
            return path;
        }
        n += 1;
    }
}
impl Host for ServiceHost {
    fn look(&mut self, r: &LookRequest) -> Result<Vec<u8>, String> {
        self.local.look(r)
    }
    fn read_image(&mut self, source: &ImageSource) -> Result<Vec<u8>, String> {
        self.local.read_image(source)
    }
    fn place_image(&mut self, bytes: &[u8], ext: &str) -> Result<String, String> {
        self.local.place_image(bytes, ext)
    }
    fn strokes_added(&mut self, change: &canvas_api::Change) {
        self.local.strokes_added(change);
    }
    fn export(&mut self, document: &Document, request: &ExportRequest) -> Result<Value, String> {
        let assets = self.image_folders();
        let mine = crate::app::hand::saved();
        let shot = render::Shot {
            document,
            assets: &assets,
            frame: request.frame,
            dark: request.dark,
            paper: request.paper.as_deref(),
            plain: true,
            grid: false,
            only: &self.only,
            mine: mine.as_ref(),
        };
        let extension = request.format.extension();
        let label = export_label(&self.crop, &self.scope);
        let path = self.export_path(&label, extension);
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let narration_duration = if request.format.is_video() {
            render::narrated_duration(
                &shot,
                request.motion,
                request.speed,
                request.seconds,
                request.narration.as_ref(),
            )
        } else {
            None
        };
        render::export(&shot, request, &path, &self.dir)?;
        let mut answer = json!({
            "path":path,
            "file":name,
            "format":extension,
            "frame":request.frame.describe(),
        });
        if let Some(seconds) = narration_duration {
            answer["narration_duration"] = json!(seconds);
        }
        if let Some(relative) = self.location.as_ref().and_then(|l| l.relative(&path)) {
            answer["relative_path"] = json!(relative);
        }
        if request.chrome {
            answer["chrome"] = json!(true);
        }
        if request.format.is_video() {
            answer["flow"] = json!(request.flow);
        }
        if request.format == ExportFormat::Mp4
            && request.narration.as_ref().is_some_and(|n| n.files)
        {
            for (key, extension) in [("srt_path", "srt"), ("vtt_path", "vtt")] {
                let subtitles = path.with_extension(extension);
                if subtitles.is_file() {
                    answer[key] = json!(subtitles);
                }
            }
        }
        answer["scope"] = json!(self.scope);
        answer["camera"] = json!(if request.motion.scenes {
            "scenes"
        } else {
            "fixed"
        });
        answer["scenes"] = json!(crate::scenes::scenes(document).len());
        if request.pages.is_scenes() {
            let pages = crate::export::pages::plan(document, request.page_size, request.page_scale);
            answer["pages"] = json!(pages.map_or(0, |pages| pages.len()));
        }
        Ok(answer)
    }
}

pub(super) fn export(s: &Service, args: &Value) -> Result<Value, Value> {
    let mut p = Problems::default();
    let a = Object::read(
        args,
        "",
        &[
            ("id", &[]),
            ("format", &[]),
            ("crop", &[]),
            ("scope", &[]),
            ("scale", &[]),
            ("width", &[]),
            ("height", &[]),
            ("theme", &[]),
            ("paper", &[]),
            ("seconds", &[]),
            ("speed", &[]),
            ("show_tip", &[]),
            ("chrome", &[]),
            ("ui_script", &[]),
            ("camera", &[]),
            ("captions", &[]),
            ("rest", &[]),
            ("scene_hold", &[]),
            ("pages", &[]),
            ("style", &[]),
            ("flow", &[]),
            ("narration", &[]),
            ("subtitles", &[]),
            ("voice", &[]),
        ],
        &mut p,
    );
    let id = a.text("id", 128, &mut p).unwrap_or_default();
    let format = a.one_of(
        "format",
        &["png", "svg", "pdf", "mp4", "gif"],
        |v| match v {
            "png" => Some(ExportFormat::Png),
            "svg" => Some(ExportFormat::Svg),
            "pdf" => Some(ExportFormat::Pdf),
            "mp4" => Some(ExportFormat::Mp4),
            "gif" => Some(ExportFormat::Gif),
            _ => None,
        },
        &[],
        &mut p,
    );
    let crop = a
        .text("crop", 128, &mut p)
        .unwrap_or_else(|| "drawing".into());
    let scope = a
        .text("scope", 128, &mut p)
        .unwrap_or_else(|| "everything".into());
    let scale = a.number("scale", 0.05..=8.0, &mut p);
    let width = a
        .number(
            "width",
            spec::MIN_SIDE as f32..=spec::MAX_SIDE as f32,
            &mut p,
        )
        .and_then(|n| {
            if n.fract() == 0.0 {
                Some(n as u32)
            } else {
                p.add("width", "must be a whole number of pixels");
                None
            }
        });
    let height = a
        .number(
            "height",
            spec::MIN_SIDE as f32..=spec::MAX_SIDE as f32,
            &mut p,
        )
        .and_then(|n| {
            if n.fract() == 0.0 {
                Some(n as u32)
            } else {
                p.add("height", "must be a whole number of pixels");
                None
            }
        });
    // One side alone keeps the picture's shape: the other is worked out once the target is known.
    let one_side = match (width, height) {
        (Some(w), None) => Some((Some(w), None)),
        (None, Some(h)) => Some((None, Some(h))),
        _ => None,
    };
    let mut size = match (width, height) {
        (Some(width), Some(height)) => Some([width, height]),
        (None, None) | (Some(_), None) | (None, Some(_)) => None,
    };
    let theme = a.one_of(
        "theme",
        &["light", "dark"],
        |v| match v {
            "light" => Some(false),
            "dark" => Some(true),
            _ => None,
        },
        &[],
        &mut p,
    );
    let paper = a.text("paper", 100, &mut p).and_then(|v| {
        if v == "none" {
            Some(v)
        } else {
            match colour::parse(&v) {
                Some(c) if c != "auto" && c != "transparent" => Some(c),
                _ => {
                    p.add("paper", "expected a colour or none");
                    None
                }
            }
        }
    });
    let seconds_given = a.number("seconds", 0.5..=spec::MAX_SCENE_SECONDS as f32, &mut p);
    let seconds_explicit = args.get("seconds").is_some_and(|value| !value.is_null());
    let speed = a.number(
        "speed",
        crate::scenes::MIN_SPEED..=crate::scenes::MAX_SPEED,
        &mut p,
    );
    let style = a
        .one_of(
            "style",
            &["draw", "slides"],
            |word| match word {
                "draw" => Some(crate::scene_plan::Style::Draw),
                "slides" => Some(crate::scene_plan::Style::Slides),
                _ => None,
            },
            &[],
            &mut p,
        )
        .unwrap_or_default();
    let slides = style == crate::scene_plan::Style::Slides;
    let hold_range = if slides {
        crate::scenes::MIN_SHOW_FOR..=crate::scenes::MAX_SHOW_FOR
    } else {
        0.0..=crate::scenes::MAX_HOLD
    };
    let scene_hold = a.number("scene_hold", hold_range, &mut p);
    // With a hold but no length or speed, a drawing plays at natural pace so the hold is the only
    // change. A slideshow's length is the sum of its slides, so it is worked out from the plan.
    let speed = speed.or_else(|| {
        (!slides && scene_hold.is_some() && !seconds_explicit && seconds_given.is_none())
            .then_some(1.0)
    });
    let seconds = seconds_given.unwrap_or(8.0) as f64;
    let show_tip = a.flag("show_tip", &mut p).unwrap_or(false);
    let chrome = a.flag("chrome", &mut p).unwrap_or(false);
    let flow = a.flag("flow", &mut p);
    if flow.is_some() && format.is_some_and(|format| !format.is_video()) {
        p.add("flow", "flow only moves in videos");
    }
    let flow = flow.unwrap_or(true);
    let narration_requested = a.flag("narration", &mut p);
    let voice_explicit = args
        .get("voice")
        .is_some_and(|v| !v.is_null() && v.as_str().is_none_or(|s| !s.trim().is_empty()));
    let voice = VoiceChoice::parse(a.text("voice", 200, &mut p).as_deref());
    let mut burn = false;
    let mut track = false;
    let mut files = false;
    if let Some(value) = a.get("subtitles") {
        match value {
            Value::Array(items) => {
                for item in items {
                    match item.as_str() {
                        Some("burned") => burn = true,
                        Some("track") => track = true,
                        Some("files") => files = true,
                        _ => p.add(
                            "subtitles",
                            format!("expected burned, track or files, got {item}"),
                        ),
                    }
                }
            }
            _ => p.add("subtitles", "expected a list of burned, track or files"),
        }
    }
    let mut camera = a
        .one_of(
            "camera",
            &spec::Camera::NAMES,
            spec::Camera::parse,
            &[],
            &mut p,
        )
        .unwrap_or_default();
    let captions = a.flag("captions", &mut p).unwrap_or(false);
    let rest = a
        .one_of("rest", &spec::REST_NAMES, spec::rest, &[], &mut p)
        .unwrap_or(crate::scene_plan::Rest::Overview);
    let pages_mode = a
        .one_of(
            "pages",
            &spec::Pages::NAMES,
            spec::Pages::parse,
            &[],
            &mut p,
        )
        .unwrap_or_default();
    let raw_script = args.get("ui_script").filter(|v| !v.is_null());
    if raw_script.is_some() && !chrome {
        p.add(
            "ui_script",
            "needs chrome: true, which draws the app window",
        );
    }
    if id.is_empty() {
        p.add("id", "required");
    }
    if format.is_none() {
        p.add("format", "required: png, svg, pdf, mp4 or gif");
    }
    // A PDF is one picture per page, not a replay: its rest has nothing to apply to.
    if format == Some(ExportFormat::Pdf) && args.get("rest").is_some_and(|v| !v.is_null()) {
        p.add(
            "rest",
            "rest applies to MP4 and GIF replays that follow scenes; a PDF is not a replay",
        );
    }
    if narration_requested == Some(true) && format.is_some_and(|format| !format.is_video()) {
        p.add(
            "narration",
            "narration applies to mp4 and gif videos, not stills",
        );
    }
    if voice_explicit && format.is_some_and(|format| !format.is_video()) {
        p.add("voice", "voice applies to mp4 and gif videos, not stills");
    }
    if voice_explicit && narration_requested == Some(false) {
        p.add("voice", "cannot combine voice with narration: false");
    }
    if args.get("subtitles").is_some() && format.is_some_and(|format| !format.is_video()) {
        p.add(
            "subtitles",
            "subtitles apply to mp4 and gif videos, not stills",
        );
    }
    checked(p)?;
    let lock = s.drawing_lock(&id).map_err(failure)?;
    let _guard = lock.lock().map_err(|_| failure("Drawing unavailable"))?;
    let dir = dir(s, &id).map_err(failure)?;
    let _file_lock = crate::persistence::lock_document(&document_path(&dir)).map_err(failure)?;
    let (draft, mut job, dir, _) = load(s, &id).map_err(|e| e.to_mcp())?;
    if matches!(job.status.as_str(), "queued" | "running") {
        return Err(failure("The drawing is busy; wait first"));
    }
    // Scenes and frames are known only now, and a longer replay needs them.
    let scene_list = crate::scenes::scenes(&draft.document);
    let has_scenes = !scene_list.is_empty();
    let mut late = Problems::default();
    // Narration is on by default only when the drawing has words and a voice engine is configured.
    let has_narration = scene_list.iter().any(|scene| scene.narration.is_some());
    let settings = crate::ai::Settings::load();
    let engine_configured = settings.voice.engine != crate::ai::VoiceEngine::None;
    let narration_on = narration_requested.unwrap_or(
        (has_narration && engine_configured)
            || (voice_explicit && format.is_some_and(ExportFormat::is_video)),
    );
    let narration_request = if narration_on && format.is_some_and(ExportFormat::is_video) {
        if !has_narration {
            late.add("narration", "no scene has narration to speak");
            None
        } else {
            Some(NarrationRequest {
                voice: voice.clone(),
                burn: if args.get("subtitles").is_some() {
                    burn
                } else {
                    true
                },
                track,
                files,
            })
        }
    } else {
        None
    };
    let scope = match scope.as_str() {
        "everything" | "all" => spec::ExportScope::Everything,
        // A page per scene already is the scenes: asking for both means the deck.
        "scenes" if pages_mode.is_scenes() => spec::ExportScope::Everything,
        "scenes" => spec::ExportScope::Scenes,
        "outside" => spec::ExportScope::Outside,
        id if scene_list.iter().any(|scene| scene.id == id) => {
            spec::ExportScope::Scene(id.to_string())
        }
        _ => {
            late.add(
                "scope",
                "expected everything, scenes, outside, or the id of a scene",
            );
            spec::ExportScope::Everything
        }
    };
    if scope != spec::ExportScope::Everything && scene_list.is_empty() {
        late.add(
            "scope",
            "the drawing has no scenes; use scope \"everything\"",
        );
    }
    let mut only = plan::scope_ids(&draft.document, &scope).unwrap_or_default();
    if scope != spec::ExportScope::Everything && only.is_empty() {
        late.add(
            "scope",
            match &scope {
                spec::ExportScope::Scenes => "the scenes hold no elements to export".into(),
                spec::ExportScope::Scene(id) => {
                    format!("scene {id:?} holds no elements to export")
                }
                spec::ExportScope::Outside => "no element is outside every scene".into(),
                spec::ExportScope::Everything => unreachable!(),
            },
        );
    }
    let (content, selected) = match crop.as_str() {
        "page" | "canvas" => (spec::Crop::Page, None),
        "drawing" | "all" => (spec::Crop::Drawing, None),
        _ => {
            let mut problems = Problems::default();
            let ids = draft.resolve(std::slice::from_ref(&crop), "crop", &mut problems);
            checked(problems)?;
            (spec::Crop::Selection, Some(ids))
        }
    };
    if chrome && content != spec::Crop::Drawing {
        late.add(
            "crop",
            "the app window shows the whole drawing; use crop \"drawing\"",
        );
    }
    if chrome && scope != spec::ExportScope::Everything {
        late.add(
            "scope",
            "the app window shows the whole drawing; use scope \"everything\"",
        );
    }
    if pages_mode.is_scenes() {
        if scope != spec::ExportScope::Everything {
            late.add(
                "scope",
                "one page per scene shows each scene whole; for a slide deck send only pages \"scenes\" (scope \"scenes\" works too), or use pages \"one\" with this scope",
            );
        }
        if content != spec::Crop::Drawing {
            late.add(
                "crop",
                "each page is one scene's rectangle, so crop does not apply; leave crop out with pages \"scenes\"",
            );
        }
    }
    // One scene or the world outside them has no scene camera to follow: stay on its frame.
    let requested_camera = camera;
    if matches!(
        scope,
        spec::ExportScope::Scene(_) | spec::ExportScope::Outside
    ) {
        camera = spec::Camera::Fixed;
    }
    let scenes_used =
        format.is_some_and(ExportFormat::is_video) && camera.follows_scenes(has_scenes);
    if narration_request.is_some() {
        // Refuse a narration export that cannot follow the scenes before resolving the engine,
        // requesting a speech server or synthesizing anything.
        if !scenes_used {
            late.add(
                "narration",
                "Narration needs the camera on the scenes. Choose camera Scenes.",
            );
        } else if let Err(error) = crate::voice::engine(&settings.voice) {
            late.add("narration", error.to_string());
        } else if let Some(error) = crate::app::voice_ui::consent_error(&settings.voice) {
            late.add("narration", error);
        }
    }
    checked(late)?;
    let motion = spec::Motion {
        scenes: scenes_used,
        captions,
        rest,
        scene_hold: scene_hold.filter(|_| scenes_used),
        style,
    };
    // A scene camera needs its (invisible) scene elements inside the filtered shot.
    if !only.is_empty() && scenes_used {
        only.extend(scene_list.iter().map(|scene| scene.id.clone()));
    }
    let scope_name = match &scope {
        spec::ExportScope::Everything => "everything".to_string(),
        spec::ExportScope::Scenes => "scenes".to_string(),
        spec::ExportScope::Outside => "outside".to_string(),
        spec::ExportScope::Scene(id) => id.clone(),
    };
    let mut notes: Vec<String> = Vec::new();
    if has_narration
        && format.is_some_and(ExportFormat::is_video)
        && narration_requested.is_none()
        && !narration_on
    {
        notes.push(
            "Narration was not spoken: no voice engine is configured in Settings > AI & models."
                .into(),
        );
    }
    if narration_request.is_some() && format == Some(ExportFormat::Gif) {
        notes.push(
            "GIF has no sound; narration is shown as captions only if captions are burned.".into(),
        );
    }
    if scenes_used && crop != "drawing" && args.get("crop").is_some() {
        notes.push("The camera follows the scenes, so crop does not frame the replay; it only sets the drawing's size.".into());
    }
    if camera != requested_camera
        && matches!(
            scope,
            spec::ExportScope::Scene(_) | spec::ExportScope::Outside
        )
    {
        notes.push("The content scope is one area, so the camera stays fixed on it.".into());
    }
    if pages_mode.is_scenes()
        && let Some(note) =
            crate::export::pages::unplaced_note(crate::export::pages::unplaced(&draft.document))
    {
        notes.push(note);
    }
    // A scene has no ink: its crop is its rectangle, exactly, and takes no video padding.
    let scene = crate::canvas_api::scenes::frame_of(&draft.document, &crop);
    let mut target = match scene {
        Some(rect) => rect,
        None => plan::scope_target(
            &draft.document,
            &scope,
            content,
            selected.as_deref().unwrap_or(&[]),
            draft.canvas,
        ),
    };
    if format.is_some_and(ExportFormat::is_video) && scene.is_none() {
        let hand = crate::app::hand::saved();
        target = plan::scope_video_target(
            &draft.document,
            &scope,
            content,
            target,
            selected.as_deref().unwrap_or(&[]),
            show_tip,
            hand.as_ref(),
        );
    }
    if let Some((w, h)) = one_side {
        let aspect = (target[2] / target[3].max(1.0)).max(1e-3);
        let side = |n: f32| (n.round() as u32).clamp(16, 4_096);
        size = Some(match (w, h) {
            (Some(w), _) => [w, side(w as f32 / aspect)],
            (_, Some(h)) => [side(h as f32 * aspect), h],
            _ => unreachable!("one side is given"),
        });
    }
    let frame = if chrome {
        render::chrome::frame(&draft.document, render::chrome::WINDOW)
    } else {
        // A still picture of a wide target gets a longer side, so a deck is not a thin strip.
        let max = if format.is_some_and(ExportFormat::is_video) || scale.is_some() {
            1600
        } else {
            look::still_max(target, 1600, 540)
        };
        plan::frame(target, size, scale, max)
    };
    // Elements named in the script are placed in the window this frame draws.
    let script = match raw_script {
        Some(value) => {
            let place = render::chrome::place_in_window(&draft.document, &frame);
            render::chrome::script(value, &place).map_err(|why| {
                let mut p = Problems::default();
                p.add("ui_script", why);
                checked(p)
                    .err()
                    .unwrap_or_else(|| failure("ui_script is not valid"))
            })?
        }
        None => Vec::new(),
    };
    let dark = theme.unwrap_or(draft.dark);
    // A speed-driven video's exact length is known here, before the child renderer starts, so
    // its frame count and the plan it plays agree to the last frame.
    let (seconds, speed) = match speed {
        Some(speed) => {
            let pace = crate::replay::ReplayPace::Speed(speed);
            let seconds = if scenes_used {
                paced_plan_seconds(
                    &draft.document,
                    motion,
                    pace,
                    scene_hold,
                    &frame,
                    dark,
                    rest,
                )
                .unwrap_or(seconds)
            } else {
                // A fixed camera holds the finished drawing for half a second at the end.
                let hand = crate::app::hand::saved();
                f64::from(
                    crate::replay::ReplayPlan::paced(&draft.document, pace, hand.as_ref(), dark)
                        .ink_duration(),
                ) + 0.5
            };
            (seconds, Some(speed))
        }
        // A slideshow's length is its slides: without a length asked for, the plan says how long
        // it lasts; with one, every slide is scaled to fit it, and it must be long enough.
        None if slides && scenes_used => {
            let pace = if seconds_explicit {
                crate::replay::ReplayPace::Duration(seconds as f32)
            } else {
                crate::replay::ReplayPace::Speed(1.0)
            };
            let aspect = (frame.world[2] - frame.world[0]).max(1e-6)
                / (frame.world[3] - frame.world[1]).max(1e-6);
            let hand = crate::app::hand::saved();
            let plan = crate::scene_plan::ScenePlan::new(
                &draft.document,
                pace,
                scene_hold,
                hand.as_ref(),
                dark,
                aspect,
                frame.px[0] as f32,
                rest,
                motion.style,
                &Default::default(),
            );
            let mut timing = Problems::default();
            let seconds = match plan {
                Some(plan) if seconds_explicit => {
                    if let Err(why) = plan.check_seconds(seconds as f32) {
                        timing.add("seconds", &why);
                    }
                    seconds
                }
                Some(plan) => plan.duration() as f64,
                None => seconds,
            };
            checked(timing)?;
            (seconds, None)
        }
        None => (seconds, None),
    };
    notes.extend(long_replay_note(format, seconds_explicit, seconds, speed));
    if let Some(format) = format {
        let checks = spec::Checks {
            format,
            size,
            scale,
            seconds,
            chrome,
            camera,
            has_scenes,
            captions,
            speed,
            scene_hold,
            seconds_explicit,
            pages: pages_mode,
            whole: scope == spec::ExportScope::Everything && content == spec::Crop::Drawing,
            style,
        };
        let mut checked_options = Problems::default();
        if let Err(problem) = spec::validate(&checks) {
            checked_options.add(problem.field, &problem.message);
        }
        checked(checked_options)?;
    }
    let request = ExportRequest {
        format: format.unwrap(),
        frame,
        dark,
        paper: paper.or(draft.paper.clone()),
        seconds,
        show_tip,
        chrome,
        script,
        motion,
        speed,
        pages: pages_mode,
        page_size: size,
        page_scale: scale,
        flow,
        narration: None,
    };
    let scene_count = scene_list.len();
    let camera_used = if scenes_used { "scenes" } else { "fixed" };
    let exports = export_dir(&dir);
    let project_location = location(&dir);
    let host = || ServiceHost {
        local: drawing_host(&dir, &draft.assets),
        dir: dir.clone(),
        exports: exports.clone(),
        location: project_location.clone(),
        crop: crop.clone(),
        scope: scope_name.clone(),
        only: only.clone(),
    };
    if matches!(
        request.format,
        ExportFormat::Png | ExportFormat::Svg | ExportFormat::Pdf
    ) {
        let mut output = host().export(&draft.document, &request).map_err(failure)?;
        if !notes.is_empty() {
            output["notes"] = json!(notes);
        }
        if request.format == ExportFormat::Png {
            let file = output["file"].as_str().unwrap_or_default().to_string();
            job.png = Some(format!("/v1/jobs/{id}/files/{file}"));
            job.png_path = output["path"].as_str().map(str::to_string);
            write_job(s, &job).map_err(failure)?;
        }
        return Ok(ToolResult::ok(
            json!({"id":id,"revision":draft.revision,"status":"succeeded","export":output}),
        )
        .to_mcp());
    }
    s.active
        .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| {
            (n < super::super::MAX_JOBS).then_some(n + 1)
        })
        .map_err(|_| failure("Too many active jobs; retry later"))?;
    job.status = "running".into();
    job.stage = "exporting".into();
    job.error = None;
    job.notes = notes.clone();
    if let Err(e) = write_job(s, &job) {
        s.active.fetch_sub(1, Ordering::SeqCst);
        return Err(failure(e));
    }
    let state = s.clone();
    let id2 = id.clone();
    let voice_settings = (*settings.voice).clone();
    std::thread::spawn(move || {
        let mut host = ServiceHost {
            local: drawing_host(&dir, &draft.assets),
            dir: dir.clone(),
            exports,
            location: project_location,
            crop,
            scope: scope_name,
            only,
        };
        let mut request = request;
        let mut narration_info: Option<NarrationInfo> = None;
        let outcome = match &narration_request {
            Some(spec) => {
                let mut progress = |scene: usize, total: usize| {
                    if let Ok(lock) = state.drawing_lock(&id2)
                        && let Ok(_guard) = lock.lock()
                        && let Ok(mut job) = read_job(&state, &id2)
                    {
                        job.progress = Some(json!(format!("speaking {scene}/{total}")));
                        let _ = write_job(&state, &job);
                    }
                };
                match build_narration_with(&draft.document, &voice_settings, spec, &mut progress) {
                    Ok(Some(built)) => {
                        request.narration = Some(built.track);
                        narration_info = Some(built.info);
                        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            host.export(&draft.document, &request)
                        }))
                        .unwrap_or_else(|_| Err("Export worker crashed".into()))
                    }
                    Ok(None) => std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        host.export(&draft.document, &request)
                    }))
                    .unwrap_or_else(|_| Err("Export worker crashed".into())),
                    Err(e) => Err(e),
                }
            }
            None => std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                host.export(&draft.document, &request)
            }))
            .unwrap_or_else(|_| Err("Export worker crashed".into())),
        };
        if let Ok(lock) = state.drawing_lock(&id2)
            && let Ok(_guard) = lock.lock()
            && let Ok(mut job) = read_job(&state, &id2)
        {
            job.progress = None;
            match outcome {
                Ok(output) => {
                    job.status = "succeeded".into();
                    job.stage = "complete".into();
                    if let Some(actual) = output.get("narration_duration").and_then(Value::as_f64)
                        && request.speed.is_none()
                        && let Some(note) = crate::scene_plan::narration_minimum_note(
                            request.seconds as f32,
                            actual as f32,
                        )
                        && !job.notes.iter().any(|existing| existing == &note)
                    {
                        job.notes.push(note);
                    }
                    let file = output["file"].as_str().unwrap_or_default().to_string();
                    let path = output["path"].as_str().map(str::to_string);
                    if let Some(info) = &narration_info {
                        job.narration = Some(info.to_json());
                    }
                    job.srt_path = output["srt_path"].as_str().map(str::to_string);
                    job.vtt_path = output["vtt_path"].as_str().map(str::to_string);
                    if request.format == ExportFormat::Mp4 {
                        job.mp4 = Some(format!("/v1/jobs/{id2}/files/{file}"));
                        job.mp4_path = path;
                    } else if request.format == ExportFormat::Gif {
                        job.gif = Some(format!("/v1/jobs/{id2}/files/{file}"));
                        job.gif_path = path;
                    }
                }
                Err(e) => {
                    job.status = "failed".into();
                    job.stage = "failed".into();
                    job.error = Some(e);
                }
            }
            let _ = write_job(&state, &job);
        }
        state.active.fetch_sub(1, Ordering::SeqCst);
    });
    Ok(ToolResult::ok(
        json!({"id":id,"status":"running","stage":"exporting","camera":camera_used,"scenes":scene_count,"flow":flow,"notes":notes,"say":"Call wait for the export."}),
    )
    .to_mcp())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{Element, NarrationSettings, SceneSettings, Transition};

    fn two_narrated_scenes() -> Document {
        let mut document = Document::default();
        for (index, id) in ["s1", "s2"].into_iter().enumerate() {
            let mut scene = Element::new("scene", index as f32 * 1000.0, 0.0);
            scene.id = id.into();
            (scene.w, scene.h) = (400.0, 300.0);
            scene.scene = Some(SceneSettings {
                order: index as u32 + 1,
                show_for: Some(20.0),
                transition: Transition::Glide,
                narration: Some("Spoken words for this scene.".into()),
                ..Default::default()
            });
            let mut boxed = Element::new("rect", index as f32 * 1000.0 + 60.0, 60.0);
            boxed.id = format!("b{index}");
            (boxed.w, boxed.h) = (120.0, 80.0);
            document.elements.push(scene);
            document.elements.push(boxed);
        }
        document.meta.narration = Some(NarrationSettings::default());
        document
    }

    #[test]
    fn a_slides_export_by_speed_uses_the_slides_plan() {
        let document = two_narrated_scenes();
        let frame = look::Frame {
            world: [0.0, 0.0, 800.0, 400.0],
            px: [1280, 800],
            scale: 1.0,
        };
        let slides = spec::Motion {
            scenes: true,
            style: crate::scene_plan::Style::Slides,
            rest: crate::scene_plan::Rest::Skip,
            ..Default::default()
        };
        let by_speed = paced_plan_seconds(
            &document,
            slides,
            crate::replay::ReplayPace::Speed(1.0),
            None,
            &frame,
            false,
            crate::scene_plan::Rest::Skip,
        )
        .expect("a plan");
        let expected = crate::scene_plan::ScenePlan::new(
            &document,
            crate::replay::ReplayPace::Speed(1.0),
            None,
            None,
            false,
            2.0,
            1280.0,
            crate::scene_plan::Rest::Skip,
            crate::scene_plan::Style::Slides,
            &Default::default(),
        )
        .expect("a slides plan")
        .duration() as f64;
        assert!(
            (by_speed - expected).abs() < 1e-3,
            "{by_speed} vs {expected}"
        );
        let draw = paced_plan_seconds(
            &document,
            spec::Motion {
                style: crate::scene_plan::Style::Draw,
                ..slides
            },
            crate::replay::ReplayPace::Speed(1.0),
            None,
            &frame,
            false,
            crate::scene_plan::Rest::Skip,
        )
        .expect("a draw plan");
        assert!(
            (by_speed - draw).abs() > 5.0,
            "the slides plan ({by_speed}) must differ from Draw ({draw}) for this test to bite"
        );
    }

    #[test]
    fn narration_to_an_unallowed_host_is_refused_before_any_request() {
        let document = two_narrated_scenes();
        let settings = crate::ai::VoiceSettings {
            engine: crate::ai::VoiceEngine::Http,
            http: crate::ai::HttpVoice {
                base_url: "https://api.openai.com/v1".into(),
                model: "gpt-4o-mini-tts".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        let error = build_narration(
            &document,
            &settings,
            &NarrationRequest {
                burn: true,
                ..Default::default()
            },
        )
        .unwrap_err();
        assert!(error.contains("api.openai.com"), "{error}");
        assert!(error.contains("not allowed"), "{error}");
    }

    #[test]
    fn voice_choice_parses_and_resolves_explicit_default_and_inherit() {
        assert_eq!(VoiceChoice::parse(None), VoiceChoice::Inherit);
        assert_eq!(VoiceChoice::parse(Some("")), VoiceChoice::Inherit);
        assert_eq!(VoiceChoice::parse(Some("   ")), VoiceChoice::Inherit);
        assert_eq!(VoiceChoice::parse(Some("default")), VoiceChoice::Default);
        assert_eq!(VoiceChoice::parse(Some("  DEFAULT  ")), VoiceChoice::Default);
        assert_eq!(
            VoiceChoice::parse(Some(" af_heart ")),
            VoiceChoice::Specific("af_heart".into())
        );

        // Inherit: drawing voice -> machine default -> None.
        assert_eq!(
            VoiceChoice::Inherit.resolve(Some("drawing_v"), Some("machine_v")),
            Some("drawing_v".into())
        );
        assert_eq!(
            VoiceChoice::Inherit.resolve(None, Some("machine_v")),
            Some("machine_v".into())
        );
        assert_eq!(VoiceChoice::Inherit.resolve(None, None), None);

        // Default: machine default (or None), always ignoring drawing voice.
        assert_eq!(
            VoiceChoice::Default.resolve(Some("drawing_v"), Some("machine_v")),
            Some("machine_v".into())
        );
        assert_eq!(VoiceChoice::Default.resolve(Some("drawing_v"), None), None);

        // Specific: overrides both.
        assert_eq!(
            VoiceChoice::Specific("custom_v".into())
                .resolve(Some("drawing_v"), Some("machine_v")),
            Some("custom_v".into())
        );
    }

    #[test]
    fn build_narration_voice_default_overrides_drawing_voice() {
        let mut document = two_narrated_scenes();
        document.meta.narration = Some(NarrationSettings {
            voice: Some("drawing_voice".into()),
            ..Default::default()
        });
        // Use a local command engine that writes a dummy WAV and logs the requested voice.
        let dir = std::env::temp_dir().join(format!(
            "crtalo-voice-test-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let out_log = dir.join("voice.txt");
        let script = dir.join("tts.sh");
        let out_path = out_log.display();
        std::fs::write(
            &script,
            format!(
                "#!/bin/sh\necho \"$2\" > \"{out_path}\"\nffmpeg -y -f lavfi -i anullsrc=r=48000:cl=mono -t 0.1 -c:a pcm_s16le \"$3\" >/dev/null 2>&1\n"
            ),
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = std::fs::metadata(&script).unwrap().permissions();
            perms.set_mode(0o755);
            std::fs::set_permissions(&script, perms).unwrap();
        }
        let settings = crate::ai::VoiceSettings {
            engine: crate::ai::VoiceEngine::Command,
            default_voice: Some("machine_default".into()),
            command: crate::ai::CommandVoice {
                program: script.display().to_string(),
                args: vec!["{text}".into(), "{voice}".into(), "{out}".into()],
                ..Default::default()
            },
            ..Default::default()
        };
        let built = build_narration_with(
            &document,
            &settings,
            &NarrationRequest {
                voice: VoiceChoice::Default,
                burn: true,
                ..Default::default()
            },
            |_, _| {},
        )
        .expect("synthesis succeeds")
        .expect("narration built");
        assert_eq!(built.info.voice.as_deref(), Some("machine_default"));
        assert_eq!(built.info.to_json()["voice"], json!("machine_default"));
        let logged = std::fs::read_to_string(&out_log).unwrap();
        assert_eq!(logged.trim(), "machine_default");
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn test_service(root: &Path) -> Service {
        use std::collections::HashMap;
        use std::sync::{Arc, Mutex, atomic::AtomicUsize};
        Service {
            token: Arc::new(String::new()),
            root: Arc::new(root.to_path_buf()),
            active: Arc::new(AtomicUsize::new(0)),
            prompt_lock: Arc::new(Mutex::new(())),
            prompt_client: Arc::new(Mutex::new(None)),
            catalogue_lock: Arc::new(Mutex::new(())),
            drawing_locks: Arc::new(Mutex::new(HashMap::new())),
            live: Arc::new(Mutex::new(HashMap::new())),
            live_directory: Arc::new(root.join("live")),
            import_root: None,
            leases: crate::file_lease::Registry::at(root.join("leases")),
            share: None,
            share_handle: None,
        }
    }

    #[test]
    fn export_validation_rejects_voice_on_png_and_with_narration_false() {
        let root = std::env::temp_dir().join(format!(
            "crtalo-export-val-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let service = test_service(&root);
        let err = export(
            &service,
            &json!({"id": "d1", "format": "png", "voice": "af_heart"}),
        )
        .unwrap_err();
        let text = err.to_string();
        assert!(
            text.contains("voice applies to mp4 and gif videos, not stills"),
            "{text}"
        );

        let err = export(
            &service,
            &json!({"id": "d1", "format": "mp4", "narration": false, "voice": "default"}),
        )
        .unwrap_err();
        let text = err.to_string();
        assert!(
            text.contains("cannot combine voice with narration: false"),
            "{text}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
