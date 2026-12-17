//! Intermediate representation for one slide, before lowering into Crtalo elements.
//!
//! These types mirror spec §3.1 names (`Node`, `Payload`, `Paragraphs`) but are local to
//! this leaf. The shared core maps them onto its own `UnitIR` once F00 lands; nothing here
//! references core types or source paths. Coordinates are points, +x right, +y down.

use super::color::Rgba;
use super::transform::Affine;

/// Axis-aligned rectangle in points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// One drawable object. `rect` is the pre-transform local box `(0,0,w,h)`; `transform`
/// maps it into slide points. Apply the transform once, to the rect.
#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    /// Unique within the slide: dotted traversal path such as `0.2.1`.
    pub key: String,
    /// `p:cNvPr/@id` when present. Connector and group references use it.
    pub source_id: Option<u32>,
    pub name: String,
    /// Stable drawing order across the whole slide (source traversal order).
    pub z: u32,
    pub parent_group: Option<String>,
    pub rect: Rect,
    pub transform: Affine,
    /// `cNvPr/@hidden="1"`. Kept for the caller to decide, never silently dropped.
    pub hidden: bool,
    /// Where the object came from. Master and layout decoration is reported separately.
    pub origin: Origin,
    pub payload: Payload,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Origin {
    Slide,
    Layout,
    Master,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Payload {
    /// Auto or preset shape. `text` is present when the shape has a text body.
    Shape(ShapeData),
    /// Custom geometry. Native path lowering is deferred; the source path count is kept for reporting.
    CustomPath { paths: usize, fill: Option<Rgba>, stroke: Option<Stroke> },
    Group,
    /// Connector with stored endpoint references (`stCxn` / `endCxn`): (source shape id, site index).
    Connector {
        preset: String,
        start: Option<(u32, u32)>,
        end: Option<(u32, u32)>,
        stroke: Option<Stroke>,
        /// DrawingML preset dash name (`dash`, `dot`, `solid`, ...), as written.
        dash: Option<String>,
        /// Line-start (OOXML `headEnd`) and line-end (`tailEnd`) arrow type names, as written.
        start_head: Option<String>,
        end_head: Option<String>,
    },
    /// Picture: part name of the image relationship, plus crop fractions `[l, t, r, b]` in 0..1.
    Picture { image_part: Option<String>, crop: [f64; 4] },
    Table(super::tables::Grid),
    Chart(super::charts::ChartSpec),
    /// Anything the reader cannot represent natively, with a stable reason code.
    Unsupported { reason: &'static str },
}

#[derive(Debug, Clone, PartialEq)]
pub struct ShapeData {
    /// Preset geometry name, e.g. `rect`, `roundRect`, `ellipse`. `txBox` for text boxes.
    pub preset: String,
    pub fill: Option<Rgba>,
    pub stroke: Option<Stroke>,
    pub text: Option<Vec<Paragraph>>,
    /// Placeholder type when this shape is a placeholder (`title`, `body`, ...).
    pub placeholder: Option<String>,
    /// Text body orientation (`a:bodyPr/@vert`), for example `vert270`, as written.
    pub vertical: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stroke {
    /// Width in points.
    pub width_pt: f64,
    pub color: Rgba,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Paragraph {
    /// 0-based list level.
    pub level: u8,
    pub align: Option<String>,
    /// Bullet or number prefix, already formatted (for example `• ` or `2. `).
    pub bullet: Option<String>,
    pub runs: Vec<Run>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Run {
    /// Exact source text. `\n` marks an explicit line break (`a:br`).
    pub text: String,
    pub size_pt: Option<f64>,
    pub bold: bool,
    pub italic: bool,
    pub color: Option<Rgba>,
    /// Resolved family name (theme references already applied), or `None` for the default.
    pub family: Option<String>,
}

/// A slide-level result: ordered nodes, notes and reader diagnostics.
#[derive(Debug, Clone, PartialEq)]
pub struct SlideIR {
    pub ordinal: u32,
    pub hidden: bool,
    /// Visible label: title text, else first heading, else `Slide N` (spec §5.1 item 3).
    pub label: String,
    /// Slide size in points.
    pub size_pt: [f64; 2],
    /// Resolved slide background when a solid fill was found on the slide, layout or master.
    pub background: Option<Rgba>,
    pub nodes: Vec<Node>,
    pub notes: Option<String>,
    pub diags: Vec<super::error::Diag>,
}
