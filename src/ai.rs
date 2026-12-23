//! OpenCode V2 requests. Each request owns a fresh root session whose drawing is staged and
//! committed as one change. Follow-ups continue the session on a newly frozen canvas.
use crate::agents::Agent;
use crate::canvas_api::{
    self, Draft, Picture, Profile,
    control::Control,
    geometry, live,
    look::{self, Frame},
    render,
};
mod cli;
pub mod import;
mod opencode;
pub use crate::canvas_api::{Mode, Scope};
use crate::mcp::{self, Run, ServerState};
use crate::scene::{Document, Element, Patch, Stage};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use image::ImageFormat;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::mpsc::Sender;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;
use uuid::Uuid;
use wait_timeout::ChildExt;

/// The one line a style adds to the prompt: its name, the slug to read, and that the request wins.
pub(crate) fn style_line(slug: &str) -> String {
    let name = if slug == crate::styles::DEFAULT {
        "Default".to_owned()
    } else {
        crate::styles::name_of(slug).unwrap_or_else(|_| slug.to_owned())
    };
    format!(
        "Style: {name}. Read it before drawing with crtalo.style('{slug}') and follow it; the request wins where they differ."
    )
}

/// The request as the prompt opens it: the request text, then the style line when a style was chosen.
pub(crate) fn prompt_head(request: &str, style: Option<&str>) -> String {
    match style {
        Some(slug) => format!("{request}\n{}", style_line(slug)),
        None => request.to_owned(),
    }
}

pub type SharedWake = Arc<Mutex<Option<rune::Waker>>>;
pub fn wake(waker: &SharedWake) {
    if let Ok(guard) = waker.lock()
        && let Some(wake) = guard.as_ref()
    {
        wake();
    }
}

/// Model steps in one turn. Drawing takes many small calls.
const STEPS: u32 = 300;
/// The one OpenCode agent that edits a drawing, in every working mode.
const AGENT: &str = "crtalo";
/// Sessions that can still be followed up.
const KEPT_SESSIONS: usize = 16;
/// Timeout for a single image-generation API call.
const IMAGE_GENERATE_TIMEOUT: Duration = Duration::from_secs(300);
/// Keep serialized `--data` CLI arguments safely below Linux's per-argument limit.
const MAX_REFERENCE_PAYLOAD_BYTES: usize = 80_000;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// The OpenCode server. Used only when `agent` is OpenCode.
    pub server: String,
    /// The OpenCode model as `provider/model`. Used only when `agent` is OpenCode.
    pub model: String,
    /// The coding agent the AI panel runs. A missing setting means OpenCode.
    pub agent: crate::agents::Agent,
    /// The model for `agent` when it is not OpenCode; empty means that agent's default.
    pub agent_model: String,
    pub mcp_port: u16,
    /// The colour theme: `auto`, `system` or a theme's slug. See `themes::ThemeChoice`.
    pub theme: String,
    /// The interface size multiplier for the window chrome: 1.0 is standard,
    /// larger values magnify panels, toolbar, dialogs and labels for dense
    /// displays at 100% OS scaling. A missing key means 1.0. Canvas content
    /// keeps world units and is unaffected. See `AppState::interface_scale`.
    #[serde(default = "default_interface_scale")]
    pub interface_scale: f32,
    /// Whether the window checks for a newer build once a day when it opens. See updates.rs.
    pub update_check_on_launch: bool,
    /// When the last automatic update check ran, in Unix seconds. 0 means never.
    pub last_update_check: u64,
    /// The build that made that last check, as "version commit" (see `updates::running_build`). Empty when
    /// none. A check by another build does not count, so a fresh install is checked when it first opens.
    pub last_update_check_build: String,
    /// A version the person chose to skip in the automatic update prompt. Empty when none.
    pub skipped_update: String,
    /// Whether pointer drags snap to neighbours (alignment, equal spacing, resize and
    /// shape-draw corners). A missing key means on, as snapping always was. See the
    /// snapping module in app. Ctrl/Cmd grid snapping on a move is separate and stays
    /// available while this is off.
    #[serde(default = "default_true")]
    pub smart_snap: bool,
    /// Whether pausing at the end of a pen stroke turns a recognised line, rectangle or
    /// ellipse into that shape on release. Off by default: a held stroke stays freehand,
    /// as it was drawn, unless the person opts in under Settings > Drawing & input.
    /// A missing key means off. See the gesture module in app.
    pub hold_to_shape: bool,
    /// Whether stylus pressure and tilt are recorded on tablet pen strokes. On by default;
    /// when off, tablet strokes keep uniform tool width while the eraser end still erases.
    #[serde(default = "default_true")]
    pub pen_pressure: bool,
    /// Whether recorded freehand pen strokes are path-smoothed. On by default; when off,
    /// strokes keep raw recorded vertices without spline rounding.
    #[serde(default = "default_true")]
    pub stroke_smoothing: bool,
    /// Whether connector flow particles move in the editor and presentations. On by default;
    /// when off they stay still. Saves at once. See flow.rs.
    #[serde(default = "default_true")]
    pub animate_flow: bool,
    /// Display name shown to peers in Live Share sessions. Empty falls back to OS user name.
    #[serde(default)]
    pub display_name: String,
    /// Whether persistent Live Share links may be created and served. Off stops every link.
    pub persistent_links: bool,
    /// Shape-pack ids the person turned off; disabled packs are not searched or inserted.
    pub packs_disabled: Vec<String>,
    /// Favourite shapes as `"pack/id"`, ranked first in Shapes search.
    pub shape_favourites: Vec<String>,
    /// Recent shapes as `"pack/id"`, newest first (at most 24).
    pub shape_recents: Vec<String>,
    /// How inserted icon shapes are drawn: a faithful picture or hand-drawn ink.
    pub icon_look: IconLook,
    /// Whether the window scans the home folders for Crtalo projects in the background at
    /// launch (and on demand). On by default. See `app/projects.rs` and Settings > Files.
    #[serde(default = "default_true")]
    pub project_scan_enabled: bool,
    /// The folders the project scan looks under, as typed (`~` is home). An empty list means
    /// the defaults (`~/dev`, `~/Documents`, `~/Desktop`).
    #[serde(default = "default_scan_roots")]
    pub project_scan_roots: Vec<String>,
    /// Voice engine for narrated videos. Per machine, never saved in drawings. Boxed so `Settings`
    /// stays small in every state and async future that carries it.
    #[serde(default)]
    pub voice: Box<VoiceSettings>,
    /// Last-used connector/arrow defaults remembered across sessions.
    #[serde(default)]
    pub arrow_defaults: SavedArrowDefaults,
    /// Preferences for opening clickable element links (local file editor & browser safety prompts).
    #[serde(default)]
    pub links: LinkSettings,
}

/// Settings for opening element links (local file editor choice & trust prompts).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct LinkSettings {
    pub editor_mode: EditorMode,
    /// Binary name or absolute path used when `editor_mode == EditorMode::Custom`. Never run via a shell.
    pub custom_editor_cmd: String,
    /// Argv template tokens supporting `{path}`, `{line}`, `{col}`, `{end_line}`.
    pub custom_editor_args: Vec<String>,
    /// Prompt before opening local files outside the current drawing's project folder.
    pub confirm_external_files: bool,
    /// Prompt before opening non-HTTPS (`http://`) links to non-loopback hosts.
    pub confirm_insecure_http: bool,
}

impl Default for LinkSettings {
    fn default() -> Self {
        Self {
            editor_mode: EditorMode::Auto,
            custom_editor_cmd: String::new(),
            custom_editor_args: vec!["{path}".into()],
            confirm_external_files: true,
            confirm_insecure_http: true,
        }
    }
}

/// Which editor opens local file element links.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum EditorMode {
    /// Recognized GUI `$VISUAL`/`$EDITOR` (for line/column jump), else OS default file editor.
    #[default]
    Auto,
    /// Always hand off to the OS default file editor (`text/plain` handler / `open -t` / Windows assoc).
    SystemDefault,
    VsCode,
    Cursor,
    Zed,
    Sublime,
    JetBrains,
    NeovimTerminal,
    HelixTerminal,
    Custom,
}

impl EditorMode {
    pub const ALL: [Self; 10] = [
        Self::Auto,
        Self::SystemDefault,
        Self::VsCode,
        Self::Cursor,
        Self::Zed,
        Self::Sublime,
        Self::JetBrains,
        Self::NeovimTerminal,
        Self::HelixTerminal,
        Self::Custom,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto (default editor)",
            Self::SystemDefault => "System default",
            Self::VsCode => "VS Code",
            Self::Cursor => "Cursor",
            Self::Zed => "Zed",
            Self::Sublime => "Sublime Text",
            Self::JetBrains => "JetBrains",
            Self::NeovimTerminal => "Neovim (terminal)",
            Self::HelixTerminal => "Helix (terminal)",
            Self::Custom => "Custom…",
        }
    }
}

/// Persisted connector & arrow style defaults, remembered across tool switches and restarts.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct SavedArrowDefaults {
    pub route: crate::scene::Route,
    pub smart_grid: bool,
    pub corner_radius: f32,
    pub dash: crate::scene::Dash,
    pub line_jump: crate::scene::LineJump,
    pub avoid_crossings: bool,
    pub grid_step: f32,
    pub line_spacing: f32,
    pub clearance: f32,
    pub stroke_width: f32,
    pub arrow_start: Option<crate::scene::Arrowhead>,
    pub arrow_end: Option<crate::scene::Arrowhead>,
    pub relation: Option<crate::scene::Relation>,
    pub line_arrow_start: Option<crate::scene::Arrowhead>,
    pub line_arrow_end: Option<crate::scene::Arrowhead>,
}

impl Default for SavedArrowDefaults {
    fn default() -> Self {
        Self {
            route: crate::scene::Route::Straight,
            smart_grid: false,
            corner_radius: crate::scene::DEFAULT_ELBOW_CORNER_RADIUS,
            dash: crate::scene::Dash::Solid,
            line_jump: crate::scene::LineJump::None,
            avoid_crossings: true,
            grid_step: crate::scene::DEFAULT_GRID_STEP,
            line_spacing: crate::scene::DEFAULT_LINE_SPACING,
            clearance: crate::scene::DEFAULT_CLEARANCE,
            stroke_width: 1.5,
            arrow_start: None,
            arrow_end: None,
            relation: None,
            line_arrow_start: None,
            line_arrow_end: None,
        }
    }
}

/// Voice settings for narrated videos, remembered per machine.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct VoiceSettings {
    /// `"none"` (default), `"command"`, or `"http"`.
    pub engine: VoiceEngine,
    pub command: CommandVoice,
    pub http: HttpVoice,
    /// Voice used when a drawing names none.
    pub default_voice: Option<String>,
}

/// Which speech engine is configured.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum VoiceEngine {
    /// No narration synthesis; the default.
    #[default]
    None,
    /// A local program on this computer.
    Command,
    /// An OpenAI-compatible speech server.
    Http,
}

/// A local program that writes a WAV file for narration text.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct CommandVoice {
    /// Program, resolved on PATH with `setup_assistant::find_program`.
    pub program: String,
    /// Arguments. Placeholders: `{out}` (WAV path to write), `{voice}`, `{rate}`, `{text_file}`.
    /// Text is also written to stdin. No shell is involved.
    pub args: Vec<String>,
    /// Optional program and args that print one voice id per line (for the voice picker).
    pub list_voices: Option<Vec<String>>,
    /// Which preset filled this in, for the UI only.
    pub preset: Option<String>,
}

/// An OpenAI-compatible `POST {base_url}/audio/speech` speech server.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct HttpVoice {
    /// OpenAI-compatible speech endpoint base (OpenAI, Kokoro-FastAPI, LocalAI, ...).
    pub base_url: String,
    pub model: String,
    /// Name of an environment variable or a file path holding the key. Never the key itself.
    pub key_env: Option<String>,
    pub key_file: Option<PathBuf>,
    /// Person confirmed that narration text is sent to this host. Reset when `base_url`'s host changes.
    pub allowed_host: Option<String>,
}

/// How an inserted SVG icon is drawn.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum IconLook {
    /// Faithful picture of the SVG.
    #[default]
    Picture,
    /// Converted to a hand-drawn outline with a marker wash.
    Ink,
}

fn default_true() -> bool {
    true
}
fn default_scan_roots() -> Vec<String> {
    crate::app::projects::DEFAULT_SCAN_ROOTS
        .iter()
        .map(|r| r.to_string())
        .collect()
}
fn default_interface_scale() -> f32 {
    1.0
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            server: String::new(),
            model: String::new(),
            agent: crate::agents::Agent::OpenCode,
            agent_model: String::new(),
            mcp_port: 7331,
            theme: "auto".to_owned(),
            update_check_on_launch: true,
            last_update_check: 0,
            last_update_check_build: String::new(),
            skipped_update: String::new(),
            smart_snap: true,
            hold_to_shape: false,
            pen_pressure: true,
            stroke_smoothing: true,
            animate_flow: true,
            interface_scale: 1.0,
            display_name: String::new(),
            persistent_links: true,
            packs_disabled: Vec::new(),
            shape_favourites: Vec::new(),
            shape_recents: Vec::new(),
            icon_look: IconLook::Picture,
            project_scan_enabled: true,
            project_scan_roots: default_scan_roots(),
            voice: Box::default(),
            arrow_defaults: SavedArrowDefaults::default(),
            links: LinkSettings::default(),
        }
    }
}
impl Settings {
    pub fn path() -> PathBuf {
        crate::paths::config_dir().join("settings.json")
    }
    pub fn load() -> Self {
        fs::read(Self::path())
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }
    /// In unit tests, skip touching the real user config file unless a test explicitly
    /// overrides `CRTALO_HOME` or `XDG_CONFIG_HOME`.
    fn test_write_skipped() -> bool {
        #[cfg(test)]
        {
            std::env::var_os("CRTALO_HOME").is_none()
                && std::env::var_os("XDG_CONFIG_HOME").is_none()
        }
        #[cfg(not(test))]
        {
            false
        }
    }

    fn write_atomic(path: &Path, settings: &Settings) -> Result<(), String> {
        let dir = path.parent().ok_or("Missing settings directory")?;
        let temp = dir.join(format!(
            "settings.{}.{}.tmp",
            std::process::id(),
            Uuid::new_v4().simple()
        ));
        let bytes = serde_json::to_vec_pretty(settings).map_err(|e| e.to_string())?;
        let write_result = (|| -> std::io::Result<()> {
            let mut file = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&temp)?;
            std::io::Write::write_all(&mut file, &bytes)?;
            file.sync_all()?;
            drop(file);
            fs::rename(&temp, path)?;
            Ok(())
        })();
        if let Err(e) = write_result {
            let _ = fs::remove_file(&temp);
            return Err(e.to_string());
        }
        Ok(())
    }

    fn open_lock(path: &Path) -> Result<fs::File, String> {
        let dir = path.parent().ok_or("Missing settings directory")?;
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let lock_path = dir.join("settings.lock");
        let file = fs::OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(&lock_path)
            .map_err(|e| e.to_string())?;
        file.lock().map_err(|e| e.to_string())?;
        Ok(file)
    }

    /// Locked read-modify-write against an explicit `settings.json` path.
    /// If the file is missing, starts from `Settings::default()`.
    /// If the file exists but cannot be read or parsed as JSON, refuses to overwrite it.
    pub(crate) fn update_at(
        path: &Path,
        f: impl FnOnce(&mut Settings),
    ) -> Result<Settings, String> {
        let _lock = Self::open_lock(path)?;
        let mut current = match fs::read(path) {
            Ok(bytes) => serde_json::from_slice::<Settings>(&bytes).map_err(|e| {
                format!(
                    "Refusing to overwrite unreadable settings file {}: {e}",
                    path.display()
                )
            })?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Settings::default(),
            Err(e) => {
                return Err(format!(
                    "Refusing to overwrite unreadable settings file {}: {e}",
                    path.display()
                ));
            }
        };
        f(&mut current);
        Self::write_atomic(path, &current)?;
        Ok(current)
    }

    /// Locked read-modify-write of the user's `settings.json`.
    pub fn update(f: impl FnOnce(&mut Settings)) -> Result<Settings, String> {
        crate::migrate::write_allowed()?;
        if Self::test_write_skipped() {
            let mut next = Self::load();
            f(&mut next);
            return Ok(next);
        }
        Self::update_at(&Self::path(), f)
    }

    pub fn save(&self) -> Result<(), String> {
        crate::migrate::write_allowed()?;
        if Self::test_write_skipped() {
            return Ok(());
        }
        let path = Self::path();
        let _lock = Self::open_lock(&path)?;
        Self::write_atomic(&path, self)
    }
    pub fn model_ref(&self) -> Result<Option<Value>, String> {
        if self.model.trim().is_empty() {
            return Ok(None);
        }
        let (provider, id) = self
            .model
            .split_once('/')
            .ok_or("Model must be provider/model")?;
        let (id, variant) = id
            .split_once('#')
            .map_or((id, None), |(id, variant)| (id, Some(variant)));
        if provider.is_empty() || id.is_empty() || variant == Some("") {
            return Err("Model must be provider/model".into());
        }
        let mut model = json!({"providerID":provider,"id":id});
        if let Some(variant) = variant {
            model["variant"] = json!(variant);
        }
        Ok(Some(model))
    }
}

#[derive(Clone, Debug)]
pub struct Model {
    pub id: String,
    pub name: String,
    pub tools: bool,
    pub vision: bool,
    pub variants: Vec<String>,
}

fn parse_model(v: &Value) -> Option<Model> {
    let provider = v.get("providerID")?.as_str()?;
    let id = v.get("id")?.as_str()?;
    let caps = v.get("capabilities")?;
    Some(Model {
        id: format!("{provider}/{id}"),
        name: v
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or(id)
            .to_owned(),
        tools: caps.get("tools").and_then(Value::as_bool).unwrap_or(false),
        vision: caps
            .get("input")
            .and_then(Value::as_array)
            .is_some_and(|a| a.iter().any(|x| x == "image")),
        variants: v
            .get("variants")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|x| x.get("id").and_then(Value::as_str).map(str::to_owned))
            .collect(),
    })
}

pub fn discover(
    settings: &Settings,
    location: Option<&Path>,
) -> Result<(Model, Vec<Model>), String> {
    if settings.agent != Agent::OpenCode {
        return Ok(cli::models(settings.agent));
    }
    // A freshly opened OpenCode Location can report no default while plugins settle.
    let mut default = None;
    for attempt in 0..6 {
        let value = api_at(settings, location, "get", "/api/model/default", None)?;
        default = parse_model(value.get("data").unwrap_or(&value));
        if default.is_some() {
            break;
        }
        if attempt < 5 {
            std::thread::sleep(std::time::Duration::from_secs(1));
        }
    }
    let default = default.unwrap_or_else(|| Model {
        id: "(not configured)".into(),
        name: "No default".into(),
        tools: false,
        vision: false,
        variants: vec![],
    });
    let list = api_at(settings, location, "get", "/api/model", None)?;
    let mut models: Vec<_> = list
        .get("data")
        .and_then(Value::as_array)
        .ok_or("OpenCode returned an invalid model list")?
        .iter()
        .filter(|v| v.get("enabled").and_then(Value::as_bool) != Some(false))
        .filter_map(parse_model)
        .filter(|m| m.tools)
        .collect();
    models.sort_by(|a, b| a.id.cmp(&b.id));
    Ok((default, models))
}

fn selected_model(settings: &Settings, location: &Path) -> Result<Model, String> {
    let (default, models) = discover(settings, Some(location))
        .map_err(|e| format!("Cannot discover OpenCode models: {e}"))?;
    choose_model(settings, default, models)
}

fn choose_model(settings: &Settings, default: Model, models: Vec<Model>) -> Result<Model, String> {
    let selected = match settings.model_ref()? {
        None => default,
        Some(reference) => {
            let key = format!(
                "{}/{}",
                reference["providerID"].as_str().unwrap(),
                reference["id"].as_str().unwrap()
            );
            let model = models.into_iter().find(|m| m.id == key).ok_or_else(|| format!("Model {key} is unavailable or does not support tools. Choose an enabled tool-capable model in Settings."))?;
            if let Some(variant) = reference.get("variant").and_then(Value::as_str)
                && !model.variants.iter().any(|v| v == variant)
            {
                return Err(format!(
                    "Variant {variant} is unavailable for {key}; choose another in Settings."
                ));
            }
            model
        }
    };
    if !selected.tools {
        return Err(format!(
            "Server default {} does not support tools. Choose an enabled tool-capable model in Settings.",
            selected.id
        ));
    }
    Ok(selected)
}

#[derive(Debug)]
#[allow(dead_code)] // The editor split consumes the live progress events.
pub enum Event {
    /// Everything drawn so far in this turn, after every accepted call.
    Preview {
        session_id: String,
        patch: Patch,
    },
    /// One accepted call: added or changed elements in drawing order, and removed ones.
    Strokes {
        session_id: String,
        elements: Vec<Element>,
        removed_ids: Vec<String>,
        stage: Option<Stage>,
    },
    /// The AI moved on to this stage.
    Stage {
        session_id: String,
        stage: Stage,
    },
    /// The AI looked at this world rectangle.
    Look {
        session_id: String,
        world: geometry::Rect,
    },
    /// New image files the coming Finished patch uses. Copy them beside the document first.
    Assets {
        session_id: String,
        files: Vec<PathBuf>,
    },
    /// The run ended. The patch is everything drawn in this turn; commit it with the run's scope.
    Finished {
        session_id: String,
        patch: Option<Patch>,
    },
    Failed {
        session_id: String,
        message: String,
    },
    Models {
        server: String,
        result: Result<(Model, Vec<Model>), String>,
    },
    Progress {
        session_id: String,
        message: String,
    },
    /// The file or the failure, and a note about the export (such as elements on no page).
    Exported(Result<PathBuf, String>, Option<String>),
}

/// One request, frozen at the moment it was sent.
#[derive(Clone, Debug)]
pub struct Request {
    pub document: Document,
    pub revision: u64,
    pub selection: Vec<String>,
    /// In world units.
    pub pointer: [f32; 2],
    /// Canvas size in points, for pictures of what the person really sees.
    pub window: [f32; 2],
    pub dark: bool,
    pub text: String,
    pub mode: Mode,
    /// The model for this request. Empty means the saved default.
    pub model: String,
    /// The folder with the document's images.
    pub assets: Option<PathBuf>,
    /// A part of the canvas the person marked, `[left, top, right, bottom]` in world units.
    /// The run works only inside it; `selection` then holds the elements it contains.
    pub region: Option<[f32; 4]>,
    /// The style the ask chose, by slug (Default is "default"). None names no style: the prompt gets no style line.
    pub style: Option<String>,
}

/// An app-owned session that can be followed up.
#[derive(Clone)]
struct Session {
    settings: Settings,
    mode: Mode,
    scope: Scope,
    /// Elements earlier turns added. A follow-up may change them.
    owned: Vec<String>,
    /// Held by the turn that uses the session, so a follow-up starts after the last one's cleanup.
    turn: Arc<AtomicBool>,
    started: std::time::Instant,
    /// The agent's own session ID for follow-ups: a Claude Code session UUID, or the Codex thread
    /// ID learned from its first turn. None for OpenCode, which keeps its own session.
    cli_id: Option<String>,
}

#[derive(Clone)]
pub struct Client {
    pub settings: Settings,
    pub server: ServerState,
    location: PathBuf,
    sessions: Arc<Mutex<HashMap<String, Session>>>,
}

/// What a worker thread needs for one turn.
struct Turn {
    id: String,
    text: String,
    document: Document,
    control: Arc<Control>,
    follow_up: bool,
    style: Option<String>,
}

#[allow(dead_code)] // Follow-up and pen controls are the editor split's public integration points.
impl Client {
    pub fn location(&self) -> PathBuf {
        self.location.clone()
    }

    #[cfg(test)]
    pub(crate) fn dummy_for_test() -> Self {
        Self {
            settings: Settings::default(),
            server: ServerState {
                token: "test".into(),
                active: Arc::default(),
            },
            location: PathBuf::from("test-ai-location"),
            sessions: Arc::default(),
        }
    }
    pub fn start(settings: Settings) -> Result<Self, String> {
        if settings.agent == Agent::OpenCode {
            settings.model_ref()?;
        }
        let token = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
        let location =
            crate::paths::state_dir().join(format!("instance-{}", Uuid::new_v4().simple()));
        render::private_directory(&location)?;
        render::write_private(&location.join("token"), token.as_bytes())?;
        render::write_private(
            &location.join("owner.json"),
            &serde_json::to_vec(&json!({
                "pid":std::process::id(), "server":settings.server
            }))
            .map_err(|e| e.to_string())?,
        )?;
        render::write_private(
            &location.join("opencode.json"),
            &serde_json::to_vec_pretty(&config(&location, settings.mcp_port))
                .map_err(|e| e.to_string())?,
        )?;
        // Start the listener last so a filesystem error cannot strand the port.
        let server = mcp::start(token, settings.mcp_port)?;
        let recovery_settings = settings.clone();
        std::thread::spawn(move || recover_owned_sessions(&recovery_settings));
        Ok(Self {
            settings,
            server,
            location,
            sessions: Arc::default(),
        })
    }

    /// Starts a request in a fresh session and returns its ID.
    pub fn submit(
        &self,
        request: Request,
        tx: Sender<Event>,
        waker: SharedWake,
    ) -> Result<String, String> {
        let id = format!("ses_{}", Uuid::new_v4().simple());
        let mut session_settings = self.settings.clone();
        // The Ask panel's per-ask model rides on the request; it never changes saved settings.
        // An empty request model means "the saved default": keep the stored Settings model
        // (service prompt_document and smoke pass String::new() for exactly this).
        let asked = request.model.trim();
        if !asked.is_empty() {
            if session_settings.agent == Agent::OpenCode {
                session_settings.model = asked.to_owned();
            } else {
                session_settings.agent_model = asked.to_owned();
            }
        }
        let session = Session {
            settings: session_settings,
            mode: request.mode,
            scope: Scope::default(),
            owned: Vec::new(),
            turn: Arc::default(),
            started: std::time::Instant::now(),
            // Claude Code takes its session ID up front; Codex reports its thread ID in the first turn.
            cli_id: (self.settings.agent == Agent::Claude).then(|| Uuid::new_v4().to_string()),
        };
        self.begin(id.clone(), session, request, false, tx, waker)?;
        Ok(id)
    }

    /// Continues a session with a newly frozen canvas. The mode stays the one it began with.
    pub fn follow_up(
        &self,
        session_id: &str,
        request: Request,
        tx: Sender<Event>,
        waker: SharedWake,
    ) -> Result<(), String> {
        let session = self
            .sessions
            .lock()
            .map_err(|_| "AI state unavailable")?
            .get(session_id)
            .cloned()
            .ok_or("That request can no longer be continued; start a new one")?;
        self.begin(session_id.to_owned(), session, request, true, tx, waker)
    }

    /// What a run may change. The app commits its patch with this scope.
    pub fn scope(&self, session_id: &str) -> Scope {
        self.sessions
            .lock()
            .ok()
            .and_then(|s| s.get(session_id).map(|s| s.scope.clone()))
            .unwrap_or_default()
    }

    /// Whether follow_up would accept this session.
    pub fn can_follow_up(&self, session_id: &str) -> bool {
        self.sessions
            .lock()
            .is_ok_and(|s| s.contains_key(session_id))
    }

    fn begin(
        &self,
        id: String,
        mut session: Session,
        request: Request,
        follow_up: bool,
        tx: Sender<Event>,
        waker: SharedWake,
    ) -> Result<(), String> {
        if request.text.trim().is_empty() {
            return Err("Enter a prompt first".into());
        }
        let mode = session.mode;
        if session
            .turn
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return Err("The previous turn is still ending; try the follow-up shortly".into());
        }
        session
            .owned
            .retain(|id| request.document.elements.iter().any(|e| &e.id == id));
        session.scope =
            canvas_api::editor_scope(&request.selection, &session.owned, request.region);
        let draft = draft(&request, mode, &session.scope);
        let control: Arc<Control> = Arc::default();
        let turn = Turn {
            id: id.clone(),
            text: request.text,
            document: request.document,
            control: control.clone(),
            follow_up,
            style: request.style,
        };
        {
            let mut active = match self.server.active.lock() {
                Ok(active) => active,
                Err(_) => {
                    session.turn.store(false, Ordering::Release);
                    return Err("AI state unavailable".into());
                }
            };
            if active.contains_key(&id) {
                session.turn.store(false, Ordering::Release);
                return Err("An AI request is already running".into());
            }
            active.insert(
                id.clone(),
                Run {
                    session_id: id.clone(),
                    settings: session.settings.clone(),
                    draft,
                    control,
                    serial: Arc::default(),
                    script: Arc::new(Mutex::new(
                        canvas_api::scoped_script::ScopedScriptSession::new(format!("editor-{id}"))
                            .for_agent(),
                    )),
                    directory: self.location.clone(),
                    assets: self.location.join(format!("{id}.assets")),
                    tx: tx.clone(),
                    waker: waker.clone(),
                },
            );
        }
        let mut client = self.clone();
        client.settings = session.settings.clone();
        let lock = session.turn.clone();
        if let Ok(mut sessions) = self.sessions.lock() {
            sessions.insert(id, session);
            while sessions.len() > KEPT_SESSIONS {
                let oldest = sessions
                    .iter()
                    .min_by_key(|(_, s)| s.started)
                    .map(|(id, _)| id.clone());
                match oldest {
                    Some(id) => sessions.remove(&id),
                    None => break,
                };
            }
        }
        std::thread::spawn(move || {
            struct TurnGuard(Arc<AtomicBool>);
            impl Drop for TurnGuard {
                fn drop(&mut self) {
                    self.0.store(false, Ordering::Release);
                }
            }
            let _guard = TurnGuard(lock);
            let result = if turn.control.stopped() {
                Err("Cancelled".into())
            } else {
                client.run(&turn)
            };
            let run = client.take(&turn.id, Some(&turn.control));
            if turn.control.report() {
                match result {
                    Ok(()) => client.deliver(&turn.id, run),
                    Err(message) => {
                        let _ = tx.send(Event::Failed {
                            session_id: turn.id.clone(),
                            message,
                        });
                    }
                }
            }
            wake(&waker);
        });
        Ok(())
    }

    /// Removes the active run, if it is this one. Afterwards no tool call can change it.
    fn take(&self, id: &str, control: Option<&Arc<Control>>) -> Option<Run> {
        let mut active = self.server.active.lock().ok()?;
        let mine = active
            .get(id)
            .is_some_and(|r| control.is_none_or(|c| Arc::ptr_eq(c, &r.control)));
        if mine { active.remove(id) } else { None }
    }

    /// Sends the finished drawing and remembers what it added.
    fn deliver(&self, id: &str, run: Option<Run>) {
        let Some(run) = run else { return };
        let patch = run.draft.patch("AI drawing");
        if let Some(patch) = &patch {
            let files = live::images(&run.assets, patch);
            if !files.is_empty() {
                let _ = run.tx.send(Event::Assets {
                    session_id: id.into(),
                    files,
                });
            }
            let old: std::collections::HashSet<&str> = run
                .draft
                .base
                .elements
                .iter()
                .map(|e| e.id.as_str())
                .collect();
            if let Ok(mut sessions) = self.sessions.lock()
                && let Some(session) = sessions.get_mut(id)
            {
                let added = patch
                    .upsert_elements
                    .iter()
                    .filter(|e| !old.contains(e.id.as_str()))
                    .map(|e| e.id.clone());
                session.owned.extend(added);
            }
        }
        let _ = run.tx.send(Event::Finished {
            session_id: id.into(),
            patch,
        });
        wake(&run.waker);
    }

    /// Stops a run and discards what it drew. It cannot be followed up.
    pub fn cancel(&self, session_id: &str) {
        let mut settings = self.settings.clone();
        if let Ok(mut sessions) = self.sessions.lock()
            && let Some(session) = sessions.remove(session_id)
        {
            settings = session.settings;
        }
        if let Some(run) = self.take(session_id, None) {
            run.control.stop();
            settings = run.settings;
            let _ = fs::remove_dir_all(run.assets);
        }
        let id = session_id.to_owned();
        // Other agents stop when their child process is killed: the turn's wait loop does that.
        if settings.agent == Agent::OpenCode {
            std::thread::spawn(move || {
                let _ = interrupt(&settings, &id);
                let _ = archive(&settings, &id);
            });
        }
    }

    /// The person takes the pen for a moment: the AI's tool calls wait. False if it was not running.
    pub fn pause(&self, session_id: &str) -> bool {
        self.control(session_id).is_some_and(|c| c.pause())
    }

    pub fn resume(&self, session_id: &str) -> bool {
        self.control(session_id).is_some_and(|c| c.resume())
    }

    pub fn is_paused(&self, session_id: &str) -> bool {
        self.control(session_id).is_some_and(|c| c.is_paused())
    }

    fn control(&self, session_id: &str) -> Option<Arc<Control>> {
        let active = self.server.active.lock().ok()?;
        active.get(session_id).map(|r| r.control.clone())
    }

    /// The person takes over: the AI stops and the strokes so far are kept, through the usual
    /// Finished event. The session is interrupted and archived behind the scenes and can be
    /// followed up. False if the run had already ended.
    pub fn finish_now(&self, session_id: &str) -> bool {
        let Some(run) = self.take(session_id, None) else {
            return false;
        };
        run.control.stop();
        if !run.control.report() {
            return false;
        }
        self.deliver(session_id, Some(run));
        true
    }

    /// One turn on the chosen agent. The shared lifecycle (pictures, events, cleanup) is here; the
    /// agent's own steps are in `opencode` (sessions) or `cli` (a child process per turn).
    fn run(&self, turn: &Turn) -> Result<(), String> {
        let result = match self.settings.agent {
            Agent::OpenCode => self.run_opencode(turn),
            agent => cli::run(self, turn, agent),
        };
        remove_pictures(&self.location, &turn.id);
        result
    }

    /// Renders what the person sees, and the whole canvas when there is more of it.
    fn freeze_pictures(&self, turn: &Turn, vision: bool) -> Result<Vec<(PathBuf, Frame)>, String> {
        let (snapshot, dark, paper, assets) = {
            let active = self.server.active.lock().map_err(|_| "AI unavailable")?;
            let run = active
                .get(&turn.id)
                .filter(|r| Arc::ptr_eq(&r.control, &turn.control))
                .ok_or("Cancelled")?;
            let d = &run.draft;
            (d.snapshot, d.dark, d.paper.clone(), d.assets.clone())
        };
        let frames: Vec<Frame> = match snapshot {
            Some(s) if vision => std::iter::once(s.main).chain(s.overview).collect(),
            _ => Vec::new(),
        };
        let mine = crate::app::hand::saved();
        let shots: Vec<Result<Picture, String>> = std::thread::scope(|scope| {
            let handles: Vec<_> = frames
                .iter()
                .map(|frame| {
                    let shot = render::Shot {
                        document: &turn.document,
                        assets: &assets,
                        frame: *frame,
                        dark,
                        paper: paper.as_deref(),
                        plain: true,
                        grid: false,
                        only: &[],
                        mine: mine.as_ref(),
                    };
                    scope.spawn(move || {
                        let png = render::picture(&shot, &self.location)?;
                        look::bounded(png, look::MAX_IMAGE_BYTES)
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|h| h.join().unwrap_or_else(|_| Err("Rendering failed".into())))
                .collect()
        });
        let mut files = Vec::new();
        let mut pictures = Vec::new();
        for ((frame, shot), name) in frames.iter().zip(shots).zip(["canvas", "overview"]) {
            // Without a picture the run continues from the scene itself.
            let Ok(picture) = shot else { continue };
            let extension = if picture.mime == "image/jpeg" {
                "jpg"
            } else {
                "png"
            };
            let path = self
                .location
                .join(format!("{}.{name}.{extension}", turn.id));
            let _ = fs::remove_file(&path);
            render::write_private(&path, &picture.bytes)?;
            files.push((path, *frame));
            pictures.push(picture);
        }
        let mut active = self.server.active.lock().map_err(|_| "AI unavailable")?;
        let run = active
            .get_mut(&turn.id)
            .filter(|r| Arc::ptr_eq(&r.control, &turn.control))
            .ok_or("Cancelled")?;
        run.draft.vision = vision;
        // Keep the frame metadata even for text-only models or failed renders. It still
        // describes the frozen viewport, selection and any whole-canvas overview.
        run.draft.attached = Arc::new(pictures);
        Ok(files)
    }

    /// The words of a turn, the same for every agent: the request, the context and a line for
    /// each attached picture.
    fn prompt_text(&self, turn: &Turn, pictures: &[(PathBuf, Frame)]) -> Result<String, String> {
        let context = {
            let active = self.server.active.lock().map_err(|_| "AI unavailable")?;
            let run = active
                .get(&turn.id)
                .filter(|r| Arc::ptr_eq(&r.control, &turn.control))
                .ok_or("Cancelled")?;
            context(&run.draft, turn.follow_up)
        };
        let mut text = format!(
            "{}\n\n{context}",
            prompt_head(&turn.text, turn.style.as_deref())
        );
        for (path, frame) in pictures {
            let (name, what) = picture_name(path);
            let [x, y, w, h] = frame.world.map(geometry::round);
            text.push_str(&format!(
                "\nAttached picture {name} shows {what}: world [{x},{y},{w},{h}] at {} pixels per unit.",
                frame.scale
            ));
        }
        Ok(text)
    }

    fn prompt(&self, turn: &Turn, pictures: &[(PathBuf, Frame)]) -> Result<Value, String> {
        let text = self.prompt_text(turn, pictures)?;
        let mut files = Vec::new();
        for (path, _) in pictures {
            let (name, what) = picture_name(path);
            let uri = reqwest::Url::from_file_path(path)
                .map_err(|_| "Invalid canvas preview path")?
                .to_string();
            let extension = path.extension().and_then(|e| e.to_str()).unwrap_or("png");
            files.push(json!({"uri":uri,"name":format!("{name}.{extension}"),"description":format!("The frozen Crtalo canvas: {what}")}));
        }
        let mut prompt = json!({"id":format!("msg_{}", Uuid::new_v4().simple()),"text":text});
        if !files.is_empty() {
            prompt["files"] = json!(files);
        }
        Ok(prompt)
    }

    fn is_active(&self, turn: &Turn) -> bool {
        self.server.active.lock().is_ok_and(|active| {
            active
                .get(&turn.id)
                .is_some_and(|r| Arc::ptr_eq(&r.control, &turn.control))
        })
    }
}

/// The private Location: one editor agent with every editing tool, whatever the working mode.
fn config(location: &Path, port: u16) -> Value {
    let agent = json!({
        "description": "Crtalo canvas editor",
        "mode": "primary",
        "system": canvas_api::editor_system(),
        "steps": STEPS,
        "permissions": permissions(),
    });
    let token = format!("Bearer {{file:{}}}", location.join("token").display());
    json!({
        "$schema":"https://opencode.ai/config.json",
        "mcp":{"servers":{"crtalo":{"type":"remote","url":format!("http://127.0.0.1:{port}/mcp"),"oauth":false,"codemode":false,"headers":{"Authorization":token}}}},
        "agents": {(AGENT): agent}
    })
}

/// The staged copy of the canvas a turn draws on.
fn draft(request: &Request, mode: Mode, scope: &Scope) -> Draft {
    let mut draft = Draft::new(
        request.document.clone(),
        request.revision,
        Profile::Editor,
        mode,
    );
    let window = if request.window.iter().all(|n| (50.0..=20_000.0).contains(n)) {
        request.window
    } else {
        [1200.0, 800.0]
    };
    draft.canvas = live::view(&request.document, window);
    if let Some([left, top, right, bottom]) = request.region {
        // The run is shown the marked part, with some room around it, and works only inside it.
        let pad = ((right - left).max(bottom - top) * 0.05).max(24.0);
        draft.canvas = [
            left - pad,
            top - pad,
            right - left + pad * 2.0,
            bottom - top + pad * 2.0,
        ];
    }
    draft.scope = scope.clone();
    draft.selection = request.selection.clone();
    draft.pointer = Some(request.pointer);
    draft.dark = request.dark;
    draft.paper = request.document.meta.paper.clone();
    draft.brief = request.text.chars().take(4_000).collect();
    draft.assets.extend(request.assets.clone());
    let selected = geometry::union_all(
        request
            .document
            .elements
            .iter()
            .filter(|e| request.selection.contains(&e.id))
            .map(|e| geometry::element_bounds(&request.document, e)),
    );
    let pointer = match request.region {
        Some([l, t, r, b]) => [(l + r) / 2.0, (t + b) / 2.0],
        None => request.pointer,
    };
    draft.snapshot = Some(look::snapshot(
        draft.canvas,
        window,
        selected,
        pointer,
        geometry::content_bounds(&request.document),
    ));
    draft
}

/// What the model is told with every prompt.
fn context(draft: &Draft, follow_up: bool) -> String {
    let [x, y, w, h] = geometry::report(draft.canvas);
    let mut text = format!(
        "Canvas revision {}. Working mode: {}; switch with canvas.set_mode({{mode}}) in a script if another fits better. You may {}. The person sees world [{x},{y},{w},{h}].",
        draft.revision,
        draft.mode.name(),
        draft.scope.describe()
    );
    if let Some([l, t, r, b]) = draft.scope.region {
        text.push_str(&format!(
            " The person marked the region [{:.0},{:.0},{:.0},{:.0}] (x, y, width, height). Work only inside it: anything you add or change that reaches outside is refused.",
            l, t, r - l, b - t
        ));
    } else if let Some([px, py]) = draft.pointer {
        text.push_str(&format!(" Their pointer is at [{px:.0},{py:.0}]."));
    }
    if !draft.selection.is_empty() {
        text.push_str(&format!(
            " {} elements are selected; canvas.state() lists them first.",
            draft.selection.len()
        ));
    }
    if follow_up {
        text.push_str(" This continues the same drawing on the canvas as it is now; what you drew before may have been edited. Call canvas.state() first.");
    }
    if let Some(snapshot) = draft.snapshot {
        text.push_str(&format!(
            " Frozen main picture rectangle: {:?}.",
            geometry::report(snapshot.main.world)
        ));
        if let Some(overview) = snapshot.overview {
            text.push_str(&format!(
                " Whole-canvas thumbnail rectangle: {:?}.",
                geometry::report(overview.world)
            ));
        }
    }
    if !draft.vision {
        text.push_str(" You cannot see pictures in this run; work from canvas.state() and measured bounds, and skip canvas.look.");
    }
    text
}

fn idle_time(session: &Value) -> Option<f64> {
    session.pointer("/time/idle").and_then(Value::as_f64)
}

/// The outcome of this turn. A continued session still shows the last turn's outcome until it has
/// been busy and idle again.
fn outcome(session: &Value, baseline: Option<f64>) -> Option<&str> {
    let idle = idle_time(session);
    let busy = session.pointer("/time/busy").and_then(Value::as_f64);
    if baseline.is_some() && idle == baseline {
        return None;
    }
    if let (Some(busy), Some(idle)) = (busy, idle)
        && busy > idle
    {
        return None;
    }
    session.get("outcome").and_then(Value::as_str)
}

/// The name and description of a frozen picture: the whole canvas or what the person sees.
fn picture_name(path: &Path) -> (&'static str, &'static str) {
    if path.to_string_lossy().contains(".overview.") {
        ("overview", "the whole canvas")
    } else {
        ("canvas", "what the person sees")
    }
}

fn remove_pictures(location: &Path, id: &str) {
    for name in [
        "canvas.png",
        "canvas.jpg",
        "overview.png",
        "overview.jpg",
        "png",
        "rune-canvas.json",
    ] {
        let _ = fs::remove_file(location.join(format!("{id}.{name}")));
    }
}

/// Poll independent, short authenticated requests; a long model turn never holds a CLI open.
fn wait_for_completion(
    active: impl Fn() -> bool,
    mut poll: impl FnMut() -> Result<Option<Result<(), String>>, String>,
    mut interrupt: impl FnMut(),
    mut progress: impl FnMut(Duration),
    mut pause: impl FnMut(),
    paused: impl Fn() -> Duration,
    timeout: Option<Duration>,
) -> Result<(), String> {
    let start = std::time::Instant::now();
    let pause_at_start = paused();
    let mut failures = 0;
    loop {
        if !active() {
            interrupt();
            return Err("Cancelled".into());
        }
        if let Some(limit) = timeout
            && start
                .elapsed()
                .saturating_sub(paused().saturating_sub(pause_at_start))
                >= limit
        {
            interrupt();
            return Err(format!(
                "OpenCode did not finish within {} minutes; the request was interrupted.",
                limit.as_secs().div_ceil(60).max(1)
            ));
        }
        match poll() {
            Ok(Some(outcome)) => return outcome,
            Ok(None) => failures = 0,
            Err(e) => {
                failures += 1;
                if failures >= 5 {
                    interrupt();
                    return Err(format!("Lost contact with OpenCode while waiting: {e}"));
                }
            }
        }
        progress(
            start
                .elapsed()
                .saturating_sub(paused().saturating_sub(pause_at_start)),
        );
        pause();
    }
}

/// A prompt can unarchive a session; archive only after it has been admitted.
/// Interrupt even when admission is uncertain or cancellation races with it.
fn admit_and_archive(
    id: &str,
    prompt: &Value,
    active: impl Fn() -> bool,
    mut request: impl FnMut(&str, &str, Option<&Value>) -> Result<Value, String>,
) -> Result<(), String> {
    let interrupt_path = format!("/api/session/{id}/interrupt");
    if let Err(e) = request("post", &format!("/api/session/{id}/prompt"), Some(prompt)) {
        let _ = request("post", &interrupt_path, None);
        return Err(format!("Could not submit AI prompt: {e}"));
    }
    let result = request(
        "patch",
        &format!("/api/session/{id}"),
        Some(&json!({"archived":true})),
    );
    if let Err(e) = result {
        let _ = request("post", &interrupt_path, None);
        return Err(format!("Could not archive Crtalo session: {e}"));
    }
    if !active() {
        let _ = request("post", &interrupt_path, None);
        return Err("Cancelled".into());
    }
    Ok(())
}

fn finish_archive(
    result: Result<(), String>,
    archive: impl FnOnce() -> Result<(), String>,
) -> (Result<(), String>, bool) {
    match archive() {
        Ok(()) => (result, true),
        Err(e) => {
            let warning = format!("Could not archive Crtalo session; recovery will retry: {e}");
            (
                Err(match result {
                    Ok(()) => warning,
                    Err(original) => format!("{original}; {warning}"),
                }),
                false,
            )
        }
    }
}

/// The editor agent may call one tool of Crtalo: `script`. Every drawing action is a function inside
/// it, so no other tool, legacy or direct, is allowed.
fn permissions() -> Value {
    let rules = vec![
        json!({"action":"*","resource":"*","effect":"deny"}),
        json!({"action":format!("crtalo_{}", canvas_api::registry::SCRIPT_TOOL),"resource":"*","effect":"allow"}),
    ];
    json!(rules)
}

fn api(
    settings: &Settings,
    method: &str,
    path: &str,
    body: Option<&Value>,
) -> Result<Value, String> {
    api_at(settings, None, method, path, body)
}

fn api_at(
    settings: &Settings,
    location: Option<&Path>,
    method: &str,
    path: &str,
    body: Option<&Value>,
) -> Result<Value, String> {
    api_at_with_timeout(
        settings,
        location,
        method,
        path,
        body,
        Duration::from_secs(20),
    )
}

fn api_at_with_timeout(
    settings: &Settings,
    location: Option<&Path>,
    method: &str,
    path: &str,
    body: Option<&Value>,
    timeout: Duration,
) -> Result<Value, String> {
    let mut command = Command::new("opencode");
    if !settings.server.trim().is_empty() {
        command.arg("--server").arg(settings.server.trim());
    }
    command.args(["api", method, path]);
    if let Some(location) = location {
        command
            .arg("--header")
            .arg(format!("x-opencode-directory:{}", location.display()));
    }
    if let Some(body) = body {
        command.arg("--data").arg(body.to_string());
    }
    // A response goes to a file, not a pipe: the CLI writes large bodies asynchronously and
    // exits before a pipe's tail is flushed, so a 254-model list arrived cut short every time.
    let mut body = Body::new().map_err(|e| format!("Cannot run opencode: {e}"))?;
    command
        .stdout(Stdio::from(
            body.handle()
                .map_err(|e| format!("Cannot run opencode: {e}"))?,
        ))
        .stderr(Stdio::piped());
    crate::process::hide_console(&mut command);
    let mut child = command
        .spawn()
        .map_err(|e| format!("Cannot run opencode: {e}"))?;
    let stderr = child.stderr.take().ok_or("Missing child stderr")?;
    let stderr = std::thread::spawn(move || drain_limited(stderr, 8 * 1024 * 1024));
    let status =
        wait_with_timeout(&mut child, timeout).map_err(|e| format!("Cannot run opencode: {e}"))?;
    let stderr = stderr.join().map_err(|_| "stderr reader failed")??;
    if !status.success() {
        let error = String::from_utf8_lossy(&stderr);
        let stderr_line = error.lines().find(|line| !line.trim().is_empty());
        let stdout_line = body.read().ok().and_then(|bytes| {
            serde_json::from_slice::<Value>(&bytes)
                .ok()
                .and_then(|v| {
                    v.get("message")
                        .or_else(|| v.pointer("/error/message"))
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                })
                .or_else(|| {
                    String::from_utf8_lossy(&bytes)
                        .lines()
                        .find(|l| !l.trim().is_empty())
                        .map(str::to_owned)
                })
        });
        let message = stderr_line
            .map(str::to_owned)
            .or(stdout_line)
            .unwrap_or_else(|| "OpenCode request failed".into());
        return Err(message.chars().take(240).collect());
    }
    let stdout = body
        .read()
        .map_err(|e| format!("Cannot run opencode: {e}"))?;
    if stdout.is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_slice(&stdout)
        .map_err(|e| format!("OpenCode returned an invalid response ({e})"))
}

pub(crate) fn output_with_timeout(
    command: &mut Command,
    timeout: std::time::Duration,
) -> Result<Output, String> {
    crate::process::hide_console(command);
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    // Drain both pipes while the child runs; prompt admission can return an image
    // larger than a pipe buffer. Keep draining after the cap to avoid a deadlock.
    let stdout = child.stdout.take().ok_or("Missing child stdout")?;
    let stderr = child.stderr.take().ok_or("Missing child stderr")?;
    let out = std::thread::spawn(move || drain_limited(stdout, 64 * 1024 * 1024));
    let err = std::thread::spawn(move || drain_limited(stderr, 8 * 1024 * 1024));
    let status = wait_with_timeout(&mut child, timeout);
    let stdout = out.join().map_err(|_| "stdout reader failed")??;
    let stderr = err.join().map_err(|_| "stderr reader failed")??;
    Ok(Output {
        status: status?,
        stdout,
        stderr,
    })
}

/// Waits for a child, killing it after the timeout.
fn wait_with_timeout(
    child: &mut std::process::Child,
    timeout: std::time::Duration,
) -> Result<std::process::ExitStatus, String> {
    match child.wait_timeout(timeout) {
        Ok(Some(status)) => Ok(status),
        Ok(None) => {
            let _ = child.kill();
            let _ = child.wait();
            Err("request timed out".to_string())
        }
        Err(e) => {
            let _ = child.kill();
            let _ = child.wait();
            Err(e.to_string())
        }
    }
}

/// A private scratch file one response body goes into, deleted when it is dropped.
struct Body {
    path: PathBuf,
    file: fs::File,
}

impl Body {
    fn new() -> Result<Self, String> {
        let path =
            std::env::temp_dir().join(format!("crtalo-response-{}.json", Uuid::new_v4().simple()));
        let mut options = fs::OpenOptions::new();
        options.read(true).write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let file = options.open(&path).map_err(|e| e.to_string())?;
        Ok(Self { path, file })
    }

    /// A second handle on the file, for the child's stdout.
    fn handle(&self) -> Result<fs::File, String> {
        self.file.try_clone().map_err(|e| e.to_string())
    }

    /// Everything the child wrote, from the start of the file.
    fn read(&mut self) -> Result<Vec<u8>, String> {
        self.file
            .seek(SeekFrom::Start(0))
            .map_err(|e| e.to_string())?;
        let mut bytes = Vec::new();
        self.file
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        Ok(bytes)
    }
}

impl Drop for Body {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

fn drain_limited(mut input: impl Read, limit: usize) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    let mut chunk = [0_u8; 8192];
    let mut too_large = false;
    loop {
        let n = input.read(&mut chunk).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        let remaining = limit.saturating_sub(bytes.len());
        bytes.extend_from_slice(&chunk[..n.min(remaining)]);
        too_large |= n > remaining;
    }
    if too_large {
        Err("OpenCode response exceeded the size limit".into())
    } else {
        Ok(bytes)
    }
}

fn interrupt(settings: &Settings, id: &str) -> Result<(), String> {
    api(
        settings,
        "post",
        &format!("/api/session/{id}/interrupt"),
        None,
    )
    .map(|_| ())
}

fn archive(settings: &Settings, id: &str) -> Result<(), String> {
    api(
        settings,
        "patch",
        &format!("/api/session/{id}"),
        Some(&json!({"archived":true})),
    )
    .map(|_| ())
}

/// Retry only markers written by a previous, no-longer-running Crtalo instance.
fn recover_owned_sessions(settings: &Settings) {
    let Ok(dirs) = fs::read_dir(crate::paths::state_dir()) else {
        return;
    };
    for entry in dirs.flatten() {
        if !entry.file_type().is_ok_and(|t| t.is_dir())
            || !entry.file_name().to_string_lossy().starts_with("instance-")
        {
            continue;
        }
        let Ok(bytes) = fs::read(entry.path().join("owner.json")) else {
            continue;
        };
        let Ok(owner) = serde_json::from_slice::<Value>(&bytes) else {
            continue;
        };
        let Some(pid) = owner
            .get("pid")
            .and_then(Value::as_u64)
            .and_then(|pid| u32::try_from(pid).ok())
            .filter(|&pid| pid != 0)
        else {
            continue;
        };
        // An extant PID might be reused, so skip rather than risk another live run.
        // A permission error or unsupported platform is also treated as still running.
        if crate::process::running(pid) {
            continue;
        }
        let Ok(files) = fs::read_dir(entry.path()) else {
            continue;
        };
        for file in files.flatten() {
            if !file.file_type().is_ok_and(|t| t.is_file()) {
                continue;
            }
            let name = file.file_name();
            let name = name.to_string_lossy();
            let Some(id) = name.strip_suffix(".pending") else {
                continue;
            };
            if id.len() != 36
                || !id.starts_with("ses_")
                || !id[4..].bytes().all(|c| c.is_ascii_hexdigit())
            {
                continue;
            }
            let Ok(marker) = fs::read_to_string(file.path()) else {
                continue;
            };
            let server_matches = if marker == id {
                owner.get("server").and_then(Value::as_str) == Some(settings.server.as_str())
            } else {
                serde_json::from_str::<Value>(&marker).is_ok_and(|value| {
                    value.get("id").and_then(Value::as_str) == Some(id)
                        && value.get("server").and_then(Value::as_str)
                            == Some(settings.server.as_str())
                })
            };
            if !server_matches {
                continue;
            }
            let _ = interrupt(settings, id);
            if archive(settings, id).is_ok() {
                let _ = fs::remove_file(file.path());
                let _ = fs::remove_file(entry.path().join(format!("{id}.rune-canvas.json")));
                let _ = fs::remove_file(entry.path().join(format!("{id}.png")));
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct ImageModel {
    provider_id: String,
    id: String,
    name: String,
    accepts_images: bool,
    released: f64,
    variants: Vec<String>,
}

impl ImageModel {
    fn full_id(&self) -> String {
        format!("{}/{}", self.provider_id, self.id)
    }
}

fn parse_image_model(v: &Value) -> Option<ImageModel> {
    if v.get("enabled").and_then(Value::as_bool) == Some(false) {
        return None;
    }
    let provider_id = v.get("providerID")?.as_str()?.to_owned();
    let id = v.get("id")?.as_str()?.to_owned();
    let name = v
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or(&id)
        .to_owned();
    let accepts_images = v
        .pointer("/capabilities/input")
        .and_then(Value::as_array)
        .is_some_and(|inputs| {
            inputs.iter().any(|x| {
                x.as_str()
                    .is_some_and(|s| s == "image" || s.starts_with("image/"))
            })
        });
    let released = v
        .pointer("/time/released")
        .and_then(Value::as_f64)
        .unwrap_or(0.0);
    let variants = v
        .get("variants")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|x| x.get("id").and_then(Value::as_str).map(str::to_owned))
        .collect();
    Some(ImageModel {
        provider_id,
        id,
        name,
        accepts_images,
        released,
        variants,
    })
}

fn discover_image_models(
    settings: &Settings,
    location: Option<&Path>,
) -> Result<Vec<ImageModel>, String> {
    let list = api_at(settings, location, "get", "/api/model?types=image", None)?;
    let models = list
        .get("data")
        .and_then(Value::as_array)
        .ok_or("OpenCode returned an invalid image model list")?
        .iter()
        .filter_map(parse_image_model)
        .collect();
    Ok(models)
}

fn format_image_models(models: &[ImageModel]) -> String {
    models
        .iter()
        .take(12)
        .map(|m| format!("{} ({})", m.full_id(), m.name))
        .collect::<Vec<_>>()
        .join(", ")
}

fn resolve_image_model(
    requested: Option<&str>,
    models: &[ImageModel],
    preferred_provider: Option<&str>,
    requires_image_input: bool,
) -> Result<(String, String, Option<String>), String> {
    if models.is_empty() {
        return Err("No image generation model is available in OpenCode.".into());
    }
    let sort_best = |list: &mut Vec<&ImageModel>| {
        list.sort_by(|a, b| {
            let a_pref = preferred_provider.is_some_and(|p| a.provider_id.eq_ignore_ascii_case(p));
            let b_pref = preferred_provider.is_some_and(|p| b.provider_id.eq_ignore_ascii_case(p));
            b_pref
                .cmp(&a_pref)
                .then_with(|| {
                    b.released
                        .partial_cmp(&a.released)
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
                .then_with(|| a.provider_id.cmp(&b.provider_id))
                .then_with(|| a.id.cmp(&b.id))
        });
    };
    let (chosen, variant) = match requested.map(str::trim).filter(|s| !s.is_empty()) {
        None => {
            let mut candidates: Vec<&ImageModel> = models
                .iter()
                .filter(|m| !requires_image_input || m.accepts_images)
                .collect();
            if candidates.is_empty() {
                return Err("None of the available image models accept input images.".into());
            }
            sort_best(&mut candidates);
            (candidates[0], None)
        }
        Some(raw) => {
            let (query, variant) = match raw.split_once('#') {
                Some((q, v)) => {
                    if q.trim().is_empty() || v.trim().is_empty() {
                        return Err(format!(
                            "Invalid image model {raw:?}. Use \"providerID/modelID\" or \"providerID/modelID#variant\"."
                        ));
                    }
                    (q.trim(), Some(v.trim()))
                }
                None => (raw, None),
            };
            let q_lower = query.to_ascii_lowercase();
            let mut matches: Vec<&ImageModel> = models
                .iter()
                .filter(|m| m.full_id().eq_ignore_ascii_case(query))
                .collect();
            if matches.is_empty() {
                matches = models
                    .iter()
                    .filter(|m| {
                        m.id.eq_ignore_ascii_case(query) || m.name.eq_ignore_ascii_case(query)
                    })
                    .collect();
            }
            if matches.is_empty() {
                let tokens: Vec<&str> = q_lower
                    .split(|c: char| !c.is_ascii_alphanumeric())
                    .filter(|t| !t.is_empty())
                    .collect();
                if !tokens.is_empty() {
                    matches = models
                        .iter()
                        .filter(|m| {
                            let haystack = format!("{}/{} {}", m.provider_id, m.id, m.name)
                                .to_ascii_lowercase();
                            tokens.iter().all(|tok| haystack.contains(tok))
                        })
                        .collect();
                }
            }
            if matches.is_empty() {
                return Err(format!(
                    "Image model {query:?} is unavailable. Available image models: {}",
                    format_image_models(models)
                ));
            }
            sort_best(&mut matches);
            let chosen = matches[0];
            let resolved_variant = match variant {
                Some(v) => {
                    let found = chosen
                        .variants
                        .iter()
                        .find(|cand| cand.eq_ignore_ascii_case(v))
                        .cloned();
                    match found {
                        Some(canonical) => Some(canonical),
                        None => {
                            return Err(if chosen.variants.is_empty() {
                                format!("Image model {} has no variants.", chosen.full_id())
                            } else {
                                format!(
                                    "Variant {v:?} is unavailable for {}. Available: {}",
                                    chosen.full_id(),
                                    chosen.variants.join(", ")
                                )
                            });
                        }
                    }
                }
                None => None,
            };
            if requires_image_input && !chosen.accepts_images {
                let image_capable: Vec<ImageModel> = models
                    .iter()
                    .filter(|m| m.accepts_images)
                    .cloned()
                    .collect();
                return Err(if image_capable.is_empty() {
                    format!(
                        "Image model {} does not accept input images, and no available image model does.",
                        chosen.full_id()
                    )
                } else {
                    format!(
                        "Image model {} does not accept input images. Image models that do: {}",
                        chosen.full_id(),
                        format_image_models(&image_capable)
                    )
                });
            }
            (chosen, resolved_variant)
        }
    };
    Ok((chosen.provider_id.clone(), chosen.id.clone(), variant))
}

fn mime_for_format(format: ImageFormat) -> &'static str {
    match format {
        ImageFormat::Jpeg => "image/jpeg",
        ImageFormat::WebP => "image/webp",
        _ => "image/png",
    }
}

fn encode_reference_image(bytes: &[u8], max_bytes: usize) -> Result<Value, String> {
    let (rgba, format) = look::decode(bytes)?;
    if bytes.len() <= max_bytes {
        return Ok(json!({
            "data": STANDARD.encode(bytes),
            "mime": mime_for_format(format),
        }));
    }
    let png = look::encode(&rgba)?;
    let bounded = look::bounded(png, max_bytes)?;
    Ok(json!({
        "data": STANDARD.encode(&bounded.bytes),
        "mime": bounded.mime,
    }))
}

pub fn generate_image(
    settings: &Settings,
    location: Option<&Path>,
    request: &canvas_api::GenerateImageRequest,
) -> Result<Vec<u8>, String> {
    let models = discover_image_models(settings, location)
        .map_err(|e| format!("Cannot discover OpenCode image models: {e}"))?;
    let preferred_provider = settings
        .model
        .split_once('/')
        .map(|(provider, _)| provider.trim())
        .filter(|p| !p.is_empty());
    let (provider_id, model_id, variant) = resolve_image_model(
        request.model.as_deref(),
        &models,
        preferred_provider,
        !request.images.is_empty(),
    )?;
    let mut model = json!({"providerID": provider_id, "id": model_id});
    if let Some(variant) = variant {
        model["variant"] = json!(variant);
    }
    let mut body = json!({
        "model": model,
        "prompt": request.prompt,
        "n": 1,
    });
    if let Some(aspect) = &request.aspect {
        body["aspect"] = json!(aspect);
    }
    if let Some(resolution) = &request.resolution {
        body["resolution"] = json!(resolution);
    }
    if !request.images.is_empty() {
        let per_image = (MAX_REFERENCE_PAYLOAD_BYTES / request.images.len()).max(8_000);
        let mut encoded = Vec::with_capacity(request.images.len());
        for bytes in &request.images {
            encoded.push(encode_reference_image(bytes, per_image)?);
        }
        body["images"] = Value::Array(encoded);
    }
    let response = api_at_with_timeout(
        settings,
        location,
        "post",
        "/api/experimental/generate/image",
        Some(&body),
        IMAGE_GENERATE_TIMEOUT,
    )?;
    let encoded = response
        .pointer("/data/images/0/data")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{provider_id}/{model_id} returned no image"))?;
    let raw = STANDARD
        .decode(encoded.trim())
        .map_err(|e| format!("Image model returned invalid image data ({e})"))?;
    look::decode(&raw)?;
    Ok(raw)
}

/// Copy only validated, content-addressed images into the window's drawing.
pub fn install_assets(files: &[PathBuf], assets: &crate::assets::Assets) -> Result<(), String> {
    for path in files {
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or("Invalid image asset")?;
        if !crate::scene::valid_asset(name) {
            return Err("Invalid image asset".into());
        }
        let bytes = render::read_image_file(path)?;
        if assets.add_bytes(&bytes)?.name != name {
            return Err("Image asset hash does not match its name".into());
        }
    }
    Ok(())
}

/// An opt-in integration check against the configured live OpenCode service.
pub fn smoke() -> Result<(), String> {
    let probe = std::net::TcpListener::bind(("127.0.0.1", 0)).map_err(|e| e.to_string())?;
    let port = probe.local_addr().map_err(|e| e.to_string())?.port();
    drop(probe);
    let mut settings = Settings::load();
    settings.mcp_port = port;
    let client = Client::start(settings)?;
    let (tx, rx) = std::sync::mpsc::channel();
    let id = client.submit(
        Request { document: Document::default(), revision: 0, selection: Vec::new(), pointer: [500.0, 360.0], window: [1200.0, 800.0], dark: false, text: "Create a simple left-to-right checkout diagram with three labelled boxes: Browser, Checkout API, Payments. Connect them with arrows.".into(), mode: Mode::Diagram, model: String::new(), assets: None, region: None, style: None },
        tx, Arc::new(Mutex::new(None)),
    )?;
    println!("Crtalo live AI check started: {id}");
    loop {
        match rx.recv_timeout(std::time::Duration::from_secs(180)) {
            Ok(Event::Preview { patch, .. }) => {
                println!("Patch staged with {} elements", patch.upsert_elements.len())
            }
            Ok(Event::Finished {
                patch: Some(patch), ..
            }) => {
                if patch.upsert_elements.is_empty() {
                    return Err("AI returned an empty patch".into());
                }
                println!(
                    "Live {} patch succeeded with {} elements",
                    client.settings.agent.name(),
                    patch.upsert_elements.len()
                );
                return Ok(());
            }
            Ok(Event::Finished { patch: None, .. }) => {
                return Err("AI completed without a canvas patch".into());
            }
            Ok(Event::Failed { message, .. }) => return Err(message),
            Ok(_) => {}
            Err(_) => {
                client.cancel(&id);
                return Err("AI smoke test timed out".into());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_ask_prompt_carries_exactly_one_style_line_naming_the_style() {
        let head = prompt_head("Draw a cache.", Some("default"));
        assert_eq!(
            head,
            "Draw a cache.\nStyle: Default. Read it before drawing with crtalo.style('default') and follow it; the request wins where they differ."
        );
        assert_eq!(head.matches("\nStyle: ").count(), 1);
        assert_eq!(prompt_head("Draw a cache.", None), "Draw a cache.");
    }

    #[test]
    fn saved_style_lines_name_the_slug_to_read_even_for_a_style_called_clean() {
        let saved = style_line("ink");
        assert!(saved.contains("crtalo.style('ink')"), "{saved}");
        let clean_saved = style_line("clean");
        assert!(
            clean_saved.contains("crtalo.style('clean')"),
            "{clean_saved}"
        );
    }

    use super::*;

    #[test]
    fn default_and_explicit_models_preserve_preferences_and_capabilities() {
        let no_tools = parse_model(&json!({"providerID":"acp","id":"cursor","capabilities":{"tools":false,"input":["text"]}})).unwrap();
        let text_model = parse_model(&json!({"providerID":"example","id":"text","name":"Text","capabilities":{"tools":true,"input":["text"]},"variants":[{"id":"high"}]})).unwrap();
        let mut settings: Settings =
            serde_json::from_value(json!({"server":"","model":"example/text#high"})).unwrap();
        assert_eq!(
            settings.model_ref().unwrap().unwrap(),
            json!({"providerID":"example","id":"text","variant":"high"})
        );
        let selected = choose_model(&settings, no_tools.clone(), vec![text_model.clone()]).unwrap();
        assert!(!selected.vision);
        settings.model = String::new();
        assert!(settings.model_ref().unwrap().is_none());
        assert!(
            choose_model(&settings, no_tools, vec![text_model])
                .unwrap_err()
                .contains("does not support tools")
        );
        settings.model = "example/text#missing".into();
        assert!(settings.model_ref().is_ok());
    }

    #[test]
    fn admission_archives_after_prompt_and_interrupts_on_cancel_or_failure() {
        for scenario in ["success", "cancel", "archive_error", "admission_error"] {
            let mut calls: Vec<(String, String, Option<Value>)> = vec![];
            let result = admit_and_archive(
                "ses_owned",
                &json!({"text":"draw"}),
                || scenario != "cancel",
                |method, path, body| {
                    calls.push((method.into(), path.into(), body.cloned()));
                    if (scenario == "archive_error" && method == "patch")
                        || (scenario == "admission_error" && path.ends_with("/prompt"))
                    {
                        return Err("unavailable".into());
                    }
                    Ok(Value::Null)
                },
            );
            assert_eq!(calls[0].1, "/api/session/ses_owned/prompt");
            if scenario != "admission_error" {
                assert_eq!(calls[1].0, "patch");
                assert_eq!(calls[1].2, Some(json!({"archived":true})));
            }
            if scenario == "success" {
                assert!(result.is_ok());
                assert_eq!(calls.len(), 2);
            } else {
                assert!(result.is_err());
                assert!(calls.last().unwrap().1.ends_with("/interrupt"));
            }
        }
    }

    #[test]
    fn terminal_cleanup_archives_success_and_failure_and_retains_uncertain_marker() {
        for outcome in [Ok(()), Err("cancelled".to_owned())] {
            let mut called = false;
            let (result, archived) = finish_archive(outcome.clone(), || {
                called = true;
                Ok(())
            });
            assert!(called && archived);
            assert_eq!(result, outcome);
            let (result, archived) = finish_archive(outcome, || Err("offline".into()));
            assert!(!archived);
            assert!(result.unwrap_err().contains("recovery will retry"));
        }
    }

    #[test]
    fn polling_survives_long_turns_and_transient_errors_and_cancels() {
        use std::{cell::Cell, time::Duration};
        let count = Cell::new(0);
        let interrupted = Cell::new(false);
        let result = wait_for_completion(
            || true,
            || {
                let n = count.get();
                count.set(n + 1);
                if n == 4 || n == 100 {
                    Err("temporary disconnect".into())
                } else if n < 200 {
                    Ok(None)
                } else {
                    Ok(Some(Ok(())))
                }
            },
            || interrupted.set(true),
            |_| {},
            || {},
            || Duration::ZERO,
            Some(Duration::from_secs(10)),
        );
        assert!(result.is_ok());
        assert_eq!(count.get(), 201);
        assert!(!interrupted.get());
        let result = wait_for_completion(
            || false,
            || Ok(None),
            || interrupted.set(true),
            |_| {},
            || {},
            || Duration::ZERO,
            Some(Duration::from_secs(10)),
        );
        assert_eq!(result.unwrap_err(), "Cancelled");
        assert!(interrupted.get());
    }

    #[test]
    fn text_only_context_keeps_both_frozen_world_rectangles() {
        let mut document = Document::default();
        let mut element = Element::new("rect", 5000.0, 100.0);
        element.id = "far".into();
        document.elements.push(element);
        let request = Request {
            document,
            revision: 1,
            selection: vec![],
            pointer: [900.0, 400.0],
            window: [1200.0, 800.0],
            dark: false,
            text: "draw".into(),
            mode: Mode::Draw,
            model: String::new(),
            assets: None,
            region: None,
            style: None,
        };
        let mut frozen = draft(&request, Mode::Draw, &Scope::default());
        frozen.vision = false;
        assert!(frozen.snapshot.unwrap().overview.is_some());
        let text = context(&frozen, false);
        assert!(
            text.contains("Frozen main picture rectangle")
                && text.contains("Whole-canvas thumbnail rectangle")
        );
        let result = canvas_api::call(
            &mut frozen,
            "get_state",
            &json!({}),
            &mut crate::canvas_api::testing::Recorder::default(),
        );
        assert!(result.value["pictures"]["main"]["world"].is_array());
        assert!(result.value["pictures"]["whole_canvas"]["world"].is_array());
        assert!(result.pictures.is_empty());
    }

    #[test]
    fn one_editor_agent_is_allowed_script_and_nothing_else() {
        let rules = permissions();
        let rules = rules.as_array().unwrap();
        assert_eq!(rules[0]["effect"], "deny");
        let allowed: Vec<&str> = rules
            .iter()
            .filter(|r| r["effect"] == "allow")
            .map(|r| r["action"].as_str().unwrap())
            .collect();
        assert_eq!(allowed, ["crtalo_script"], "{rules:?}");
        // Every drawing tool, legacy tool and session tool is refused by the agent's permissions too.
        for name in canvas_api::editor_tools()
            .into_iter()
            .chain(canvas_api::registry::legacy_names())
            .filter(|name| *name != "script")
        {
            assert!(
                !allowed.contains(&format!("crtalo_{name}").as_str()),
                "{name} is allowed"
            );
        }
    }

    #[test]
    fn config_has_exactly_one_editor_agent_with_the_skill_and_the_same_permissions() {
        let _pin = crate::canvas_api::scoped_script::pin_scoped_on(true);
        let value = config(Path::new("location"), 7444);
        let agents = value["agents"].as_object().unwrap();
        assert_eq!(
            agents.keys().map(String::as_str).collect::<Vec<_>>(),
            ["crtalo"]
        );
        let agent = &agents["crtalo"];
        assert_eq!(agent["mode"], "primary");
        assert_eq!(agent["steps"], 300);
        assert_eq!(agent["system"], canvas_api::editor_system());
        assert_eq!(agent["permissions"], permissions());
        assert_eq!(AGENT, "crtalo");
    }

    #[test]
    fn the_working_mode_is_named_in_the_context_with_how_to_switch() {
        let request = Request {
            document: Document::default(),
            revision: 4,
            selection: vec![],
            pointer: [0.0, 0.0],
            window: [1200.0, 800.0],
            dark: false,
            text: "annotate the bug".into(),
            mode: Mode::Annotate,
            model: String::new(),
            assets: None,
            region: None,
            style: None,
        };
        let frozen = draft(&request, Mode::Annotate, &Scope::default());
        let text = context(&frozen, false);
        assert!(
            text.contains("Working mode: annotate; switch with canvas.set_mode"),
            "{text}"
        );
    }

    #[test]
    fn finish_now_keeps_only_the_accepted_strokes_and_stops_late_calls() {
        let _pin = crate::canvas_api::scoped_script::pin_scoped_on(true);
        let (server, rx) = crate::mcp::tests::state(Document::default(), Mode::Draw);
        let client = Client {
            settings: Settings::default(),
            server,
            location: PathBuf::from("/tmp/opencode"),
            sessions: Arc::default(),
        };
        let request = crate::mcp::tests::params(
            "ses_own",
            "draw",
            json!({"strokes":[{"points":[[0,0],[20,20]]}]}),
        );
        assert!(crate::mcp::call_tool(&client.server, &request)["isError"].is_null());
        let _ = rx.try_iter().count();
        assert!(client.finish_now("ses_own"));
        assert!(!client.finish_now("ses_own"));
        let ended: Vec<_> = rx.try_iter().collect();
        assert!(
            matches!(&ended[..], [Event::Finished { patch: Some(p), .. }] if p.upsert_elements.len() == 1)
        );
        assert_eq!(
            crate::mcp::call_tool(&client.server, &request)["isError"],
            true
        );
    }

    #[test]
    fn submit_carries_the_per_ask_model_into_its_session() {
        fn request_with(model: &str) -> Request {
            Request {
                document: Document::default(),
                revision: 1,
                selection: vec![],
                pointer: [0.0, 0.0],
                window: [1200.0, 800.0],
                dark: false,
                text: "draw".into(),
                mode: Mode::Draw,
                model: model.into(),
                assets: None,
                region: None,
                style: None,
            }
        }
        // OpenCode: the request model becomes the session's model, saved settings untouched.
        let client = Client::dummy_for_test();
        let (tx, _) = std::sync::mpsc::channel();
        let id = client
            .submit(request_with("example/text"), tx, Arc::default())
            .unwrap();
        let stored = client.sessions.lock().unwrap()[&id].settings.clone();
        assert_eq!(stored.model, "example/text");
        assert!(client.settings.model.is_empty());

        // Empty means the server default for this ask.
        let (tx, _) = std::sync::mpsc::channel();
        let id = client.submit(request_with(""), tx, Arc::default()).unwrap();
        let stored = client.sessions.lock().unwrap()[&id].settings.clone();
        assert!(stored.model.is_empty());

        // Other agents carry the request model in agent_model instead.
        let mut cli_client = Client::dummy_for_test();
        cli_client.settings.agent = Agent::Codex;
        let (tx, _) = std::sync::mpsc::channel();
        let id = cli_client
            .submit(request_with("gpt-5"), tx, Arc::default())
            .unwrap();
        let stored = cli_client.sessions.lock().unwrap()[&id].settings.clone();
        assert_eq!(stored.agent_model, "gpt-5");
    }

    #[test]
    fn follow_up_cannot_overlap_the_previous_turn_cleanup() {
        let (server, _) = crate::mcp::tests::state(Document::default(), Mode::Draw);
        server.active.lock().unwrap().clear();
        let client = Client {
            settings: Settings::default(),
            server,
            location: PathBuf::from("/tmp/opencode"),
            sessions: Arc::default(),
        };
        let session = Session {
            settings: Settings::default(),
            mode: Mode::Draw,
            scope: Scope::default(),
            owned: vec![],
            turn: Arc::new(AtomicBool::new(true)),
            started: std::time::Instant::now(),
            cli_id: None,
        };
        client
            .sessions
            .lock()
            .unwrap()
            .insert("ses_own".into(), session);
        let request = Request {
            document: Document::default(),
            revision: 1,
            selection: vec![],
            pointer: [0.0, 0.0],
            window: [1200.0, 800.0],
            dark: false,
            text: "continue".into(),
            mode: Mode::Draw,
            model: String::new(),
            assets: None,
            region: None,
            style: None,
        };
        let (tx, _) = std::sync::mpsc::channel();
        let error = client
            .follow_up("ses_own", request, tx, Arc::default())
            .unwrap_err();
        assert!(error.contains("previous turn"));
        assert!(client.server.active.lock().unwrap().is_empty());
    }

    #[test]
    fn paused_time_does_not_consume_the_turn_deadline() {
        use std::cell::Cell;
        let n = Cell::new(0);
        let paused = Cell::new(Duration::ZERO);
        let outcome = wait_for_completion(
            || true,
            || {
                n.set(n.get() + 1);
                Ok((n.get() == 3).then_some(Ok(())))
            },
            || {},
            |_| {},
            || {
                std::thread::sleep(Duration::from_millis(60));
                paused.set(paused.get() + Duration::from_secs(1));
            },
            || paused.get(),
            Some(Duration::from_millis(50)),
        );
        assert!(outcome.is_ok());
    }

    #[test]
    fn unbudgeted_runs_do_not_time_out_while_waiting() {
        use std::cell::Cell;
        let n = Cell::new(0);
        let outcome = wait_for_completion(
            || true,
            || {
                n.set(n.get() + 1);
                Ok((n.get() == 3).then_some(Ok(())))
            },
            || {},
            |_| {},
            || std::thread::sleep(Duration::from_millis(30)),
            || Duration::ZERO,
            None,
        );
        assert!(outcome.is_ok());
        assert_eq!(n.get(), 3);
    }

    #[test]
    fn image_model_resolution_matches_exact_shorthand_variants_and_defaults() {
        let list = vec![
            parse_image_model(&json!({
                "providerID": "google-vertex",
                "id": "gemini-nano-banana-3",
                "name": "Nano Banana 3",
                "capabilities": {"input": ["text", "image"]},
                "variants": [{"id": "minimal"}, {"id": "high"}],
                "time": {"released": 2000}
            }))
            .unwrap(),
            parse_image_model(&json!({
                "providerID": "opencode",
                "id": "gpt-image-2.5-sunburst",
                "name": "GPT Image 2.5 Sunburst",
                "capabilities": {"input": ["text"]},
                "variants": [],
                "time": {"released": 1500}
            }))
            .unwrap(),
        ];
        assert!(
            parse_image_model(&json!({
                "providerID": "google-vertex",
                "id": "disabled-model",
                "enabled": false,
                "capabilities": {"input": ["text"]},
                "time": {"released": 9000}
            }))
            .is_none()
        );

        assert_eq!(
            resolve_image_model(
                Some("google-vertex/gemini-nano-banana-3#high"),
                &list,
                None,
                false
            )
            .unwrap(),
            (
                "google-vertex".into(),
                "gemini-nano-banana-3".into(),
                Some("high".into())
            )
        );
        assert_eq!(
            resolve_image_model(Some("vertex gemini nano bana 3"), &list, None, true).unwrap(),
            ("google-vertex".into(), "gemini-nano-banana-3".into(), None)
        );
        assert_eq!(
            resolve_image_model(None, &list, Some("opencode"), false).unwrap(),
            ("opencode".into(), "gpt-image-2.5-sunburst".into(), None)
        );
        assert_eq!(
            resolve_image_model(None, &list, Some("opencode"), true).unwrap(),
            ("google-vertex".into(), "gemini-nano-banana-3".into(), None)
        );
        assert!(
            resolve_image_model(Some("gpt-image-2.5-sunburst"), &list, None, true)
                .unwrap_err()
                .contains("does not accept input images")
        );
        assert!(
            resolve_image_model(
                Some("google-vertex/gemini-nano-banana-3#bad"),
                &list,
                None,
                false
            )
            .unwrap_err()
            .contains("Available: minimal, high")
        );
    }

    #[test]
    fn reference_images_stay_within_cli_payload_budget() {
        let mut seed = 7_u32;
        let noise = image::RgbaImage::from_fn(400, 300, |_, _| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            image::Rgba([
                (seed >> 8) as u8,
                (seed >> 16) as u8,
                (seed >> 24) as u8,
                255,
            ])
        });
        let png = look::encode(&noise).unwrap();
        assert!(png.len() > 40_000);
        let encoded = encode_reference_image(&png, 40_000).unwrap();
        let data = encoded["data"].as_str().unwrap();
        assert!(data.len() < 60_000, "{}", data.len());
        assert_eq!(encoded["mime"], "image/jpeg");
    }

    #[test]
    #[cfg(unix)]
    fn child_output_larger_than_pipe_capacity_is_drained() {
        let mut command = Command::new("sh");
        command.args([
            "-c",
            "head -c 2097152 /dev/zero; head -c 2097152 /dev/zero >&2",
        ]);
        let output = output_with_timeout(&mut command, std::time::Duration::from_secs(10)).unwrap();
        assert!(output.status.success());
        assert_eq!(output.stdout.len(), 2097152);
        assert_eq!(output.stderr.len(), 2097152);
    }

    #[test]
    #[cfg(unix)]
    fn a_response_body_is_read_whole_from_its_own_file() {
        // The CLI can exit before a piped body is flushed; a file keeps every byte.
        let mut body = Body::new().unwrap();
        let path = body.path.clone();
        let mut command = Command::new("sh");
        command.args(["-c", "head -c 2097152 /dev/zero"]);
        command.stdout(Stdio::from(body.handle().unwrap()));
        let mut child = command.spawn().unwrap();
        let status = wait_with_timeout(&mut child, std::time::Duration::from_secs(10)).unwrap();
        assert!(status.success());
        assert_eq!(body.read().unwrap().len(), 2097152);
        drop(body);
        assert!(!path.exists(), "the scratch file is removed");
    }

    #[test]
    #[cfg(unix)]
    fn timed_out_child_is_killed_and_reaped() {
        let mut command = Command::new("sh");
        command.args(["-c", "exec sleep 5"]);
        let start = std::time::Instant::now();
        assert!(output_with_timeout(&mut command, std::time::Duration::from_millis(100)).is_err());
        assert!(start.elapsed() < std::time::Duration::from_secs(3));
    }
}

#[cfg(test)]
mod settings_tests {
    use super::Settings;

    #[test]
    fn a_settings_file_from_before_themes_loads_as_auto() {
        let old =
            r#"{"server":"http://127.0.0.1:4096","model":"anthropic/claude","mcp_port":7444}"#;
        let settings: Settings = serde_json::from_str(old).expect("old settings load");
        assert_eq!(settings.theme, "auto");
        assert_eq!(settings.server, "http://127.0.0.1:4096");
        assert_eq!(settings.model, "anthropic/claude");
        assert_eq!(settings.mcp_port, 7444);
    }

    #[test]
    fn an_empty_settings_file_loads_with_every_default() {
        let settings: Settings = serde_json::from_str("{}").expect("empty settings load");
        assert_eq!(settings.theme, "auto");
        assert_eq!(settings.mcp_port, 7331);
    }

    #[test]
    fn a_settings_file_without_an_agent_runs_opencode() {
        let old = r#"{"server":"s","model":"p/m","mcp_port":7444,"theme":"nord"}"#;
        let settings: Settings = serde_json::from_str(old).expect("old settings load");
        assert_eq!(settings.agent, crate::agents::Agent::OpenCode);
        assert!(settings.agent_model.is_empty());
        assert_eq!(settings.model, "p/m");
        let chosen: Settings =
            serde_json::from_str(r#"{"agent":"claude","agent_model":"sonnet"}"#).unwrap();
        assert_eq!(chosen.agent, crate::agents::Agent::Claude);
        assert_eq!(chosen.agent_model, "sonnet");
        let text = serde_json::to_string(&chosen).unwrap();
        let back: Settings = serde_json::from_str(&text).unwrap();
        assert_eq!(back.agent, crate::agents::Agent::Claude);
        assert_eq!(back.agent_model, "sonnet");
    }

    #[test]
    fn interface_size_defaults_to_standard_and_round_trips() {
        let settings: Settings = serde_json::from_str("{}").expect("empty settings load");
        assert_eq!(settings.interface_scale, 1.0);
        let old: Settings = serde_json::from_str(r#"{"theme":"nord","interface_scale":1.5}"#)
            .expect("old settings load");
        assert_eq!(old.theme, "nord");
        assert_eq!(old.interface_scale, 1.5);
        let text = serde_json::to_string(&old).unwrap();
        let back: Settings = serde_json::from_str(&text).unwrap();
        assert_eq!(back.interface_scale, 1.5);
    }

    #[test]
    fn saving_a_theme_keeps_the_other_settings() {
        let mut settings: Settings =
            serde_json::from_str(r#"{"server":"s","model":"m","mcp_port":9}"#).unwrap();
        settings.theme = "nord".to_owned();
        let text = serde_json::to_string(&settings).unwrap();
        let back: Settings = serde_json::from_str(&text).unwrap();
        assert_eq!(back.theme, "nord");
        assert_eq!(back.server, "s");
        assert_eq!(back.model, "m");
        assert_eq!(back.mcp_port, 9);
    }

    #[test]
    fn update_at_merges_independent_fields_without_clobbering() {
        use super::{Uuid, VoiceEngine};
        use std::fs;
        let dir = std::env::temp_dir().join(format!("crtalo-settings-merge-{}", Uuid::new_v4()));
        let path = dir.join("settings.json");

        // Starting from a missing file creates it with defaults + mutation.
        let initial = Settings::update_at(&path, |s| {
            s.model = "anthropic/claude-sonnet".into();
            s.server = "http://127.0.0.1:4096".into();
            s.display_name = "Kristijan".into();
            s.voice.engine = VoiceEngine::Http;
            s.voice.http.base_url = "http://127.0.0.1:8880/v1".into();
        })
        .expect("initial update_at");
        assert_eq!(initial.display_name, "Kristijan");

        // Independent theme update keeps model, server, display_name, and voice intact.
        let after_theme = Settings::update_at(&path, |s| {
            s.theme = "nord".into();
        })
        .expect("theme update_at");
        assert_eq!(after_theme.theme, "nord");
        assert_eq!(after_theme.model, "anthropic/claude-sonnet");
        assert_eq!(after_theme.server, "http://127.0.0.1:4096");
        assert_eq!(after_theme.display_name, "Kristijan");
        assert_eq!(after_theme.voice.engine, VoiceEngine::Http);
        assert_eq!(after_theme.voice.http.base_url, "http://127.0.0.1:8880/v1");

        // Independent update-check update keeps everything else intact.
        let after_check = Settings::update_at(&path, |s| {
            s.last_update_check = 1_700_000_000;
            s.last_update_check_build = "0.1.0 abc".into();
        })
        .expect("check update_at");
        assert_eq!(after_check.theme, "nord");
        assert_eq!(after_check.model, "anthropic/claude-sonnet");
        assert_eq!(after_check.display_name, "Kristijan");
        assert_eq!(after_check.voice.engine, VoiceEngine::Http);
        assert_eq!(after_check.last_update_check, 1_700_000_000);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn update_at_refuses_to_overwrite_corrupt_json() {
        use super::Uuid;
        use std::fs;
        let dir = std::env::temp_dir().join(format!("crtalo-settings-corrupt-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        let corrupt = "{ not valid json";
        fs::write(&path, corrupt).unwrap();

        let err = Settings::update_at(&path, |s| {
            s.theme = "nord".into();
        })
        .expect_err("corrupt settings must not be overwritten");
        assert!(err.contains("Refusing to overwrite"), "{err}");
        assert_eq!(fs::read_to_string(&path).unwrap(), corrupt);

        let _ = fs::remove_dir_all(&dir);
    }
}
