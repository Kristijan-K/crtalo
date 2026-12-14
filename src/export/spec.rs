//! What an export asks for, and what the renderers can genuinely do with it.
//!
//! The window's Export dialog and the headless service both build these checks, so an option the
//! person can see is never silently dropped on one side only. The dialog only offers a control
//! when the current format supports it; [validate] is the final guard for a request assembled
//! elsewhere.

use crate::scene_plan::{Rest, Style};
use crate::scenes::{MAX_HOLD, MAX_SHOW_FOR, MIN_SHOW_FOR};
use std::path::Path;

/// The smallest side of a fixed output, in pixels.
pub const MIN_SIDE: u32 = 16;
/// The largest side of a fixed output, in pixels.
pub const MAX_SIDE: u32 = 4096;
/// The shortest replay an export may render, in seconds.
pub const MIN_SECONDS: f64 = 2.0;
/// The longest replay an export may render, in seconds. Five minutes is the ceiling for a plain
/// replay too, so a long walkthrough does not need scenes just to be longer than a minute.
pub const MAX_SECONDS: f64 = 300.0;
/// The longest replay that follows scenes, in seconds. Each scene needs its own share of the time,
/// so a tour of a dozen scenes can reach the same ceiling.
pub const MAX_SCENE_SECONDS: f64 = 300.0;
/// The replay length used when the caller does not choose one.
pub const DEFAULT_SECONDS: f64 = 8.0;
/// The fallback page when no display size is reachable; prefer [default_page].
pub const PAGE: [f32; 4] = [0.0, 0.0, 1200.0, 800.0];

/// Bounds for a default canvas size, in world units: the same range `canvas_open` accepts.
const MIN_DEFAULT_SIDE: f32 = 50.0;
const MAX_DEFAULT_SIDE: f32 = 20_000.0;

/// Parses a `CRTALO_CANVAS_SIZE` value (`WIDTHxHEIGHT`, also accepting `,` or space).
fn parse_canvas_size(value: &str) -> Option<[f32; 2]> {
    let mut parts = value
        .split([',', 'x', 'X', ' '])
        .filter(|part| !part.trim().is_empty());
    let (w, h) = (parts.next()?, parts.next()?);
    if parts.next().is_some() {
        return None;
    }
    let size = [w.trim().parse().ok()?, h.trim().parse().ok()?];
    (size[0] >= MIN_DEFAULT_SIDE
        && size[0] <= MAX_DEFAULT_SIDE
        && size[1] >= MIN_DEFAULT_SIDE
        && size[1] <= MAX_DEFAULT_SIDE)
        .then_some(size)
}

/// Whether a size is usable as a default canvas: both sides inside the range `canvas_open`
/// accepts. Returns the size itself when it is.
pub(crate) fn usable_size(size: [f32; 2]) -> Option<[f32; 2]> {
    (size[0] >= MIN_DEFAULT_SIDE
        && size[0] <= MAX_DEFAULT_SIDE
        && size[1] >= MIN_DEFAULT_SIDE
        && size[1] <= MAX_DEFAULT_SIDE)
        .then_some(size)
}

/// The primary monitor's mode through RandR, or None when the server reports no primary output
/// or the primary output has no active mode. The mode is in physical pixels.
#[cfg(target_os = "linux")]
fn primary_output_size(
    conn: &impl x11rb::protocol::randr::ConnectionExt,
    root: u32,
) -> Option<[f32; 2]> {
    let output = conn
        .randr_get_output_primary(root)
        .ok()?
        .reply()
        .ok()?
        .output;
    if output == 0 {
        return None;
    }
    let info = conn
        .randr_get_output_info(output, x11rb::CURRENT_TIME)
        .ok()?
        .reply()
        .ok()?;
    if info.crtc == 0 {
        return None;
    }
    let crtc = conn
        .randr_get_crtc_info(info.crtc, info.timestamp)
        .ok()?
        .reply()
        .ok()?;
    usable_size([crtc.width as f32, crtc.height as f32])
}

/// The primary monitor's size in physical pixels through X11, when an X display is reachable.
/// The primary RandR output is preferred; the root window spans every monitor, so it is only the
/// fallback. XWayland counts: it reports the monitor the window system sees. A headless service
/// has no `DISPLAY`, so it gets None here and uses the recorded display instead. Linux only:
/// `x11rb` is a Linux-only dependency.
#[cfg(target_os = "linux")]
fn monitor_size() -> Option<[f32; 2]> {
    use x11rb::connection::Connection as _;
    let (conn, screen) = x11rb::connect(None).ok()?;
    let root = conn.setup().roots.get(screen)?;
    primary_output_size(&conn, root.root)
        .or_else(|| usable_size([root.width_in_pixels as f32, root.height_in_pixels as f32]))
}

/// The primary monitor's size in physical pixels. The thread is made per-monitor DPI aware for
/// the query, so the metrics are not scaled, and its previous awareness is restored straight
/// after. A window that is open records the monitor itself (see `display.rs`).
#[cfg(windows)]
#[allow(unsafe_code)]
fn monitor_size() -> Option<[f32; 2]> {
    use windows_sys::Win32::UI::HiDpi::{
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};
    // SAFETY: `DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2` is a predefined context handle.
    let previous =
        unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    // SAFETY: plain system metric queries that take no pointers.
    let (width, height) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
    if !previous.is_null() {
        // SAFETY: `previous` was returned by `SetThreadDpiAwarenessContext` on this thread.
        unsafe { SetThreadDpiAwarenessContext(previous) };
    }
    usable_size([width as f32, height as f32])
}

/// Other platforms (macOS) have no query here: the recorded display or the fallback decides.
#[cfg(not(any(target_os = "linux", windows)))]
fn monitor_size() -> Option<[f32; 2]> {
    None
}

/// Where a default canvas size came from, in lookup order. `crtalo doctor` names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CanvasSource {
    /// `CRTALO_CANVAS_SIZE`.
    Env,
    /// The monitor recorded by the window in `display.json`.
    RecordedDisplay,
    /// The platform's own query, now.
    Monitor,
    /// Nothing was known: 1200x800.
    Fallback,
}

impl CanvasSource {
    /// The words `crtalo doctor` uses for the source.
    pub fn label(self) -> &'static str {
        match self {
            CanvasSource::Env => "CRTALO_CANVAS_SIZE",
            CanvasSource::RecordedDisplay => "recorded display",
            CanvasSource::Monitor => "monitor",
            CanvasSource::Fallback => "fallback",
        }
    }
}

/// The lookup order as a pure choice: `CRTALO_CANVAS_SIZE`, then the recorded display, then the
/// platform query, then the fallback. `monitor` runs only when the first two have nothing.
pub fn choose_default(
    env: Option<[f32; 2]>,
    recorded: Option<[f32; 2]>,
    monitor: impl FnOnce() -> Option<[f32; 2]>,
) -> ([f32; 2], CanvasSource) {
    if let Some(size) = env {
        return (size, CanvasSource::Env);
    }
    if let Some(size) = recorded {
        return (size, CanvasSource::RecordedDisplay);
    }
    match monitor() {
        Some(size) => (size, CanvasSource::Monitor),
        None => ([PAGE[2], PAGE[3]], CanvasSource::Fallback),
    }
}

/// The override from `CRTALO_CANVAS_SIZE`, when it is set and valid. An invalid value is reported
/// and ignored.
fn env_canvas_size() -> Option<[f32; 2]> {
    let value = std::env::var("CRTALO_CANVAS_SIZE")
        .ok()
        .filter(|value| !value.trim().is_empty())?;
    let size = parse_canvas_size(&value);
    if size.is_none() {
        eprintln!(
            "Crtalo: ignoring CRTALO_CANVAS_SIZE {value:?}: expected WIDTHxHEIGHT within 50..=20000"
        );
    }
    size
}

/// The default canvas size and where it came from, for this process. `state_dir` is the folder
/// that holds the recorded display.
pub fn default_canvas_for(state_dir: &Path) -> ([f32; 2], CanvasSource) {
    choose_default(
        env_canvas_size(),
        crate::display::recorded_size(state_dir),
        monitor_size,
    )
}

/// The default canvas size for drawings that do not choose one: `CRTALO_CANVAS_SIZE` when it
/// names a size, else the monitor recorded by the window, else the platform's query, else
/// 1200x800. A new drawing fills its monitor, and exports of an empty drawing match the screen
/// they are viewed on.
pub fn default_canvas_size() -> [f32; 2] {
    default_canvas_for(&crate::paths::state_dir()).0
}

/// The default page rect: the default canvas size with its origin at zero.
pub fn default_page() -> [f32; 4] {
    let [w, h] = default_canvas_size();
    [0.0, 0.0, w, h]
}

/// How the camera of a replay moves.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Camera {
    /// Scenes when the drawing has any scenes or frames, otherwise the fixed camera.
    #[default]
    Auto,
    /// The whole drawing, or the crop, in one frame for the whole replay.
    Fixed,
    /// Each scene in turn, with the camera gliding between them.
    Scenes,
}

impl Camera {
    /// The names the headless service and the MCP schema use, in order.
    pub const NAMES: [&'static str; 3] = ["auto", "fixed", "scenes"];

    /// The camera named `text`, or None for any other word.
    pub fn parse(text: &str) -> Option<Camera> {
        match text {
            "auto" => Some(Camera::Auto),
            "fixed" => Some(Camera::Fixed),
            "scenes" => Some(Camera::Scenes),
            _ => None,
        }
    }

    /// Whether the replay follows scenes, given whether the drawing has any scenes or frames.
    pub fn follows_scenes(self, has_scenes: bool) -> bool {
        match self {
            Camera::Auto | Camera::Scenes => has_scenes,
            Camera::Fixed => false,
        }
    }
}

/// The names of the rests, in order: what happens to elements that belong to no scene.
pub const REST_NAMES: [&str; 3] = ["overview", "first", "skip"];

/// The rest named `text`, or None for any other word.
pub fn rest(text: &str) -> Option<Rest> {
    match text {
        "overview" => Some(Rest::Overview),
        "first" => Some(Rest::First),
        "skip" => Some(Rest::Skip),
        _ => None,
    }
}

/// The options of a replay that depend on scenes. A plain replay uses the default.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Motion {
    /// The camera follows the scenes rather than staying on one frame.
    pub scenes: bool,
    /// A lower-third label names the scene while it is on screen.
    pub captions: bool,
    /// What happens to the elements that belong to no scene.
    pub rest: Rest,
    /// A hold that replaces every scene's own, in seconds: the hold after drawing in Draw, or the
    /// time on screen in Slides.
    pub scene_hold: Option<f32>,
    /// Whether the pen draws each scene, or the finished drawing is shown on slides.
    pub style: Style,
}

impl Motion {
    /// The replay's options as the child renderer's flags. A plain replay has none.
    pub fn arguments(self) -> Vec<String> {
        if !self.scenes {
            return Vec::new();
        }
        let rest = REST_NAMES[match self.rest {
            Rest::Overview => 0,
            Rest::First => 1,
            Rest::Skip => 2,
        }];
        let mut args: Vec<String> = ["--replay-camera", "scenes", "--replay-rest", rest]
            .map(str::to_owned)
            .into();
        if self.captions {
            args.push("--replay-captions".into());
        }
        if self.style == Style::Slides {
            args.push("--replay-style".into());
            args.push("slides".into());
        }
        if let Some(hold) = self.scene_hold {
            args.push("--replay-hold".into());
            args.push(hold.to_string());
        }
        args
    }
}

/// How a PDF is paged: one page for the drawing, or one page per scene.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Pages {
    /// One page: the drawing, cropped as the request asks.
    #[default]
    One,
    /// One page per scene, each showing that scene as a presentation does.
    Scenes,
}

impl Pages {
    /// The names the MCP schema and the dialog use.
    pub const NAMES: [&'static str; 2] = ["one", "scenes"];

    /// The paging named `text`, or None for any other word.
    pub fn parse(text: &str) -> Option<Pages> {
        match text {
            "one" => Some(Pages::One),
            "scenes" => Some(Pages::Scenes),
            _ => None,
        }
    }

    pub fn is_scenes(self) -> bool {
        self == Pages::Scenes
    }
}

/// A file format the renderers write.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Png,
    Svg,
    Pdf,
    Mp4,
    Gif,
}

impl Format {
    pub const ALL: [Format; 5] = [
        Format::Png,
        Format::Svg,
        Format::Pdf,
        Format::Mp4,
        Format::Gif,
    ];

    pub fn extension(self) -> &'static str {
        match self {
            Format::Png => "png",
            Format::Svg => "svg",
            Format::Pdf => "pdf",
            Format::Mp4 => "mp4",
            Format::Gif => "gif",
        }
    }

    /// The short name on a format button.
    pub fn label(self) -> &'static str {
        match self {
            Format::Png => "PNG",
            Format::Svg => "SVG",
            Format::Pdf => "PDF",
            Format::Mp4 => "MP4",
            Format::Gif => "GIF",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Format::Png => "Export PNG",
            Format::Svg => "Export SVG",
            Format::Pdf => "Export PDF",
            Format::Mp4 => "Export MP4 video",
            Format::Gif => "Export GIF",
        }
    }

    pub fn filter(self) -> &'static str {
        match self {
            Format::Png => "PNG image",
            Format::Svg => "SVG drawing",
            Format::Pdf => "PDF document",
            Format::Mp4 => "MP4 video",
            Format::Gif => "GIF animation",
        }
    }

    pub fn is_video(self) -> bool {
        matches!(self, Format::Mp4 | Format::Gif)
    }

    /// The formats whose renderer can draw the whole app window around the drawing.
    pub fn supports_chrome(self) -> bool {
        matches!(self, Format::Png | Format::Mp4 | Format::Gif)
    }
}

/// What part of the drawing an export shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Crop {
    /// The ink, with a little air around it.
    #[default]
    Drawing,
    /// The page, including empty space around the ink.
    Page,
    /// The person's current selection. The caller supplies its ids.
    Selection,
}

impl Crop {
    pub const ALL: [Crop; 3] = [Crop::Drawing, Crop::Page, Crop::Selection];

    pub fn label(self) -> &'static str {
        match self {
            Crop::Drawing => "Drawing",
            Crop::Page => "Page",
            Crop::Selection => "Selection",
        }
    }
}

/// Which elements an export includes. The crop decides how they are framed; this decides which
/// ones are drawn at all.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ExportScope {
    /// Every element in the drawing.
    #[default]
    Everything,
    /// Only the elements a scene holds: what a presentation shows.
    Scenes,
    /// Only the elements of the scene with this id.
    Scene(String),
    /// Only the elements no scene holds.
    Outside,
}

impl ExportScope {
    /// Whether the scope needs scenes to exist.
    pub fn needs_scenes(&self) -> bool {
        matches!(
            self,
            ExportScope::Scenes | ExportScope::Scene(_) | ExportScope::Outside
        )
    }

    /// The id of the one scene this scope names, if it names one.
    pub fn scene(&self) -> Option<&str> {
        match self {
            ExportScope::Scene(id) => Some(id),
            _ => None,
        }
    }
}

/// The drawing's light or dark palette.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Theme {
    #[default]
    Light,
    Dark,
}

impl Theme {
    pub fn from_dark(dark: bool) -> Self {
        if dark { Theme::Dark } else { Theme::Light }
    }

    pub fn is_dark(self) -> bool {
        self == Theme::Dark
    }

    pub fn label(self) -> &'static str {
        match self {
            Theme::Light => "Light",
            Theme::Dark => "Dark",
        }
    }
}

/// The two ways a fixed output may be turned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Orientation {
    Landscape,
    Portrait,
}

impl Orientation {
    /// `size` with the long side in this orientation and the short side the other way.
    pub fn normalize(self, size: [u32; 2]) -> [u32; 2] {
        let [w, h] = size;
        match self {
            Orientation::Landscape if w < h => [h, w],
            Orientation::Portrait if w > h => [h, w],
            _ => [w, h],
        }
    }
}

/// A request that can be checked before any renderer starts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Checks {
    pub format: Format,
    /// An exact output size; `None` uses the drawing's own proportions.
    pub size: Option<[u32; 2]>,
    /// Pixels per world unit, when the caller chose a scale instead of a size.
    pub scale: Option<f32>,
    pub seconds: f64,
    /// Render the app window around the drawing.
    pub chrome: bool,
    /// The camera the request asked for.
    pub camera: Camera,
    /// Whether the drawing has scenes, or frames that stand in for them.
    pub has_scenes: bool,
    /// Whether the request asks for scene captions.
    pub captions: bool,
    /// A drawing speed multiplier for a video: 1 is natural pace.
    pub speed: Option<f32>,
    /// A hold that replaces every scene's own, in seconds: the hold after drawing in Draw, or the
    /// time on screen in Slides.
    pub scene_hold: Option<f32>,
    /// Whether the caller gave an explicit length, rather than a speed or the default.
    pub seconds_explicit: bool,
    /// How a PDF is paged. One page per scene is a PDF option.
    pub pages: Pages,
    /// Whether the request shows the whole drawing: scope everything and the drawing's own crop.
    pub whole: bool,
    /// Draw the scenes' ink, or show the finished drawing on slides.
    pub style: Style,
}

/// A field name and a sentence a person can act on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    pub field: &'static str,
    pub message: String,
}

impl Problem {
    fn new(field: &'static str, message: impl Into<String>) -> Self {
        Self {
            field,
            message: message.into(),
        }
    }
}

/// Checks that every requested option applies to this format. An option that cannot apply is an
/// error, never a silent no-op.
pub fn validate(checks: &Checks) -> Result<(), Problem> {
    if let Some([w, h]) = checks.size {
        if !(MIN_SIDE..=MAX_SIDE).contains(&w) || !(MIN_SIDE..=MAX_SIDE).contains(&h) {
            return Err(Problem::new(
                "size",
                format!(
                    "Output size is {w}×{h}; each side must be {MIN_SIDE} to {MAX_SIDE} pixels."
                ),
            ));
        }
        if checks.scale.is_some() {
            return Err(Problem::new(
                "size",
                "Choose either an output size or a scale, not both.",
            ));
        }
    }
    if let Some(scale) = checks.scale
        && (!scale.is_finite() || !(0.05..=8.0).contains(&scale))
    {
        return Err(Problem::new("scale", "Scale must be from 0.05 to 8."));
    }
    if checks.style == Style::Slides {
        if !checks.format.is_video() {
            return Err(Problem::new(
                "style",
                "Slides are a video: export MP4 or GIF. For one picture of the finished drawing, use format \"png\".",
            ));
        }
        if !checks.has_scenes {
            return Err(Problem::new(
                "style",
                "Slides show each scene in turn, and this drawing has no scenes or frames. Add scenes, or export a PNG of the whole drawing.",
            ));
        }
        if !checks.camera.follows_scenes(checks.has_scenes) {
            return Err(Problem::new(
                "style",
                "Slides follow scenes, and camera \"fixed\" would be one still frame. Use camera \"scenes\", or export a PNG of the whole drawing.",
            ));
        }
    }
    if checks.camera == Camera::Scenes && !checks.has_scenes {
        return Err(Problem::new(
            "camera",
            "The drawing has no scenes or frames to follow; add scenes, or use camera \"fixed\".",
        ));
    }
    if checks.camera == Camera::Scenes && !checks.format.is_video() {
        return Err(Problem::new(
            "camera",
            "Scenes replay as MP4 or GIF; PNG, SVG and PDF are single pictures.",
        ));
    }
    let scenes = checks.format.is_video() && checks.camera.follows_scenes(checks.has_scenes);
    if checks.captions && !scenes {
        return Err(Problem::new(
            "captions",
            "Captions label scenes in an MP4 or GIF replay of a drawing that has scenes.",
        ));
    }
    if let Some(speed) = checks.speed {
        if checks.style == Style::Slides {
            return Err(Problem::new(
                "speed",
                "Slides draw nothing; set scene_hold or seconds.",
            ));
        }
        if checks.seconds_explicit {
            return Err(Problem::new(
                "speed",
                "Choose either seconds or speed, not both.",
            ));
        }
        if !checks.format.is_video() {
            return Err(Problem::new(
                "speed",
                "Speed applies to MP4 and GIF replays; PNG, SVG and PDF are single pictures.",
            ));
        }
        if !speed.is_finite() || !(0.25..=10.0).contains(&speed) {
            return Err(Problem::new("speed", "Speed must be 0.25 to 10."));
        }
    }
    if let Some(hold) = checks.scene_hold {
        let (low, high) = match checks.style {
            Style::Draw => (0.0, MAX_HOLD),
            Style::Slides => (MIN_SHOW_FOR, MAX_SHOW_FOR),
        };
        if !hold.is_finite() || !(low..=high).contains(&hold) {
            let message = match checks.style {
                Style::Draw => "Scene hold must be 0 to 30 seconds.".to_string(),
                Style::Slides => format!(
                    "In Slides, scene hold is the time each scene stays on screen: {MIN_SHOW_FOR} to {MAX_SHOW_FOR} seconds."
                ),
            };
            return Err(Problem::new("scene_hold", message));
        }
        if !scenes {
            return Err(Problem::new(
                "scene_hold",
                "Scene hold needs an MP4 or GIF replay that follows scenes.",
            ));
        }
    }
    let longest = if scenes {
        MAX_SCENE_SECONDS
    } else {
        MAX_SECONDS
    };
    if checks.format.is_video() {
        // A computed duration may be shorter than a chosen one: a two-second drawing at 4× is
        // half a second. Only a length the caller typed has to clear MIN_SECONDS.
        let too_short = checks.seconds_explicit && checks.seconds < MIN_SECONDS;
        if !checks.seconds.is_finite()
            || checks.seconds <= 0.0
            || too_short
            || checks.seconds > longest
        {
            return Err(Problem::new(
                "seconds",
                format!("Replay length must be {MIN_SECONDS} to {longest} seconds."),
            ));
        }
    }
    if checks.pages.is_scenes() {
        if checks.format != Format::Pdf {
            return Err(Problem::new(
                "pages",
                "Pages per scene applies to PDF only; PNG, SVG, MP4 and GIF are single pictures or replays.",
            ));
        }
        if !checks.has_scenes {
            return Err(Problem::new(
                "pages",
                "The drawing has no scenes or frames, so there is no page per scene. Add scenes, or use pages \"one\".",
            ));
        }
        if !checks.whole {
            return Err(Problem::new(
                "pages",
                "Pages per scene shows the whole drawing, one scene at a time; use scope \"everything\" and leave the crop out.",
            ));
        }
        if checks.chrome {
            return Err(Problem::new(
                "pages",
                "Pages per scene draws each scene, not the app window; turn off the app window.",
            ));
        }
    }
    if checks.chrome {
        if !checks.format.supports_chrome() {
            return Err(Problem::new(
                "chrome",
                "The app window can be exported as PNG, MP4 or GIF, not SVG or PDF.",
            ));
        }
        if checks.size.is_some() {
            return Err(Problem::new(
                "size",
                "The app window is 1280×800; choose the drawing's own size.",
            ));
        }
        if checks.scale.is_some() {
            return Err(Problem::new(
                "scale",
                "The app window is 1280×800 and does not take a scale.",
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn checks(format: Format) -> Checks {
        Checks {
            format,
            size: None,
            scale: None,
            seconds: DEFAULT_SECONDS,
            chrome: false,
            camera: Camera::Auto,
            has_scenes: false,
            captions: false,
            speed: None,
            scene_hold: None,
            seconds_explicit: true,
            pages: Pages::One,
            whole: true,
            style: Style::Draw,
        }
    }

    /// A video of a drawing with scenes, following them, in Slides.
    fn slides() -> Checks {
        let mut request = checks(Format::Mp4);
        request.has_scenes = true;
        request.camera = Camera::Scenes;
        request.style = Style::Slides;
        request.seconds_explicit = false;
        request
    }

    #[test]
    fn default_canvas_size_parses_width_by_height() {
        assert_eq!(parse_canvas_size("1920x1200"), Some([1920.0, 1200.0]));
        assert_eq!(parse_canvas_size("1920,1200"), Some([1920.0, 1200.0]));
        assert_eq!(parse_canvas_size("1920 1200"), Some([1920.0, 1200.0]));
        assert_eq!(parse_canvas_size(" 1920X1200 "), Some([1920.0, 1200.0]));
        assert_eq!(parse_canvas_size("1200x800"), Some([1200.0, 800.0]));
        assert_eq!(parse_canvas_size(""), None);
        assert_eq!(parse_canvas_size("wide"), None);
        assert_eq!(parse_canvas_size("1920x1200x2"), None);
        assert_eq!(parse_canvas_size("10x800"), None);
        assert_eq!(parse_canvas_size("1920x99999"), None);
    }

    #[test]
    fn default_canvas_size_is_sane_wherever_it_comes_from() {
        // Whatever provides it (override, monitor, fallback), the default is a
        // usable canvas on every machine this test runs on.
        let [w, h] = default_canvas_size();
        assert!((50.0..=20_000.0).contains(&w), "{w}");
        assert!((50.0..=20_000.0).contains(&h), "{h}");
        assert_eq!(default_page(), [0.0, 0.0, w, h]);
    }

    #[test]
    fn the_override_beats_the_recorded_display_which_beats_the_monitor() {
        let monitor = || Some([3840.0, 2160.0]);
        let recorded = Some([2560.0, 1440.0]);
        let env = Some([1920.0, 1080.0]);
        assert_eq!(
            choose_default(env, recorded, monitor),
            ([1920.0, 1080.0], CanvasSource::Env)
        );
        assert_eq!(
            choose_default(None, recorded, monitor),
            ([2560.0, 1440.0], CanvasSource::RecordedDisplay)
        );
        assert_eq!(
            choose_default(None, None, monitor),
            ([3840.0, 2160.0], CanvasSource::Monitor)
        );
        assert_eq!(
            choose_default(None, None, || None),
            ([1200.0, 800.0], CanvasSource::Fallback)
        );
    }

    #[test]
    fn the_platform_query_runs_only_when_nothing_recorded_says_the_size() {
        let asked = std::cell::Cell::new(false);
        let ask = || {
            asked.set(true);
            Some([3840.0, 2160.0])
        };
        choose_default(Some([1920.0, 1080.0]), None, ask);
        assert!(!asked.get(), "an override needs no query");
        choose_default(None, Some([2560.0, 1440.0]), ask);
        assert!(!asked.get(), "a recorded display needs no query");
        choose_default(None, None, ask);
        assert!(asked.get(), "with nothing else, the platform is asked");
    }

    #[test]
    fn a_recorded_display_is_read_from_the_state_folder() {
        let dir = std::env::temp_dir().join(format!("crtalo-spec-state-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        crate::display::record(&dir, 2560, 1440, 1.5).expect("record");
        assert_eq!(crate::display::recorded_size(&dir), Some([2560.0, 1440.0]));
        let (size, source) = choose_default(None, crate::display::recorded_size(&dir), || None);
        assert_eq!(
            (size, source),
            ([2560.0, 1440.0], CanvasSource::RecordedDisplay)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_monitor_size_is_used_only_when_it_is_a_usable_canvas() {
        assert_eq!(usable_size([2560.0, 1440.0]), Some([2560.0, 1440.0]));
        assert_eq!(usable_size([49.0, 1440.0]), None);
        assert_eq!(usable_size([2560.0, 20_001.0]), None);
    }

    #[test]
    fn slides_need_a_video_that_follows_scenes() {
        assert!(validate(&slides()).is_ok());
        let mut gif = slides();
        gif.format = Format::Gif;
        assert!(validate(&gif).is_ok());

        let mut no_scenes = slides();
        no_scenes.has_scenes = false;
        let problem = validate(&no_scenes).unwrap_err();
        assert_eq!(problem.field, "style");
        assert!(problem.message.contains("PNG"), "{}", problem.message);

        let mut fixed = slides();
        fixed.camera = Camera::Fixed;
        let problem = validate(&fixed).unwrap_err();
        assert_eq!(problem.field, "style");
        assert!(problem.message.contains("PNG"), "{}", problem.message);

        let mut picture = slides();
        picture.format = Format::Png;
        assert_eq!(validate(&picture).unwrap_err().field, "style");
    }

    #[test]
    fn slides_draw_nothing_so_a_speed_is_refused() {
        let mut request = slides();
        request.speed = Some(2.0);
        let problem = validate(&request).unwrap_err();
        assert_eq!(problem.field, "speed");
        assert_eq!(
            problem.message,
            "Slides draw nothing; set scene_hold or seconds."
        );
    }

    #[test]
    fn slides_scene_hold_is_a_time_on_screen_from_half_a_second_to_two_minutes() {
        let mut request = slides();
        request.scene_hold = Some(0.5);
        assert!(validate(&request).is_ok());
        request.scene_hold = Some(120.0);
        assert!(validate(&request).is_ok());
        request.scene_hold = Some(0.4);
        assert_eq!(validate(&request).unwrap_err().field, "scene_hold");
        request.scene_hold = Some(120.1);
        assert_eq!(validate(&request).unwrap_err().field, "scene_hold");
        // Draw keeps its own range: 0 to 30 seconds after the drawing.
        let mut draw = slides();
        draw.style = Style::Draw;
        draw.scene_hold = Some(60.0);
        assert_eq!(validate(&draw).unwrap_err().field, "scene_hold");
    }

    #[test]
    fn motion_names_the_slides_style_only_when_it_is_slides() {
        let motion = Motion {
            scenes: true,
            style: Style::Slides,
            ..Default::default()
        };
        let args = motion.arguments();
        let at = args
            .iter()
            .position(|a| a == "--replay-style")
            .expect("the style flag");
        assert_eq!(args[at + 1], "slides");
        let draw = Motion {
            scenes: true,
            ..Default::default()
        };
        assert!(!draw.arguments().iter().any(|a| a == "--replay-style"));
    }

    #[test]
    fn every_format_has_an_extension_filter_and_label() {
        for format in Format::ALL {
            assert!(!format.extension().is_empty());
            assert!(!format.filter().is_empty());
            assert!(!format.label().is_empty());
            assert!(format.title().contains(format.label()));
        }
        assert!(Format::Mp4.is_video() && Format::Gif.is_video());
        assert!(!Format::Png.is_video() && !Format::Pdf.is_video());
    }

    #[test]
    fn fixed_dimensions_must_be_whole_pixels_inside_the_renderer_range() {
        let mut request = checks(Format::Png);
        request.size = Some([MIN_SIDE, MAX_SIDE]);
        assert!(validate(&request).is_ok());
        request.size = Some([MIN_SIDE - 1, 800]);
        assert_eq!(validate(&request).unwrap_err().field, "size");
        request.size = Some([800, MAX_SIDE + 1]);
        assert_eq!(validate(&request).unwrap_err().field, "size");
    }

    #[test]
    fn scale_and_dimensions_cannot_both_claim_the_output() {
        let mut request = checks(Format::Png);
        request.size = Some([800, 600]);
        request.scale = Some(1.0);
        assert_eq!(validate(&request).unwrap_err().field, "size");
    }

    #[test]
    fn replay_length_is_checked_only_for_video_formats() {
        let mut request = checks(Format::Mp4);
        request.seconds = 1.0;
        assert_eq!(validate(&request).unwrap_err().field, "seconds");
        request.seconds = MAX_SECONDS + 1.0;
        assert_eq!(validate(&request).unwrap_err().field, "seconds");
        request.seconds = 1.0;
        request.format = Format::Png;
        assert!(validate(&request).is_ok());
        request.seconds = f64::NAN;
        request.format = Format::Gif;
        assert_eq!(validate(&request).unwrap_err().field, "seconds");
    }

    #[test]
    fn app_window_chrome_is_only_for_formats_that_draw_it_at_its_own_size() {
        for format in Format::ALL {
            let mut request = checks(format);
            request.chrome = true;
            if format.supports_chrome() {
                assert!(validate(&request).is_ok(), "{format:?}");
            } else {
                assert_eq!(validate(&request).unwrap_err().field, "chrome");
            }
        }
        let mut request = checks(Format::Png);
        request.chrome = true;
        request.size = Some([800, 600]);
        assert_eq!(validate(&request).unwrap_err().field, "size");
        request.size = None;
        request.scale = Some(1.0);
        assert_eq!(validate(&request).unwrap_err().field, "scale");
    }

    #[test]
    fn a_replay_may_run_five_minutes_with_or_without_scenes() {
        let mut request = checks(Format::Mp4);
        request.has_scenes = true;
        request.seconds = 300.0;
        assert!(validate(&request).is_ok());
        request.seconds = MAX_SCENE_SECONDS + 1.0;
        assert_eq!(validate(&request).unwrap_err().field, "seconds");
        request.camera = Camera::Fixed;
        request.seconds = 300.0;
        assert!(validate(&request).is_ok());
    }

    #[test]
    fn scenes_need_scenes_or_frames_and_a_video_format() {
        let mut request = checks(Format::Mp4);
        request.camera = Camera::Scenes;
        assert_eq!(validate(&request).unwrap_err().field, "camera");
        request.has_scenes = true;
        assert!(validate(&request).is_ok());
        request.format = Format::Png;
        assert_eq!(validate(&request).unwrap_err().field, "camera");
    }

    #[test]
    fn auto_camera_follows_scenes_only_when_there_are_some() {
        assert!(Camera::Auto.follows_scenes(true));
        assert!(!Camera::Auto.follows_scenes(false));
        assert!(!Camera::Fixed.follows_scenes(true));
        let mut request = checks(Format::Gif);
        request.captions = true;
        assert_eq!(validate(&request).unwrap_err().field, "captions");
        request.has_scenes = true;
        assert!(validate(&request).is_ok());
    }

    #[test]
    fn camera_and_rest_words_are_the_documented_names() {
        for name in Camera::NAMES {
            assert!(Camera::parse(name).is_some(), "{name}");
        }
        assert_eq!(Camera::parse("zoom"), None);
        assert_eq!(rest("overview"), Some(Rest::Overview));
        assert_eq!(rest("first"), Some(Rest::First));
        assert_eq!(rest("skip"), Some(Rest::Skip));
        assert_eq!(rest("last"), None);
    }

    #[test]
    fn motion_is_passed_to_the_renderer_only_when_it_follows_scenes() {
        assert!(Motion::default().arguments().is_empty());
        let motion = Motion {
            scenes: true,
            captions: true,
            rest: Rest::First,
            scene_hold: Some(1.5),
            style: Style::Draw,
        };
        assert_eq!(
            motion.arguments(),
            [
                "--replay-camera",
                "scenes",
                "--replay-rest",
                "first",
                "--replay-captions",
                "--replay-hold",
                "1.5"
            ]
        );
    }

    #[test]
    fn orientation_swaps_the_sides_it_needs_to() {
        assert_eq!(Orientation::Landscape.normalize([800, 1200]), [1200, 800]);
        assert_eq!(Orientation::Portrait.normalize([1200, 800]), [800, 1200]);
        assert_eq!(Orientation::Landscape.normalize([1600, 900]), [1600, 900]);
        assert_eq!(Orientation::Portrait.normalize([900, 1600]), [900, 1600]);
    }

    #[test]
    fn speed_and_seconds_are_alternatives_for_a_video() {
        let mut request = checks(Format::Mp4);
        request.speed = Some(2.0);
        request.seconds_explicit = false;
        request.seconds = 4.0;
        assert!(validate(&request).is_ok());
        request.seconds_explicit = true;
        let problem = validate(&request).unwrap_err();
        assert_eq!(problem.field, "speed");
        assert_eq!(problem.message, "Choose either seconds or speed, not both.");
    }

    #[test]
    fn speed_must_be_in_range_and_only_for_video() {
        let mut request = checks(Format::Mp4);
        request.speed = Some(0.24);
        request.seconds_explicit = false;
        request.seconds = 4.0;
        assert_eq!(validate(&request).unwrap_err().field, "speed");
        request.speed = Some(10.1);
        assert_eq!(validate(&request).unwrap_err().field, "speed");
        request.speed = Some(f32::NAN);
        assert_eq!(validate(&request).unwrap_err().field, "speed");
        request.speed = Some(2.0);
        request.format = Format::Png;
        assert_eq!(validate(&request).unwrap_err().field, "speed");
    }

    #[test]
    fn a_computed_speed_duration_may_be_shorter_than_the_minimum_length() {
        let mut request = checks(Format::Mp4);
        request.speed = Some(4.0);
        request.seconds_explicit = false;
        request.seconds = 0.5;
        assert!(validate(&request).is_ok(), "a tiny drawing at 4x is valid");
        request.seconds = 0.0;
        assert_eq!(validate(&request).unwrap_err().field, "seconds");
        request.seconds = 0.5;
        request.speed = None;
        request.seconds_explicit = true;
        assert_eq!(validate(&request).unwrap_err().field, "seconds");
    }

    #[test]
    fn scene_hold_is_checked_and_only_applies_to_scene_replays() {
        let mut request = checks(Format::Mp4);
        request.has_scenes = true;
        request.camera = Camera::Scenes;
        request.scene_hold = Some(30.0);
        assert!(validate(&request).is_ok());
        request.scene_hold = Some(30.1);
        assert_eq!(validate(&request).unwrap_err().field, "scene_hold");
        request.scene_hold = Some(-0.1);
        assert_eq!(validate(&request).unwrap_err().field, "scene_hold");
        request.scene_hold = Some(1.0);
        request.camera = Camera::Fixed;
        assert_eq!(validate(&request).unwrap_err().field, "scene_hold");
        request.format = Format::Png;
        assert_eq!(validate(&request).unwrap_err().field, "scene_hold");
    }

    #[test]
    fn one_page_per_scene_is_a_pdf_option_for_a_whole_drawing_with_scenes() {
        let mut request = checks(Format::Pdf);
        request.pages = Pages::Scenes;
        request.has_scenes = true;
        assert!(validate(&request).is_ok());
        assert_eq!(Pages::parse("scenes"), Some(Pages::Scenes));
        assert_eq!(Pages::parse("slides"), None);

        for format in [Format::Png, Format::Svg, Format::Mp4, Format::Gif] {
            let mut other = request;
            other.format = format;
            assert_eq!(validate(&other).unwrap_err().field, "pages", "{format:?}");
        }
        request.has_scenes = false;
        assert_eq!(validate(&request).unwrap_err().field, "pages");
        request.has_scenes = true;
        request.whole = false;
        let problem = validate(&request).unwrap_err();
        assert_eq!(problem.field, "pages");
        assert!(problem.message.contains("scope"), "{}", problem.message);
        request.whole = true;
        request.chrome = true;
        assert_eq!(validate(&request).unwrap_err().field, "pages");
    }
}
