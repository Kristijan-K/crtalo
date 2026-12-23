//! Document model and the single, transactional mutation path.
use crate::geometry;
pub use crate::geometry::arrow_points;
pub use crate::import::graph::Direction;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use uuid::Uuid;

const MAX_ELEMENTS: usize = 10_000;
const MAX_POINTS: usize = 50_000;
/// Characters of Markdown source one card may hold.
pub const MAX_MARKDOWN: usize = 200_000;

/// The newest document version this build writes for a drawing that does not embed its images.
/// Version 1 documents still load unchanged.
pub const VERSION: u32 = 2;

/// The version written for a drawing that embeds its images. Older builds reject it, so they never
/// open such a file as a drawing without its images. In memory such a drawing is still [`VERSION`]:
/// the version only tells the file format apart.
pub const EMBEDDED_VERSION: u32 = 3;

/// The tag for connector smart-grid routing settings on elements: the smart-grid fields of
/// `scene::Style` (`smart_grid`, `grid_step`, `line_spacing`, `clearance`, `avoid_crossings`,
/// `pinned_segment`, `line_jump`). An older build would drop them when it writes the drawing, so
/// a drawing that uses them records this tag.
pub const SMART_GRID_FEATURE: &str = "connector-smart-grid";
/// The tag for clickable element links (`Element::link`): web URLs and local file editor links.
/// An older build would drop them on save, so a drawing that uses them records this tag.
pub const ELEMENT_LINKS_FEATURE: &str = "element-links";
/// The feature tags this build understands. A feature is a field, or a value of a field, that an
/// older build would silently drop when it writes the drawing back. Such a field gets a tag here.
/// Whenever a document uses the field, [`required_features`] adds the tag to `requires`, so an
/// older build refuses to edit the drawing instead of losing data. Everything that predates slides
/// is baseline, which older builds keep intact.
pub const KNOWN_FEATURES: &[&str] = &[
    SLIDES_FEATURE,
    SLIDE_INTROS_FEATURE,
    SLIDE_TRANSITIONS_FEATURE,
    SPEAKER_NOTES_FEATURE,
    COMPONENTS_FEATURE,
    SMART_GRID_FEATURE,
    ELEMENT_LINKS_FEATURE,
];

/// The tag for slide timing and presenter-bar settings: a scene's `show_for` and `meta.slides`.
pub const SLIDES_FEATURE: &str = "scene-slides";
/// Saved per-presentation intro controls, understood only by builds that animate slide intros.
pub const SLIDE_INTROS_FEATURE: &str = "scene-slide-intros";
/// Canvas-independent deck transitions (`slide`, `fade`), direction, and duration.
pub const SLIDE_TRANSITIONS_FEATURE: &str = "scene-slide-transitions";
/// Speaker notes on a scene, and the saved "show notes while presenting" default: an older build
/// would drop the text when it writes the drawing back, so it must refuse to edit instead.
pub const SPEAKER_NOTES_FEATURE: &str = "scene-speaker-notes";
/// The most characters one scene's speaker notes may hold.
pub const MAX_SCENE_NOTES: usize = 4000;
/// The most characters one scene's narration may hold.
pub const MAX_SCENE_NARRATION: usize = 4000;
/// Range and defaults for a drawing's narration settings.
pub const MIN_NARRATION_RATE: f32 = 0.5;
pub const MAX_NARRATION_RATE: f32 = 2.0;
pub const MAX_NARRATION_PAD: f32 = 5.0;
pub const DEFAULT_NARRATION_RATE: f32 = 1.0;
pub const DEFAULT_NARRATION_LEAD_IN: f32 = 0.4;
pub const DEFAULT_NARRATION_TAIL: f32 = 0.6;
/// Reusable component masters, linked instances, design tokens and named styles
/// (see components.rs): an older build would drop the masters and links on save.
pub const COMPONENTS_FEATURE: &str = "components";

/// The feature tags a document needs because it uses a field that an older build would drop. This
/// is the only place those tags are computed, and the save path adds them to `requires`. A drawing
/// with no slide settings needs none, so it is saved as it always was.
pub fn required_features(document: &Document) -> BTreeSet<String> {
    let uses_slides = document.meta.slides.is_some()
        || document
            .elements
            .iter()
            .any(|e| e.scene.as_ref().is_some_and(|s| s.show_for.is_some()));
    let mut features = BTreeSet::new();
    if uses_slides {
        features.insert(SLIDES_FEATURE.to_string());
    }
    if document.meta.slides.as_ref().is_some_and(|s| {
        s.intro || s.intro_speed != 1.0 || !s.intro_pencil || s.intro_duration != 3.0
    }) {
        features.insert(SLIDE_INTROS_FEATURE.to_string());
    }
    let uses_slide_transitions = document.meta.slides.as_ref().is_some_and(|s| {
        s.transition.is_some()
            || s.transition_direction != SlideDirection::Left
            || s.transition_duration.is_some()
    }) || document.elements.iter().any(|e| {
        e.scene
            .as_ref()
            .is_some_and(|s| matches!(s.transition, Transition::Slide | Transition::Fade))
    });
    if uses_slide_transitions {
        features.insert(SLIDE_TRANSITIONS_FEATURE.to_string());
    }
    let uses_notes = document.meta.slides.as_ref().is_some_and(|s| s.show_notes)
        || document.elements.iter().any(|e| {
            e.scene
                .as_ref()
                .and_then(|s| s.notes.as_deref())
                .is_some_and(|n| !n.trim().is_empty())
        });
    if uses_notes {
        features.insert(SPEAKER_NOTES_FEATURE.to_string());
    }
    if crate::components::uses_components(document) {
        features.insert(COMPONENTS_FEATURE.to_string());
    }
    if document
        .elements
        .iter()
        .any(|e| e.style.has_smart_grid_settings())
    {
        features.insert(SMART_GRID_FEATURE.to_string());
    }
    if document.elements.iter().any(|e| e.link.is_some()) {
        features.insert(ELEMENT_LINKS_FEATURE.to_string());
    }
    features
}

/// The tags in a document's `requires` that this build does not know. A drawing with any of them
/// was written by a newer build: it opens read-only and this build never saves it.
pub fn unknown_features(document: &Document) -> Vec<String> {
    document
        .requires
        .iter()
        .filter(|tag| !KNOWN_FEATURES.contains(&tag.as_str()))
        .cloned()
        .collect()
}

/// The message shown for a drawing that a newer build wrote, or `None` when this build may edit
/// it. Viewing and exporting always work; only editing and saving are refused.
pub fn read_only_refusal(document: &Document) -> Option<String> {
    let unknown = unknown_features(document);
    (!unknown.is_empty()).then(|| {
        format!(
            "Made with a newer Crtalo (needs: {}). Update Crtalo to edit this drawing. Viewing and exporting still work.",
            unknown.join(", ")
        )
    })
}

/// Every element kind the document format accepts.
pub const KINDS: &[&str] = &[
    "rect",
    "ellipse",
    "diamond",
    "triangle",
    "line",
    "arrow",
    "text",
    "freehand",
    "sticky",
    "frame",
    "lane",
    "database",
    "image",
    "code",
    "table",
    "markdown",
    "ui_button",
    "ui_input",
    "ui_card",
    "ui_modal",
    "ui_navbar",
    "timeline",
    "chart",
    "diagram",
    "scene",
    "shape",
    "uml_class",
    "uml_sequence",
];

/// Declares a snake_case document enum with the list of names used in tool schemas and errors.
macro_rules! names {
    ($(#[$meta:meta])* $name:ident { $first:ident = $first_text:literal $(, $rest:ident = $rest_text:literal)* $(,)? }) => {
        $(#[$meta])*
        #[allow(clippy::enum_variant_names)] // A brush named Brush is the right word.
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
        pub enum $name {
            #[default]
            #[serde(rename = $first_text)]
            $first,
            $(#[serde(rename = $rest_text)] $rest,)*
        }
        #[allow(dead_code)]
        impl $name {
            pub const ALL: &'static [$name] = &[$name::$first $(, $name::$rest)*];
            pub const NAMES: &'static [&'static str] = &[$first_text $(, $rest_text)*];
            pub fn name(self) -> &'static str {
                match self {
                    $name::$first => $first_text,
                    $($name::$rest => $rest_text,)*
                }
            }
            pub fn parse(text: &str) -> Option<Self> {
                Self::ALL.iter().copied().find(|v| v.name() == text)
            }
            pub fn is_default(&self) -> bool {
                *self == Self::default()
            }
        }
    };
}

names!(
    /// The tool a stroke was made with.
    Brush { Ink = "ink", Pencil = "pencil", Brush = "brush", Marker = "marker", Highlighter = "highlighter" }
);
impl Brush {
    /// The brushes offered in the tools and to models: Ink, Pencil, Marker and Highlighter. The
    /// retired `brush` still loads from old files and is drawn as Ink, but is not offered.
    pub const OFFERED: &'static [Brush] =
        &[Brush::Ink, Brush::Pencil, Brush::Marker, Brush::Highlighter];

    /// The brush a choice shows as selected, and draws with: the retired `brush` is Ink, and every
    /// other brush is itself.
    pub fn as_offered(self) -> Self {
        match self {
            Brush::Brush => Brush::Ink,
            brush => brush,
        }
    }
}
names!(
    /// How a line is drawn. `Clean` is exact geometry.
    Hand { Clean = "clean", Careful = "careful", Sketch = "sketch", Loose = "loose", Mine = "mine" }
);
names!(
    /// How a closed region is coloured. `Solid` is the version 1 behaviour.
    FillStyle { Solid = "solid", None = "none", Hatch = "hatch", Marker = "marker" }
);
names!(Dash { Solid = "solid", Dashed = "dashed", Dotted = "dotted" });
names!(Route { Straight = "straight", Curved = "curved", Elbow = "elbow" });
names!(
    /// How a routed connector draws a crossing with another routed connector.
    LineJump { None = "none", Bridge = "bridge", Gap = "gap" }
);

/// Default smart-grid routing step: zero follows the document's `meta.grid_size`.
pub const DEFAULT_GRID_STEP: f32 = 0.0;
/// Default distance between parallel smart-grid routes, in world units.
pub const DEFAULT_LINE_SPACING: f32 = 16.0;
/// Default minimum distance smart routes keep from shapes and other routes, in world units.
pub const DEFAULT_CLEARANCE: f32 = 24.0;
/// The radius a new connector's elbow corners start with (the Round preset).
pub const DEFAULT_ELBOW_CORNER_RADIUS: f32 = 16.0;
/// Preset elbow corner radii, in world units, as `(name, radius)`: Sharp, Soft and Round.
pub const ELBOW_CORNER_PRESETS: &[(&str, f32)] = &[
    ("Sharp", 0.0),
    ("Soft", 8.0),
    ("Round", DEFAULT_ELBOW_CORNER_RADIUS),
];
names!(Arrowhead { Arrow = "arrow", None = "none", Triangle = "triangle", TriangleOpen = "triangle_open", Dot = "dot", Bar = "bar", Diamond = "diamond", DiamondOpen = "diamond_open", One = "one", Many = "many", ZeroOrOne = "0..1", ExactlyOne = "1", ZeroOrMany = "0..*", OneOrMany = "1..*" });
// The semantic meaning of a UML relationship on a connector. The meaning stays when the person
// later changes the dash or heads by hand.
names!(Relation {
    Association = "association", Directed = "directed", Generalization = "generalization",
    Realization = "realization", Dependency = "dependency", Aggregation = "aggregation",
    Composition = "composition", Include = "include", Extend = "extend", Transition = "transition",
});
names!(Font { Sans = "sans", Hand = "hand", Mono = "mono", Serif = "serif" });
names!(Align { Center = "center", Left = "left", Right = "right" });
names!(Author { User = "user", Ai = "ai", Import = "import" });
names!(
    /// The drawing stage, in the order a person works.
    Stage { Construct = "construct", Contour = "contour", Detail = "detail", Colour = "colour", Shade = "shade", Finish = "finish" }
);

/// The replay settings of a scene element. A scene is never painted; it only tells the replay
/// where the camera goes, in what order and for how long.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SceneSettings {
    /// The scene's number. Scenes replay in ascending order; equal numbers keep document order.
    pub order: u32,
    /// Seconds the camera holds on the scene after its ink is drawn. Absent means the default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hold: Option<f32>,
    /// Drawing speed multiplier for this scene, relative to the replay's pace. Absent means 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed: Option<f32>,
    /// How the camera reaches this scene from the previous one.
    #[serde(default)]
    pub transition: Transition,
    /// Seconds the scene stays on screen in Slides style and in auto-advancing presentation.
    /// Absent means the drawing's default (`Meta::slides`), then five seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub show_for: Option<f32>,
    /// The presenter's private notes for this slide. Never painted, never exported, and never
    /// shown in a presentation unless the presenter deliberately turns notes on (N, or the
    /// saved default below). Absent means no notes, exactly as in older files.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    /// Words spoken over this scene in a narrated video. Exported (unlike `notes`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub narration: Option<String>,
}

/// Voice and timing settings for narrated exports of this drawing.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NarrationSettings {
    /// Voice id for this drawing, understood by the configured engine. Absent = engine default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice: Option<String>,
    /// Speaking rate multiplier, 0.5..=2.0, default 1.0.
    #[serde(
        default = "default_narration_rate",
        skip_serializing_if = "is_narration_rate"
    )]
    pub rate: f32,
    /// Silence before a scene's narration starts, seconds, 0..=5, default 0.4.
    #[serde(
        default = "default_narration_lead_in",
        skip_serializing_if = "is_narration_lead_in"
    )]
    pub lead_in: f32,
    /// Silence kept after it ends before the next scene moves, seconds, 0..=5, default 0.6.
    #[serde(
        default = "default_narration_tail",
        skip_serializing_if = "is_narration_tail"
    )]
    pub tail: f32,
}

fn default_narration_rate() -> f32 {
    DEFAULT_NARRATION_RATE
}
fn default_narration_lead_in() -> f32 {
    DEFAULT_NARRATION_LEAD_IN
}
fn default_narration_tail() -> f32 {
    DEFAULT_NARRATION_TAIL
}
fn is_narration_rate(v: &f32) -> bool {
    *v == DEFAULT_NARRATION_RATE
}
fn is_narration_lead_in(v: &f32) -> bool {
    *v == DEFAULT_NARRATION_LEAD_IN
}
fn is_narration_tail(v: &f32) -> bool {
    *v == DEFAULT_NARRATION_TAIL
}

impl Default for NarrationSettings {
    fn default() -> Self {
        Self {
            voice: None,
            rate: DEFAULT_NARRATION_RATE,
            lead_in: DEFAULT_NARRATION_LEAD_IN,
            tail: DEFAULT_NARRATION_TAIL,
        }
    }
}

/// Whether the numbers of a drawing's narration settings are finite and in range.
pub fn valid_narration_settings(n: &NarrationSettings) -> bool {
    n.rate.is_finite()
        && (MIN_NARRATION_RATE..=MAX_NARRATION_RATE).contains(&n.rate)
        && n.lead_in.is_finite()
        && (0.0..=MAX_NARRATION_PAD).contains(&n.lead_in)
        && n.tail.is_finite()
        && (0.0..=MAX_NARRATION_PAD).contains(&n.tail)
}

/// How a drawing's slides behave: the defaults for every scene and the presentation's controls.
/// Each field is left out of the file while it has its default, so a drawing that never sets one
/// is saved as before.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SlideSettings {
    /// Seconds each scene stays on screen when the scene sets no time of its own. Absent means 5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub show_for: Option<f32>,
    /// Presentation moves on by itself after each slide's time. Absent means off.
    #[serde(default, skip_serializing_if = "is_false")]
    pub auto_advance: bool,
    /// After the last slide, presentation starts again from the first. Absent means off.
    #[serde(default, rename = "loop", skip_serializing_if = "is_false")]
    pub looping: bool,
    /// How much of the presenter bar a presentation starts with. Absent means full.
    #[serde(default, skip_serializing_if = "is_full_controls")]
    pub controls: PresentControls,
    /// Automatically draw the assigned elements when each slide is shown. Off by default.
    #[serde(default, skip_serializing_if = "is_false")]
    pub intro: bool,
    /// Intro drawing pace multiplier, clamped to 0.25–4.
    #[serde(
        default = "default_intro_speed",
        skip_serializing_if = "is_intro_speed"
    )]
    pub intro_speed: f32,
    /// Show the animated pencil cursor during slide intros.
    #[serde(default = "default_intro_pencil", skip_serializing_if = "is_true")]
    pub intro_pencil: bool,
    /// Target duration in seconds (0.5–12); intro drawing is paced to fit.
    #[serde(
        default = "default_intro_duration",
        skip_serializing_if = "is_intro_duration"
    )]
    pub intro_duration: f32,
    /// Whether a presentation starts by showing speaker notes. Off by default: notes are
    /// private unless the presenter deliberately shows them. The presenter can still toggle
    /// them for this presentation only (N); that change is not saved.
    #[serde(default, skip_serializing_if = "is_false")]
    pub show_notes: bool,
    /// Deck-level default transition for new/bulk-updated slides. Absent uses each scene's own
    /// transition (default `Glide`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transition: Option<Transition>,
    /// Forward motion direction for `Slide` transitions, irrespective of canvas layout.
    /// Absent means `Left` (forward pushes current slide left, next enters from right).
    #[serde(default, skip_serializing_if = "is_default_direction")]
    pub transition_direction: SlideDirection,
    /// Transition duration in seconds (`0.15..=1.5`). Absent uses `0.35 s` for `Slide`/`Fade`
    /// and `0.5 s` for `Glide`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transition_duration: Option<f32>,
    /// What clicking a content element does during a presentation. Absent means `Pulse`.
    #[serde(default, skip_serializing_if = "ClickHighlight::is_default")]
    pub click_highlight: ClickHighlight,
}

names!(ClickHighlight {
    Pulse = "pulse",
    Glow = "glow",
    PinGlow = "pin_glow",
    Off = "off",
});

fn is_default_direction(d: &SlideDirection) -> bool {
    *d == SlideDirection::Left
}

fn default_intro_speed() -> f32 {
    1.0
}
fn default_intro_pencil() -> bool {
    true
}
fn default_intro_duration() -> f32 {
    3.0
}
fn is_intro_speed(v: &f32) -> bool {
    *v == 1.0
}
fn is_intro_duration(v: &f32) -> bool {
    *v == 3.0
}

impl Default for SlideSettings {
    fn default() -> Self {
        Self {
            show_for: None,
            auto_advance: false,
            looping: false,
            controls: PresentControls::Full,
            intro: false,
            intro_speed: 1.0,
            intro_pencil: true,
            intro_duration: 3.0,
            show_notes: false,
            transition: None,
            transition_direction: SlideDirection::Left,
            transition_duration: None,
            click_highlight: ClickHighlight::Pulse,
        }
    }
}

/// How much of the presenter bar a presentation shows. The presenter can cycle through these
/// while presenting; the drawing saves the one a presentation starts with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PresentControls {
    /// The full presenter bar: slide navigation and the other controls.
    #[default]
    Full,
    /// Only slide navigation: the previous and next buttons with the slide count.
    Pages,
    /// No presenter bar at all.
    None,
}

impl PresentControls {
    /// The next mode in the cycle Full, Pages, None, then Full again.
    pub fn cycled(self) -> Self {
        match self {
            Self::Full => Self::Pages,
            Self::Pages => Self::None,
            Self::None => Self::Full,
        }
    }

    /// The name of the mode as the File menu shows it.
    pub fn label(self) -> &'static str {
        match self {
            Self::Full => "Full",
            Self::Pages => "Pages",
            Self::None => "Hidden",
        }
    }
}

/// Default duration in seconds for canvas-independent `Slide` / `Fade` transitions.
pub const DEFAULT_SLIDE_TRANSITION_SECS: f32 = 0.35;
/// Default duration in seconds for spatial `Glide` camera moves.
pub const DEFAULT_GLIDE_SECS: f32 = 0.5;
/// Shortest allowed slide transition duration, in seconds.
pub const MIN_TRANSITION_SECS: f32 = 0.15;
/// Longest allowed slide transition duration, in seconds.
pub const MAX_TRANSITION_SECS: f32 = 1.5;

/// Forward motion direction for [`Transition::Slide`], independent of canvas layout.
/// Backward navigation mirrors this direction automatically.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SlideDirection {
    /// Forward pushes the current slide left and brings the next slide in from the right.
    #[default]
    Left,
    /// Forward pushes the current slide right and brings the next slide in from the left.
    Right,
    /// Forward pushes the current slide up and brings the next slide in from the bottom.
    Up,
    /// Forward pushes the current slide down and brings the next slide in from the top.
    Down,
}

impl SlideDirection {
    pub const ALL: [Self; 4] = [Self::Left, Self::Right, Self::Up, Self::Down];

    pub fn opposite(self) -> Self {
        match self {
            Self::Left => Self::Right,
            Self::Right => Self::Left,
            Self::Up => Self::Down,
            Self::Down => Self::Up,
        }
    }

    /// Unit vector pointing the way the outgoing slide exits during a forward move.
    pub fn exit_vector(self) -> [f32; 2] {
        match self {
            Self::Left => [-1.0, 0.0],
            Self::Right => [1.0, 0.0],
            Self::Up => [0.0, -1.0],
            Self::Down => [0.0, 1.0],
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Left => "Left",
            Self::Right => "Right",
            Self::Up => "Up",
            Self::Down => "Down",
        }
    }

    pub fn arrow(self) -> &'static str {
        match self {
            Self::Left => "\u{2190}",
            Self::Right => "\u{2192}",
            Self::Up => "\u{2191}",
            Self::Down => "\u{2193}",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Right => "right",
            Self::Up => "up",
            Self::Down => "down",
        }
    }

    pub fn parse(word: &str) -> Option<Self> {
        match word {
            "left" => Some(Self::Left),
            "right" => Some(Self::Right),
            "up" => Some(Self::Up),
            "down" => Some(Self::Down),
            _ => None,
        }
    }
}

/// How the replay or presentation camera moves to a scene.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Transition {
    /// An eased 2D camera move across the canvas, zooming out when the scene is far away.
    #[default]
    Glide,
    /// An instant change of view.
    Cut,
    /// A PowerPoint-style push transition driven by slide order, irrespective of canvas position.
    Slide,
    /// A smooth cross-dissolve between fitted slides, irrespective of canvas position.
    Fade,
}

impl Transition {
    pub const ALL: [Self; 4] = [Self::Slide, Self::Fade, Self::Glide, Self::Cut];

    /// Whether this transition renders two isolated fitted slides instead of panning the canvas.
    pub fn is_deck_stage(self) -> bool {
        matches!(self, Self::Slide | Self::Fade)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Glide => "Glide",
            Self::Cut => "Cut",
            Self::Slide => "Slide",
            Self::Fade => "Fade",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Glide => "glide",
            Self::Cut => "cut",
            Self::Slide => "slide",
            Self::Fade => "fade",
        }
    }

    pub fn cycled(self) -> Self {
        match self {
            Self::Glide => Self::Slide,
            Self::Slide => Self::Fade,
            Self::Fade => Self::Cut,
            Self::Cut => Self::Glide,
        }
    }

    pub fn duration_secs(self, override_: Option<f32>) -> f32 {
        match self {
            Self::Cut => 0.0,
            Self::Slide | Self::Fade => override_
                .filter(|v| v.is_finite())
                .unwrap_or(DEFAULT_SLIDE_TRANSITION_SECS)
                .clamp(MIN_TRANSITION_SECS, MAX_TRANSITION_SECS),
            Self::Glide => override_
                .filter(|v| v.is_finite())
                .unwrap_or(DEFAULT_GLIDE_SECS)
                .clamp(MIN_TRANSITION_SECS, MAX_TRANSITION_SECS),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Document {
    pub version: u32,
    pub meta: Meta,
    #[serde(default)]
    pub viewport: Viewport,
    pub elements: Vec<Element>,
    /// Keep every image the drawing uses inside the saved file. Absent means false.
    #[serde(default, skip_serializing_if = "is_false")]
    pub embed_assets: bool,
    /// The images of an embedded drawing, by asset name, as base64. Filled only while a copy is
    /// written or read; it is never kept in the drawing's own state or its history.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub embedded_assets: BTreeMap<String, String>,
    /// Feature tags a build must understand to edit this drawing without losing data. See
    /// [`KNOWN_FEATURES`]. Absent for a drawing that uses no feature.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub requires: BTreeSet<String>,
    /// Reusable component masters (not canvas elements). Absent means none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub components: Vec<crate::components::ComponentMaster>,
    /// Design tokens colours and text can reference. Absent means none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tokens: Vec<crate::components::DesignToken>,
    /// Reusable named styles. Absent means none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub named_styles: Vec<crate::components::NamedStyle>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Meta {
    pub title: String,
    #[serde(default = "grid_default")]
    pub grid_size: f32,
    /// Paper colour. Absent follows the app theme.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paper: Option<String>,
    /// Colours saved with this document, newest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub palette: Vec<String>,
    /// Presentation settings for the drawing's slides. Absent means the defaults.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slides: Option<SlideSettings>,
    /// Narration voice and timing settings. Absent means the defaults.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub narration: Option<NarrationSettings>,
    /// What a stamp file is: its kind, a short description and its colour palette. Absent in a
    /// drawing and in stamps saved before kinds existed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stamp: Option<crate::stamps::StampMeta>,
    /// Where this drawing came from and what was merged into it (see crate::merge). Absent for a
    /// drawing that was never copied or merged, so older files are unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lineage: Option<crate::merge::lineage::Lineage>,
}

fn grid_default() -> f32 {
    16.0
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Viewport {
    pub pan_x: f32,
    pub pan_y: f32,
    pub zoom: f32,
}

impl Default for Viewport {
    fn default() -> Self {
        Self {
            pan_x: 0.0,
            pan_y: 0.0,
            zoom: 1.0,
        }
    }
}

impl Default for Document {
    fn default() -> Self {
        Self {
            version: VERSION,
            meta: Meta {
                lineage: None,
                stamp: None,
                title: "Untitled drawing".into(),
                grid_size: 16.0,
                paper: None,
                palette: Vec::new(),
                slides: None,
                narration: None,
            },
            viewport: Viewport::default(),
            elements: Vec::new(),
            embed_assets: false,
            embedded_assets: BTreeMap::new(),
            requires: BTreeSet::new(),
            components: Vec::new(),
            tokens: Vec::new(),
            named_styles: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Element {
    pub id: String,
    pub kind: String,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default)]
    pub style: Style,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub points: Vec<[f32; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bindings: Option<Bindings>,
    /// End labels and semantic relationship of a connector. Absent on ordinary connectors.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connector: Option<ConnectorExtras>,

    /// Clockwise rotation in degrees around the centre of the bounds.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub rotation: f32,
    /// Elements sharing a group move and select together.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    /// The frame, image or code card this element belongs to and moves with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    /// A numbered pin marker. Its label is its number; its parent, if any, is what it is pinned to.
    #[serde(default, skip_serializing_if = "is_false")]
    pub pin: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub locked: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub hidden: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<Author>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<Stage>,
    /// Replay settings of a scene: a numbered area the replay camera visits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scene: Option<SceneSettings>,

    /// Stroke elements. An absent brush is a uniform version 1 line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brush: Option<Brush>,
    /// Absent means clean geometry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hand: Option<Hand>,
    /// Whether a recorded freehand stroke is path-smoothed (`None` means legacy true).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smooth: Option<bool>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub closed: bool,
    /// An SVG path in local coordinates, used instead of `points`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub d: Option<String>,
    /// Recorded pressure per point, 0 to 1. Empty or the same length as `points`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pressure: Vec<f32>,
    /// Recorded milliseconds from the start of the stroke. Empty or the same length as `points`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub time_ms: Vec<u32>,
    /// Recorded pen tilt per point, each axis from -1 to 1 (0 is upright). Empty or the same length
    /// as `points`; never invented, so a tablet that reports no tilt leaves it empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tilt: Vec<[f32; 2]>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<ImageData>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<CodeData>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table: Option<TableData>,
    /// A card of Markdown source, drawn as formatted text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub markdown: Option<MarkdownData>,
    /// Swimlane orientation. A lane is an independent parent for the content it contains.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lane: Option<LaneData>,
    /// What this element was made from, so it can be edited as source again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<SourceData>,
    /// A timeline's lanes, tracks and events, as source text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeline: Option<TimelineData>,
    /// A chart's source, in the format `crate::chart` parses.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chart: Option<ChartData>,
    /// A diagram block's source text and layout overrides.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diagram: Option<DiagramData>,
    /// A vector shape's parts in a unit box.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shape: Option<ShapeData>,
    /// A UML class box: name, stereotypes and member compartments.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uml_class: Option<UmlClassData>,
    /// A UML sequence diagram: Mermaid `sequenceDiagram` source text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uml_sequence: Option<SequenceData>,
    /// Where a shape or icon came from; informational only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stencil: Option<StencilRef>,
    /// Named points connectors can bind to, as fractions of this element's box.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ports: Vec<Port>,
    /// The component master template this element is an instance of, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub component: Option<crate::components::ComponentLink>,
    /// The named style this element's concrete style was resolved from, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style_ref: Option<String>,
    /// The palette entries this element's colours came from, when it was saved in a stamp.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub palette: Option<PaletteTags>,
    /// Optional clickable external target (web URL or local file in editor).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<ElementLink>,
}

/// A clickable link attached to any canvas element.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub struct ElementLink {
    #[serde(flatten)]
    pub target: LinkTarget,
    /// Optional short display label / tooltip (<= 200 chars).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// Discriminated link destination. Keeping Web and File separate prevents scheme
/// confusion and lets exports and browser Web Share strip local paths cleanly.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LinkTarget {
    /// Opens in the user's default browser (`http://` or `https://` only).
    Web { url: String },
    /// Opens in the user's local file editor.
    File {
        /// Relative to drawing folder or project root (preferred), `~/...`, or absolute path.
        path: String,
        /// Optional 1-based line number.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        line: Option<u32>,
        /// Optional 1-based column number (requires `line`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        column: Option<u32>,
        /// Optional 1-based inclusive end line (aligns with `CodeData.link`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        end_line: Option<u32>,
    },
}

/// The names of the palette entries an element's colours came from, and the stamp it was saved in.
/// Each field is absent when that colour was not one of the stamp's palette entries.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct PaletteTags {
    /// The stamp's name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stamp: Option<String>,
    /// The palette entry the fill came from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill: Option<String>,
    /// The palette entry the stroke came from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stroke: Option<String>,
    /// The palette entry the text colour came from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

fn is_zero(v: &f32) -> bool {
    *v == 0.0
}
fn is_one(v: &f32) -> bool {
    *v == 1.0
}
fn is_false(v: &bool) -> bool {
    !*v
}
fn is_full_controls(v: &PresentControls) -> bool {
    *v == PresentControls::Full
}
fn one() -> f32 {
    1.0
}
fn yes() -> bool {
    true
}
fn is_true(v: &bool) -> bool {
    *v
}

/// A region of a picture whose pixels are blurred or pixelated in every output.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Obscure {
    /// `[x, y, w, h]` fractions of the whole, uncropped picture (same space as `redact`).
    pub rect: [f32; 4],
    pub kind: ObscureKind,
    /// Strength as a fraction of the picture's longer natural side: the pixelate block side,
    /// or the blur radius. Clamped to [MIN_OBSCURE, MAX_OBSCURE] on write.
    #[serde(default = "obscure_default")]
    pub strength: f32,
}
names!(ObscureKind { Blur = "blur", Pixelate = "pixelate" });

pub const MIN_OBSCURE: f32 = 0.006;
pub const MAX_OBSCURE: f32 = 0.08;
#[allow(dead_code)] // used by the editor and script API packages
pub const OBSCURE_PRESETS: [(&str, f32); 3] =
    [("light", 0.008), ("medium", 0.015), ("strong", 0.03)];
fn obscure_default() -> f32 {
    0.015
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct ImageData {
    /// `sha256-<64 hex>.<png|jpg|webp|svg>`, stored beside the document.
    pub asset: String,
    pub natural: [f32; 2],
    /// Visible part as `[x, y, w, h]` fractions of the original.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crop: Option<[f32; 4]>,
    /// Regions, as fractions of the original, whose pixels are destroyed on export.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub redact: Vec<[f32; 4]>,
    /// Blurred and pixelated regions, applied in order, before redactions and before the crop.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub obscure: Vec<Obscure>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alt: Option<String>,
    /// The text this picture was drawn from, when it was drawn from text (a Mermaid diagram, say),
    /// so the source can be kept with the picture.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<PictureSource>,
    /// The area left lit, as fractions of the original; the rest of the picture is dimmed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spotlight: Option<[f32; 4]>,
    /// Set while the picture is traced: the opacity and lock it had before, restored on untrace.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trace: Option<Trace>,
    /// Colours of an SVG picture replaced when it is drawn and exported. Only for `.svg` assets.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub colors: Vec<ColorSwap>,
}

/// One colour of an SVG picture, and the colour it is drawn in instead.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct ColorSwap {
    /// The colour in the file, as `#rrggbb`.
    pub from: String,
    /// The colour to draw: `#rrggbb`, or `transparent`.
    pub to: String,
    /// A label for the colour, if the person gave one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// The text a picture was drawn from, and what kind of text it is.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct PictureSource {
    /// `mermaid` for now.
    pub format: String,
    pub text: String,
}

/// What a traced picture was before tracing made it faint and locked.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Trace {
    pub opacity: f32,
    pub locked: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct CodeData {
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lang: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub line_numbers: bool,
    #[serde(default = "first_line", skip_serializing_if = "is_first_line")]
    pub start_line: u32,
    /// Highlighted lines, counted from 1 within `text`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub highlight: Vec<u32>,
    /// `path:start-end` when linked to a file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    /// `dark` or `light`. Absent follows the document.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme: Option<String>,
}
fn first_line() -> u32 {
    1
}
fn is_first_line(v: &u32) -> bool {
    *v == 1
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct TableData {
    /// The first row is the header when `header` is set.
    pub rows: Vec<Vec<String>>,
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub header: bool,
    /// Stable row identities for ERD tables, including the title at index zero. Empty for
    /// ordinary imported tables, preserving their existing format and behaviour.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub row_ids: Vec<String>,
}

/// The source of a Markdown card. A plain card shows its text exactly as written.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct MarkdownData {
    pub text: String,
    /// Shows the text as written, without reading Markdown syntax (a pasted `.txt` file).
    #[serde(default, skip_serializing_if = "is_false")]
    pub plain: bool,
}

names!(LaneOrientation { Horizontal = "horizontal", Vertical = "vertical" });

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct LaneData {
    #[serde(default)]
    pub orientation: LaneOrientation,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct TimelineData {
    /// The source, in the format `crate::timeline` parses.
    pub text: String,
    /// The time the replay has reached. Only ever set while a replay is drawn, never saved.
    #[serde(skip)]
    pub until: Option<f32>,
}

/// A chart's source. The replay sets `reveal` (0 to 1) only while it draws, never saved.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct ChartData {
    pub text: String,
    #[serde(skip)]
    pub reveal: Option<f32>,
}

names!(DiagramLang { Mermaid = "mermaid", D2 = "d2" });

names!(
    /// The UML class box kind, shown as a stereotype or italic name where UML calls for it.
    ClassKind { Class = "class", Abstract = "abstract", Interface = "interface", Enum = "enum", Record = "record" }
);

/// A UML class member: an attribute, operation or enum literal. Its id is stable so arrows and
/// pins can bind to the row while the class is edited or reordered.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Hash)]
pub struct Member {
    pub id: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_static: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_abstract: bool,
}

/// The structured data of a `uml_class` element: a named box with stereotypes, attributes,
/// operations and enum literals. Rendered through the source-element dispatcher.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Hash)]
pub struct UmlClassData {
    /// May carry generics, e.g. "Repository<T>".
    pub name: String,
    #[serde(default, skip_serializing_if = "ClassKind::is_default")]
    pub kind: ClassKind,
    /// Shown as «...» above the name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stereotypes: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attributes: Vec<Member>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub operations: Vec<Member>,
    /// Enum literals (kind = enum).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub literals: Vec<Member>,
    /// Hide empty compartments (UML allows it). Default true.
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub hide_empty: bool,
}

impl Default for UmlClassData {
    fn default() -> Self {
        Self {
            name: String::new(),
            kind: ClassKind::Class,
            stereotypes: Vec::new(),
            attributes: Vec::new(),
            operations: Vec::new(),
            literals: Vec::new(),
            hide_empty: true,
        }
    }
}

impl UmlClassData {
    /// Every member in display order: attributes, then operations, then literals.
    pub fn members(&self) -> impl Iterator<Item = &Member> {
        self.attributes
            .iter()
            .chain(self.operations.iter())
            .chain(self.literals.iter())
    }

    /// The total number of members across all compartments.
    pub fn member_count(&self) -> usize {
        self.members().count()
    }
}

/// The saved data of a `uml_sequence` element: Mermaid `sequenceDiagram` source text, expanded
/// into ordinary elements by the native UML sequence renderer.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct SequenceData {
    pub text: String,
    #[serde(skip)]
    pub reveal: Option<f32>,
}

/// A diagram block's source and what the person has changed about its layout.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct DiagramData {
    pub lang: DiagramLang,
    pub text: String,
    /// Positions a person dragged, by node id, as fractions of the block's box. Survive re-layout;
    /// a node that disappears from the source loses its entry on the next save.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub placed: BTreeMap<String, [f32; 2]>,
    /// Layout direction override; absent = the source's own (`flowchart LR`, `direction: right`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direction: Option<Direction>,
    #[serde(skip)]
    pub reveal: Option<f32>,
}

/// A vector shape from a pack (or made by hand): parts in a unit box, drawn in the
/// element's box. See `docs/next/shape-packs.md` §4.1.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct ShapeData {
    pub parts: Vec<ShapePart>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub keep_aspect: bool,
    #[serde(
        default,
        skip_serializing_if = "crate::packs::format::LabelAt::is_default"
    )]
    pub label_at: crate::packs::format::LabelAt,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label_box: Option<[f32; 4]>,
}

/// One path part of a [`ShapeData`], in unit-box coordinates.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct ShapePart {
    pub d: String,
    #[serde(
        default,
        skip_serializing_if = "crate::packs::format::Paint::is_default"
    )]
    pub paint: crate::packs::format::Paint,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dash: Option<crate::packs::format::Dash>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<f32>,
    #[serde(
        default,
        skip_serializing_if = "crate::packs::format::FillRule::is_default"
    )]
    pub fill_rule: crate::packs::format::FillRule,
}

/// Where a shape or icon came from. Informational: drawing never needs the pack.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct StencilRef {
    pub pack: String,
    pub id: String,
    pub version: String,
}

/// A named point connectors can attach to, as fractions of the element's box.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Port {
    pub name: String,
    pub at: [f32; 2],
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct SourceData {
    /// `mermaid`, `sql`, `compose`, `openapi`, `svg` or `excalidraw`.
    pub format: String,
    pub text: String,
}

names!(FlowLook {
    Dots = "dots",
    Dashes = "dashes",
    Comet = "comet",
    Pulse = "pulse",
    Surge = "surge",
    Beam = "beam",
    Chevrons = "chevrons",
    Tracer = "tracer",
    Glow = "glow",
});
names!(FlowDirection { Forward = "forward", Reverse = "reverse", Both = "both" });

/// Particles moving along a connector. Absent means no flow.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Flow {
    #[serde(default, skip_serializing_if = "FlowLook::is_default")]
    pub look: FlowLook,
    /// World units per second along the path. 5..=1000, default 90.
    #[serde(default = "flow_speed")]
    pub speed: f32,
    /// World units between particles. 8..=2000, default 36. `pulse` ignores it (one particle).
    #[serde(default = "flow_spacing")]
    pub spacing: f32,
    #[serde(default, skip_serializing_if = "FlowDirection::is_default")]
    pub direction: FlowDirection,
    /// Particle colour; absent = the connector's stroke. `#rrggbb` or `$token`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// Optional end colour for a start→end gradient along the shaft. `#rrggbb` or `$token`.
    /// Absent keeps a uniform `color` (or stroke colour).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_color: Option<String>,
    /// Sinusoidal thickness modulation amplitude (0.0..=1.0, default 0.0).
    /// At 1.0, width breathes between 0.5x and 1.5x along the travel cycle.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub width_pulse: f32,
    /// Particle size as a multiple of the stroke width. 1..=6, default 2.2.
    #[serde(default = "flow_size")]
    pub size: f32,
    /// Scene ids during which the flow runs in presentations and scene replays. Empty = always.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scenes: Vec<String>,
    /// Seconds after its scene starts (or after the connector is drawn in a replay) before the
    /// flow starts. 0..=60, default 0. Lets a slide show A→B, then B→C.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub delay: f32,
}

impl Default for Flow {
    fn default() -> Self {
        Self {
            look: FlowLook::Dots,
            speed: flow_speed(),
            spacing: flow_spacing(),
            direction: FlowDirection::Forward,
            color: None,
            end_color: None,
            width_pulse: 0.0,
            size: flow_size(),
            scenes: Vec::new(),
            delay: 0.0,
        }
    }
}

fn flow_speed() -> f32 {
    90.0
}
fn flow_spacing() -> f32 {
    36.0
}
fn flow_size() -> f32 {
    2.2
}

names!(EffectKind {
    // Tier A — pure overlay (zero tile invalidation)
    Glow = "glow",
    Orbit = "orbit",
    Ripple = "ripple",
    Sheen = "sheen",
    Vortex = "vortex",
    Highlight = "highlight",
    // Tier B — live element (tile-excluded while animating)
    Trace = "trace",
    Boil = "boil",
    Breathe = "breathe",
    Float = "float",
});

impl EffectKind {
    /// Returns `true` for Tier B effects that replace or transform the element itself
    /// and must be excluded from static tiles while animating.
    pub fn is_tier_b(&self) -> bool {
        matches!(self, Self::Trace | Self::Boil | Self::Breathe | Self::Float)
    }
}

names!(EffectTrigger {
    Always = "always",
    Enter = "enter",
    Arrival = "arrival",
    Click = "click",
});

/// Visual animation effect attached to any element. Absent means no effect.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Effect {
    #[serde(default, skip_serializing_if = "EffectKind::is_default")]
    pub kind: EffectKind,
    #[serde(default, skip_serializing_if = "EffectTrigger::is_default")]
    pub trigger: EffectTrigger,
    /// Cycles per second (or path speed multiplier for Orbit/Trace/Vortex). 0.1..=5.0, default 1.0.
    #[serde(default = "effect_speed", skip_serializing_if = "is_one")]
    pub speed: f32,
    /// Visual strength (halo width, ripple reach, float amplitude, scale). 0.1..=2.0, default 1.0.
    #[serde(default = "effect_intensity", skip_serializing_if = "is_one")]
    pub intensity: f32,
    /// Effect colour; absent = element's stroke (or accent for Highlight). `#rrggbb` or `$token`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// Optional secondary colour (used by Orbit/Vortex/Glow gradients). `#rrggbb` or `$token`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_color: Option<String>,
    /// Scene ids during which this effect runs in presentations and scene replays. Empty = always.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scenes: Vec<String>,
    /// Seconds after scene start (or element reveal in replay) before starting. 0..=60, default 0.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub delay: f32,
}

impl Default for Effect {
    fn default() -> Self {
        Self {
            kind: EffectKind::Glow,
            trigger: EffectTrigger::Always,
            speed: effect_speed(),
            intensity: effect_intensity(),
            color: None,
            end_color: None,
            scenes: Vec::new(),
            delay: 0.0,
        }
    }
}

fn effect_speed() -> f32 {
    1.0
}
fn effect_intensity() -> f32 {
    1.0
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Style {
    #[serde(default = "stroke_default")]
    pub stroke: String,
    #[serde(default = "fill_default")]
    pub fill: String,
    #[serde(default = "width_default")]
    pub stroke_width: f32,
    #[serde(default = "radius_default")]
    pub corner_radius: f32,
    #[serde(default)]
    pub roughness: f32,
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub opacity: f32,
    #[serde(default, skip_serializing_if = "FillStyle::is_default")]
    pub fill_style: FillStyle,
    /// Hatch and marker direction in degrees.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill_angle: Option<f32>,
    #[serde(default, skip_serializing_if = "Dash::is_default")]
    pub dash: Dash,
    #[serde(default, skip_serializing_if = "Route::is_default")]
    pub route: Route,
    /// Whether this connector is routed on the smart grid. Off for legacy files and by default,
    /// so drawings made before smart routing load and save exactly as before.
    #[serde(default, skip_serializing_if = "is_false")]
    pub smart_grid: bool,
    /// Smart-grid routing step in world units. Zero follows the document's `meta.grid_size`.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub grid_step: f32,
    /// Distance between parallel smart-grid routes, in world units.
    #[serde(
        default = "line_spacing_default",
        skip_serializing_if = "is_line_spacing_default"
    )]
    pub line_spacing: f32,
    /// Minimum distance smart-grid routes keep from shapes and other routes, in world units.
    #[serde(
        default = "clearance_default",
        skip_serializing_if = "is_clearance_default"
    )]
    pub clearance: f32,
    /// Whether the smart router avoids crossings when another route is possible.
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub avoid_crossings: bool,
    /// A segment the person pinned in world coordinates, as its two ends. `None` lets the router
    /// choose the segment again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned_segment: Option<[[f32; 2]; 2]>,
    /// How a crossing is drawn where two routed connectors meet: plain, a bridge hop or a gap.
    #[serde(default, skip_serializing_if = "LineJump::is_default")]
    pub line_jump: LineJump,
    /// Absent draws no head at the start of an arrow.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arrow_start: Option<Arrowhead>,
    /// Absent draws the normal head at the end of an arrow.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arrow_end: Option<Arrowhead>,
    /// Optional world-unit arrowhead size, used when a whole drawing is scaled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arrow_size: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font: Option<Font>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub bold: bool,
    /// Italic text: the font's italic face, or a synthetic oblique when it has none.
    #[serde(default, skip_serializing_if = "is_false")]
    pub italic: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_size: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub align: Option<Align>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_color: Option<String>,
    /// Particles moving along this connector. Only on lines and arrows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flow: Option<Flow>,
    /// Visual animation effect attached to this element. Allowed on any element except `"scene"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effect: Option<Effect>,
}
fn stroke_default() -> String {
    "#5541bf".into()
}
fn fill_default() -> String {
    "#eeebff".into()
}
fn width_default() -> f32 {
    2.0
}
fn radius_default() -> f32 {
    12.0
}
fn line_spacing_default() -> f32 {
    DEFAULT_LINE_SPACING
}
fn clearance_default() -> f32 {
    DEFAULT_CLEARANCE
}
fn is_line_spacing_default(v: &f32) -> bool {
    *v == DEFAULT_LINE_SPACING
}
fn is_clearance_default(v: &f32) -> bool {
    *v == DEFAULT_CLEARANCE
}
impl Default for Style {
    fn default() -> Self {
        Self {
            stroke: stroke_default(),
            fill: fill_default(),
            stroke_width: 2.0,
            corner_radius: 12.0,
            roughness: 0.0,
            opacity: 1.0,
            fill_style: FillStyle::Solid,
            fill_angle: None,
            dash: Dash::Solid,
            route: Route::Straight,
            smart_grid: false,
            grid_step: DEFAULT_GRID_STEP,
            line_spacing: DEFAULT_LINE_SPACING,
            clearance: DEFAULT_CLEARANCE,
            avoid_crossings: true,
            pinned_segment: None,
            line_jump: LineJump::None,
            arrow_start: None,
            arrow_end: None,
            arrow_size: None,
            font: None,
            bold: false,
            italic: false,
            font_size: None,
            align: None,
            text_color: None,
            flow: None,
            effect: None,
        }
    }
}

impl Style {
    /// The non-negative corner radius used to round elbow connectors.
    pub fn elbow_corner_radius(&self) -> f32 {
        if self.corner_radius.is_finite() {
            self.corner_radius.max(0.0)
        } else {
            0.0
        }
    }

    /// The smart-grid step this connector routes on: its own `grid_step`, or the document's grid
    /// when `grid_step` is zero.
    pub fn effective_grid_step(&self, document_grid: f32) -> f32 {
        if self.grid_step > 0.0 {
            self.grid_step
        } else {
            document_grid
        }
    }

    /// Whether any smart-grid routing field differs from its legacy default. Used to record the
    /// feature tag so an older build refuses to edit instead of silently dropping them.
    pub fn has_smart_grid_settings(&self) -> bool {
        self.smart_grid
            || self.grid_step != DEFAULT_GRID_STEP
            || self.line_spacing != DEFAULT_LINE_SPACING
            || self.clearance != DEFAULT_CLEARANCE
            || !self.avoid_crossings
            || self.pinned_segment.is_some()
            || self.line_jump != LineJump::None
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Bindings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_anchor: Option<Anchor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_anchor: Option<Anchor>,
    /// The named connection point of the start target this end is bound to, if any.
    /// The anchor then holds the point as an ordinary fraction anchor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_port: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_port: Option<String>,
}

/// Text at a connector's ends and its semantic relationship. Absent on ordinary connectors.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Hash)]
pub struct ConnectorExtras {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relation: Option<Relation>,
    /// Multiplicity / role near the start and end, e.g. "1", "0..*", "+items".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_label: Option<String>,
}

impl ConnectorExtras {
    pub fn is_empty(&self) -> bool {
        self.relation.is_none() && self.start_label.is_none() && self.end_label.is_none()
    }
}

/// Where on its target a connector attaches. Without one it meets the nearest edge.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Anchor {
    /// Fractions of the target's width and height.
    At([f32; 2]),
    /// A line of a code card, counted from 1 within its text.
    Line(u32),
    /// A row of a table, counted from 0.
    Row(u32),
    /// A milestone of a timeline, by its id.
    Mark(String),
    /// A point of a picture as fractions of the whole, uncropped picture, so it stays on the same pixel through crops.
    Spot([f32; 2]),
}

impl Element {
    pub fn new(kind: &str, x: f32, y: f32) -> Self {
        let (w, h) = match kind {
            "ellipse" => (120.0, 120.0),
            "triangle" => (140.0, 120.0),
            "text" => (160.0, 36.0),
            "ui_button" => (144.0, 44.0),
            "ui_input" => (216.0, 46.0),
            "ui_card" | "ui_modal" => (280.0, 180.0),
            "ui_navbar" => (420.0, 64.0),
            "sticky" => (160.0, 160.0),
            "frame" => (640.0, 400.0),
            "lane" => (640.0, 150.0),
            "database" => (160.0, 110.0),
            "code" => (440.0, 200.0),
            "table" => (360.0, 160.0),
            "timeline" => (760.0, 520.0),
            "chart" => (640.0, 420.0),
            "diagram" => (640.0, 420.0),
            "uml_class" => (220.0, 120.0),
            "uml_sequence" => (640.0, 420.0),
            "markdown" => (420.0, 320.0),
            _ => (160.0, 100.0),
        };
        let label = match kind {
            "ui_button" => Some("Button".into()),
            "ui_input" => Some("Enter text…".into()),
            "ui_card" => Some("Card".into()),
            "ui_modal" => Some("Modal".into()),
            "ui_navbar" => Some("Navigation".into()),
            "frame" => Some("Frame".into()),
            "lane" => Some("Lane".into()),
            "database" => Some("Database".into()),
            _ => None,
        };
        let mut style = Style::default();
        match kind {
            "freehand" | "line" | "arrow" | "text" => {
                style.stroke = "auto".into();
                style.fill = "transparent".into();
            }
            "sticky" => {
                style.stroke = "transparent".into();
                style.fill = "#ffe99a".into();
                style.corner_radius = 4.0;
            }
            "frame" => {
                style.stroke = "auto".into();
                style.fill = "transparent".into();
                style.stroke_width = 1.0;
                style.corner_radius = 4.0;
            }
            "lane" => {
                style.stroke = "auto".into();
                style.fill = "auto".into();
                style.stroke_width = 1.0;
                style.corner_radius = 0.0;
            }
            "table" => {
                style.stroke = "auto".into();
                style.fill = "auto".into();
                style.text_color = None;
                style.stroke_width = 1.0;
                style.corner_radius = 8.0;
            }
            "image" => {
                style.stroke = "transparent".into();
                style.corner_radius = 0.0;
            }
            "timeline" | "chart" | "diagram" | "shape" | "uml_sequence" => {
                style.stroke = "auto".into();
                style.fill = "transparent".into();
                style.corner_radius = 0.0;
            }
            "uml_class" => {
                style.stroke = "auto".into();
                style.fill = "auto".into();
                style.stroke_width = 1.2;
                style.corner_radius = 6.0;
            }
            "code" | "markdown" => {
                style.stroke = "auto".into();
                style.fill = "auto".into();
                style.corner_radius = 8.0;
            }
            _ => {}
        }
        let mut e = Self {
            id: format!("el_{}", Uuid::new_v4().simple()),
            kind: kind.into(),
            x: x - w / 2.0,
            y: y - h / 2.0,
            w,
            h,
            label,
            style,
            code: (kind == "code").then(|| CodeData {
                line_numbers: true,
                start_line: 1,
                ..CodeData::default()
            }),
            table: (kind == "table").then(|| TableData {
                rows: vec![vec![String::new(); 3]; 4],
                header: true,
                row_ids: Vec::new(),
            }),
            markdown: (kind == "markdown").then(MarkdownData::default),
            lane: (kind == "lane").then(LaneData::default),
            timeline: (kind == "timeline").then(|| TimelineData {
                text: crate::timeline::EXAMPLE.into(),
                until: None,
            }),
            chart: (kind == "chart").then(|| ChartData {
                text: crate::chart::EXAMPLE.into(),
                reveal: None,
            }),
            diagram: (kind == "diagram").then(|| DiagramData {
                lang: DiagramLang::Mermaid,
                text: crate::diagram::EXAMPLE.into(),
                placed: BTreeMap::new(),
                direction: None,
                reveal: None,
            }),
            uml_class: (kind == "uml_class").then(crate::uml::class::sample_data),
            uml_sequence: (kind == "uml_sequence").then(crate::uml::sequence::sample_data),
            ..Self::default()
        };
        if kind == "uml_class" {
            crate::uml::class::sync_height(&mut e);
            e.x = x - e.w / 2.0;
            e.y = y - e.h / 2.0;
        }
        if kind == "uml_sequence" {
            crate::uml::sequence::sync_size(&mut e);
            e.x = x - e.w / 2.0;
            e.y = y - e.h / 2.0;
        }
        e
    }
}

impl Document {
    pub fn validate(&self) -> Result<(), String> {
        self.validate_header()?;
        let mut ids = HashSet::new();
        for element in &self.elements {
            if !ids.insert(element.id.as_str()) {
                return Err("Missing, duplicate, or overlong element ID".into());
            }
            self.validate_element(element)?;
        }
        for element in &self.elements {
            self.validate_binding(element, &ids)?;
        }
        crate::components::validate_components(self)?;
        Ok(())
    }

    /// The document-level checks of [`Document::validate`]: version, element count and the
    /// viewport and grid. Split out so a caller that knows most elements are unchanged can
    /// re-check only those (see `canvas_api::draft`).
    pub(crate) fn validate_header(&self) -> Result<(), String> {
        if !(1..=EMBEDDED_VERSION).contains(&self.version) {
            return Err("Unsupported document version".into());
        }
        if self.elements.len() > MAX_ELEMENTS {
            return Err("Too many elements".into());
        }
        if !self.viewport.pan_x.is_finite()
            || !self.viewport.pan_y.is_finite()
            || !self.viewport.zoom.is_finite()
            || !(0.00001..=10.0).contains(&self.viewport.zoom)
            || !self.meta.grid_size.is_finite()
            || self.meta.grid_size <= 0.0
        {
            return Err("Invalid viewport or grid".into());
        }
        if self
            .meta
            .narration
            .as_ref()
            .is_some_and(|n| !valid_narration_settings(n))
        {
            return Err("Invalid narration settings".into());
        }
        // Document-level component masters, tokens and styles: checked with the
        // header so the incremental validation path (which calls this) covers them.
        crate::components::validate_components(self)?;
        Ok(())
    }

    /// Whether any connector's flow or element's effect names a scene id that is not a scene
    /// element in this drawing.
    pub fn has_dangling_flow_scenes(&self) -> bool {
        let scenes: HashSet<&str> = self
            .elements
            .iter()
            .filter(|e| e.kind == "scene")
            .map(|e| e.id.as_str())
            .collect();
        self.elements.iter().any(|e| {
            e.style
                .flow
                .as_ref()
                .is_some_and(|flow| flow.scenes.iter().any(|id| !scenes.contains(id.as_str())))
                || e.style
                    .effect
                    .as_ref()
                    .is_some_and(|effect| {
                        effect.scenes.iter().any(|id| !scenes.contains(id.as_str()))
                    })
        })
    }

    /// Drops flow and effect scene ids that name no scene element, returning a warning for each
    /// dropped id. Saves call this so a dangling id never makes the document invalid and never
    /// survives into the file.
    pub fn drop_dangling_flow_scenes(&mut self) -> Vec<String> {
        let scenes: HashSet<String> = self
            .elements
            .iter()
            .filter(|e| e.kind == "scene")
            .map(|e| e.id.clone())
            .collect();
        let mut warnings = Vec::new();
        for e in &mut self.elements {
            if let Some(flow) = &mut e.style.flow {
                let mut dropped = Vec::new();
                flow.scenes.retain(|id| {
                    if scenes.contains(id) {
                        true
                    } else {
                        dropped.push(id.clone());
                        false
                    }
                });
                for id in dropped {
                    warnings.push(format!(
                        "Connector {}: dropped flow scene {id:?}, which is not a scene in this drawing",
                        e.id
                    ));
                }
            }
            if let Some(effect) = &mut e.style.effect {
                let mut dropped = Vec::new();
                effect.scenes.retain(|id| {
                    if scenes.contains(id) {
                        true
                    } else {
                        dropped.push(id.clone());
                        false
                    }
                });
                for id in dropped {
                    warnings.push(format!(
                        "Element {}: dropped effect scene {id:?}, which is not a scene in this drawing",
                        e.id
                    ));
                }
            }
        }
        warnings
    }

    /// The per-element checks of [`Document::validate`] for one element, without the
    /// duplicate-id and binding checks that need the whole document.
    pub(crate) fn validate_element(&self, element: &Element) -> Result<(), String> {
        if element.id.is_empty() || element.id.len() > 128 {
            return Err("Missing, duplicate, or overlong element ID".into());
        }
        if !KINDS.contains(&element.kind.as_str()) {
            return Err(format!("Unsupported element kind: {}", element.kind));
        }
        if ![
            element.x,
            element.y,
            element.w,
            element.h,
            element.style.stroke_width,
            element.style.corner_radius,
            element.style.roughness,
            element.style.grid_step,
            element.style.line_spacing,
            element.style.clearance,
        ]
        .iter()
        .all(|n| n.is_finite() && n.abs() <= 1_000_000.0)
            || element.w < 0.0
            || element.h < 0.0
            || element.style.stroke_width < 0.0
            || element.style.stroke_width > 100.0
            || element.style.grid_step < 0.0
            || element.style.line_spacing <= 0.0
            || element.style.clearance < 0.0
            || element.style.pinned_segment.is_some_and(|segment| {
                segment
                    .iter()
                    .flatten()
                    .any(|n| !n.is_finite() || n.abs() > 1_000_000.0)
            })
            || element
                .style
                .arrow_size
                .is_some_and(|size| !(0.0..=1_000_000.0).contains(&size))
            || element.points.len() > MAX_POINTS
            || element
                .points
                .iter()
                .flatten()
                .any(|n| !n.is_finite() || n.abs() > 1_000_000.0)
            || element.label.as_ref().is_some_and(|s| s.len() > 50_000)
            || !valid_color(&element.style.stroke)
            || !valid_color(&element.style.fill)
            || element
                .style
                .text_color
                .as_deref()
                .is_some_and(|c| !valid_color(c))
            || !(0.0..=1.0).contains(&element.style.opacity)
            || element
                .style
                .font_size
                .is_some_and(|n| !(1.0..=2_000.0).contains(&n))
            || element.style.fill_angle.is_some_and(|n| !n.is_finite())
            || element
                .style
                .flow
                .as_ref()
                .is_some_and(|flow| !valid_flow(element, flow))
            || element
                .style
                .effect
                .as_ref()
                .is_some_and(|effect| !valid_effect(element, effect))
            || !element.rotation.is_finite()
            || !valid_stroke(element)
            || element
                .connector
                .as_ref()
                .is_some_and(|connector| !valid_connector(element, connector))
            || !valid_content(element)
            || !valid_scene_narration(element)
            || element
                .link
                .as_ref()
                .is_some_and(|link| crate::links::validate_link(link).is_err())
        {
            return Err(format!(
                "Invalid geometry, style or content for {}",
                element.id
            ));
        }
        Ok(())
    }

    /// The binding checks of [`Document::validate`] for one element, against the ids
    /// present in the document.
    pub(crate) fn validate_binding(
        &self,
        element: &Element,
        ids: &HashSet<&str>,
    ) -> Result<(), String> {
        if let Some(binding) = &element.bindings {
            for target in [&binding.start_id, &binding.end_id].into_iter().flatten() {
                if !ids.contains(target.as_str()) || target == &element.id {
                    return Err(format!("Invalid connector binding for {}", element.id));
                }
            }
        }
        Ok(())
    }

    /// The topmost visible element under a world point. Tests use it; the editor uses `hit_where`.
    #[cfg(test)]
    pub fn hit(&self, x: f32, y: f32) -> Option<String> {
        geometry::hit(self, x, y)
    }

    pub fn bindable_near(&self, x: f32, y: f32, radius: f32) -> Option<String> {
        geometry::bindable_near(self, x, y, radius)
    }
}

/// A connector's extras belong only on a line or arrow, and its end labels are short.
fn valid_connector(e: &Element, connector: &ConnectorExtras) -> bool {
    matches!(e.kind.as_str(), "line" | "arrow")
        && [
            connector.start_label.as_deref(),
            connector.end_label.as_deref(),
        ]
        .into_iter()
        .flatten()
        .all(|label| label.chars().count() <= 200)
}

fn valid_stroke(e: &Element) -> bool {
    (e.pressure.is_empty() || e.pressure.len() == e.points.len())
        && (e.time_ms.is_empty() || e.time_ms.len() == e.points.len())
        && e.pressure.iter().all(|p| (0.0..=1.0).contains(p))
        && (e.tilt.is_empty() || e.tilt.len() == e.points.len())
        && e.tilt.iter().flatten().all(|t| (-1.0..=1.0).contains(t))
        && e.time_ms.windows(2).all(|t| t[0] <= t[1])
        && e.d.as_ref().is_none_or(|d| d.len() <= 200_000)
        && [&e.group, &e.parent]
            .into_iter()
            .flatten()
            .all(|id| !id.is_empty() && id.len() <= 128)
}

/// Whether an asset name is a content hash, and so cannot name a path outside the asset folder.
pub fn valid_asset(name: &str) -> bool {
    name.strip_prefix("sha256-")
        .and_then(|rest| rest.split_once('.'))
        .is_some_and(|(hash, extension)| {
            hash.len() == 64
                && hash
                    .bytes()
                    .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
                && matches!(extension, "png" | "jpg" | "webp" | "svg")
        })
}

fn valid_fraction(r: &[f32; 4]) -> bool {
    r.iter().all(|n| (0.0..=1.0).contains(n)) && r[0] + r[2] <= 1.001 && r[1] + r[3] <= 1.001
}

/// Colour swaps are only for SVG pictures, and each colour must be a real colour (`#` form, or
/// `transparent` as the target). `auto` means nothing in a file, so it is refused.
fn valid_swaps(image: &ImageData) -> bool {
    if image.colors.is_empty() {
        return true;
    }
    image.asset.ends_with(".svg")
        && image.colors.len() <= 64
        && image.colors.iter().all(|c| {
            c.from.starts_with('#')
                && valid_color(&c.from)
                && (valid_color(&c.to) || c.to == "transparent")
                && c.to != "auto"
                && c.name.as_ref().is_none_or(|n| n.len() <= 200)
        })
}

fn valid_scene_narration(e: &Element) -> bool {
    e.kind != "scene"
        || e.scene.as_ref().is_none_or(|s| {
            s.narration
                .as_ref()
                .is_none_or(|n| n.chars().count() <= MAX_SCENE_NARRATION)
        })
}

fn valid_content(e: &Element) -> bool {
    let content = match e.kind.as_str() {
        "image" => e.image.is_some(),
        "code" => e.code.is_some(),
        "table" => e.table.is_some(),
        "markdown" => e.markdown.is_some(),
        "lane" => e.lane.is_some(),
        "timeline" => e.timeline.is_some(),
        "chart" => e.chart.is_some(),
        "diagram" => e.diagram.is_some(),
        "shape" => e.shape.is_some(),
        "uml_class" => e.uml_class.is_some(),
        "uml_sequence" => e.uml_sequence.is_some(),
        _ => true,
    };
    content
        && e.image.as_ref().is_none_or(|i| {
            valid_asset(&i.asset)
                && i.natural.iter().all(|n| (1.0..=100_000.0).contains(n))
                && i.crop.as_ref().is_none_or(valid_fraction)
                && i.redact.len() <= 1_000
                && i.redact.iter().all(valid_fraction)
                && i.obscure.len() <= 200
                && i.redact.len() + i.obscure.len() <= 1_000
                && i.obscure.iter().all(|o| {
                    valid_fraction(&o.rect)
                        && o.strength.is_finite()
                        && (MIN_OBSCURE..=MAX_OBSCURE).contains(&o.strength)
                })
                && i.spotlight.as_ref().is_none_or(valid_fraction)
                && i.trace
                    .as_ref()
                    .is_none_or(|t| (0.0..=1.0).contains(&t.opacity))
                && i.alt.as_ref().is_none_or(|s| s.len() <= 10_000)
                && valid_swaps(i)
        })
        && e.code.as_ref().is_none_or(|c| {
            c.text.len() <= 500_000
                && c.highlight.len() <= 10_000
                && matches!(c.theme.as_deref(), None | Some("dark" | "light"))
                && [&c.lang, &c.title, &c.link]
                    .into_iter()
                    .flatten()
                    .all(|s| s.len() <= 4_096)
        })
        && e.markdown
            .as_ref()
            .is_none_or(|m| m.text.chars().count() <= MAX_MARKDOWN)
        && e.table.as_ref().is_none_or(|t| {
            t.rows.len() <= 2_000
                && t.rows.iter().all(|r| r.len() <= 200)
                && t.rows.iter().flatten().map(String::len).sum::<usize>() <= 500_000
                && (t.row_ids.is_empty()
                    || (t.row_ids.len() == t.rows.len()
                        && t.row_ids.iter().all(|id| !id.is_empty() && id.len() <= 128)
                        && t.row_ids.iter().collect::<HashSet<_>>().len() == t.row_ids.len()))
        })
        && e.source
            .as_ref()
            .is_none_or(|s| s.format.len() <= 64 && s.text.len() <= 500_000)
        && e.timeline
            .as_ref()
            .is_none_or(|t| t.text.chars().count() <= crate::timeline::MAX_CHARS)
        && e.chart
            .as_ref()
            .is_none_or(|c| c.text.chars().count() <= crate::chart::MAX_CHARS)
        && e.diagram.as_ref().is_none_or(|d| {
            d.text.chars().count() <= crate::diagram::MAX_CHARS
                && d.placed.len() <= 2_000
                && d.placed
                    .iter()
                    .all(|(id, at)| !id.is_empty() && id.len() <= 256 && valid_placed(at))
        })
        && e.shape.as_ref().is_none_or(valid_shape)
        && e.uml_class.as_ref().is_none_or(valid_uml_class)
        && e.uml_sequence
            .as_ref()
            .is_none_or(|s| s.text.chars().count() <= crate::uml::sequence::MAX_CHARS)
        && e.stencil.as_ref().is_none_or(valid_stencil)
        && valid_ports(e)
}

const MAX_PORTS: usize = 64;

/// The shape limits of docs/next/shape-packs.md §2: at most 64 parts and 200,000 path
/// characters, at most one outline part (the first), valid fractions and widths.
fn valid_uml_class(data: &UmlClassData) -> bool {
    const MAX_MEMBER_CHARS: usize = 500;
    data.name.chars().count() <= MAX_MEMBER_CHARS
        && data.stereotypes.len() <= 50
        && data
            .stereotypes
            .iter()
            .all(|s| s.chars().count() <= MAX_MEMBER_CHARS)
        && data.member_count() <= 500
        && data.members().all(|m| {
            !m.id.is_empty() && m.id.len() <= 128 && m.text.chars().count() <= MAX_MEMBER_CHARS
        })
        && data
            .members()
            .map(|m| m.id.as_str())
            .collect::<HashSet<_>>()
            .len()
            == data.member_count()
}

fn valid_shape(shape: &ShapeData) -> bool {
    if shape.parts.len() > crate::shape::MAX_PARTS {
        return false;
    }
    let mut outlines = 0usize;
    let mut chars = 0usize;
    for (i, part) in shape.parts.iter().enumerate() {
        if part.d.is_empty() {
            return false;
        }
        chars = chars.saturating_add(part.d.chars().count());
        if chars > crate::shape::MAX_PATH_CHARS {
            return false;
        }
        if part.paint == crate::packs::format::Paint::Outline {
            outlines += 1;
            if i != 0 {
                return false;
            }
        }
        if part
            .width
            .is_some_and(|w| !(w.is_finite() && w > 0.0 && w <= 100.0))
        {
            return false;
        }
    }
    if outlines > 1 {
        return false;
    }
    if shape.label_box.is_some() && shape.label_at != crate::packs::format::LabelAt::Inside {
        return false;
    }
    if let Some([x, y, w, h]) = shape.label_box {
        let ok = [x, y, w, h]
            .iter()
            .all(|n| n.is_finite() && (0.0..=1.0).contains(n))
            && w > 0.0
            && h > 0.0
            && x + w <= 1.0005
            && y + h <= 1.0005;
        if !ok {
            return false;
        }
    }
    true
}

fn valid_stencil(stencil: &StencilRef) -> bool {
    !stencil.pack.is_empty()
        && stencil.pack.len() <= 40
        && !stencil.id.is_empty()
        && stencil.id.len() <= 64
        && !stencil.version.is_empty()
        && stencil.version.len() <= 40
}

pub(crate) fn supports_ports(kind: &str) -> bool {
    matches!(
        kind,
        "shape" | "image" | "rect" | "ellipse" | "diamond" | "triangle" | "database" | "sticky"
        | "frame"
    ) || kind.starts_with("uml_")
}

fn valid_ports(e: &Element) -> bool {
    if e.ports.is_empty() {
        return true;
    }
    if !supports_ports(&e.kind) || e.ports.len() > MAX_PORTS {
        return false;
    }
    let mut names: HashSet<String> = HashSet::new();
    e.ports.iter().all(|port| {
        let name = port.name.trim();
        !name.is_empty()
            && port.name.chars().count() <= 80
            && names.insert(port.name.to_lowercase())
            && port
                .at
                .iter()
                .all(|n| n.is_finite() && (0.0..=1.0).contains(n))
    })
}

fn valid_placed(at: &[f32; 2]) -> bool {
    at.iter().all(|v| v.is_finite() && (-1.0..=2.0).contains(v))
}

fn valid_flow(element: &Element, flow: &Flow) -> bool {
    matches!(element.kind.as_str(), "line" | "arrow")
        && flow.speed.is_finite()
        && (5.0..=1000.0).contains(&flow.speed)
        && flow.spacing.is_finite()
        && (8.0..=2000.0).contains(&flow.spacing)
        && flow.size.is_finite()
        && (1.0..=6.0).contains(&flow.size)
        && flow.width_pulse.is_finite()
        && (0.0..=1.0).contains(&flow.width_pulse)
        && flow.delay.is_finite()
        && (0.0..=60.0).contains(&flow.delay)
        && flow.color.as_deref().is_none_or(valid_effect_color)
        && flow.end_color.as_deref().is_none_or(valid_effect_color)
        && flow.scenes.len() <= 64
        && flow
            .scenes
            .iter()
            .all(|id| !id.is_empty() && id.len() <= 128)
}

fn valid_effect(element: &Element, effect: &Effect) -> bool {
    element.kind != "scene"
        && effect.speed.is_finite()
        && (0.1..=5.0).contains(&effect.speed)
        && effect.intensity.is_finite()
        && (0.1..=2.0).contains(&effect.intensity)
        && effect.delay.is_finite()
        && (0.0..=60.0).contains(&effect.delay)
        && effect.color.as_deref().is_none_or(valid_effect_color)
        && effect.end_color.as_deref().is_none_or(valid_effect_color)
        && effect.scenes.len() <= 64
        && effect
            .scenes
            .iter()
            .all(|id| !id.is_empty() && id.len() <= 128)
}

fn valid_effect_color(s: &str) -> bool {
    valid_color(s)
        || s.strip_prefix('$')
            .is_some_and(|name| !name.is_empty() && name.len() <= 64)
}

pub fn valid_color(s: &str) -> bool {
    s == "transparent"
        || s == "auto"
        || (s.starts_with('#')
            && matches!(s.len(), 4 | 7 | 9)
            && s[1..].bytes().all(|c| c.is_ascii_hexdigit()))
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Patch {
    pub base_revision: u64,
    pub operation_id: String,
    pub summary: String,
    #[serde(default)]
    pub delete_ids: Vec<String>,
    #[serde(default)]
    pub upsert_elements: Vec<Element>,
    /// The component masters after this patch, or None to leave the drawing's
    /// masters as they are. Legacy element-only patches carry None everywhere
    /// here and apply exactly as they always did; a library-only change carries
    /// Some (possibly an empty list) and no elements, so it is never a no-op.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub components: Option<Vec<crate::components::ComponentMaster>>,
    /// The design tokens after this patch, or None to leave them unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tokens: Option<Vec<crate::components::DesignToken>>,
    /// The named styles after this patch, or None to leave them unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub named_styles: Option<Vec<crate::components::NamedStyle>>,
    /// The drawing's lineage after this patch (its pending merge and its merges), or None to leave it as it is.
    /// The empty lineage is a drawing without any: it is saved as none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lineage: Option<crate::merge::lineage::Lineage>,
}

impl Patch {
    /// Whether this patch changes any part of the component library (masters,
    /// tokens or named styles) relative to `base`.
    pub fn library_differs_from(&self, base: &Document) -> bool {
        self.components
            .as_ref()
            .is_some_and(|c| *c != base.components)
            || self.tokens.as_ref().is_some_and(|t| *t != base.tokens)
            || self
                .named_styles
                .as_ref()
                .is_some_and(|s| *s != base.named_styles)
    }

    /// Whether the patch's elements were derived from `base`'s component
    /// library: an instance or styled element (a component link, a style
    /// reference, a binding to a named port), or the deletion of one. Such a
    /// result rests on the masters, tokens and styles it was drawn against.
    pub fn depends_on_library(&self, base: &Document) -> bool {
        if self.upsert_elements.iter().any(element_uses_library) {
            return true;
        }
        let deleted: HashSet<&str> = self.delete_ids.iter().map(String::as_str).collect();
        base.elements
            .iter()
            .filter(|e| deleted.contains(e.id.as_str()))
            .any(element_uses_library)
    }

    /// Whether rebasing this patch onto `current` would ride over a library
    /// change made since `base`: the patch changes or rests on the library, so
    /// all three sections must still be as `base` had them. An unrelated
    /// element-only patch never conflicts here.
    pub fn library_conflict(&self, current: &Document, base: &Document) -> bool {
        if !self.library_differs_from(base) && !self.depends_on_library(base) {
            return false;
        }
        current.components != base.components
            || current.tokens != base.tokens
            || current.named_styles != base.named_styles
    }

    /// Why a patch that changes the component library must not commit without
    /// an actual whole-drawing claim, or None when it may. `whole_claim` is
    /// the caller's word for that claim (an `Area::Whole` the window itself
    /// holds), never a scope the patch or the run merely asserts.
    pub fn library_claim_refusal(&self, base: &Document, whole_claim: bool) -> Option<String> {
        (self.library_differs_from(base) && !whole_claim).then(|| {
            "Changing component masters, tokens or named styles needs a claim on the whole \
             drawing; this request's claim is part of it, so nothing was changed"
                .to_owned()
        })
    }
}

/// Whether an element rests on the component library: it is part of an
/// instance, carries a named style, or is bound to a named connection point.
fn element_uses_library(element: &Element) -> bool {
    element.component.is_some()
        || element.style_ref.is_some()
        || element
            .bindings
            .as_ref()
            .is_some_and(|b| b.start_port.is_some() || b.end_port.is_some())
}

pub struct Store {
    pub document: Document,
    pub revision: u64,
    /// Unique per Store instance, handed out by Store::new: two editors (or one editor
    /// that opened a different drawing, resetting revision to 0) never share an identity, so a
    /// render-cache key built from it cannot collide across a same-revision document swap.
    identity: u64,
    undo: Vec<Document>,
    redo: Vec<Document>,
}

/// Handed out once per Store::new. A process-wide counter (not per-editor) is what makes the
/// identity unique across editors sharing one thread's caches.
static NEXT_STORE_IDENTITY: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

impl Store {
    pub(crate) fn identity(&self) -> u64 {
        self.identity
    }

    pub fn new(document: Document) -> Result<Self, String> {
        document.validate()?;
        Ok(Self {
            document,
            revision: 0,
            identity: NEXT_STORE_IDENTITY.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            undo: Vec::new(),
            redo: Vec::new(),
        })
    }

    /// A key identifying the document as committed right now: (identity, revision), mixed
    /// into one word with the high bit clear (so it never collides with the high-bit snapshot
    /// keys DocCache::cached_for_key also accepts). Every commit, undo and redo bumps revision;
    /// replacing the whole store (open, new, a shared room's document) mints a new identity even
    /// at the same revision. Callers must still pass None -- the structural fingerprint decides
    /// -- whenever the document may have been mutated in place since the last commit, because no
    /// key can see an in-place edit.
    pub fn cache_key(&self) -> u64 {
        let key = self
            .identity
            .wrapping_mul(0x9e37_79b9_7f4a_7c15)
            .rotate_left(23)
            ^ self.revision.wrapping_mul(0xc2b2_ae3d_27d4_eb4f)
            ^ 0x7374_6f72_656b_6579;
        let key = key & !(1u64 << 63);
        if key == 0 { 1 } else { key }
    }

    /// Every document undo and redo can reach.
    pub fn history(&self) -> impl Iterator<Item = &Document> {
        self.undo.iter().chain(&self.redo)
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn commit(&mut self, mut next: Document) -> Result<bool, String> {
        // Validate the supplied version and data before any migration can normalize them.
        next.validate()?;
        upgrade_on_edit(&self.document, &mut next);
        next.validate()?;
        if self.document == next {
            return Ok(false);
        }
        self.undo.push(std::mem::replace(&mut self.document, next));
        if self.undo.len() > 100 {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.revision = self.revision.saturating_add(1);
        Ok(true)
    }

    /// The document that undo would return to, without changing anything.
    pub fn undo_target(&self) -> Option<&Document> {
        self.undo.last()
    }

    /// The document a redo would bring back, if any.
    pub fn redo_target(&self) -> Option<&Document> {
        self.redo.last()
    }

    pub fn undo(&mut self) -> bool {
        let Some(mut previous) = self.undo.pop() else {
            return false;
        };
        // Viewport changes are not undoable drawing edits. Keep the current view
        // when navigating document history instead of restoring an old zoom/pan.
        previous.viewport = self.document.viewport.clone();
        self.redo
            .push(std::mem::replace(&mut self.document, previous));
        self.revision = self.revision.saturating_add(1);
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(mut next) = self.redo.pop() else {
            return false;
        };
        next.viewport = self.document.viewport.clone();
        self.undo.push(std::mem::replace(&mut self.document, next));
        self.revision = self.revision.saturating_add(1);
        true
    }

    /// Test-only: the app commits with `patch_rebased`.
    #[cfg(test)]
    pub fn patch(
        &mut self,
        patch: &Patch,
        selected: &[String],
        generation: bool,
    ) -> Result<bool, String> {
        if patch.base_revision != self.revision {
            return Err("Canvas changed while AI was working".into());
        }
        let next = apply_patch(&self.document, patch, selected, generation)?;
        self.commit(next)
    }

    /// Applies a patch drawn against `base`, the frozen document its run started from, to the
    /// current document as one undo step. Only the elements the patch touches must still be as
    /// `base` had them: an unrelated edit made meanwhile is kept, and the revision is not checked.
    /// Returns whether anything changed.
    pub fn patch_rebased(&mut self, patch: &Patch, base: &Document) -> Result<bool, String> {
        // A patch that changes or rests on the component library was drawn
        // against `base`'s masters, tokens and styles: if any of those moved
        // since, landing it would silently overwrite the newer library.
        if patch.library_conflict(&self.document, base) {
            return Err(
                "Component masters, tokens or named styles changed while AI was working".into(),
            );
        }
        let current: HashMap<&str, &Element> = self
            .document
            .elements
            .iter()
            .map(|e| (e.id.as_str(), e))
            .collect();
        let original: HashMap<&str, &Element> =
            base.elements.iter().map(|e| (e.id.as_str(), e)).collect();
        let edits = patch
            .delete_ids
            .iter()
            .map(String::as_str)
            .chain(patch.upsert_elements.iter().map(|e| e.id.as_str()));
        for id in edits {
            let before = original.get(id);
            if before != current.get(id) {
                return Err(match before {
                    Some(_) => format!("{id} was changed while AI was working"),
                    None => format!("{id} collides with an element added while AI was working"),
                });
            }
        }
        let next = apply_patch(&self.document, patch, &[], false)?;
        self.commit(next)
    }
}

/// Upgrade on a real edit without making old, formerly unfilled pen strokes suddenly fill in.
pub fn upgrade_on_edit(previous: &Document, next: &mut Document) {
    if *previous == *next {
        return;
    }
    if previous.version == 1 && next.version == 1 {
        let old: HashMap<&str, &Element> = previous
            .elements
            .iter()
            .map(|e| (e.id.as_str(), e))
            .collect();
        for element in &mut next.elements {
            if element.kind == "freehand"
                && old.get(element.id.as_str()).is_some_and(|before| {
                    before.kind == "freehand" && before.style.fill == element.style.fill
                })
            {
                element.style.fill = "transparent".into();
            }
        }
    }
    next.version = VERSION;
}

/// The lavender that version 2 headless plans stored on every element they did not colour. It is
/// the editor's surface colour (`Style::default`), not a choice anyone made.
const RETIRED_DEFAULT_FILL: &str = "#eeebff";

/// Drops the retired plan default from a document as it loads, so an old drawing renders as its
/// plan meant: unfilled. Anything made or styled since then carries a trace of that: the editor gives
/// every element it makes an `el_` ID, and the tools, the editor's own styling and imports record an
/// author. Old plans recorded neither, so an element with the default and neither came from a plan.
/// The next save keeps the change.
/// A document as it loads from a file's bytes, on disk or in the browser viewer:
/// a version 3 (embedded-images) file is the same drawing as a version 2 one, and
/// retired default fills are dropped. This is the one parse both loaders share;
/// `persistence::read_document` is this function.
pub fn parse_document(bytes: &[u8]) -> Result<Document, serde_json::Error> {
    let mut document: Document = serde_json::from_slice(bytes)?;
    if document.version == EMBEDDED_VERSION {
        document.version = VERSION;
    }
    retire_default_fills(&mut document);
    Ok(document)
}

pub fn retire_default_fills(document: &mut Document) {
    for element in &mut document.elements {
        retire_default_fill(element);
    }
}

/// The load-time rule for one element (see retire_default_fills). Lineage hashes apply it too, so an element
/// hashes the same in memory as after a save and read back (docs/next/collab-finish.md, Track B: hashes).
pub fn retire_default_fill(element: &mut Element) {
    if element.author.is_none()
        && !is_editor_id(&element.id)
        && element
            .style
            .fill
            .eq_ignore_ascii_case(RETIRED_DEFAULT_FILL)
    {
        element.style.fill = "transparent".into();
    }
}

/// The IDs the editor gives the elements it makes: `el_` and a simple UUID.
fn is_editor_id(id: &str) -> bool {
    id.strip_prefix("el_").is_some_and(|hex| {
        hex.len() == 32
            && hex
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}

/// Validate a patch atomically. The untrusted model never edits the live document directly.
pub fn apply_patch(
    document: &Document,
    patch: &Patch,
    selected: &[String],
    generation: bool,
) -> Result<Document, String> {
    if patch.operation_id.is_empty()
        || patch.operation_id.len() > 128
        || patch.summary.len() > 2_000
    {
        return Err("Invalid patch metadata".into());
    }
    let old: HashMap<&str, &Element> = document
        .elements
        .iter()
        .map(|e| (e.id.as_str(), e))
        .collect();
    let allowed: HashSet<&str> = selected.iter().map(String::as_str).collect();
    let mut touched = HashSet::new();
    for id in &patch.delete_ids {
        if !old.contains_key(id.as_str()) || !touched.insert(id.as_str()) {
            return Err("Invalid delete IDs".into());
        }
        if generation || (!selected.is_empty() && !allowed.contains(id.as_str())) {
            return Err("Patch is outside its scope".into());
        }
    }
    for e in &patch.upsert_elements {
        if !touched.insert(e.id.as_str()) {
            return Err("Duplicate patch ID".into());
        }
        if (generation && old.contains_key(e.id.as_str()))
            || (!generation
                && !selected.is_empty()
                && (!old.contains_key(e.id.as_str()) || !allowed.contains(e.id.as_str())))
        {
            return Err("Patch is outside its scope".into());
        }
    }
    let deletes: HashSet<&str> = patch.delete_ids.iter().map(String::as_str).collect();
    // A patch that deletes a table its chart cannot do without is refused, as an edit of a table is.
    crate::chart_source::check_unlinks(document, &deletes)?;
    // The charts that read each edited id before the patch, so a chart that already reads must still read.
    let reading: Vec<(&str, Vec<String>)> = patch
        .upsert_elements
        .iter()
        .map(|e| {
            let before = crate::chart_source::reading_links(document, &e.id);
            (e.id.as_str(), before)
        })
        .collect();
    let replacements: HashMap<&str, &Element> = patch
        .upsert_elements
        .iter()
        .map(|e| (e.id.as_str(), e))
        .collect();
    let mut next = document.clone();
    next.elements.retain(|e| !deletes.contains(e.id.as_str()));
    for e in &mut next.elements {
        if let Some(replacement) = replacements.get(e.id.as_str()) {
            *e = (*replacement).clone();
        }
        detach_deleted(document, e, &deletes)?;
    }
    for e in &patch.upsert_elements {
        if !old.contains_key(e.id.as_str()) {
            next.elements.push(e.clone());
        }
    }
    for (id, before) in &reading {
        crate::chart_source::check_links(&next, id, before)?;
    }
    // The library sections a patch carries replace the drawing's whole; the
    // ones it leaves as None (every legacy element-only patch) stay as they
    // are. The validation below judges the result as one document, so a
    // library change and the elements riding on it commit together or not
    // at all.
    if let Some(components) = &patch.components {
        next.components = components.clone();
    }
    if let Some(tokens) = &patch.tokens {
        next.tokens = tokens.clone();
    }
    if let Some(named_styles) = &patch.named_styles {
        next.named_styles = named_styles.clone();
    }
    if let Some(lineage) = &patch.lineage {
        let empty = crate::merge::lineage::Lineage::default();
        next.meta.lineage = (*lineage != empty).then(|| lineage.clone());
    }
    next.validate()?;
    Ok(next)
}

/// Keep an arrow's visible endpoint in place when its bound shape is deleted. A chart linked to a
/// table that is going keeps the table's rows as its own data; an error means it could not, and the
/// delete must be refused.
pub fn detach_deleted(
    document: &Document,
    e: &mut Element,
    deleted: &HashSet<&str>,
) -> Result<(), String> {
    if e.parent.as_deref().is_some_and(|id| deleted.contains(id)) {
        e.parent = None;
    }
    if let Some(flow) = &mut e.style.flow {
        flow.scenes.retain(|id| !deleted.contains(id.as_str()));
    }
    if let Some(effect) = &mut e.style.effect {
        effect.scenes.retain(|id| !deleted.contains(id.as_str()));
    }
    crate::chart_source::unlink_deleted(document, e, deleted)?;
    let Some(bindings) = &e.bindings else {
        return Ok(());
    };
    let start = bindings
        .start_id
        .as_ref()
        .is_some_and(|id| deleted.contains(id.as_str()));
    let end = bindings
        .end_id
        .as_ref()
        .is_some_and(|id| deleted.contains(id.as_str()));
    if !start && !end {
        return Ok(());
    }
    let points = if e.style.route == Route::Elbow {
        geometry::connector_vertices(document, e)
    } else {
        arrow_points(document, e)
    };
    if e.style.route == Route::Curved {
        // The resolved path is already curved. Keep it as a polyline instead of smoothing it
        // a second time after detachment.
        e.style.route = Route::Straight;
    }
    let min_x = points.iter().map(|p| p[0]).fold(f32::INFINITY, f32::min);
    let min_y = points.iter().map(|p| p[1]).fold(f32::INFINITY, f32::min);
    let max_x = points
        .iter()
        .map(|p| p[0])
        .fold(f32::NEG_INFINITY, f32::max);
    let max_y = points
        .iter()
        .map(|p| p[1])
        .fold(f32::NEG_INFINITY, f32::max);
    e.x = min_x;
    e.y = min_y;
    e.w = max_x - min_x;
    e.h = max_y - min_y;
    // The resolved points already include the rotation.
    e.rotation = 0.0;
    e.points = points
        .into_iter()
        .map(|p| [p[0] - min_x, p[1] - min_y])
        .collect();
    if let Some(bindings) = &mut e.bindings {
        if start {
            bindings.start_id = None;
        }
        if end {
            bindings.end_id = None;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn patch_is_atomic_and_undoes_in_one_step() {
        let mut store = Store::new(Document::default()).unwrap();
        let a = Element::new("rect", 100.0, 100.0);
        let b = Element::new("ellipse", 300.0, 100.0);
        let patch = Patch {
            base_revision: 0,
            operation_id: "one".into(),
            summary: "Make nodes".into(),
            delete_ids: vec![],
            upsert_elements: vec![a, b],
            components: None,
            tokens: None,
            named_styles: None,
            lineage: None,
        };
        assert!(store.patch(&patch, &[], true).unwrap());
        assert_eq!(store.document.elements.len(), 2);
        assert!(store.undo());
        assert!(store.document.elements.is_empty());
        assert!(store.redo());
        assert_eq!(store.document.elements.len(), 2);
    }

    #[test]
    fn cache_key_tracks_revision_and_store_identity() {
        let mut store = Store::new(Document::default()).unwrap();
        let k0 = store.cache_key();
        assert_ne!(
            k0 & (1u64 << 63),
            1u64 << 63,
            "store keys keep the high bit clear"
        );
        assert_ne!(k0, 0);

        // A commit moves the key; undo moves it again (even though undo restores the first
        // document, its revision never returns to 0, so no stale hit is possible).
        let mut next = Document::default();
        next.elements.push(Element::new("rect", 10.0, 10.0));
        assert!(store.commit(next).unwrap());
        let k1 = store.cache_key();
        assert_ne!(k1, k0);
        assert!(store.undo());
        let k2 = store.cache_key();
        assert_ne!(k2, k1);
        assert_ne!(k2, k0, "undo must not resurrect the pre-commit key");
        assert!(store.redo());
        assert_ne!(store.cache_key(), k2);

        // A second store -- another editor, or the same editor after opening a different
        // drawing (revision back at 0) -- never shares the first store's key.
        let other = Store::new(Document::default()).unwrap();
        assert_ne!(other.cache_key(), k0);
        assert_ne!(other.cache_key(), 0);
    }

    fn token(name: &str, value: &str) -> crate::components::DesignToken {
        crate::components::DesignToken {
            name: name.into(),
            kind: crate::components::TokenKind::Color,
            value: value.into(),
        }
    }

    fn named_style(id: &str, name: &str) -> crate::components::NamedStyle {
        crate::components::NamedStyle {
            id: id.into(),
            name: name.into(),
            stroke: None,
            fill: Some("#fff3bf".into()),
            text_color: None,
            stroke_width: None,
            corner_radius: None,
            opacity: None,
            font_size: None,
            dash: None,
            fill_style: None,
            font: None,
            align: None,
        }
    }

    /// A patch carrying only library sections (no elements), as a
    /// library-only components call produces.
    fn library_patch(tokens: Option<Vec<crate::components::DesignToken>>) -> Patch {
        Patch {
            base_revision: 0,
            operation_id: "library".into(),
            summary: "Library".into(),
            delete_ids: vec![],
            upsert_elements: vec![],
            components: None,
            tokens,
            named_styles: None,
            lineage: None,
        }
    }

    #[test]
    fn a_legacy_element_only_patch_json_carries_no_library_and_keeps_it() {
        // A patch written before the library fields existed has none of them:
        // it still reads, and applying it leaves the library untouched.
        let mut doc = Document::default();
        doc.tokens.push(token("Brand", "#111111"));
        let legacy = r##"{"base_revision":0,"operation_id":"old","summary":"Add","delete_ids":[],"upsert_elements":[{"id":"a","kind":"rect","x":0.0,"y":0.0,"w":10.0,"h":10.0}]}"##;
        let patch: Patch = serde_json::from_str(legacy).unwrap();
        assert!(
            patch.components.is_none() && patch.tokens.is_none() && patch.named_styles.is_none()
        );
        let next = apply_patch(&doc, &patch, &[], false).unwrap();
        assert_eq!(next.elements.len(), 1);
        assert_eq!(next.tokens, doc.tokens);
    }

    #[test]
    fn a_library_only_patch_applies_and_undoes_in_one_step() {
        let mut doc = Document::default();
        doc.tokens.push(token("Brand", "#111111"));
        let mut store = Store::new(doc).unwrap();
        // Clearing the tokens is a change (Some of an empty list), not a no-op.
        let patch = library_patch(Some(vec![]));
        let saved = serde_json::to_value(&patch).unwrap();
        assert_eq!(
            saved["tokens"],
            serde_json::json!([]),
            "an emptied section serializes"
        );
        assert!(
            saved.get("components").is_none(),
            "untouched sections stay out"
        );
        assert!(store.patch(&patch, &[], false).unwrap());
        assert!(store.document.tokens.is_empty());
        assert!(store.undo());
        assert_eq!(store.document.tokens.len(), 1);
        assert!(store.redo());
        assert!(store.document.tokens.is_empty());
    }

    #[test]
    fn a_library_patch_is_refused_on_a_moved_library_but_rebases_over_unrelated_edits() {
        let mut base = Document::default();
        let mut a = Element::new("rect", 100.0, 100.0);
        a.id = "a".into();
        base.elements.push(a);
        base.tokens.push(token("Brand", "#111111"));
        let patch = library_patch(Some(vec![token("Brand", "#222222")]));

        // The person changed a token meanwhile: the AI result was drawn
        // against the old token, so it must not overwrite theirs.
        let mut store = Store::new(base.clone()).unwrap();
        let mut moved = store.document.clone();
        moved.tokens[0].value = "#333333".into();
        store.commit(moved).unwrap();
        let before = store.document.clone();
        let error = store.patch_rebased(&patch, &base).unwrap_err();
        assert!(
            error
                .contains("Component masters, tokens or named styles changed while AI was working"),
            "{error}"
        );
        assert_eq!(store.document, before, "nothing was overwritten");

        // An unrelated element edit meanwhile does not block the library patch.
        let mut store = Store::new(base.clone()).unwrap();
        let mut moved = store.document.clone();
        moved.elements[0].x += 50.0;
        store.commit(moved).unwrap();
        assert!(store.patch_rebased(&patch, &base).unwrap());
        assert_eq!(store.document.tokens[0].value, "#222222");
        assert_eq!(store.document.elements[0].x, base.elements[0].x + 50.0);
        assert!(store.undo());
        assert_eq!(store.document.tokens[0].value, "#111111", "one undo step");
        assert_eq!(store.document.elements[0].x, base.elements[0].x + 50.0);
    }

    #[test]
    fn an_element_only_patch_resting_on_the_library_is_refused_on_a_moved_library() {
        // Inserting a styled element changes no library section, but the
        // element was resolved against base's style: a token change meanwhile
        // (which the style may reference) makes it stale.
        let mut base = Document::default();
        let mut a = Element::new("rect", 100.0, 100.0);
        a.id = "a".into();
        base.elements.push(a);
        base.tokens.push(token("Brand", "#111111"));
        base.named_styles.push(named_style("sty_1", "Highlight"));
        let mut styled = Element::new("rect", 300.0, 100.0);
        styled.id = "new".into();
        styled.style_ref = Some("sty_1".into());
        let patch = Patch {
            base_revision: 0,
            operation_id: "styled".into(),
            summary: "Styled".into(),
            delete_ids: vec![],
            upsert_elements: vec![styled],
            components: None,
            tokens: None,
            named_styles: None,
            lineage: None,
        };
        assert!(patch.depends_on_library(&base));
        assert!(!patch.library_differs_from(&base));

        let mut store = Store::new(base.clone()).unwrap();
        let mut moved = store.document.clone();
        moved.tokens[0].value = "#333333".into();
        store.commit(moved).unwrap();
        let error = store.patch_rebased(&patch, &base).unwrap_err();
        assert!(error.contains("changed while AI was working"), "{error}");
        assert_eq!(store.document.elements.len(), 1);

        // The same patch over an unrelated move lands.
        let mut store = Store::new(base.clone()).unwrap();
        let mut moved = store.document.clone();
        moved.elements[0].x += 50.0;
        store.commit(moved).unwrap();
        assert!(store.patch_rebased(&patch, &base).unwrap());
        assert_eq!(store.document.elements.len(), 2);
    }

    #[test]
    fn version_one_documents_load_and_default_fields_stay_out_of_the_file() {
        let text = r##"{"version":1,"meta":{"title":"Old"},"elements":[{"id":"a","kind":"rect","x":0.0,"y":0.0,"w":10.0,"h":10.0,"style":{"stroke":"#111111","fill":"#222222","stroke_width":2.0,"corner_radius":12.0,"roughness":0.0}}]}"##;
        let document: Document = serde_json::from_str(text).unwrap();
        document.validate().unwrap();
        assert_eq!(document.elements[0].style.fill_style, FillStyle::Solid);
        let saved = serde_json::to_value(&document.elements[0]).unwrap();
        let original: serde_json::Value = serde_json::from_str(text).unwrap();
        assert_eq!(saved, original["elements"][0]);
    }

    #[test]
    fn version_two_content_is_validated() {
        let mut e = Element::new("freehand", 0.0, 0.0);
        e.points = vec![[0.0, 0.0], [5.0, 5.0]];
        e.pressure = vec![0.5];
        let check = |e: &Element| {
            let mut d = Document::default();
            d.elements.push(e.clone());
            d.validate()
        };
        assert!(check(&e).is_err(), "pressure must match points");
        e.pressure = vec![0.5, 1.0];
        e.time_ms = vec![16, 4];
        assert!(check(&e).is_err(), "time must not go backwards");
        e.time_ms = vec![0, 16];
        e.style.stroke = "auto".into();
        assert!(check(&e).is_ok());
        e.tilt = vec![[0.1, -0.2]];
        assert!(check(&e).is_err(), "tilt must match points");
        e.tilt = vec![[0.1, -0.2], [1.5, 0.0]];
        assert!(check(&e).is_err(), "tilt is at most 1 on each axis");
        e.tilt = vec![[0.1, -0.2], [0.9, 0.0]];
        assert!(check(&e).is_ok(), "tilt that matches is kept");
        e.tilt = Vec::new();
        let mut image = Element::new("image", 0.0, 0.0);
        assert!(check(&image).is_err(), "an image needs its data");
        image.image = Some(ImageData {
            asset: "../../etc/passwd".into(),
            natural: [10.0, 10.0],
            ..ImageData::default()
        });
        assert!(check(&image).is_err());
        image.image.as_mut().unwrap().asset = format!("sha256-{}.png", "a".repeat(64));
        assert!(check(&image).is_ok());
    }

    #[test]
    fn obscured_picture_regions_round_trip_and_validate_limits() {
        let region = |kind, strength| Obscure {
            rect: [0.1, 0.1, 0.2, 0.2],
            kind,
            strength,
        };
        let mut e = Element::new("image", 0.0, 0.0);
        e.image = Some(ImageData {
            asset: format!("sha256-{}.png", "a".repeat(64)),
            natural: [200.0, 100.0],
            obscure: vec![
                region(ObscureKind::Blur, MIN_OBSCURE),
                region(ObscureKind::Pixelate, MAX_OBSCURE),
            ],
            ..ImageData::default()
        });
        let mut d = Document::default();
        d.elements.push(e.clone());
        d.validate().unwrap();
        let saved = String::from_utf8(crate::persistence::document_bytes(&d).unwrap()).unwrap();
        let back: Document = serde_json::from_str(&saved).unwrap();
        assert_eq!(
            back.elements[0].image.as_ref().unwrap().obscure,
            e.image.as_ref().unwrap().obscure
        );
        // The default strength when absent is medium.
        let parsed: Obscure =
            serde_json::from_value(serde_json::json!({"rect":[0.1,0.1,0.2,0.2],"kind":"blur"}))
                .unwrap();
        assert_eq!(parsed.strength, 0.015);

        let bad = e.clone();
        let check = |obscure: Vec<Obscure>, redact: Vec<[f32; 4]>| {
            let mut probe = bad.clone();
            let data = probe.image.as_mut().unwrap();
            data.obscure = obscure;
            data.redact = redact;
            let mut doc = Document::default();
            doc.elements.push(probe);
            doc.validate()
        };
        assert!(
            check(vec![region(ObscureKind::Blur, MIN_OBSCURE - 0.001)], vec![]).is_err(),
            "below the minimum strength"
        );
        assert!(
            check(vec![region(ObscureKind::Blur, MAX_OBSCURE + 0.001)], vec![]).is_err(),
            "above the maximum strength"
        );
        assert!(
            check(vec![region(ObscureKind::Blur, f32::NAN)], vec![]).is_err(),
            "NaN strength"
        );
        assert!(
            check(vec![region(ObscureKind::Blur, f32::INFINITY)], vec![]).is_err(),
            "infinite strength"
        );
        assert!(
            check(
                vec![Obscure {
                    rect: [0.9, 0.0, 0.2, 0.1],
                    kind: ObscureKind::Blur,
                    strength: 0.015,
                }],
                vec![]
            )
            .is_err(),
            "a region outside the picture"
        );
        assert!(
            check(vec![region(ObscureKind::Blur, 0.015); 201], vec![]).is_err(),
            "more than 200 obscured regions"
        );
        assert!(
            check(
                vec![region(ObscureKind::Blur, 0.015); 200],
                vec![[0.0, 0.0, 0.1, 0.1]; 801]
            )
            .is_err(),
            "more than 1000 obscured and redacted regions together"
        );
        assert!(
            check(
                vec![region(ObscureKind::Blur, 0.015); 200],
                vec![[0.0, 0.0, 0.1, 0.1]; 800]
            )
            .is_ok(),
            "200 obscured and 800 redacted regions are allowed"
        );
    }

    #[test]
    fn markdown_cards_round_trip_and_leave_plain_out_of_the_file() {
        let mut e = Element::new("markdown", 0.0, 0.0);
        e.markdown = Some(MarkdownData {
            text: "# Title\n\nSome **bold** text".into(),
            plain: false,
        });
        let saved = serde_json::to_value(&e).unwrap();
        assert!(saved["markdown"].get("plain").is_none());
        let back: Element = serde_json::from_value(saved).unwrap();
        assert_eq!(back, e);
        e.markdown.as_mut().unwrap().plain = true;
        let saved = serde_json::to_value(&e).unwrap();
        assert_eq!(saved["markdown"]["plain"], true);
    }

    #[test]
    fn markdown_cards_need_their_source_and_a_bounded_length() {
        let check = |e: &Element| {
            let mut d = Document::default();
            d.elements.push(e.clone());
            d.validate()
        };
        let mut e = Element::new("markdown", 0.0, 0.0);
        assert!(check(&e).is_ok());
        e.markdown = None;
        assert!(check(&e).is_err(), "a markdown card needs its source");
        e.markdown = Some(MarkdownData {
            text: "a".repeat(200_000),
            plain: false,
        });
        assert!(check(&e).is_ok());
        e.markdown.as_mut().unwrap().text.push('a');
        assert!(
            check(&e).is_err(),
            "more than 200,000 characters is refused"
        );
    }

    #[test]
    fn stale_and_out_of_scope_patches_do_not_modify_the_document() {
        let mut doc = Document::default();
        doc.elements.push(Element::new("rect", 100.0, 100.0));
        doc.elements.push(Element::new("rect", 300.0, 100.0));
        let selected = vec![doc.elements[0].id.clone()];
        let original = doc.clone();
        let patch = Patch {
            base_revision: 0,
            operation_id: "x".into(),
            summary: "bad".into(),
            delete_ids: vec![doc.elements[1].id.clone()],
            upsert_elements: vec![],
            components: None,
            tokens: None,
            named_styles: None,
            lineage: None,
        };
        assert!(apply_patch(&doc, &patch, &selected, false).is_err());
        assert_eq!(doc, original);
        let mut store = Store::new(doc).unwrap();
        store.revision = 1;
        assert!(store.patch(&patch, &selected, false).is_err());
        assert_eq!(store.document, original);
    }

    #[test]
    fn deleting_a_moved_shape_detaches_at_its_visible_edge() {
        let mut doc = Document::default();
        let mut shape = Element::new("rect", 100.0, 100.0);
        shape.x += 90.0;
        let mut arrow = Element::new("arrow", 0.0, 0.0);
        arrow.x = 100.0;
        arrow.y = 100.0;
        arrow.w = 250.0;
        arrow.h = 0.0;
        arrow.points = vec![[0.0, 0.0], [250.0, 0.0]];
        arrow.bindings = Some(Bindings {
            start_id: Some(shape.id.clone()),
            ..Bindings::default()
        });
        doc.elements = vec![shape.clone(), arrow.clone()];
        let before = arrow_points(&doc, &arrow)[0];
        let patch = Patch {
            base_revision: 0,
            operation_id: "delete".into(),
            summary: "Delete".into(),
            delete_ids: vec![shape.id],
            upsert_elements: vec![],
            components: None,
            tokens: None,
            named_styles: None,
            lineage: None,
        };
        let next = apply_patch(&doc, &patch, &[], false).unwrap();
        let remaining = &next.elements[0];
        assert_eq!(remaining.bindings.as_ref().unwrap().start_id, None);
        assert_eq!(arrow_points(&next, remaining)[0], before);
    }

    #[test]
    fn selection_cleanup_cannot_add_outside_objects() {
        let mut doc = Document::default();
        let a = Element::new("rect", 100.0, 100.0);
        doc.elements.push(a.clone());
        let patch = Patch {
            base_revision: 0,
            operation_id: "x".into(),
            summary: "x".into(),
            delete_ids: vec![],
            upsert_elements: vec![Element::new("rect", 900.0, 900.0)],
            components: None,
            tokens: None,
            named_styles: None,
            lineage: None,
        };
        assert!(apply_patch(&doc, &patch, &[a.id], false).is_err());
    }

    #[test]
    fn undo_preserves_the_current_viewport() {
        let mut store = Store::new(Document::default()).unwrap();
        let mut next = store.document.clone();
        next.elements.push(Element::new("rect", 100.0, 100.0));
        store.commit(next).unwrap();
        store.document.viewport.pan_x = 123.0;
        assert!(store.undo());
        assert_eq!(store.document.viewport.pan_x, 123.0);
        assert!(store.redo());
        assert_eq!(store.document.viewport.pan_x, 123.0);
    }

    #[test]
    fn path_hit_tests_use_the_line_not_the_bounding_box() {
        let mut doc = Document::default();
        let mut line = Element::new("arrow", 0.0, 0.0);
        line.x = 0.0;
        line.y = 0.0;
        line.w = 200.0;
        line.h = 200.0;
        line.points = vec![[0.0, 0.0], [200.0, 200.0]];
        doc.elements.push(line.clone());
        assert_eq!(doc.hit(100.0, 100.0), Some(line.id));
        assert_eq!(doc.hit(190.0, 10.0), None);
    }

    /// An ellipse with an ID, an author and a fill, as an old plan, the editor or a tool wrote it.
    fn drawn(id: &str, author: Option<Author>, fill: &str) -> Element {
        let mut e = Element::new("ellipse", 0.0, 0.0);
        e.id = id.into();
        e.author = author;
        e.style.fill = fill.into();
        e
    }

    #[test]
    fn only_the_old_plan_default_fill_is_retired() {
        let editor_id = format!("el_{}", "0".repeat(32));
        let mut doc = Document {
            elements: vec![
                drawn("s_body", None, "#eeebff"),
                drawn("el_title_ab", None, "#EEEBFF"),
                drawn("f_body", None, "#e67e22"),
                drawn(&editor_id, None, "#eeebff"),
                drawn("s3", Some(Author::Ai), "#eeebff"),
                drawn("pasted", Some(Author::Import), "#eeebff"),
                Element::new("rect", 0.0, 0.0),
            ],
            ..Document::default()
        };
        retire_default_fills(&mut doc);
        let fills: Vec<&str> = doc.elements.iter().map(|e| e.style.fill.as_str()).collect();
        assert_eq!(
            fills,
            [
                "transparent",
                "transparent",
                "#e67e22",
                "#eeebff",
                "#eeebff",
                "#eeebff",
                "#eeebff"
            ]
        );
        let once = doc.clone();
        retire_default_fills(&mut doc);
        assert_eq!(doc, once, "retiring is idempotent");
    }

    #[test]
    fn a_pin_flag_is_saved_only_when_set_and_older_documents_load() {
        let plain = Element::new("ellipse", 0.0, 0.0);
        let text = serde_json::to_string(&plain).unwrap();
        assert!(!text.contains("\"pin\""), "{text}");
        let old: Element = serde_json::from_str(&text).unwrap();
        assert!(!old.pin);

        let mut pin = plain.clone();
        pin.pin = true;
        let text = serde_json::to_string(&pin).unwrap();
        assert!(text.contains("\"pin\":true"), "{text}");
        let back: Element = serde_json::from_str(&text).unwrap();
        assert!(back.pin);
    }

    #[test]
    fn a_pin_bound_to_a_mark_round_trips_and_older_pins_without_it_still_load() {
        let mut pin = Element::new("ellipse", 0.0, 0.0);
        pin.pin = true;
        pin.bindings = Some(Bindings {
            start_id: Some("sales".into()),
            start_anchor: Some(Anchor::Mark("q2".into())),
            end_id: None,
            end_anchor: None,
            ..Bindings::default()
        });
        let text = serde_json::to_string(&pin).unwrap();
        let back: Element = serde_json::from_str(&text).unwrap();
        assert_eq!(back.bindings, pin.bindings);

        let mut old = Element::new("ellipse", 0.0, 0.0);
        old.pin = true;
        let text = serde_json::to_string(&old).unwrap();
        assert!(!text.contains("bindings"), "{text}");
        let loaded: Element = serde_json::from_str(&text).unwrap();
        assert!(loaded.bindings.is_none());
    }
}

#[cfg(test)]
mod timeline_serde_tests {
    use super::*;

    #[test]
    fn a_timeline_round_trips_and_its_replay_time_is_never_saved() {
        let mut e = Element::new("timeline", 0.0, 0.0);
        if let Some(timeline) = e.timeline.as_mut() {
            timeline.until = Some(1995.0);
        }
        let json = serde_json::to_string(&e).expect("serialises");
        assert!(!json.contains("until"), "{json}");
        let back: Element = serde_json::from_str(&json).expect("loads");
        let timeline = back.timeline.expect("the timeline survives");
        assert_eq!(timeline.until, None);
        assert_eq!(timeline.text, crate::timeline::EXAMPLE);
    }

    #[test]
    fn elements_without_a_timeline_serialise_as_before() {
        let json = serde_json::to_string(&Element::new("rect", 0.0, 0.0)).expect("serialises");
        assert!(!json.contains("timeline"), "{json}");
    }

    #[test]
    fn a_timeline_source_longer_than_the_limit_is_refused() {
        let mut e = Element::new("timeline", 0.0, 0.0);
        if let Some(timeline) = e.timeline.as_mut() {
            timeline.text = "x".repeat(crate::timeline::MAX_CHARS + 1);
        }
        let document = Document {
            embed_assets: false,
            embedded_assets: Default::default(),
            requires: Default::default(),
            components: Vec::new(),
            tokens: Vec::new(),
            named_styles: Vec::new(),
            version: VERSION,
            meta: Meta {
                lineage: None,
                stamp: None,
                title: String::new(),
                grid_size: 16.0,
                paper: None,
                palette: Vec::new(),
                slides: None,
                narration: None,
            },
            viewport: Viewport::default(),
            elements: vec![e],
        };
        assert!(document.validate().is_err());
    }

    #[test]
    fn a_drawing_without_slide_settings_writes_no_slide_fields_and_needs_no_tag() {
        let text = r##"{"version":2,"meta":{"title":"T","grid_size":16.0},"viewport":{"pan_x":0.0,"pan_y":0.0,"zoom":1.0},"elements":[{"id":"s","kind":"scene","x":0.0,"y":0.0,"w":100.0,"h":80.0,"scene":{"order":1}}]}"##;
        let document: Document = serde_json::from_str(text).unwrap();
        assert!(document.meta.slides.is_none());
        assert!(required_features(&document).is_empty());
        let saved = serde_json::to_string(&document).unwrap();
        assert!(!saved.contains("show_for"), "{saved}");
        assert!(!saved.contains("slides"), "{saved}");
        assert!(!saved.contains("requires"), "{saved}");
    }

    #[test]
    fn slide_settings_round_trip_under_their_json_names_and_need_their_tag() {
        let mut document = Document::default();
        document.meta.slides = Some(SlideSettings {
            show_for: Some(4.0),
            auto_advance: true,
            looping: true,
            ..Default::default()
        });
        let mut scene = Element::new("scene", 0.0, 0.0);
        scene.id = "s".into();
        scene.scene = Some(SceneSettings {
            order: 1,
            show_for: Some(6.5),
            ..Default::default()
        });
        document.elements.push(scene);
        let text = serde_json::to_string(&document).unwrap();
        assert!(text.contains("\"show_for\":6.5"), "{text}");
        assert!(text.contains("\"loop\":true"), "{text}");
        assert!(text.contains("\"auto_advance\":true"), "{text}");
        assert!(!text.contains("\"looping\""), "{text}");
        let back: Document = serde_json::from_str(&text).unwrap();
        assert_eq!(back, document);
        assert_eq!(
            required_features(&document),
            BTreeSet::from([SLIDES_FEATURE.to_string()])
        );
        assert!(KNOWN_FEATURES.contains(&SLIDES_FEATURE));
    }

    #[test]
    fn a_scene_time_alone_or_a_slides_object_alone_needs_the_tag() {
        let mut scene_only = Document::default();
        let mut e = Element::new("scene", 0.0, 0.0);
        e.scene = Some(SceneSettings {
            show_for: Some(2.0),
            ..Default::default()
        });
        scene_only.elements.push(e);
        assert_eq!(required_features(&scene_only).len(), 1);
        let mut slides_only = Document::default();
        slides_only.meta.slides = Some(SlideSettings::default());
        assert_eq!(required_features(&slides_only).len(), 1);
    }

    #[test]
    fn legacy_slide_settings_default_intro_off_and_omit_intro_fields_when_saved() {
        let text = r#"{"version":2,"meta":{"title":"","slides":{"show_for":8,"controls":"pages"}},"elements":[]}"#;
        let document: Document = serde_json::from_str(text).unwrap();
        let settings = document.meta.slides.as_ref().unwrap();
        assert!(!settings.intro);
        assert_eq!(settings.intro_speed, 1.0);
        assert!(settings.intro_pencil);
        assert_eq!(settings.intro_duration, 3.0);
        assert_eq!(settings.controls, PresentControls::Pages);
        let saved = crate::persistence::document_bytes(&document).unwrap();
        let saved = String::from_utf8(saved).unwrap();
        assert!(!saved.contains("intro"), "{saved}");
        assert!(saved.contains("scene-slides"));
    }

    #[test]
    fn non_default_intro_settings_round_trip() {
        let mut document = Document::default();
        document.meta.slides = Some(SlideSettings {
            intro: true,
            intro_speed: 2.0,
            intro_pencil: false,
            intro_duration: 6.0,
            ..Default::default()
        });
        let bytes = crate::persistence::document_bytes(&document).unwrap();
        let saved = String::from_utf8(bytes).unwrap();
        let loaded: Document = serde_json::from_str(&saved).unwrap();
        assert_eq!(loaded.meta.slides, document.meta.slides);
        assert!(loaded.requires.contains(SLIDES_FEATURE));
        assert!(loaded.requires.contains(SLIDE_INTROS_FEATURE));
        assert!(KNOWN_FEATURES.contains(&SLIDE_INTROS_FEATURE));
    }

    #[test]
    fn speaker_notes_round_trip_gate_the_file_and_old_files_have_none() {
        // An old file: a scene with no notes field, and slides with no show_notes.
        let old = r##"{"version":2,"meta":{"title":"","slides":{"show_for":8}},"elements":[{"id":"s","kind":"scene","x":0.0,"y":0.0,"w":100.0,"h":80.0,"scene":{"order":1}}]}"##;
        let document: Document = serde_json::from_str(old).unwrap();
        assert_eq!(document.elements[0].scene.as_ref().unwrap().notes, None);
        assert!(!document.meta.slides.as_ref().unwrap().show_notes);
        assert!(!required_features(&document).contains(SPEAKER_NOTES_FEATURE));
        // With notes (and showing them by default) the tag is required, so an older build
        // refuses to edit rather than dropping the text.
        let mut noted = document.clone();
        noted.elements[0].scene.as_mut().unwrap().notes = Some("Say hello".into());
        noted.meta.slides.as_mut().unwrap().show_notes = true;
        assert!(required_features(&noted).contains(SPEAKER_NOTES_FEATURE));
        assert!(KNOWN_FEATURES.contains(&SPEAKER_NOTES_FEATURE));
        let bytes = crate::persistence::document_bytes(&noted).unwrap();
        let saved = String::from_utf8(bytes).unwrap();
        assert!(saved.contains("scene-speaker-notes"), "{saved}");
        let loaded: Document = serde_json::from_str(&saved).unwrap();
        assert_eq!(loaded.meta, noted.meta);
        assert_eq!(loaded.elements, noted.elements);
        // Notes alone (default hidden) still gate the file.
        let mut hidden = Document::default();
        let mut e = Element::new("scene", 0.0, 0.0);
        e.scene = Some(SceneSettings {
            notes: Some("x".into()),
            ..Default::default()
        });
        hidden.elements.push(e);
        assert!(required_features(&hidden).contains(SPEAKER_NOTES_FEATURE));
        // Blank notes gate nothing and write nothing.
        hidden.elements[0].scene.as_mut().unwrap().notes = Some("  ".into());
        assert!(!required_features(&hidden).contains(SPEAKER_NOTES_FEATURE));
    }

    #[test]
    fn present_controls_round_trip_and_full_is_not_written() {
        let text = r#"{"version":2,"meta":{"title":"","slides":{}},"elements":[]}"#;
        let absent: Document = serde_json::from_str(text).unwrap();
        assert_eq!(
            absent.meta.slides.as_ref().unwrap().controls,
            PresentControls::Full
        );
        let saved = serde_json::to_string(&absent).unwrap();
        assert!(!saved.contains("controls"), "{saved}");

        for (mode, name) in [
            (PresentControls::Pages, "pages"),
            (PresentControls::None, "none"),
        ] {
            let mut document = Document::default();
            document.meta.slides = Some(SlideSettings {
                controls: mode,
                ..Default::default()
            });
            let text = serde_json::to_string(&document).unwrap();
            assert!(text.contains(&format!("\"controls\":\"{name}\"")), "{text}");
            let back: Document = serde_json::from_str(&text).unwrap();
            assert_eq!(back, document);
        }
    }

    #[test]
    fn flow_round_trips_through_save_and_load_validation() {
        let mut document = Document::default();
        let mut arrow = Element::new("arrow", 100.0, 100.0);
        arrow.style.flow = Some(Flow {
            look: FlowLook::Comet,
            speed: 120.0,
            spacing: 40.0,
            direction: FlowDirection::Both,
            color: Some("#ff8800".into()),
            end_color: Some("#00aaff".into()),
            width_pulse: 0.6,
            size: 3.0,
            scenes: vec!["s1".into()],
            delay: 0.5,
        });
        let mut scene = Element::new("scene", 0.0, 0.0);
        scene.id = "s1".into();
        document.elements.push(arrow.clone());
        document.elements.push(scene);
        document.validate().unwrap();
        let bytes = crate::persistence::document_bytes(&document).unwrap();
        let saved = String::from_utf8(bytes).unwrap();
        assert!(saved.contains("\"flow\""), "{saved}");
        let loaded: Document = serde_json::from_str(&saved).unwrap();
        assert_eq!(loaded.elements[0].style.flow, arrow.style.flow);
        loaded.validate().unwrap();

        // A defaulted flow spells out nothing it can omit and reads back from `{}`.
        let text = r#"{"version":2,"meta":{"title":""},"elements":[{"id":"a","kind":"arrow","x":0.0,"y":0.0,"w":10.0,"h":10.0,"style":{"flow":{}}}]}"#;
        let doc: Document = serde_json::from_str(text).unwrap();
        let flow = doc.elements[0].style.flow.as_ref().unwrap();
        assert_eq!(flow.look, FlowLook::Dots);
        assert_eq!(flow.speed, 90.0);
        assert_eq!(flow.spacing, 36.0);
        assert_eq!(flow.direction, FlowDirection::Forward);
        assert_eq!(flow.size, 2.2);
        assert_eq!(flow.delay, 0.0);
        assert_eq!(flow.color, None);
        assert_eq!(flow.end_color, None);
        assert_eq!(flow.width_pulse, 0.0);
        assert!(flow.scenes.is_empty());
    }

    #[test]
    fn save_drops_dangling_flow_scenes_with_warnings() {
        let mut document = Document::default();
        let mut scene = Element::new("scene", 0.0, 0.0);
        scene.id = "s1".into();
        let mut arrow = Element::new("arrow", 10.0, 10.0);
        arrow.id = "a1".into();
        arrow.style.flow = Some(Flow {
            scenes: vec!["s1".into(), "gone".into(), "gone".into()],
            ..Flow::default()
        });
        document.elements.push(scene);
        document.elements.push(arrow);
        assert!(document.has_dangling_flow_scenes());

        let bytes = crate::persistence::document_bytes(&document).unwrap();
        let saved: Document = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            saved.elements[1].style.flow.as_ref().unwrap().scenes,
            vec!["s1".to_string()]
        );
        assert!(!saved.has_dangling_flow_scenes());
        saved.validate().unwrap();

        let mut cleaned = document.clone();
        let warnings = cleaned.drop_dangling_flow_scenes();
        assert_eq!(warnings.len(), 2);
        assert!(warnings[0].contains("connector") || warnings[0].contains("Connector"));
        assert!(warnings[0].contains("gone"));
        assert_eq!(
            cleaned.elements[1].style.flow.as_ref().unwrap().scenes,
            vec!["s1".to_string()]
        );
        assert!(!cleaned.has_dangling_flow_scenes());
        assert!(cleaned.drop_dangling_flow_scenes().is_empty());
    }

    #[test]
    fn invalid_flow_is_refused() {
        let validate = |kind: &str, flow: Flow| {
            let mut document = Document::default();
            let mut e = Element::new(kind, 10.0, 10.0);
            e.style.flow = Some(flow);
            document.elements.push(e);
            document.validate()
        };
        let valid = |flow: Flow| validate("arrow", flow).is_ok();
        let base = Flow::default();
        assert!(validate("arrow", base.clone()).is_ok());
        assert!(validate("line", base.clone()).is_ok());
        assert!(validate("rect", base.clone()).is_err());
        assert!(!valid(Flow {
            speed: 4.0,
            ..base.clone()
        }));
        assert!(!valid(Flow {
            speed: 1001.0,
            ..base.clone()
        }));
        assert!(!valid(Flow {
            spacing: 7.0,
            ..base.clone()
        }));
        assert!(!valid(Flow {
            size: 6.5,
            ..base.clone()
        }));
        assert!(!valid(Flow {
            delay: 61.0,
            ..base.clone()
        }));
        assert!(!valid(Flow {
            speed: f32::NAN,
            ..base.clone()
        }));
        assert!(!valid(Flow {
            color: Some("red".into()),
            ..base.clone()
        }));
        assert!(valid(Flow {
            color: Some("$brand".into()),
            ..base.clone()
        }));
        assert!(valid(Flow {
            color: Some("#ff8800".into()),
            ..base.clone()
        }));
        assert!(!valid(Flow {
            scenes: vec!["s".repeat(129)],
            ..base.clone()
        }));
        assert!(!valid(Flow {
            scenes: vec!["s".into(); 65],
            ..base.clone()
        }));
        assert!(valid(Flow {
            scenes: vec!["s".into(); 64],
            ..base.clone()
        }));
        // A dangling scene id is tolerated: scenes can vanish without invalidating the drawing.
        assert!(valid(Flow {
            scenes: vec!["gone".into()],
            ..base.clone()
        }));
        // New Flow fields: end_color and width_pulse validation.
        assert!(valid(Flow {
            end_color: Some("#339af0".into()),
            width_pulse: 0.5,
            ..base.clone()
        }));
        assert!(valid(Flow {
            end_color: Some("$accent".into()),
            width_pulse: 1.0,
            ..base.clone()
        }));
        assert!(!valid(Flow {
            end_color: Some("blue".into()),
            ..base.clone()
        }));
        assert!(!valid(Flow {
            width_pulse: -0.1,
            ..base.clone()
        }));
        assert!(!valid(Flow {
            width_pulse: 1.1,
            ..base.clone()
        }));
        assert!(!valid(Flow {
            width_pulse: f32::NAN,
            ..base
        }));
    }

    #[test]
    fn effect_round_trips_and_defaults_from_empty_object() {
        let mut document = Document::default();
        let mut shape = Element::new("rect", 10.0, 20.0);
        shape.style.effect = Some(Effect {
            kind: EffectKind::Orbit,
            trigger: EffectTrigger::Arrival,
            speed: 2.0,
            intensity: 1.5,
            color: Some("#339af0".into()),
            end_color: Some("#51cf66".into()),
            scenes: vec!["s1".into()],
            delay: 0.75,
        });
        let mut scene = Element::new("scene", 0.0, 0.0);
        scene.id = "s1".into();
        document.elements.push(shape.clone());
        document.elements.push(scene);
        document.validate().unwrap();
        let bytes = crate::persistence::document_bytes(&document).unwrap();
        let saved = String::from_utf8(bytes).unwrap();
        assert!(saved.contains("\"effect\""), "{saved}");
        let loaded: Document = serde_json::from_str(&saved).unwrap();
        assert_eq!(loaded.elements[0].style.effect, shape.style.effect);
        loaded.validate().unwrap();

        // A defaulted effect reads back from `{}` and omits default fields on save.
        let text = r#"{"version":2,"meta":{"title":""},"elements":[{"id":"r","kind":"rect","x":0.0,"y":0.0,"w":40.0,"h":40.0,"style":{"effect":{}}}]}"#;
        let doc: Document = serde_json::from_str(text).unwrap();
        let effect = doc.elements[0].style.effect.as_ref().unwrap();
        assert_eq!(effect.kind, EffectKind::Glow);
        assert_eq!(effect.trigger, EffectTrigger::Always);
        assert_eq!(effect.speed, 1.0);
        assert_eq!(effect.intensity, 1.0);
        assert_eq!(effect.color, None);
        assert_eq!(effect.end_color, None);
        assert!(effect.scenes.is_empty());
        assert_eq!(effect.delay, 0.0);
        assert!(!effect.kind.is_tier_b());
        assert!(EffectKind::Trace.is_tier_b());
        assert!(EffectKind::Boil.is_tier_b());
        assert!(EffectKind::Breathe.is_tier_b());
        assert!(EffectKind::Float.is_tier_b());
    }

    #[test]
    fn invalid_effect_is_refused() {
        let validate = |kind: &str, effect: Effect| {
            let mut document = Document::default();
            let mut e = Element::new(kind, 10.0, 10.0);
            e.style.effect = Some(effect);
            document.elements.push(e);
            document.validate()
        };
        let valid = |effect: Effect| validate("rect", effect).is_ok();
        let base = Effect::default();
        assert!(validate("rect", base.clone()).is_ok());
        assert!(validate("arrow", base.clone()).is_ok());
        assert!(validate("freehand", base.clone()).is_ok());
        assert!(validate("text", base.clone()).is_ok());
        assert!(validate("scene", base.clone()).is_err());
        assert!(!valid(Effect {
            speed: 0.05,
            ..base.clone()
        }));
        assert!(!valid(Effect {
            speed: 5.1,
            ..base.clone()
        }));
        assert!(!valid(Effect {
            speed: f32::NAN,
            ..base.clone()
        }));
        assert!(!valid(Effect {
            intensity: 0.05,
            ..base.clone()
        }));
        assert!(!valid(Effect {
            intensity: 2.1,
            ..base.clone()
        }));
        assert!(!valid(Effect {
            delay: -0.1,
            ..base.clone()
        }));
        assert!(!valid(Effect {
            delay: 61.0,
            ..base.clone()
        }));
        assert!(!valid(Effect {
            color: Some("red".into()),
            ..base.clone()
        }));
        assert!(valid(Effect {
            color: Some("$brand".into()),
            end_color: Some("#51cf66".into()),
            ..base.clone()
        }));
        assert!(!valid(Effect {
            end_color: Some("green".into()),
            ..base.clone()
        }));
        assert!(!valid(Effect {
            scenes: vec!["s".repeat(129)],
            ..base.clone()
        }));
        assert!(!valid(Effect {
            scenes: vec!["s".into(); 65],
            ..base.clone()
        }));
        assert!(valid(Effect {
            scenes: vec!["s".into(); 64],
            ..base
        }));
    }

    #[test]
    fn click_highlight_round_trips_and_defaults_to_pulse() {
        let text = r#"{"version":2,"meta":{"title":"","slides":{}},"elements":[]}"#;
        let doc: Document = serde_json::from_str(text).unwrap();
        assert_eq!(
            doc.meta.slides.as_ref().unwrap().click_highlight,
            ClickHighlight::Pulse
        );
        let bytes = crate::persistence::document_bytes(&doc).unwrap();
        let saved = String::from_utf8(bytes).unwrap();
        assert!(!saved.contains("click_highlight"), "{saved}");

        for mode in [
            ClickHighlight::Glow,
            ClickHighlight::PinGlow,
            ClickHighlight::Off,
        ] {
            let mut document = Document::default();
            document.meta.slides = Some(SlideSettings {
                click_highlight: mode,
                ..Default::default()
            });
            let json = serde_json::to_string(&document).unwrap();
            assert!(json.contains("click_highlight"), "{json}");
            let back: Document = serde_json::from_str(&json).unwrap();
            assert_eq!(back.meta.slides.unwrap().click_highlight, mode);
        }
    }

    #[test]
    fn deleting_a_scene_drops_it_from_effect_scenes() {
        let mut document = Document::default();
        let mut scene = Element::new("scene", 0.0, 0.0);
        scene.id = "s1".into();
        let mut shape = Element::new("rect", 10.0, 10.0);
        shape.id = "r1".into();
        shape.style.effect = Some(Effect {
            scenes: vec!["s1".into(), "s2".into()],
            ..Effect::default()
        });
        document.elements.push(scene);
        document.elements.push(shape);
        let before = document.clone();
        let deleted: HashSet<&str> = ["s1"].into_iter().collect();
        detach_deleted(&before, &mut document.elements[1], &deleted).unwrap();
        assert_eq!(
            document.elements[1].style.effect.as_ref().unwrap().scenes,
            vec!["s2".to_string()]
        );

        assert!(document.has_dangling_flow_scenes());
        let warnings = document.drop_dangling_flow_scenes();
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("s2"));
        assert!(
            document.elements[1]
                .style
                .effect
                .as_ref()
                .unwrap()
                .scenes
                .is_empty()
        );
        assert!(!document.has_dangling_flow_scenes());
    }

    #[test]
    fn deleting_a_scene_drops_it_from_flow_scenes() {
        let mut document = Document::default();
        let mut scene = Element::new("scene", 0.0, 0.0);
        scene.id = "s1".into();
        let mut arrow = Element::new("arrow", 10.0, 10.0);
        arrow.style.flow = Some(Flow {
            scenes: vec!["s1".into(), "s2".into()],
            ..Flow::default()
        });
        document.elements.push(scene);
        document.elements.push(arrow);
        document.validate().unwrap();
        let patch = Patch {
            base_revision: 0,
            operation_id: "delete-scene".into(),
            summary: "Delete scene".into(),
            delete_ids: vec!["s1".into()],
            upsert_elements: vec![],
            components: None,
            tokens: None,
            named_styles: None,
            lineage: None,
        };
        let next = apply_patch(&document, &patch, &[], false).unwrap();
        assert_eq!(
            next.elements[0].style.flow.as_ref().unwrap().scenes,
            vec!["s2".to_string()]
        );
        next.validate().unwrap();
    }

    #[test]
    fn present_controls_cycle_and_label() {
        assert_eq!(PresentControls::Full.cycled(), PresentControls::Pages);
        assert_eq!(PresentControls::Pages.cycled(), PresentControls::None);
        assert_eq!(PresentControls::None.cycled(), PresentControls::Full);
        assert_eq!(PresentControls::Full.label(), "Full");
        assert_eq!(PresentControls::Pages.label(), "Pages");
        assert_eq!(PresentControls::None.label(), "Hidden");
    }

    #[test]
    fn narration_round_trips_and_validates_length_and_ranges() {
        let mut document = Document::default();
        document.meta.narration = Some(NarrationSettings {
            voice: Some("af_heart".into()),
            rate: 1.15,
            lead_in: 0.5,
            tail: 0.7,
        });
        let mut scene = Element::new("scene", 0.0, 0.0);
        scene.id = "s".into();
        scene.scene = Some(SceneSettings {
            order: 1,
            narration: Some("Welcome to the tour.".into()),
            ..Default::default()
        });
        document.elements.push(scene);
        document.validate().expect("valid narration");
        let text = serde_json::to_string(&document).unwrap();
        assert!(
            text.contains("\"narration\":\"Welcome to the tour.\""),
            "{text}"
        );
        assert!(text.contains("\"voice\":\"af_heart\""), "{text}");
        assert!(text.contains("\"rate\":1.15"), "{text}");
        assert!(text.contains("\"lead_in\":0.5"), "{text}");
        assert!(text.contains("\"tail\":0.7"), "{text}");
        let back: Document = serde_json::from_str(&text).unwrap();
        assert_eq!(back, document);

        // Defaults fill in when loading a partial narration object.
        let partial: Document = serde_json::from_str(
            r#"{"version":2,"meta":{"title":"","narration":{"voice":"v"}},"elements":[]}"#,
        )
        .unwrap();
        assert_eq!(
            partial.meta.narration,
            Some(NarrationSettings {
                voice: Some("v".into()),
                ..Default::default()
            })
        );
        assert_eq!(NarrationSettings::default().rate, 1.0);
        assert_eq!(NarrationSettings::default().lead_in, 0.4);
        assert_eq!(NarrationSettings::default().tail, 0.6);

        // Too-long scene narration is refused.
        let mut long = document.clone();
        long.elements[0].scene.as_mut().unwrap().narration =
            Some("x".repeat(MAX_SCENE_NARRATION + 1));
        assert!(long.validate().is_err());
        // Out-of-range drawing narration numbers are refused.
        for bad in [
            NarrationSettings {
                rate: 0.4,
                ..Default::default()
            },
            NarrationSettings {
                rate: 2.1,
                ..Default::default()
            },
            NarrationSettings {
                lead_in: -0.1,
                ..Default::default()
            },
            NarrationSettings {
                tail: 5.1,
                ..Default::default()
            },
            NarrationSettings {
                rate: f32::NAN,
                ..Default::default()
            },
        ] {
            let mut invalid = document.clone();
            invalid.meta.narration = Some(bad);
            assert!(invalid.validate().is_err());
        }
    }

    #[test]
    fn smart_grid_defaults_are_legacy_off_and_stay_out_of_old_files() {
        let style = Style::default();
        assert!(!style.smart_grid, "legacy drawings stay off");
        assert_eq!(style.grid_step, 0.0, "zero follows the document grid");
        assert_eq!(style.line_spacing, 16.0);
        assert_eq!(style.clearance, 24.0);
        assert!(style.avoid_crossings);
        assert_eq!(style.pinned_segment, None);
        assert_eq!(style.line_jump, LineJump::None);
        assert!(!style.has_smart_grid_settings());

        // A legacy style object without any smart-grid key loads with the defaults above.
        let legacy = r##"{"stroke":"#111111","fill":"transparent","stroke_width":2.0,"corner_radius":12.0,"roughness":0.0}"##;
        let parsed: Style = serde_json::from_str(legacy).unwrap();
        assert!(!parsed.smart_grid);
        assert_eq!(parsed.grid_step, 0.0);
        assert_eq!(parsed.line_spacing, 16.0);
        assert_eq!(parsed.clearance, 24.0);
        assert!(parsed.avoid_crossings);
        assert_eq!(parsed.pinned_segment, None);
        assert_eq!(parsed.line_jump, LineJump::None);

        // Defaults are omitted, so an old element serialises byte-for-byte as it did.
        let saved = serde_json::to_value(&parsed).unwrap();
        for key in [
            "smart_grid",
            "grid_step",
            "line_spacing",
            "clearance",
            "avoid_crossings",
            "pinned_segment",
            "line_jump",
        ] {
            assert!(
                saved.get(key).is_none(),
                "{key} should stay out of the file"
            );
        }
    }

    #[test]
    fn smart_grid_settings_round_trip_including_jump_names_and_pinned_segment() {
        let style = Style {
            smart_grid: true,
            grid_step: 8.0,
            line_spacing: 12.0,
            clearance: 32.0,
            avoid_crossings: false,
            pinned_segment: Some([[10.0, 20.0], [130.0, 20.0]]),
            line_jump: LineJump::Bridge,
            ..Style::default()
        };
        let saved = serde_json::to_value(&style).unwrap();
        assert_eq!(saved["smart_grid"], true);
        assert_eq!(saved["grid_step"], 8.0);
        assert_eq!(saved["line_spacing"], 12.0);
        assert_eq!(saved["clearance"], 32.0);
        assert_eq!(saved["avoid_crossings"], false);
        assert_eq!(
            saved["pinned_segment"],
            serde_json::json!([[10.0, 20.0], [130.0, 20.0]])
        );
        assert_eq!(saved["line_jump"], "bridge");
        let back: Style = serde_json::from_value(saved).unwrap();
        assert_eq!(back, style);

        for (jump, name) in [
            (LineJump::None, "none"),
            (LineJump::Bridge, "bridge"),
            (LineJump::Gap, "gap"),
        ] {
            let json = serde_json::to_value(Style {
                line_jump: jump,
                ..Style::default()
            })
            .unwrap();
            if jump == LineJump::None {
                assert!(json.get("line_jump").is_none());
            } else {
                assert_eq!(json["line_jump"], name);
                let loaded: Style = serde_json::from_value(json).unwrap();
                assert_eq!(loaded.line_jump, jump);
            }
            assert_eq!(LineJump::parse(name), Some(jump));
        }
    }

    #[test]
    fn smart_grid_validation_rejects_non_finite_and_out_of_range_values() {
        let check = |style: Style| {
            let mut e = Element::new("arrow", 40.0, 40.0);
            e.style = style;
            let mut d = Document::default();
            d.elements.push(e);
            d.validate()
        };
        assert!(check(Style::default()).is_ok());
        assert!(
            check(Style {
                smart_grid: true,
                grid_step: 16.0,
                line_spacing: 4.0,
                clearance: 0.0,
                avoid_crossings: false,
                pinned_segment: Some([[0.0, 0.0], [100.0, 0.0]]),
                line_jump: LineJump::Gap,
                ..Style::default()
            })
            .is_ok(),
            "the bounds accept zero clearance and zero grid_step"
        );
        assert!(
            check(Style {
                grid_step: 0.0,
                ..Style::default()
            })
            .is_ok()
        );
        let invalid = [
            Style {
                grid_step: -1.0,
                ..Style::default()
            },
            Style {
                grid_step: f32::NAN,
                ..Style::default()
            },
            Style {
                grid_step: f32::INFINITY,
                ..Style::default()
            },
            Style {
                line_spacing: 0.0,
                ..Style::default()
            },
            Style {
                line_spacing: -4.0,
                ..Style::default()
            },
            Style {
                line_spacing: f32::NAN,
                ..Style::default()
            },
            Style {
                clearance: -1.0,
                ..Style::default()
            },
            Style {
                clearance: f32::INFINITY,
                ..Style::default()
            },
            Style {
                pinned_segment: Some([[f32::NAN, 0.0], [10.0, 0.0]]),
                ..Style::default()
            },
            Style {
                pinned_segment: Some([[0.0, f32::INFINITY], [10.0, 0.0]]),
                ..Style::default()
            },
            Style {
                pinned_segment: Some([[0.0, 0.0], [2_000_000.0, 0.0]]),
                ..Style::default()
            },
        ];
        for style in invalid {
            assert!(check(style.clone()).is_err(), "{style:?} should be refused");
        }
    }

    #[test]
    fn smart_grid_settings_are_tagged_for_older_builds() {
        assert!(KNOWN_FEATURES.contains(&SMART_GRID_FEATURE));
        let base = || {
            let mut document = Document::default();
            document.elements.push(Element::new("arrow", 40.0, 40.0));
            document
        };
        assert!(required_features(&base()).is_empty());
        let changes: [fn(&mut Style); 7] = [
            |s: &mut Style| s.smart_grid = true,
            |s: &mut Style| s.grid_step = 8.0,
            |s: &mut Style| s.line_spacing = 12.0,
            |s: &mut Style| s.clearance = 32.0,
            |s: &mut Style| s.avoid_crossings = false,
            |s: &mut Style| s.pinned_segment = Some([[0.0, 0.0], [64.0, 0.0]]),
            |s: &mut Style| s.line_jump = LineJump::Bridge,
        ];
        for (index, change) in changes.into_iter().enumerate() {
            let mut document = base();
            change(&mut document.elements[0].style);
            assert_eq!(
                required_features(&document),
                BTreeSet::from([SMART_GRID_FEATURE.to_string()]),
                "field change {index} needs the feature tag"
            );
            let text =
                String::from_utf8(crate::persistence::document_bytes(&document).unwrap()).unwrap();
            assert!(text.contains(SMART_GRID_FEATURE), "{text}");
            let loaded: Document = serde_json::from_str(&text).unwrap();
            assert_eq!(loaded.elements, document.elements);
            assert!(unknown_features(&loaded).is_empty());
        }
    }

    #[test]
    fn elbow_corner_presets_and_grid_step_helpers_are_exposed() {
        assert_eq!(ELBOW_CORNER_PRESETS.len(), 3);
        assert_eq!(ELBOW_CORNER_PRESETS[0], ("Sharp", 0.0));
        assert_eq!(ELBOW_CORNER_PRESETS[1], ("Soft", 8.0));
        assert_eq!(ELBOW_CORNER_PRESETS[2], ("Round", 16.0));
        let style = Style {
            grid_step: 0.0,
            corner_radius: 16.0,
            ..Style::default()
        };
        assert_eq!(style.effective_grid_step(16.0), 16.0);
        assert_eq!(style.elbow_corner_radius(), 16.0);
        let custom = Style {
            grid_step: 8.0,
            corner_radius: -4.0,
            ..Style::default()
        };
        assert_eq!(custom.effective_grid_step(16.0), 8.0);
        assert_eq!(custom.elbow_corner_radius(), 0.0);
    }
}

#[cfg(test)]
mod connector_extras_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn connector_extras_round_trip_and_validate() {
        let mut e = Element::new("arrow", 0.0, 0.0);
        e.id = "rel".into();
        e.connector = Some(ConnectorExtras {
            relation: Some(Relation::Generalization),
            start_label: Some("1".into()),
            end_label: Some("0..*".into()),
        });
        let mut doc = Document::default();
        doc.elements.push(e.clone());
        assert!(doc.validate().is_ok());
        let value = serde_json::to_value(&e).unwrap();
        assert_eq!(value["connector"]["relation"], "generalization");
        assert_eq!(value["connector"]["start_label"], "1");
        assert_eq!(value["connector"]["end_label"], "0..*");
        let loaded: Element = serde_json::from_value(value).unwrap();
        assert_eq!(loaded.connector, e.connector);

        let mut bad = e.clone();
        bad.kind = "rect".into();
        doc.elements = vec![bad];
        assert!(doc.validate().is_err(), "extras only belong on connectors");

        let mut long = e;
        long.connector = Some(ConnectorExtras {
            relation: Some(Relation::Include),
            start_label: Some("x".repeat(201)),
            end_label: None,
        });
        doc.elements = vec![long];
        assert!(
            doc.validate().is_err(),
            "end labels are at most 200 characters"
        );
    }

    #[test]
    fn new_arrowhead_names_parse_and_serialize() {
        for (name, kind) in [
            ("triangle_open", Arrowhead::TriangleOpen),
            ("diamond_open", Arrowhead::DiamondOpen),
        ] {
            assert_eq!(Arrowhead::parse(name), Some(kind));
            assert_eq!(kind.name(), name);
            assert_eq!(serde_json::to_value(kind).unwrap(), json!(name));
        }
    }
}
