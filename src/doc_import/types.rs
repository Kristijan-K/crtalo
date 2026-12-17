//! Contract types for Smart Import (docs/next/smart-import.md §3). Names and shapes are normative
//! for every adapter and host row. Everything here is owned, immutable data: no Rune types, no
//! paths, no service handles, no source bytes inside a scene element.
//!
//! Persisted values use stable snake_case strings (never Rust ordinals), so a renamed variant is a
//! compile error in the serde tests rather than a silent change in a saved job or option hash.

use super::capabilities::Caps;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// The longest opaque key (unit, object, local id) in UTF-8 bytes.
pub const MAX_KEY_BYTES: usize = 256;
/// The longest display detail kept in an issue, in characters. Source content is never copied
/// into a detail beyond this, so a long label cannot reach logs or the review list whole.
pub const MAX_DETAIL_CHARS: usize = 200;

/// The three first-release source formats. Extensions are registered in §11 without changing this
/// enum's existing variants.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Format {
    Pptx,
    Pdf,
    Xlsx,
}

impl Format {
    /// The lower-case file extension a source of this format carries.
    pub fn extension(self) -> &'static str {
        match self {
            Format::Pptx => "pptx",
            Format::Pdf => "pdf",
            Format::Xlsx => "xlsx",
        }
    }

    /// The format an extension names, ignoring ASCII case. Only a hint: the bytes decide.
    pub fn from_extension(ext: &str) -> Option<Format> {
        match ext.to_ascii_lowercase().as_str() {
            "pptx" => Some(Format::Pptx),
            "pdf" => Some(Format::Pdf),
            "xlsx" => Some(Format::Xlsx),
            _ => None,
        }
    }
}

/// What one selectable unit of a source is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnitKind {
    Slide,
    Page,
    Sheet,
}

/// SHA-256 of the exact snapshot bytes. Private: never shown, logged or sent to a model.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct SourceId(pub [u8; 32]);

impl SourceId {
    pub fn of(bytes: &[u8]) -> SourceId {
        SourceId(Sha256::digest(bytes).into())
    }
}

impl TryFrom<String> for SourceId {
    type Error = Fault;
    fn try_from(text: String) -> Result<SourceId, Fault> {
        let bytes = from_hex(&text).ok_or_else(|| Fault::Malformed("source id".into()))?;
        <[u8; 32]>::try_from(bytes.as_slice())
            .map(SourceId)
            .map_err(|_| Fault::Malformed("source id".into()))
    }
}

impl fmt::Debug for SourceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "SourceId({})", to_hex(&self.0))
    }
}

/// SHA-256 of staged, validated asset bytes. The name a stored image is kept under.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct AssetKey(pub [u8; 32]);

impl AssetKey {
    pub fn of(bytes: &[u8]) -> AssetKey {
        AssetKey(Sha256::digest(bytes).into())
    }

    pub fn hex(&self) -> String {
        to_hex(&self.0)
    }
}

impl fmt::Debug for AssetKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "AssetKey({})", self.hex())
    }
}

impl From<AssetKey> for String {
    fn from(key: AssetKey) -> String {
        key.hex()
    }
}

impl TryFrom<String> for AssetKey {
    type Error = Fault;
    fn try_from(text: String) -> Result<AssetKey, Fault> {
        let bytes = from_hex(&text).ok_or_else(|| Fault::Malformed("asset key".into()))?;
        <[u8; 32]>::try_from(bytes.as_slice())
            .map(AssetKey)
            .map_err(|_| Fault::Malformed("asset key".into()))
    }
}

impl From<SourceId> for String {
    fn from(id: SourceId) -> String {
        to_hex(&id.0)
    }
}

/// Opaque read-only resource the job holds for a snapshot. Never a path.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct BlobId(pub u64);

/// A job's random identity. Events and handles from another job are refused by identity.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct JobId(pub [u8; 16]);

impl JobId {
    pub fn random() -> JobId {
        JobId(*uuid::Uuid::new_v4().as_bytes())
    }
}

impl fmt::Debug for JobId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "JobId({})", to_hex(&self.0))
    }
}

macro_rules! opaque_key {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(try_from = "String", into = "String")]
        pub struct $name(String);

        impl $name {
            /// A checked key: non-empty, at most [`MAX_KEY_BYTES`] bytes and free of control characters.
            pub fn new(text: &str) -> Result<$name, Fault> {
                check_key(text).map(|()| $name(text.to_owned()))
            }

            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl TryFrom<String> for $name {
            type Error = Fault;
            fn try_from(text: String) -> Result<$name, Fault> {
                $name::new(&text)
            }
        }

        impl From<$name> for String {
            fn from(key: $name) -> String {
                key.0
            }
        }
    };
}

opaque_key!(
    /// A unit key: stable within one source (PPTX relation, PDF page index, XLSX sheetId + relation).
    UnitKey
);
opaque_key!(
    /// An object key, unique within its unit.
    ObjectKey
);

fn check_key(text: &str) -> Result<(), Fault> {
    if text.is_empty() || text.len() > MAX_KEY_BYTES {
        return Err(Fault::Malformed("key must be 1 to 256 bytes".into()));
    }
    if text.chars().any(char::is_control) {
        return Err(Fault::Malformed("key contains a control character".into()));
    }
    Ok(())
}

/// The read-only description of an accepted source file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snapshot {
    pub id: SourceId,
    /// The display file name only, never a directory.
    pub name: String,
    pub kind: Format,
    pub size: u64,
    pub blob: BlobId,
}

/// Optional hints a probe reports without reading the unit fully.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hints {
    #[serde(default, skip_serializing_if = "is_false")]
    pub notes: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub charts: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub tables: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub images: bool,
}

/// What a probe found: every unit, in permanent source order, and the capabilities it was run with.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    pub format: Format,
    pub units: Vec<UnitInfo>,
    pub caps: Caps,
    pub issues: Vec<Issue>,
}

/// One selectable unit as a probe reports it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UnitInfo {
    pub key: UnitKey,
    /// 1-based permanent source ordinal. Never derived from a file name or a filtered index.
    pub ordinal: u32,
    pub kind: UnitKind,
    pub label: String,
    pub hidden: bool,
    /// The unit's page or slide size in points, when the format declares one.
    pub size_pt: Option<[f64; 2]>,
    #[serde(default)]
    pub hints: Hints,
}

/// Axis-aligned rectangle in unit coordinates: points, top-left origin, +x right, +y down.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RectPt {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// A 2-D affine transform `[a, b, c, d, tx, ty]`: `x' = a·x + c·y + tx`, `y' = b·x + d·y + ty`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Affine(pub [f64; 6]);

impl Default for Affine {
    fn default() -> Self {
        Affine::IDENTITY
    }
}

impl Affine {
    pub const IDENTITY: Affine = Affine([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);

    /// The point `(x, y)` mapped through this transform.
    pub fn apply(&self, x: f64, y: f64) -> [f64; 2] {
        let [a, b, c, d, tx, ty] = self.0;
        [a * x + c * y + tx, b * x + d * y + ty]
    }
}

/// Where a clip or crop rectangle is declared. Local is in the node's own rect, page is in unit
/// coordinates. Never mixed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Space {
    Local,
    Page,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Clip {
    pub rect: RectPt,
    pub space: Space,
}

/// A resolved sRGB colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Srgb(pub [u8; 3]);

impl Srgb {
    /// `#rrggbb`, the form Crtalo stores colours in.
    pub fn hex(&self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.0[0], self.0[1], self.0[2])
    }
}

impl Serialize for Srgb {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.hex())
    }
}

impl<'de> Deserialize<'de> for Srgb {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Srgb, D::Error> {
        let text = String::deserialize(d)?;
        let digits = text.strip_prefix('#').unwrap_or(&text);
        let bytes = from_hex(digits).filter(|b| b.len() == 3);
        match bytes {
            Some(b) => Ok(Srgb([b[0], b[1], b[2]])),
            None => Err(serde::de::Error::custom("colour must be #rrggbb")),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DashStyle {
    #[default]
    Solid,
    Dashed,
    Dotted,
}

/// Resolved paint for one node. Widths and radii are points; opacity is 0 to 1.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Paint {
    pub fill: Option<Srgb>,
    pub stroke: Option<Srgb>,
    pub text: Option<Srgb>,
    pub opacity: f64,
    pub stroke_width_pt: f64,
    pub dash: DashStyle,
    pub corner_radius_pt: f64,
}

impl Default for Paint {
    fn default() -> Self {
        Paint {
            fill: None,
            stroke: None,
            text: None,
            opacity: 1.0,
            stroke_width_pt: 0.0,
            dash: DashStyle::Solid,
            corner_radius_pt: 0.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
    Justify,
}

/// A run of text with one visual style. `text` may contain `\n` for an explicit line break.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Run {
    pub text: String,
    pub family: String,
    pub size_pt: f64,
    #[serde(default, skip_serializing_if = "is_false")]
    pub bold: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub italic: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<Srgb>,
    /// The link's display text only; a link target is never followed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct Paragraph {
    pub runs: Vec<Run>,
    #[serde(default)]
    pub align: Align,
    #[serde(default)]
    pub indent_pt: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bullet: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_spacing: Option<f64>,
}

pub type Paragraphs = Vec<Paragraph>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrimKind {
    Rect,
    RoundRect,
    Ellipse,
    Line,
    Arrow,
    Diamond,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Primitive {
    pub kind: PrimKind,
}

/// A path in unit coordinates. Bounded by the lowering limits, never unbounded.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PathData {
    pub points: Vec<[f64; 2]>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub closed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Head {
    #[default]
    None,
    Arrow,
    Triangle,
    Dot,
    Bar,
    Diamond,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Route {
    #[default]
    Straight,
    Curved,
    Elbow,
}

/// One end of a connector: an optional bound target with a fractional anchor, else an absolute
/// fallback point in unit coordinates. The binding is resolved after every target exists.
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct EndPoint {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<ObjectKey>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor: Option<[f64; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub point: Option<[f64; 2]>,
}

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct Endpoints {
    pub from: EndPoint,
    pub to: EndPoint,
    pub heads: [Head; 2],
    pub route: Route,
}

/// The visible fraction of an image, `[x, y, w, h]` in 0 to 1 of the natural size.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Crop {
    pub fractions: [f64; 4],
}

impl Default for Crop {
    fn default() -> Self {
        Crop {
            fractions: [0.0, 0.0, 1.0, 1.0],
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum CellValue {
    Blank,
    Text(String),
    Number(f64),
    Bool(bool),
    /// A cached result was absent; the address is reported, never a zero.
    Missing,
    /// A stored error token such as `#DIV/0!`.
    Error(String),
}

/// A populated cell. Sparse: blank cells are not stored.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Cell {
    pub row: u32,
    pub col: u32,
    /// The source address, such as `B12`. Kept so coverage can be checked exactly once per cell.
    pub addr: String,
    pub display: String,
    pub value: CellValue,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Merge {
    pub row: u32,
    pub col: u32,
    pub rows: u32,
    pub cols: u32,
}

/// A typed table. `rows` and `cols` bound the populated region; `header` marks row zero.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Grid {
    pub rows: u32,
    pub cols: u32,
    pub cells: Vec<Cell>,
    #[serde(default)]
    pub header: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub merges: Vec<Merge>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChartKind {
    Bar,
    Line,
    Area,
    Pie,
    Donut,
    Scatter,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Series {
    pub name: String,
    /// `None` is a missing sample, never zero.
    pub values: Vec<Option<f64>>,
}

/// A chart with cached data only. No formulas: source data is read, never evaluated.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SeriesSpec {
    pub kind: ChartKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub categories: Vec<String>,
    pub series: Vec<Series>,
    /// Source ranges as display text, for the lineage record.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub source: Vec<String>,
}

/// What a node paints, resolved into unit coordinates by the reader.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum Payload {
    Text(Paragraphs),
    Geometry(Primitive),
    Path(PathData),
    Group,
    Connector(Endpoints),
    Image { asset: AssetKey, crop: Crop },
    Table(Grid),
    Chart(SeriesSpec),
    Background { fill: Option<Srgb> },
    Unsupported { code: IssueCode },
}

/// One source leaf (or container) of a unit, in source traversal order.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Node {
    pub key: ObjectKey,
    /// Paint order within the unit: lower paints first.
    pub z: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_group: Option<ObjectKey>,
    pub rect: RectPt,
    #[serde(default)]
    pub transform: Affine,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip: Option<Clip>,
    pub style: Paint,
    pub data: Payload,
    /// A rendered stand-in for this node and its descendants, when the reader can make one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback: Option<AssetKey>,
}

/// Everything extraction learned about one unit. Owned and immutable once returned.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UnitIR {
    pub info: UnitInfo,
    pub extent_pt: [f64; 2],
    pub objects: Vec<Node>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<AssetKey>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub issues: Vec<Issue>,
}

/// Fidelity of one source leaf. Every selected leaf maps to exactly one of these.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Fidelity {
    Native,
    Approximated { reason: IssueCode },
    Preserved { asset: AssetKey },
    Excluded { reason: IssueCode },
}

/// How a unit is converted. Automatic is deterministic; AI is a separate isolated draft.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    #[default]
    Auto,
    Ai,
}

/// Editable native objects or one preserved page image.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Conversion {
    #[default]
    Editable,
    Image,
}

/// One selected unit with its per-unit choices.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnitSpec {
    pub key: UnitKey,
    #[serde(default)]
    pub mode: Mode,
    #[serde(default)]
    pub conversion: Conversion,
    #[serde(default)]
    pub ocr: bool,
    /// Hidden content is excluded unless this unit was individually opted in.
    #[serde(default)]
    pub include_hidden: bool,
}

/// Data options: they decide what content is produced, so changing one reruns extraction.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConvertOptions {
    #[serde(default)]
    pub conversion: Conversion,
    #[serde(default)]
    pub notes: bool,
    #[serde(default)]
    pub ocr: bool,
    #[serde(default)]
    pub include_charts: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SceneMode {
    /// One explicit scene per selected unit.
    #[default]
    Scenes,
    /// Native objects only, no cameras.
    Off,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "mode")]
pub enum Layout {
    /// Units in rows of `columns`, row-major.
    Grid { columns: u32 },
    /// One unit per row.
    Vertical,
}

impl Default for Layout {
    fn default() -> Self {
        Layout::Grid { columns: 4 }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Destination {
    #[default]
    Current,
    New,
}

/// What happens to a drawing whose only replay order is its frames.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FramesPolicy {
    /// Keep the frames as the first N scenes via equivalent cameras.
    #[default]
    Preserve,
    /// Import without scenes.
    NoScenes,
    /// Import into a new drawing.
    NewDrawing,
}

/// Placement and structure options: changing one never reruns extraction or AI.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlanOptions {
    pub units: Vec<UnitSpec>,
    #[serde(default)]
    pub scenes: SceneMode,
    #[serde(default)]
    pub layout: Layout,
    #[serde(default = "default_anchor")]
    pub anchor: [f64; 2],
    #[serde(default)]
    pub notes: bool,
    #[serde(default)]
    pub include_charts: bool,
    #[serde(default)]
    pub destination: Destination,
    #[serde(default)]
    pub frames: FramesPolicy,
}

fn default_anchor() -> [f64; 2] {
    [0.0, 0.0]
}

/// The AI controls of §9. Changing any of them reruns AI units only.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiOptions {
    /// The configured agent's model chosen for this run; empty means the agent's default.
    #[serde(default)]
    pub model: String,
    /// `original`, `clean`, `hand`, or a saved style slug.
    #[serde(default)]
    pub style: String,
    #[serde(default)]
    pub content: ContentPolicy,
    #[serde(default)]
    pub layout: LayoutPolicy,
    /// Bounded to 8,000 characters by the scheduler; longer text is refused, not truncated.
    #[serde(default)]
    pub instructions: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContentPolicy {
    #[default]
    Preserve,
    Simplify,
    Rewrite,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LayoutPolicy {
    #[default]
    Preserve,
    Improve,
    Redesign,
}

/// Four independent option hashes. Each is a SHA-256 over canonical JSON of one option group, so
/// a layout change never reruns AI and an AI change never reruns extraction.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OptionHashes {
    pub data: String,
    pub placement: String,
    pub ai: String,
}

impl OptionHashes {
    pub fn new(convert: &ConvertOptions, plan: &PlanOptions, ai: &AiOptions) -> OptionHashes {
        OptionHashes {
            data: canonical_hash(convert),
            placement: canonical_hash(&PlacementKey::of(plan)),
            ai: canonical_hash(ai),
        }
    }
}

/// The placement-only projection of [`PlanOptions`]: everything except the units themselves.
#[derive(Serialize)]
struct PlacementKey {
    scenes: SceneMode,
    layout: Layout,
    anchor: [f64; 2],
    notes: bool,
    include_charts: bool,
    destination: Destination,
    frames: FramesPolicy,
}

impl PlacementKey {
    fn of(plan: &PlanOptions) -> PlacementKey {
        PlacementKey {
            scenes: plan.scenes,
            layout: plan.layout,
            anchor: plan.anchor,
            notes: plan.notes,
            include_charts: plan.include_charts,
            destination: plan.destination,
            frames: plan.frames,
        }
    }
}

/// SHA-256 hex over the canonical JSON of a value. Field order is fixed by the struct definitions.
pub fn canonical_hash<T: Serialize>(value: &T) -> String {
    let bytes = serde_json::to_vec(value).unwrap_or_default();
    to_hex(&sha2::Sha256::digest(bytes))
}

/// Stable issue codes. Translated to user text at the edge; never persisted as ordinals.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IssueCode {
    FontSubstituted,
    FlattenedGroup,
    MissingRenderer,
    UnreadableText,
    OcrUncertain,
    NotesTooLong,
    StaleFormula,
    TableSplit,
    DependencyMissing,
    UnsupportedProtection,
    BudgetExceeded,
    StaleBase,
    ScopeDenied,
    AiMismatch,
    UnsupportedObject,
    UnsupportedFormat,
    MalformedInput,
    ImportDisabled,
    Cancelled,
    IoFailed,
    CapabilityMissing,
    HiddenExcluded,
    CellTooLarge,
    SourceChanged,
    NotesOmitted,
    Internal,
}

impl IssueCode {
    /// The stable wire name. Matches the serde representation; a test keeps them in step.
    pub fn as_str(self) -> &'static str {
        use IssueCode::*;
        match self {
            FontSubstituted => "font_substituted",
            FlattenedGroup => "flattened_group",
            MissingRenderer => "missing_renderer",
            UnreadableText => "unreadable_text",
            OcrUncertain => "ocr_uncertain",
            NotesTooLong => "notes_too_long",
            StaleFormula => "stale_formula",
            TableSplit => "table_split",
            DependencyMissing => "dependency_missing",
            UnsupportedProtection => "unsupported_protection",
            BudgetExceeded => "budget_exceeded",
            StaleBase => "stale_base",
            ScopeDenied => "scope_denied",
            AiMismatch => "ai_mismatch",
            UnsupportedObject => "unsupported_object",
            UnsupportedFormat => "unsupported_format",
            MalformedInput => "malformed_input",
            ImportDisabled => "import_disabled",
            Cancelled => "cancelled",
            IoFailed => "io_failed",
            CapabilityMissing => "capability_missing",
            HiddenExcluded => "hidden_excluded",
            CellTooLarge => "cell_too_large",
            SourceChanged => "source_changed",
            NotesOmitted => "notes_omitted",
            Internal => "internal",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Info,
    Warn,
    Block,
}

/// One user-visible finding. Counts are exact; `detail` is truncated, never the source itself.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Issue {
    pub code: IssueCode,
    pub severity: Severity,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<UnitKey>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub object: Option<ObjectKey>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<String>,
    #[serde(default = "one_count")]
    pub count: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub detail: String,
}

fn one_count() -> u32 {
    1
}

impl Issue {
    pub fn new(code: IssueCode, severity: Severity) -> Issue {
        Issue {
            code,
            severity,
            unit: None,
            object: None,
            range: None,
            count: 1,
            action: None,
            detail: String::new(),
        }
    }

    pub fn in_unit(mut self, unit: &UnitKey) -> Issue {
        self.unit = Some(unit.clone());
        self
    }

    pub fn on_object(mut self, object: &ObjectKey) -> Issue {
        self.object = Some(object.clone());
        self
    }

    /// Sets the display detail, cut to [`MAX_DETAIL_CHARS`] characters with an ellipsis.
    pub fn with_detail(mut self, detail: &str) -> Issue {
        self.detail = if detail.chars().count() > MAX_DETAIL_CHARS {
            let mut cut: String = detail.chars().take(MAX_DETAIL_CHARS - 1).collect();
            cut.push('…');
            cut
        } else {
            detail.to_owned()
        };
        self
    }
}

/// Why an operation failed. Every variant maps to one stable issue code, so a refusal is always
/// explained and never a blank success.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fault {
    /// The bytes are not a valid instance of what they claim to be.
    Malformed(String),
    /// A known feature this build does not read yet.
    Unsupported(String),
    /// A limit was reached. The operation stops; nothing is silently sampled or truncated.
    Budget(String),
    Cancelled,
    /// The base, generation or source changed since the work started.
    Stale(String),
    /// The host or the scope refused the operation.
    Refused(String),
    /// A helper, renderer or runtime capability is not available.
    Capability(String),
    Io(String),
    Internal(String),
}

impl Fault {
    pub fn code(&self) -> IssueCode {
        match self {
            Fault::Malformed(_) => IssueCode::MalformedInput,
            Fault::Unsupported(_) => IssueCode::UnsupportedFormat,
            Fault::Budget(_) => IssueCode::BudgetExceeded,
            Fault::Cancelled => IssueCode::Cancelled,
            Fault::Stale(_) => IssueCode::StaleBase,
            Fault::Refused(_) => IssueCode::ScopeDenied,
            Fault::Capability(_) => IssueCode::CapabilityMissing,
            Fault::Io(_) => IssueCode::IoFailed,
            Fault::Internal(_) => IssueCode::Internal,
        }
    }

    /// The fault as a blocking issue for a unit or the whole job.
    pub fn to_issue(&self) -> Issue {
        Issue::new(self.code(), Severity::Block).with_detail(&self.to_string())
    }
}

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Fault::Malformed(m) => write!(f, "malformed: {m}"),
            Fault::Unsupported(m) => write!(f, "unsupported: {m}"),
            Fault::Budget(m) => write!(f, "limit reached: {m}"),
            Fault::Cancelled => write!(f, "cancelled"),
            Fault::Stale(m) => write!(f, "stale: {m}"),
            Fault::Refused(m) => write!(f, "refused: {m}"),
            Fault::Capability(m) => write!(f, "capability missing: {m}"),
            Fault::Io(m) => write!(f, "io: {m}"),
            Fault::Internal(m) => write!(f, "internal: {m}"),
        }
    }
}

/// Cooperative cancellation shared by a job and its workers. Cheap to clone.
#[derive(Clone, Debug, Default)]
pub struct CancelFlag(Arc<AtomicBool>);

impl CancelFlag {
    pub fn new() -> CancelFlag {
        CancelFlag::default()
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    pub fn is_set(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

fn is_false(value: &bool) -> bool {
    !*value
}

pub fn to_hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(DIGITS[(byte >> 4) as usize] as char);
        out.push(DIGITS[(byte & 0x0f) as usize] as char);
    }
    out
}

/// Decodes hex of any even length, or `None` for odd length or a non-hex digit.
pub fn from_hex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    text.as_bytes()
        .chunks(2)
        .map(|pair| {
            let hi = (pair[0] as char).to_digit(16)?;
            let lo = (pair[1] as char).to_digit(16)?;
            Some((hi * 16 + lo) as u8)
        })
        .collect()
}
