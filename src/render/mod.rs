//! Draws a document. Knows nothing about the editor.
pub mod fill;
mod ink;
pub mod overlay;
pub mod tiles;

mod cards;
mod shapes;
pub(crate) use cards::{
    CodeTheme, SPOTLIGHT_DIM, code_theme, code_theme_for, frame_title_color, frame_title_place,
    lane_title_color, lane_title_place,
};
#[cfg(test)]
pub(crate) use ink::ink_builds;
#[allow(unused_imports)]
pub(crate) use ink::{prewarm_ink_step, prewarm_ink_step_at_zoom};
pub(crate) mod text;

use crate::assets::{Assets, Picture};
use crate::geometry::{self, Index, Point};
use crate::scene::{
    Brush, ColorSwap, Document, Element, FillStyle, Hand, Meta, Obscure, Stage, Style, Viewport,
};
use crate::themes::Chrome;
use rune::{Color, El, LineCap, Path, Shape, canvas, el};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;

/// Visual style of a transient presentation click highlight.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PresentationHighlightKind {
    Pulse,
    Glow,
}

/// One active presentation click highlight sampled for a rendered frame.
/// For `Pulse`, `value` is normalized age in `0.0..=1.0`.
/// For `Glow`, `value` is elapsed seconds since the glow began.
#[derive(Clone, Debug, PartialEq)]
pub struct PresentationHighlightSample {
    pub element_id: String,
    pub kind: PresentationHighlightKind,
    pub value: f32,
}

/// Connector-flow and element-effect animation state for one rendered frame. `seconds` is the
/// document time and `clock` maps it to each flow's own local time.
#[derive(Clone, Copy, Debug)]
pub struct FlowFrame<'a> {
    pub seconds: f32,
    pub clock: crate::flow::FlowClock<'a>,
    pub highlights: &'a [PresentationHighlightSample],
    pub effect_clock: Option<crate::effects::EffectClock<'a>>,
    pub triggered_flows: Option<&'a HashMap<String, f32>>,
}

impl<'a> FlowFrame<'a> {
    pub fn new(seconds: f32, clock: crate::flow::FlowClock<'a>) -> Self {
        Self {
            seconds,
            clock,
            highlights: &[],
            effect_clock: None,
            triggered_flows: None,
        }
    }
}

pub struct RenderContext<'a> {
    pub viewport: &'a Viewport,
    pub size: [f32; 2],
    /// The app's theme. The paper decides when the document or caller sets one.
    pub dark: bool,
    pub assets: &'a Assets,
    /// Replaces the document's paper.
    pub paper: Option<&'a str>,
    /// Draw only these elements.
    pub only: Option<&'a HashSet<String>>,
    /// The hand measured for `Hand::Mine`, if one has been saved.
    pub mine: Option<&'a crate::ink::HandProfile>,
    /// How far each Markdown card is scrolled, by element ID. Only the live window sets it, so
    /// exports, replay and headless renders always show the top of a card.
    pub scroll: Option<&'a HashMap<String, f32>>,
    /// The window's theme. Only the interactive window sets it, and the canvas uses it only when
    /// the paper is unset or `auto`. Exports and headless renders leave it None.
    pub canvas: Option<Chrome>,
    /// Build the elements within half a window beyond each edge of the view, so that elements
    /// scrolling in are already drawn. Only the editor's view sets it; exports and every other
    /// caller cull exactly to the window.
    pub overscan: bool,
    /// When set, draw connector flow particles on top of each flowing connector in paint order.
    /// Still exports and `canvas.look` leave this `None`.
    pub flow: Option<FlowFrame<'a>>,
    /// Optional prefix for per-element `rune::memo` keys so two isolated slide layers rendered
    /// simultaneously (e.g. during a `Slide` or `Fade` presentation transition) never collide.
    pub memo_prefix: Option<&'a str>,
}

impl<'a> RenderContext<'a> {
    pub fn new(viewport: &'a Viewport, size: [f32; 2], dark: bool, assets: &'a Assets) -> Self {
        Self {
            viewport,
            size,
            dark,
            assets,
            paper: None,
            only: None,
            mine: None,
            scroll: None,
            canvas: None,
            overscan: false,
            flow: None,
            memo_prefix: None,
        }
    }

    /// Whether the canvas takes its colours from the window's theme rather than from its paper.
    pub fn follows_theme(&self, document: &Document) -> bool {
        self.canvas.is_some() && Self::unset(self.paper.or(document.meta.paper.as_deref()))
    }

    fn unset(paper: Option<&str>) -> bool {
        matches!(paper, None | Some("auto"))
    }

    fn to_screen(&self, p: Point) -> Point {
        let v = self.viewport;
        [p[0] * v.zoom + v.pan_x, p[1] * v.zoom + v.pan_y]
    }
}

/// The colours a drawing is made with. Explicit colours pass through untouched; only `auto` and
/// the parts no colour was given for follow the paper.
#[derive(Clone, Copy, Debug, Hash, PartialEq)]
pub struct Theme {
    pub dark: bool,
    pub ink: Color,
    pub muted: Color,
    pub paper: Color,
    pub panel: Color,
    pub accent: Color,
    pub wash: Color,
    pub border: Color,
}

fn hex(text: &str) -> Color {
    rune::color::hex(text).unwrap_or(Color::BLACK)
}

pub(crate) fn linear_to_srgb(v: f32) -> f32 {
    let v = v.clamp(0.0, 1.0);
    if v <= 0.0031308 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    }
}

pub(crate) fn is_neutral(c: Color) -> bool {
    let r = linear_to_srgb(c.r);
    let g = linear_to_srgb(c.g);
    let b = linear_to_srgb(c.b);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    max - min < 0.08
}

impl Theme {
    pub fn new(document: &Document, context: &RenderContext) -> Self {
        let paper = context.paper.or(document.meta.paper.as_deref());
        match context.canvas {
            Some(chrome) if RenderContext::unset(paper) => Self::from_chrome(&chrome),
            _ => Self::on_paper(paper, context.dark),
        }
    }

    /// The canvas colours of the window's theme.
    pub fn from_chrome(chrome: &Chrome) -> Self {
        Self {
            dark: chrome.dark,
            ink: chrome.ink.color(),
            muted: chrome.muted.color(),
            paper: chrome.paper.color(),
            panel: chrome.panel.color(),
            accent: chrome.accent.color(),
            wash: chrome.wash.color(),
            border: chrome.border.color(),
        }
    }

    pub fn on_paper(paper: Option<&str>, app_dark: bool) -> Self {
        let explicit = paper
            .filter(|p| *p != "auto" && *p != "transparent")
            .map(hex);
        let dark = explicit
            .filter(|p| p.a > 0.5)
            .map_or(app_dark, |p| p.luminance() < 0.18);
        let base = if dark { "#18161f" } else { "#f9f8fd" };
        let ink = hex(if dark { "#f0eef8" } else { "#282839" });
        let muted = hex(if dark { "#b8b2ca" } else { "#656378" });
        let resolved_paper = match paper {
            Some("transparent") => Color::TRANSPARENT,
            _ => explicit.unwrap_or_else(|| hex(base)),
        };
        let panel = hex(if dark { "#282530" } else { "#ffffff" });
        let crtalo = crate::themes::Chrome::crtalo(dark);
        let (accent, wash, border) = if let Some(p) = explicit {
            let accent = crtalo.accent.color();
            (accent, accent.mix(p, 0.78), ink.mix(p, 0.82))
        } else {
            (
                crtalo.accent.color(),
                crtalo.wash.color(),
                crtalo.border.color(),
            )
        };
        Self {
            dark,
            ink,
            muted,
            paper: resolved_paper,
            panel,
            accent,
            wash,
            border,
        }
    }

    /// WCAG 2.1 contrast ratio between two colours, from 1.0 to 21.0.
    pub fn contrast_ratio(a: Color, b: Color) -> f32 {
        let la = a.luminance();
        let lb = b.luminance();
        (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
    }

    /// Alpha-composites `fg` over `bg` using `fg.a`.
    pub fn composite_over(fg: Color, bg: Color) -> Color {
        if fg.a >= 1.0 {
            fg.alpha(1.0)
        } else if fg.a <= 0.0 {
            bg
        } else {
            bg.mix(fg.alpha(1.0), fg.a)
        }
    }

    /// A document colour.
    pub fn color(&self, text: &str) -> Color {
        match text {
            "transparent" => Color::TRANSPARENT,
            "auto" => self.ink,
            _ => rune::color::hex(text).unwrap_or(self.ink),
        }
    }

    /// The fill of an area element. `auto` is a plain surface.
    pub fn fill(&self, e: &Element) -> Color {
        match e.style.fill.as_str() {
            "auto" => self.panel,
            fill => self.color(fill),
        }
    }

    /// Readable ink on a colour.
    pub fn on(&self, surface: Color) -> Color {
        if surface.a < 0.1 {
            return self.ink;
        }
        let base = if self.paper.a > 0.5 {
            self.paper
        } else if self.dark {
            Color::BLACK
        } else {
            Color::WHITE
        };
        let effective_bg = Self::composite_over(surface, base);
        if Self::contrast_ratio(self.ink, effective_bg) >= 4.5 {
            return self.ink;
        }
        let dark_ink = hex("#282839");
        let light_ink = Color::WHITE;
        if Self::contrast_ratio(dark_ink, effective_bg)
            >= Self::contrast_ratio(light_ink, effective_bg)
        {
            dark_ink
        } else {
            light_ink
        }
    }

    /// Ensures `fg` has at least `min_ratio` contrast against `bg`, preserving hue for chromatic
    /// colours or falling back to `self.on(bg)` for neutral colours.
    pub fn ensure_contrast(&self, fg: Color, bg: Color, min_ratio: f32) -> Color {
        if fg.a <= 0.0 {
            return fg;
        }
        let eff = Self::composite_over(fg, bg);
        if Self::contrast_ratio(eff, bg) >= min_ratio {
            return fg;
        }
        if is_neutral(fg) {
            return self.on(bg).alpha(fg.a);
        }
        let target = if bg.luminance() < 0.3 {
            Color::WHITE
        } else {
            Color::BLACK
        };
        let mut c = fg;
        for _ in 0..24 {
            c = c.mix(target.alpha(fg.a), 0.15);
            if Self::contrast_ratio(Self::composite_over(c, bg), bg) >= min_ratio {
                return c;
            }
        }
        self.on(bg).alpha(fg.a)
    }

    /// Header background fill for a table element.
    pub fn table_header(&self, e: &Element) -> Color {
        if e.style.fill_style == FillStyle::None {
            Color::TRANSPARENT
        } else if e.style.fill == "auto" {
            self.wash
        } else {
            self.color(&e.style.fill)
        }
    }

    /// Gridline / border stroke colour for a table element.
    pub fn table_rule(&self, e: &Element) -> Color {
        if e.style.stroke == "auto" {
            self.border
        } else {
            self.ensure_contrast(self.color(&e.style.stroke), self.panel, 2.5)
        }
    }

    /// Text colour for a table cell, ensuring legibility against the header or panel surface.
    pub fn table_cell_text(&self, e: &Element, heading: bool, header: Color) -> Color {
        let surface = if heading && header.a > 0.1 {
            Self::composite_over(header, self.panel)
        } else {
            self.panel
        };
        match e.style.text_color.as_deref() {
            None | Some("auto") => self.on(surface),
            Some(explicit) => self.ensure_contrast(self.color(explicit), surface, 4.5),
        }
    }

    /// Header band fill for a swimlane element.
    pub fn lane_band(&self, e: &Element) -> Color {
        if e.style.fill_style == FillStyle::None {
            Color::TRANSPARENT
        } else if e.style.fill == "auto" {
            self.wash
        } else {
            self.color(&e.style.fill)
        }
    }

    /// Outline stroke colour for a swimlane element.
    pub fn lane_stroke(&self, e: &Element) -> Color {
        if e.style.stroke == "auto" {
            self.border
        } else {
            self.color(&e.style.stroke)
        }
    }

    /// The colour of an element's own text.
    pub fn label(&self, e: &Element) -> Color {
        if let Some(color) = &e.style.text_color {
            return self.color(color);
        }
        match e.kind.as_str() {
            "text" => self.color(&e.style.stroke),
            "line" | "arrow" => self.ink,
            _ => match e.style.fill_style {
                FillStyle::Solid => self.on(self.fill(e)),
                FillStyle::None => self.ink,
                // Half of the paper shows through.
                _ => {
                    let fill = self.fill(e);
                    self.on(fill.alpha(fill.a * 0.4))
                }
            },
        }
    }
}

/// From world coordinates to points inside an element's wrapper.
struct Local {
    origin: Point,
    zoom: f32,
    size: [f32; 2],
    /// A Markdown card's scroll in world units, clamped to its content. None where a card is
    /// not scrolled in the window: exports, replay and headless renders.
    scroll: Option<f32>,
    /// Why a chart's link to a table does not resolve, so the chart draws an error card that says so.
    link_error: Option<String>,
    /// Drawn in world units under a view box, so that the zoom sizes the wrapper and the drawing
    /// does not depend on it. See `ink::zoom_free`.
    unit: bool,
    /// Discrete detail tier for freehand ink (`0` = full detail for `zoom > 0.5`, `1` = coarse
    /// zoomed-out detail for `zoom <= 0.5`).
    lod: u8,
    /// When rendering into a spatial tile, the tile's padded world rectangle `[x0, y0, x1, y1]`,
    /// used to skip expanded chart/timeline sub-elements wholly outside this tile.
    tile_world: Option<[f32; 4]>,
    /// The same tile rectangle expressed in this `Local`'s coordinates, used to cull individual
    /// ink areas and polyline segments wholly outside this tile.
    tile_clip: Option<[f32; 4]>,
    /// The opacity the ink paints itself, from [`ink::opacity_split`]: a freehand stroke that
    /// bakes its own opacity has it here, and every other drawing has one, since its wrapper
    /// applies the opacity once.
    fade: f32,
}

impl Local {
    fn at(&self, p: Point) -> Point {
        [
            (p[0] - self.origin[0]) * self.zoom,
            (p[1] - self.origin[1]) * self.zoom,
        ]
    }
    fn all(&self, points: &[Point]) -> Vec<Point> {
        points.iter().map(|p| self.at(*p)).collect()
    }
}

#[cfg(test)]
thread_local! {
    /// Elements drawn rather than reused.
    static DRAWN: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Charts and timelines whose parts were expanded rather than reused.
    static EXPANDED_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Most expanded charts, timelines, diagrams, shapes and UML blocks kept at once. A source
/// element is parsed and laid out again only when its source, box, style, theme, reveal or the
/// drawing's own version changes, so a window that redraws while a pen moves reuses every
/// unchanged expansion.
const EXPANDED_LIMIT: usize = 1024;

#[derive(Default)]
struct ExpandedCache {
    map: HashMap<u64, Rc<Vec<Element>>>,
    order: VecDeque<u64>,
}

thread_local! {
    static EXPANDED: RefCell<ExpandedCache> = RefCell::default();
}

/// The expanded children under `key`, built once and reused until any of its inputs change.
/// Bounded: evicts the oldest half when full so hot entries stay warm.
fn expanded(key: u64, build: impl FnOnce() -> Vec<Element>) -> Rc<Vec<Element>> {
    if let Some(found) = EXPANDED.with_borrow(|cache| cache.map.get(&key).cloned()) {
        return found;
    }
    let built = Rc::new(build());
    EXPANDED.with_borrow_mut(|cache| {
        if !cache.map.contains_key(&key) {
            if cache.map.len() >= EXPANDED_LIMIT {
                let drop_n = EXPANDED_LIMIT / 2;
                for _ in 0..drop_n {
                    if let Some(old) = cache.order.pop_front() {
                        cache.map.remove(&old);
                    }
                }
            }
            cache.order.push_back(key);
            cache.map.insert(key, built.clone());
        }
    });
    built
}

/// What an expansion depends on: the element's own fields (the fingerprint), where it sits,
/// its opacity (which its children bake in), the active theme paper/ink/darkness, a chart's
/// link error and the document's version.
fn expanded_key(e: &Element, theme: &Theme, version: u32, link_error: Option<&str>) -> u64 {
    let mut key = DefaultHasher::new();
    fingerprint(e, &mut key);
    [e.x, e.y].map(f32::to_bits).hash(&mut key);
    e.style.opacity.to_bits().hash(&mut key);
    theme.paper.hash(&mut key);
    theme.ink.hash(&mut key);
    theme.panel.hash(&mut key);
    theme.wash.hash(&mut key);
    theme.dark.hash(&mut key);
    link_error.hash(&mut key);
    version.hash(&mut key);
    key.finish()
}

/// Whether an element lays colour down under the ink: a highlighter stroke, a hatch or marker
/// fill, a fill with no outline of its own (the fill tool's areas, or a closed stroke whose line is
/// clear or zero wide), or anything in the colour or shade stages. The highlighter is see-through
/// and sits under the pen work; a marker stroke is opaque and is drawn in order like the ink. A
/// flat fill must never cover an outline drawn before it, so these are painted first.
pub(super) fn is_wash(e: &Element) -> bool {
    if e.source
        .as_ref()
        .is_some_and(|s| s.format == "crtalo-replay")
    {
        return e.stage == Some(Stage::Colour);
    }
    matches!(e.brush, Some(Brush::Highlighter))
        || matches!(e.style.fill_style, FillStyle::Hatch | FillStyle::Marker)
        || fill_only(e)
        || matches!(e.stage, Some(Stage::Colour | Stage::Shade))
}

/// A closed area with a fill and no visible outline.
fn fill_only(e: &Element) -> bool {
    e.closed
        && geometry::has_fill(e, 2)
        && (e.style.stroke_width <= 0.0 || e.style.stroke == "transparent")
}

/// The order elements are painted in: washes first, then everything else. Each group keeps
/// document order (and a frame still comes before the elements inside it), so ink always lands on
/// top of colour. A frame is an ordinary object in that order: bring it to front and it lies over
/// a picture or shape beneath it, as the stack says.
pub(crate) fn paint_order(document: &Document) -> Vec<usize> {
    let order = geometry::draw_order(document);
    // The cursor is an overlay, not a wash. Otherwise an already-finished opaque shape can
    // cover its nib and make the visible end of the pen appear far from the stroke head.
    let mut back = Vec::with_capacity(order.len());
    let mut front = Vec::with_capacity(order.len());
    let mut cursor = Vec::new();
    for i in order {
        let e = &document.elements[i];
        if replay_cursor(e) {
            cursor.push(i);
        } else if e.kind != "frame" && is_wash(e) && !in_frame(document, e) {
            back.push(i);
        } else {
            front.push(i);
        }
    }
    back.extend(front);
    back.extend(cursor);
    back
}

/// Whether the element sits directly in a frame. Colour in a frame is painted with that frame,
/// after it, so the frame's own fill cannot cover the colour.
fn in_frame(document: &Document, e: &Element) -> bool {
    e.parent.as_deref().is_some_and(|parent| {
        document
            .elements
            .iter()
            .any(|f| f.kind == "frame" && f.id == parent)
    })
}

fn replay_cursor(e: &Element) -> bool {
    e.source
        .as_ref()
        .is_some_and(|s| s.format == "crtalo-replay-cursor")
}

/// The visible shaft of `e` (the connector's route cut back behind its arrowheads), ready for
/// sampling by the flow engine.
pub(crate) fn connector_flow_path(index: &Index, e: &Element) -> crate::flow::FlowPath {
    if !geometry::is_connector(e) {
        return crate::flow::FlowPath::default();
    }
    let base = geometry::arrow_points_with(index, e);
    if base.len() < 2 {
        return crate::flow::FlowPath::default();
    }
    let heads = geometry::heads(e);
    let mut back = base.clone();
    back.reverse();
    let ends = [
        geometry::element_head(e, heads[0], &back),
        geometry::element_head(e, heads[1], &base),
    ];
    let shaft = geometry::connector_shaft(&base, heads, [ends[0].trim, ends[1].trim]);
    crate::flow::FlowPath::new(&shaft)
}

/// The colour of a connector's flow particles: the flow's own colour (resolving `$token`) or the
/// connector's stroke when absent.
pub(crate) fn flow_color(
    document: &Document,
    theme: &Theme,
    stroke: &str,
    flow: &crate::scene::Flow,
) -> Color {
    let raw = match flow.color.as_deref() {
        Some(value) if value.starts_with('$') => {
            crate::components::resolve_color(document, value).unwrap_or_else(|_| stroke.to_owned())
        }
        Some(value) => value.to_owned(),
        None => stroke.to_owned(),
    };
    theme.color(&raw)
}

/// Resolve an optional `#rrggbb` or `$token` colour string against the document and theme.
pub(crate) fn resolve_optional_color(
    document: &Document,
    theme: &Theme,
    value: Option<&str>,
) -> Option<Color> {
    let value = value?;
    let raw = if value.starts_with('$') {
        crate::components::resolve_color(document, value).ok()?
    } else {
        value.to_owned()
    };
    Some(theme.color(&raw))
}

fn lerp_color(a: Color, b: Color, t: f32) -> Color {
    let t = if t.is_finite() {
        t.clamp(0.0, 1.0)
    } else {
        0.0
    };
    Color {
        r: a.r + (b.r - a.r) * t,
        g: a.g + (b.g - a.g) * t,
        b: a.b + (b.b - a.b) * t,
        a: a.a + (b.a - a.a) * t,
    }
}

/// Batching accumulator for flow and effect primitives from one or many elements. Fills are one
/// compound path per colour/alpha bucket; polylines are round-capped segments.
#[derive(Default)]
pub(crate) struct FlowShapes {
    fills: BTreeMap<u64, (Color, Vec<Vec<Point>>)>,
    polylines: Vec<(Vec<Point>, Color, f32)>,
}

fn flow_color_key(color: Color) -> u64 {
    let mut hash = DefaultHasher::new();
    color.r.to_bits().hash(&mut hash);
    color.g.to_bits().hash(&mut hash);
    color.b.to_bits().hash(&mut hash);
    let alpha_q = (color.a.clamp(0.0, 1.0) * 16.0).round() as u8;
    alpha_q.hash(&mut hash);
    hash.finish()
}

/// A small circle polygon in output coordinates.
fn flow_circle(center: Point, radius: f32) -> Vec<Point> {
    const SEGMENTS: usize = 10;
    let mut points = Vec::with_capacity(SEGMENTS);
    for index in 0..SEGMENTS {
        let angle = index as f32 * std::f32::consts::TAU / SEGMENTS as f32;
        points.push([
            center[0] + angle.cos() * radius,
            center[1] + angle.sin() * radius,
        ]);
    }
    points
}

impl FlowShapes {
    pub(crate) fn is_empty(&self) -> bool {
        self.fills.is_empty() && self.polylines.is_empty()
    }

    /// Add precomputed `FlowPrimitive`s (shared by connector flows, element effects, and click
    /// highlights).
    pub(crate) fn add_primitives(
        &mut self,
        primitives: &[crate::flow::FlowPrimitive],
        start_color: Color,
        end_color: Option<Color>,
        opacity: f32,
        zoom: f32,
        map: impl Fn(Point) -> Point,
    ) {
        if primitives.is_empty() {
            return;
        }
        let opacity = if opacity.is_finite() {
            opacity.clamp(0.0, 1.0)
        } else {
            1.0
        };
        let zoom = if zoom.is_finite() && zoom > 0.0 {
            zoom
        } else {
            1.0
        };
        for primitive in primitives {
            match primitive {
                crate::flow::FlowPrimitive::Circle {
                    at,
                    radius,
                    alpha,
                    t_color,
                } => {
                    let base = match end_color {
                        Some(end) => lerp_color(start_color, end, *t_color),
                        None => start_color,
                    };
                    let a = (base.a * alpha * opacity).clamp(0.0, 1.0);
                    if a <= 0.002 {
                        continue;
                    }
                    let center = map(*at);
                    let r = radius * zoom;
                    if !center.iter().all(|v| v.is_finite()) || !r.is_finite() || r <= 0.0 {
                        continue;
                    }
                    let color = base.alpha(a);
                    let key = flow_color_key(color);
                    let entry = self.fills.entry(key).or_insert_with(|| (color, Vec::new()));
                    entry.1.push(flow_circle(center, r.max(0.25)));
                }
                crate::flow::FlowPrimitive::Polyline {
                    points,
                    width,
                    alpha,
                    t_color,
                } => {
                    if points.len() < 2 {
                        continue;
                    }
                    let base = match end_color {
                        Some(end) => lerp_color(start_color, end, *t_color),
                        None => start_color,
                    };
                    let a = (base.a * alpha * opacity).clamp(0.0, 1.0);
                    if a <= 0.002 {
                        continue;
                    }
                    let w = (width * zoom).max(0.5);
                    if !w.is_finite() {
                        continue;
                    }
                    let mut mapped = Vec::with_capacity(points.len());
                    let mut valid = true;
                    for p in points {
                        let m = map(*p);
                        if !m.iter().all(|v| v.is_finite()) {
                            valid = false;
                            break;
                        }
                        mapped.push(m);
                    }
                    if valid && mapped.len() >= 2 {
                        self.polylines.push((mapped, base.alpha(a), w));
                    }
                }
                crate::flow::FlowPrimitive::Polygon {
                    points,
                    alpha,
                    t_color,
                } => {
                    if points.len() < 3 {
                        continue;
                    }
                    let base = match end_color {
                        Some(end) => lerp_color(start_color, end, *t_color),
                        None => start_color,
                    };
                    let a = (base.a * alpha * opacity).clamp(0.0, 1.0);
                    if a <= 0.002 {
                        continue;
                    }
                    let mut mapped = Vec::with_capacity(points.len());
                    let mut valid = true;
                    for p in points {
                        let m = map(*p);
                        if !m.iter().all(|v| v.is_finite()) {
                            valid = false;
                            break;
                        }
                        mapped.push(m);
                    }
                    if valid && mapped.len() >= 3 {
                        let color = base.alpha(a);
                        let key = flow_color_key(color);
                        let entry = self.fills.entry(key).or_insert_with(|| (color, Vec::new()));
                        entry.1.push(mapped);
                    }
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn add_particles(
        &mut self,
        document: &Document,
        theme: &Theme,
        flow: &crate::scene::Flow,
        stroke: &str,
        opacity: f32,
        path: &crate::flow::FlowPath,
        seconds: f32,
        stroke_width: f32,
        zoom: f32,
        map: impl Fn(Point) -> Point,
    ) {
        let primitives = crate::flow::primitives(path, flow, stroke_width, seconds);
        if primitives.is_empty() {
            return;
        }
        let start = flow_color(document, theme, stroke, flow);
        let end = resolve_optional_color(document, theme, flow.end_color.as_deref());
        if start.a <= 0.0 && end.is_none_or(|c| c.a <= 0.0) {
            return;
        }
        self.add_primitives(&primitives, start, end, opacity, zoom, map);
    }

    pub(crate) fn shape(self, mut shape: Shape) -> Shape {
        for (_, (color, polygons)) in self.fills {
            let mut path = Path::new();
            for polygon in polygons {
                path = path.polygon(polygon);
            }
            shape = shape.fill_path(&path, color);
        }
        for (points, color, width) in self.polylines {
            for pair in points.windows(2) {
                shape = shape.line(pair[0], pair[1], width, LineCap::Round, color);
            }
        }
        shape
    }
}

/// The flow particles of one connector as a small canvas positioned at their bounds in `map`'s
/// output space. `None` when the connector has no flow, is not running at this frame, or its
/// particles would be empty.
#[allow(clippy::too_many_arguments)]
pub(crate) fn flow_element(
    document: &Document,
    index: &Index,
    theme: &Theme,
    e: &Element,
    frame: FlowFrame<'_>,
    zoom: f32,
    key: String,
    map: impl Fn(Point) -> Point,
) -> Option<El> {
    let flow = e.style.flow.as_ref()?;
    if !geometry::is_connector(e) {
        return None;
    }
    let seconds = crate::flow::flow_time_for(&e.id, flow, &frame.clock, frame.seconds)?;
    let path = connector_flow_path(index, e);
    if path.length <= 0.0 || !path.length.is_finite() {
        return None;
    }
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for point in &path.points {
        min_x = min_x.min(point[0]);
        min_y = min_y.min(point[1]);
        max_x = max_x.max(point[0]);
        max_y = max_y.max(point[1]);
    }
    if !min_x.is_finite() || !min_y.is_finite() || !max_x.is_finite() || !max_y.is_finite() {
        return None;
    }
    let stroke_width = if e.style.stroke_width.is_finite() {
        e.style.stroke_width.max(0.0)
    } else {
        2.0
    };
    let pulse_mult = 1.0 + 0.5 * flow.width_pulse.clamp(0.0, 1.0);
    let look_mult = match flow.look {
        crate::scene::FlowLook::Glow => 2.4,
        crate::scene::FlowLook::Beam => 1.55,
        crate::scene::FlowLook::Chevrons => 1.4,
        _ => 1.0,
    };
    let pad = flow.size.max(0.0) * stroke_width * 0.5 * pulse_mult * look_mult + stroke_width + 2.0;
    let corners = [
        map([min_x - pad, min_y - pad]),
        map([max_x + pad, min_y - pad]),
        map([max_x + pad, max_y + pad]),
        map([min_x - pad, max_y + pad]),
    ];
    let mut ox = f32::INFINITY;
    let mut oy = f32::INFINITY;
    let mut ex = f32::NEG_INFINITY;
    let mut ey = f32::NEG_INFINITY;
    for corner in corners {
        if !corner.iter().all(|v| v.is_finite()) {
            return None;
        }
        ox = ox.min(corner[0]);
        oy = oy.min(corner[1]);
        ex = ex.max(corner[0]);
        ey = ey.max(corner[1]);
    }
    let mut shapes = FlowShapes::default();
    shapes.add_particles(
        document,
        theme,
        flow,
        &e.style.stroke,
        e.style.opacity,
        &path,
        seconds,
        stroke_width,
        zoom,
        |point| {
            let mapped = map(point);
            [mapped[0] - ox, mapped[1] - oy]
        },
    );
    if shapes.is_empty() {
        return None;
    }
    let width = (ex - ox).max(1.0);
    let height = (ey - oy).max(1.0);
    Some(
        canvas(shapes.shape(Shape::new()))
            .key(key)
            .absolute(ox, oy)
            .size(width, height)
            .pixel_snap(false),
    )
}

/// Colour for an effect or presentation click highlight: explicit override if present, else the
/// element's stroke colour (falling back to the theme accent if the stroke matches the paper).
pub(crate) fn highlight_color(
    document: &Document,
    theme: &Theme,
    stroke: &str,
    custom: Option<&str>,
) -> Color {
    if let Some(c) = resolve_optional_color(document, theme, custom) {
        return c;
    }
    let resolved = theme.color(stroke);
    let paper = theme.paper;
    let diff = (resolved.r - paper.r).abs()
        + (resolved.g - paper.g).abs()
        + (resolved.b - paper.b).abs();
    if resolved.a <= 0.05 || diff < 0.08 {
        theme.accent
    } else {
        resolved
    }
}

/// Arrival ages (seconds since the last particle reached `target_id`) from bound incoming
/// connectors that are currently flowing.
fn incoming_arrivals(
    index: &Index,
    document: &Document,
    target_id: &str,
    frame: FlowFrame<'_>,
) -> Vec<f32> {
    let mut arrivals = Vec::new();
    for other in &document.elements {
        if other.hidden || !geometry::is_connector(other) {
            continue;
        }
        let Some(flow) = other.style.flow.as_ref() else {
            continue;
        };
        if other.bindings.as_ref().and_then(|b| b.end_id.as_deref()) != Some(target_id) {
            continue;
        }
        let Some(flow_t) =
            crate::flow::flow_time_for(&other.id, flow, &frame.clock, frame.seconds)
        else {
            continue;
        };
        let path = connector_flow_path(index, other);
        if let Some(since) = crate::flow::since_last_arrival(path.length, flow, flow_t) {
            arrivals.push(since);
        }
    }
    arrivals
}

/// Compute screen-space bounding box covering a list of world-space `FlowPrimitive`s.
pub(crate) fn primitives_canvas(
    primitives: &[crate::flow::FlowPrimitive],
    start_color: Color,
    end_color: Option<Color>,
    opacity: f32,
    zoom: f32,
    key: String,
    map: impl Fn(Point) -> Point,
) -> Option<El> {
    if primitives.is_empty() {
        return None;
    }
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for prim in primitives {
        match prim {
            crate::flow::FlowPrimitive::Circle { at, radius, .. } => {
                let r = radius.max(0.0);
                min_x = min_x.min(at[0] - r);
                min_y = min_y.min(at[1] - r);
                max_x = max_x.max(at[0] + r);
                max_y = max_y.max(at[1] + r);
            }
            crate::flow::FlowPrimitive::Polyline { points, width, .. } => {
                let half = width.max(0.0) * 0.5 + 1.0;
                for p in points {
                    min_x = min_x.min(p[0] - half);
                    min_y = min_y.min(p[1] - half);
                    max_x = max_x.max(p[0] + half);
                    max_y = max_y.max(p[1] + half);
                }
            }
            crate::flow::FlowPrimitive::Polygon { points, .. } => {
                for p in points {
                    min_x = min_x.min(p[0]);
                    min_y = min_y.min(p[1]);
                    max_x = max_x.max(p[0]);
                    max_y = max_y.max(p[1]);
                }
            }
        }
    }
    if !min_x.is_finite() || !min_y.is_finite() || !max_x.is_finite() || !max_y.is_finite() {
        return None;
    }
    let pad = 4.0 / zoom.max(1e-4);
    let corners = [
        map([min_x - pad, min_y - pad]),
        map([max_x + pad, min_y - pad]),
        map([max_x + pad, max_y + pad]),
        map([min_x - pad, max_y + pad]),
    ];
    let mut ox = f32::INFINITY;
    let mut oy = f32::INFINITY;
    let mut ex = f32::NEG_INFINITY;
    let mut ey = f32::NEG_INFINITY;
    for corner in corners {
        if !corner.iter().all(|v| v.is_finite()) {
            return None;
        }
        ox = ox.min(corner[0]);
        oy = oy.min(corner[1]);
        ex = ex.max(corner[0]);
        ey = ey.max(corner[1]);
    }
    let mut shapes = FlowShapes::default();
    shapes.add_primitives(primitives, start_color, end_color, opacity, zoom, |point| {
        let mapped = map(point);
        [mapped[0] - ox, mapped[1] - oy]
    });
    if shapes.is_empty() {
        return None;
    }
    let width = (ex - ox).max(1.0);
    let height = (ey - oy).max(1.0);
    Some(
        canvas(shapes.shape(Shape::new()))
            .key(key)
            .absolute(ox, oy)
            .size(width, height)
            .pixel_snap(false),
    )
}

/// One-shot `FlowLook::Pulse` overlay along a connector triggered by clicking its source node.
#[allow(clippy::too_many_arguments)]
fn triggered_flow_element(
    document: &Document,
    index: &Index,
    theme: &Theme,
    e: &Element,
    elapsed: f32,
    zoom: f32,
    key: String,
    map: impl Fn(Point) -> Point,
) -> Option<El> {
    if !geometry::is_connector(e) || !elapsed.is_finite() || elapsed < 0.0 {
        return None;
    }
    let flow = e.style.flow.as_ref()?;
    let path = connector_flow_path(index, e);
    if path.length <= 0.0 || !path.length.is_finite() {
        return None;
    }
    let speed = if flow.speed.is_finite() && flow.speed > 0.0 {
        flow.speed
    } else {
        120.0
    };
    let duration = path.length / speed + 0.4;
    if elapsed > duration {
        return None;
    }
    let mut one_shot = flow.clone();
    one_shot.look = crate::scene::FlowLook::Pulse;
    one_shot.delay = 0.0;
    one_shot.scenes.clear();
    let stroke_width = if e.style.stroke_width.is_finite() {
        e.style.stroke_width.max(0.0)
    } else {
        2.0
    };
    let primitives = crate::flow::primitives(&path, &one_shot, stroke_width, elapsed);
    let start_color = flow_color(document, theme, &e.style.stroke, &one_shot);
    let end_color = resolve_optional_color(document, theme, one_shot.end_color.as_deref());
    primitives_canvas(
        &primitives,
        start_color,
        end_color,
        e.style.opacity,
        zoom,
        key,
        map,
    )
}

/// Draw a `Trace` effect's progressive stroke prefix and leading dot.
pub(crate) fn trace_canvas(
    sample: &crate::effects::TraceSample,
    color: Color,
    stroke_width: f32,
    opacity: f32,
    zoom: f32,
    key: String,
    map: impl Fn(Point) -> Point,
) -> Option<El> {
    if sample.opacity <= 0.002 || sample.strokes.is_empty() {
        return None;
    }
    let mut prims = Vec::with_capacity(sample.strokes.len() + 1);
    for stroke in &sample.strokes {
        if stroke.len() >= 2 {
            prims.push(crate::flow::FlowPrimitive::Polyline {
                points: stroke.clone(),
                width: stroke_width.max(1.5),
                alpha: sample.opacity,
                t_color: 0.0,
            });
        }
    }
    if let Some(tip) = sample.tip {
        prims.push(crate::flow::FlowPrimitive::Circle {
            at: tip,
            radius: (stroke_width * 1.4).max(3.0),
            alpha: sample.opacity,
            t_color: 0.0,
        });
    }
    primitives_canvas(&prims, color, None, opacity, zoom, key, map)
}

/// Draw every visible element onto `root`, in painting order.
pub fn document(mut root: El, document: &Document, context: &RenderContext) -> El {
    let theme = Theme::new(document, context);
    let index = Index::new(document);
    let zoom = context.viewport.zoom;
    let margin = if context.overscan {
        [context.size[0] * 0.5, context.size[1] * 0.5]
    } else {
        [0.0; 2]
    };
    for i in paint_order(document) {
        let stored = &document.elements[i];
        let cursor = replay_cursor(stored);
        let replay_source = stored
            .source
            .as_ref()
            .filter(|s| s.format == "crtalo-replay");
        let filtered = context.only.is_some_and(|only| {
            !only.contains(&stored.id)
                && !cursor
                && replay_source.is_none_or(|s| !only.contains(&s.text))
        });
        // A scene is a camera target for the replay, never ink.
        if stored.hidden || filtered || stored.kind == "scene" {
            continue;
        }
        // Cull on cheap bounds before the expensive work: a chart's link is parsed, a pin is
        // placed against the mark it keeps, and a path is built from its bindings. Only paths
        // have no cheap box that stands in for their strokes.
        let mut known = None;
        if !stored.pin
            && let Some(kind) = crate::source_element::of(stored)
        {
            let bounds = kind.reach(stored);
            if culled(context, margin, fringe(bounds, zoom)) {
                continue;
            }
            if kind.kind() != "chart" {
                known = Some(bounds);
            }
        } else if !stored.pin && !geometry::is_path(stored) {
            // The strokes are not read for anything that is not a path, so this is the exact
            // answer for a fraction of the cost of building them.
            let bounds = geometry::painted_bounds(stored, &[]);
            if culled(context, margin, fringe(bounds, zoom)) {
                continue;
            }
            known = Some(bounds);
        } else if stored.kind == "freehand"
            && !stored.pin
            && stored.d.is_none()
            && let Some(bounds) = freehand_cull_bounds(stored)
            && culled(context, margin, fringe(bounds, zoom))
        {
            // A freehand's path, its ink and its ink bounds are all recomputed from its points;
            // skip all of that for a stroke far outside the view.
            continue;
        }
        let (linked, link_error) = match (stored.kind == "chart")
            .then(|| crate::chart::linked(stored, &|id| index.get(id)))
        {
            Some(Ok(resolved)) => (resolved, None),
            Some(Err(message)) => (None, Some(message)),
            None => (None, None),
        };
        let e = linked.as_ref().unwrap_or(stored);
        let resolved_pin = geometry::resolved_pin(&index, e);
        let e = resolved_pin.as_ref();
        let strokes = if geometry::is_path(e) {
            geometry::draw_paths(&index, e)
        } else {
            Vec::new()
        };
        let end_boxes = if geometry::is_connector(e) {
            geometry::connector_end_boxes(&index, e)
        } else {
            [None, None]
        };
        // Only a stored element that is not a path, a pin or a chart reaches here with known
        // bounds, and resolving those changes neither the element nor its box.
        let b = fringe(
            known.unwrap_or_else(|| geometry::painted_bounds(e, &strokes)),
            zoom,
        );
        // Where the element sits on screen now, and how big its wrapper is.
        let [x, y] = context.to_screen([b[0], b[1]]);
        let live_size = [
            ((b[2] - b[0]) * zoom).max(1.0),
            ((b[3] - b[1]) * zoom).max(1.0),
        ];
        if culled(context, margin, b) {
            continue;
        }
        // Freehand ink is drawn in world units, so a zoom change rebuilds nothing for it.
        let unit = ink::zoom_free(e);
        let draw_zoom = if unit { 1.0 } else { zoom };
        let (opacity, fade) = ink::opacity_split(e, &theme);

        // Compute active element effect sample (if any) and presentation click highlights.
        let mut active_effect: Option<(
            &crate::scene::Effect,
            crate::effects::EffectSample,
            crate::effects::EffectGeometry,
        )> = None;
        let matching_highlights: Vec<&PresentationHighlightSample> = match context.flow {
            Some(frame) if !frame.highlights.is_empty() => frame
                .highlights
                .iter()
                .filter(|h| h.element_id == e.id)
                .collect(),
            _ => Vec::new(),
        };
        if let Some(frame) = context.flow
            && let Some(effect_clock) = frame.effect_clock
            && let Some(effect) = e.style.effect.as_ref()
        {
            let arrivals = if effect.trigger == crate::scene::EffectTrigger::Arrival {
                incoming_arrivals(&index, document, &e.id, frame)
            } else {
                Vec::new()
            };
            if let Some(sample) =
                crate::effects::effect_time_for(&e.id, effect, &arrivals, &effect_clock, frame.seconds)
            {
                let geom = crate::effects::EffectGeometry::for_element(&index, e);
                active_effect = Some((effect, sample, geom));
            }
        }

        // Tier B effects: Trace, Boil, Breathe, Float + click-pulse pop scale.
        let mut scale = 1.0_f32;
        let mut offset_y = 0.0_f32;
        let mut boil_clone: Option<Element> = None;
        let mut boil_tag: Option<u64> = None;
        let mut trace_sample_opt: Option<crate::effects::TraceSample> = None;
        if let Some((effect, sample, ref geom)) = active_effect {
            match effect.kind {
                crate::scene::EffectKind::Trace => {
                    trace_sample_opt = Some(crate::effects::trace_sample(geom, effect, sample));
                }
                crate::scene::EffectKind::Boil => {
                    let mut h = DefaultHasher::new();
                    e.id.hash(&mut h);
                    let seed = crate::effects::boil_seed(h.finish(), effect, sample);
                    let frame_idx = seed % 3;
                    let mut cloned = e.clone();
                    cloned.id = format!("{}-boil-{frame_idx}", e.id);
                    let intensity = if effect.intensity.is_finite() {
                        effect.intensity.clamp(0.1, 2.0)
                    } else {
                        1.0
                    };
                    cloned.style.roughness = cloned.style.roughness.max(0.8 * intensity);
                    boil_clone = Some(cloned);
                    boil_tag = Some(seed);
                }
                crate::scene::EffectKind::Breathe => {
                    scale *= crate::effects::breathe_scale(effect, sample);
                }
                crate::scene::EffectKind::Float => {
                    offset_y += crate::effects::float_offset_y(effect, sample) * zoom;
                }
                _ => {}
            }
        }
        for hl in &matching_highlights {
            if hl.kind == PresentationHighlightKind::Pulse {
                scale *= crate::effects::pop_scale(hl.value);
            }
        }

        // Paint Tier A effect overlays and click highlight halos behind/around the element.
        if let Some((effect, sample, ref geom)) = active_effect {
            let prims =
                crate::effects::overlay_primitives(geom, effect, e.style.stroke_width, sample);
            if !prims.is_empty() {
                let start_color =
                    highlight_color(document, &theme, &e.style.stroke, effect.color.as_deref());
                let end_color =
                    resolve_optional_color(document, &theme, effect.end_color.as_deref());
                if let Some(el_fx) = primitives_canvas(
                    &prims,
                    start_color,
                    end_color,
                    e.style.opacity,
                    zoom,
                    format!("fx-{}", e.id),
                    |point| context.to_screen(point),
                ) {
                    root = root.child(el_fx);
                }
            }
        }
        if !matching_highlights.is_empty() {
            let hl_geom = active_effect
                .as_ref()
                .map(|(_, _, g)| g.clone())
                .unwrap_or_else(|| crate::effects::EffectGeometry::for_element(&index, e));
            let hl_color = highlight_color(document, &theme, &e.style.stroke, None);
            for (hl_idx, hl) in matching_highlights.iter().enumerate() {
                let prims = match hl.kind {
                    PresentationHighlightKind::Pulse => {
                        crate::effects::pulse_overlay_primitives(&hl_geom, hl.value)
                    }
                    PresentationHighlightKind::Glow => {
                        crate::effects::glow_overlay_primitives(&hl_geom, hl.value)
                    }
                };
                if let Some(hl_el) = primitives_canvas(
                    &prims,
                    hl_color,
                    None,
                    1.0,
                    zoom,
                    format!("hl-{}-{hl_idx}", e.id),
                    |point| context.to_screen(point),
                ) {
                    root = root.child(hl_el);
                }
            }
        }

        if let Some(ts) = trace_sample_opt {
            let fx_color = active_effect
                .as_ref()
                .map(|(eff, _, _)| {
                    highlight_color(document, &theme, &e.style.stroke, eff.color.as_deref())
                })
                .unwrap_or_else(|| theme.color(&e.style.stroke));
            if let Some(trace_el) = trace_canvas(
                &ts,
                fx_color,
                e.style.stroke_width,
                e.style.opacity,
                zoom,
                format!("trace-{}", e.id),
                |point| context.to_screen(point),
            ) {
                root = root.child(trace_el);
            }
        } else {
            let draw_e = boil_clone.as_ref().unwrap_or(e);
            let local = Local {
                origin: [b[0], b[1]],
                zoom: draw_zoom,
                size: if unit {
                    [(b[2] - b[0]).max(1e-3), (b[3] - b[1]).max(1e-3)]
                } else {
                    live_size
                },
                scroll: markdown_scroll(context, e),
                link_error,
                unit,
                lod: ink::ink_lod(zoom),
                tile_world: None,
                tile_clip: None,
                fade,
            };
            let picture = picture_of(context, e);
            let version = element_version(
                draw_e,
                &theme,
                zoom,
                local.scroll,
                &strokes,
                picture.as_ref().map(|p| &p.processed),
                picture.as_ref().and_then(|p| p.plain.as_ref()),
                document.version,
                context.mine,
            );
            let memo_key = match (context.memo_prefix, boil_tag) {
                (Some(prefix), Some(tag)) => format!("{prefix}-draw-{}-boil-{tag}", e.id),
                (Some(prefix), None) => format!("{prefix}-draw-{}", e.id),
                (None, Some(tag)) => format!("draw-{}-boil-{tag}", e.id),
                (None, None) => format!("draw-{}", e.id),
            };
            let body = rune::memo(memo_key, version, || {
                #[cfg(test)]
                DRAWN.set(DRAWN.get() + 1);
                let body = el().absolute(0.0, 0.0);
                // A unit drawing takes the size its wrapper is, which the zoom sets.
                let body = if unit {
                    body.w_full().h_full()
                } else {
                    body.size(local.size[0], local.size[1])
                };
                body.children(element(
                    &local,
                    draw_e,
                    &theme,
                    &strokes,
                    picture.as_ref(),
                    document.version,
                    context.mine,
                    end_boxes,
                ))
            });
            let draw_w = live_size[0] * scale;
            let draw_h = live_size[1] * scale;
            let draw_x = x - (draw_w - live_size[0]) * 0.5;
            let draw_y = y - (draw_h - live_size[1]) * 0.5 + offset_y;
            root = root.child(
                el().key(format!("element-{}", e.id))
                    .absolute(draw_x, draw_y)
                    .size(draw_w, draw_h)
                    .layer_opacity(opacity)
                    .child(body),
            );
        }
        if let Some(frame) = context.flow {
            if e.style.flow.is_some()
                && let Some(flow_el) = flow_element(
                    document,
                    &index,
                    &theme,
                    e,
                    frame,
                    zoom,
                    format!("flow-{}", e.id),
                    |point| context.to_screen(point),
                )
            {
                root = root.child(flow_el);
            }
            if let Some(triggered) = frame.triggered_flows
                && let Some(&trigger_t) = triggered.get(&e.id)
                && let Some(trig_el) = triggered_flow_element(
                    document,
                    &index,
                    &theme,
                    e,
                    frame.seconds - trigger_t,
                    zoom,
                    format!("trig-flow-{}", e.id),
                    |point| context.to_screen(point),
                )
            {
                root = root.child(trig_el);
            }
        }
    }
    root
}

/// The pictures an image element draws: the processed picture with its obscure regions applied,
/// and when that one is not ready, the unprocessed picture a card may draw with opaque boxes over
/// the regions (never the original pixels of the regions themselves).
#[derive(Clone)]
pub(crate) struct Pictures {
    pub processed: Picture,
    pub plain: Option<Picture>,
}

/// The picture an element draws: only an image reads one, drawn with its colour swaps, at the
/// size its screen box needs and with its obscure regions applied.
fn picture_of(context: &RenderContext, e: &Element) -> Option<Pictures> {
    e.image.as_ref().filter(|_| e.kind == "image").map(|image| {
        image_pictures(
            context.assets,
            &image.asset,
            &image.colors,
            picture_pixels(e, context.viewport.zoom),
            image.natural,
            &image.obscure,
        )
    })
}

/// The processed picture for one asset, plus the unprocessed fallback lookup a card needs while
/// the processed picture is still decoding or failed. With no obscure regions there is no
/// fallback: the processed picture is exactly [`Assets::picture_as`].
pub(crate) fn image_pictures(
    assets: &Assets,
    asset: &str,
    colors: &[ColorSwap],
    px: u32,
    natural: [f32; 2],
    obscure: &[Obscure],
) -> Pictures {
    let processed = assets.picture_fx(asset, colors, px, natural, obscure);
    let plain = (!obscure.is_empty() && !matches!(processed, Picture::Ready(_)))
        .then(|| assets.picture_as(asset, colors, px));
    Pictures { processed, plain }
}

/// The raster size, in pixels, an image element's picture is drawn at for this zoom: its longer
/// side on screen, doubled so high-density screens stay sharp. Only an SVG is rasterized at it.
pub(crate) fn picture_pixels(e: &Element, zoom: f32) -> u32 {
    crate::assets::svg_pixels(e.w.max(e.h) * zoom.max(1e-9) * 2.0)
}

/// The key a tile snapshot holds an image's pictures under: the asset, its colour swaps, its
/// raster size and its obscure regions. Two images of one asset with different colours, sizes or
/// obscure regions are separate pictures.
pub(crate) fn picture_slot(image: &crate::scene::ImageData, px: u32) -> String {
    format!(
        "{}|{:x}|{px}|{:x}",
        image.asset,
        crate::svg_colors::colour_key(&image.colors),
        crate::picture_fx::regions_hash(&image.obscure)
    )
}

/// A world rectangle grown by two screen points, so texture and antialiased seams that are
/// screen-space effects stay inside the element's wrapper even when the viewport is zoomed out.
fn fringe(b: [f32; 4], zoom: f32) -> [f32; 4] {
    let reach = 2.0 / zoom.max(1e-9);
    [b[0] - reach, b[1] - reach, b[2] + reach, b[3] + reach]
}

/// Whether a world rectangle (already grown by [`fringe`]) lies wholly outside the view and
/// its overscan margin.
fn culled(context: &RenderContext, margin: [f32; 2], b: [f32; 4]) -> bool {
    let zoom = context.viewport.zoom;
    let [x, y] = context.to_screen([b[0], b[1]]);
    let size = [
        ((b[2] - b[0]) * zoom).max(1.0),
        ((b[3] - b[1]) * zoom).max(1.0),
    ];
    x > context.size[0] + margin[0]
        || y > context.size[1] + margin[1]
        || x + size[0] < -margin[0]
        || y + size[1] < -margin[1]
}

/// A conservative world bound for a freehand stroke with plain points, used to cull it before
/// its path is built. It is a circle around the element's own centre, so its rotation cannot
/// take any point outside it, grown by more than any brush, hand, taper, overshoot or grain can
/// add. `None` when the points cannot give an answer, so the exact bounds are used instead.
fn freehand_cull_bounds(e: &Element) -> Option<[f32; 4]> {
    // With fewer than two points the path falls back to the element's box, whose corners this
    // point-based circle would not cover.
    if e.points.len() < 2 {
        return None;
    }
    let centre = geometry::centre(e);
    if !centre[0].is_finite() || !centre[1].is_finite() {
        return None;
    }
    let mut furthest: f32 = 0.0;
    for p in &e.points {
        let (x, y) = (e.x + p[0], e.y + p[1]);
        if !x.is_finite() || !y.is_finite() {
            return None;
        }
        furthest = furthest.max((x - centre[0]).abs().max((y - centre[1]).abs()));
    }
    // The diagonal of the square `furthest` measures bounds every rotation of the points; the
    // rest is more than the widest brush's half-width, the loosest hand's wobble and overshoot,
    // and the grain pass can reach past them.
    let reach = furthest * std::f32::consts::SQRT_2 + 200.0 + e.style.stroke_width.abs() * 2.0;
    Some([
        centre[0] - reach,
        centre[1] - reach,
        centre[0] + reach,
        centre[1] + reach,
    ])
}

/// The scroll of a Markdown card in the live window, clamped to its content. None for every other
/// element, and for every card where the caller did not ask for scrolling.
fn markdown_scroll(context: &RenderContext, e: &Element) -> Option<f32> {
    if e.kind != "markdown" {
        return None;
    }
    let scrolls = context.scroll?;
    let raw = scrolls.get(&e.id).copied().unwrap_or(0.0);
    Some(geometry::clamp_markdown_scroll(e, raw))
}

/// Whether an element paints through Rune's pixel path. A cached subtree draws live while any
/// descendant holds pixels (`El::cache`), so a tile containing one cannot be cached whole.
pub(crate) fn is_pixels_element(e: &Element) -> bool {
    e.kind == "image"
}

/// Whether a style colour can join an opaque batch: painted whole, or not at all. Hex colours
/// carry their own alpha; `auto` and any name the parser does not know resolve to the theme's
/// opaque ink or panel, and `transparent` paints nothing. A partly transparent colour needs a
/// layer of its own, so it cannot be merged.
fn opaque_text(text: &str) -> bool {
    rune::color::hex(text).is_none_or(|color| color.a >= 0.999 || color.a <= 0.0)
}

/// Whether every colour a filled or stroked element paints with can join an opaque batch.
fn opaque_paint(style: &Style) -> bool {
    let fill = style.fill_style != FillStyle::Solid || opaque_text(&style.fill);
    let stroke = style.stroke_width <= 0.0 || opaque_text(&style.stroke);
    fill && stroke
}

/// Whether an element can be merged into a tile's shared [`Shape`] canvas without changing a
/// pixel: an opaque vector drawn only with fill and stroke ops, in world points. Anything that
/// needs its own layer, layout, text, image, texture or box shadow renders through
/// [`render_element_into_tile`] instead. When in doubt, this says no.
pub(crate) fn can_batch_vector(e: &Element) -> bool {
    // A faded element, a pinned number and a wash all composite in ways a single opaque canvas
    // cannot reproduce, and a label is laid out as text at the zoom.
    if e.hidden
        || e.pin
        || e.style.opacity < 0.999
        || e.label.is_some()
        || e.connector
            .as_ref()
            .is_some_and(|extras| extras.start_label.is_some() || extras.end_label.is_some())
    {
        return false;
    }
    // An image is pixels; a hatch or marker fill is its own pass; a wash paints under the ink.
    if is_pixels_element(e)
        || matches!(e.style.fill_style, FillStyle::Hatch | FillStyle::Marker)
        || is_wash(e)
    {
        return false;
    }
    match e.kind.as_str() {
        // Laid out, painted as boxes, or made of other elements.
        "image" | "table" | "code" | "markdown" | "sticky" | "frame" | "lane" | "text"
        | "database" | "ui_button" | "ui_input" | "ui_card" | "ui_modal" | "ui_navbar" => false,
        kind if crate::source_element::is_source(kind) => false,
        // Ink keeps its own node. Its batched drawing paints the same polygons, but not the same
        // pixels: the node is placed at a fractional offset and its anti-aliased edges differ.
        // `render::tests` measures the difference. Opaque ink and marker are batchable in
        // principle, so this is the one reason they are not.
        "freehand" if ink::wants_ink(e) => false,
        "freehand" => opaque_paint(&e.style),
        "line" | "arrow" => e.style.stroke_width > 0.0 && opaque_text(&e.style.stroke),
        "rect" | "ellipse" | "diamond" | "triangle" => {
            // A Rune box snaps its edges to device pixels, and a hand-drawn outline goes through
            // the brush layer; both keep their own node.
            if (e.kind == "rect" && shapes::plain_box(e)) || ink::wants_hand_shape(e) {
                return false;
            }
            opaque_paint(&e.style)
        }
        _ => false,
    }
}

/// The tile-local `Local` a batch draws through. Size and scroll are not read by the shape
/// builders; `origin`, `zoom`, and `tile_clip` are what make the ops land where `element` puts
/// them while dropping segments wholly outside the tile.
fn batch_local(origin: Point, zoom: f32, tile_clip: Option<[f32; 4]>) -> Local {
    Local {
        origin,
        zoom,
        size: [0.0, 0.0],
        scroll: None,
        link_error: None,
        unit: false,
        lod: ink::ink_lod(zoom),
        tile_world: None,
        tile_clip,
        fade: 1.0,
    }
}

/// The `Local` transform an ink element uses inside [`render_element_into_tile_clipped`], shared
/// with [`ink::prewarm_ink_step_at_zoom`] so pre-warmed entries always build the exact `ink_key`
/// that tile rendering looks up, with the same fade.
fn ink_local(e: &Element, strokes: &[Vec<Point>], zoom: f32, theme: &Theme) -> Local {
    let b = fringe(geometry::painted_bounds(e, strokes), zoom);
    let live_size = [
        ((b[2] - b[0]) * zoom).max(1.0),
        ((b[3] - b[1]) * zoom).max(1.0),
    ];
    let unit = ink::zoom_free(e);
    let draw_zoom = if unit { 1.0 } else { zoom };
    Local {
        origin: [b[0], b[1]],
        zoom: draw_zoom,
        size: if unit {
            [(b[2] - b[0]).max(1e-3), (b[3] - b[1]).max(1e-3)]
        } else {
            live_size
        },
        scroll: None,
        link_error: None,
        unit,
        lod: ink::ink_lod(zoom),
        tile_world: None,
        tile_clip: None,
        fade: ink::opacity_split(e, theme).1,
    }
}

/// Append an element's fill and stroke ops to a tile's shared shape. `origin` and `zoom` are
/// the tile's, so the ops land exactly where [`element`] would put them at that zoom. The
/// element must pass [`can_batch_vector`]; anything else is left untouched.
#[allow(clippy::too_many_arguments)]
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn append_batched_vector(
    shape: Shape,
    e: &Element,
    strokes: &[Vec<Point>],
    origin: Point,
    zoom: f32,
    theme: &Theme,
    version: u32,
) -> Shape {
    append_batched_vector_clipped(shape, e, strokes, origin, zoom, theme, version, None)
}

/// Like [`append_batched_vector`], optionally culling polyline segments outside `tile_clip` (in
/// tile-local points).
#[allow(clippy::too_many_arguments)]
pub(crate) fn append_batched_vector_clipped(
    shape: Shape,
    e: &Element,
    strokes: &[Vec<Point>],
    origin: Point,
    zoom: f32,
    theme: &Theme,
    version: u32,
    tile_clip: Option<[f32; 4]>,
) -> Shape {
    if !can_batch_vector(e) {
        return shape;
    }
    let local = batch_local(origin, zoom, tile_clip);
    match e.kind.as_str() {
        // Never reached: `can_batch_vector` refuses ink. Kept so that the match stays exhaustive.
        "freehand" if ink::wants_ink(e) => shape,
        "freehand" => shapes::append_freehand(shape, &local, e, theme, strokes, version),
        "line" | "arrow" => {
            if strokes.is_empty() {
                shape
            } else {
                shapes::append_connector(shape, &local, e, theme, strokes)
            }
        }
        "rect" | "ellipse" | "diamond" | "triangle" => shapes::append_outlined(shape, &local, e, theme),
        _ => shape,
    }
}

/// A Markdown card's scroll as a tile sees it: the live window's value clamped to the content,
/// and nothing for any other element or any caller that did not ask for scrolling.
fn tile_scroll(e: &Element, scroll: Option<f32>) -> Option<f32> {
    if e.kind != "markdown" {
        return None;
    }
    scroll.map(|scroll| geometry::clamp_markdown_scroll(e, scroll))
}

/// One element's [`El`], positioned inside a tile whose top-left corner is the world point
/// `tile_origin` and drawn at `zoom`. Elements that cannot join a batch (cards, text, labels,
/// Rune boxes, translucent washes) use this and look exactly as they do in [`document`].
#[allow(clippy::too_many_arguments)]
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn render_element_into_tile(
    e: &Element,
    strokes: &[Vec<Point>],
    tile_origin: Point,
    zoom: f32,
    theme: &Theme,
    picture: Option<&Picture>,
    version: u32,
    mine: Option<&crate::ink::HandProfile>,
    scroll: Option<f32>,
    link_error: Option<String>,
    // The element's drawing, as `document` hashes it: the memo version.
    fingerprint: u64,
    // Where this copy is mounted, such as `tile-2-1`. An element can be drawn by more than one
    // tile, and memo ids are not scoped by the tree, so each mounted copy needs its own.
    memo_scope: &str,
    end_boxes: [Option<[f32; 4]>; 2],
) -> El {
    let pictures = picture.cloned().map(|processed| Pictures {
        processed,
        plain: None,
    });
    render_element_into_tile_pictures(
        e,
        strokes,
        tile_origin,
        zoom,
        theme,
        pictures.as_ref(),
        version,
        mine,
        scroll,
        link_error,
        fingerprint,
        memo_scope,
        end_boxes,
    )
}

/// Like [`render_element_into_tile`], with both the processed picture and its unprocessed
/// fail-closed fallback.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_element_into_tile_pictures(
    e: &Element,
    strokes: &[Vec<Point>],
    tile_origin: Point,
    zoom: f32,
    theme: &Theme,
    pictures: Option<&Pictures>,
    version: u32,
    mine: Option<&crate::ink::HandProfile>,
    scroll: Option<f32>,
    link_error: Option<String>,
    fingerprint: u64,
    memo_scope: &str,
    end_boxes: [Option<[f32; 4]>; 2],
) -> El {
    render_element_into_tile_clipped_pictures(
        e,
        strokes,
        tile_origin,
        zoom,
        theme,
        pictures,
        version,
        mine,
        scroll,
        link_error,
        fingerprint,
        memo_scope,
        None,
        end_boxes,
    )
}

/// Like [`render_element_into_tile`], with an optional padded world rectangle `tile_world` so
/// large elements spanning multiple tiles cull sub-polygons, stroke segments, and expanded
/// chart/timeline sub-elements wholly outside this tile.
#[allow(clippy::too_many_arguments)]
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn render_element_into_tile_clipped(
    e: &Element,
    strokes: &[Vec<Point>],
    tile_origin: Point,
    zoom: f32,
    theme: &Theme,
    picture: Option<&Picture>,
    version: u32,
    mine: Option<&crate::ink::HandProfile>,
    scroll: Option<f32>,
    link_error: Option<String>,
    fingerprint: u64,
    memo_scope: &str,
    tile_world: Option<[f32; 4]>,
    end_boxes: [Option<[f32; 4]>; 2],
) -> El {
    let pictures = picture.cloned().map(|processed| Pictures {
        processed,
        plain: None,
    });
    render_element_into_tile_clipped_pictures(
        e,
        strokes,
        tile_origin,
        zoom,
        theme,
        pictures.as_ref(),
        version,
        mine,
        scroll,
        link_error,
        fingerprint,
        memo_scope,
        tile_world,
        end_boxes,
    )
}

/// The clipped tile element with the processed picture and its fail-closed fallback.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_element_into_tile_clipped_pictures(
    e: &Element,
    strokes: &[Vec<Point>],
    tile_origin: Point,
    zoom: f32,
    theme: &Theme,
    pictures: Option<&Pictures>,
    version: u32,
    mine: Option<&crate::ink::HandProfile>,
    scroll: Option<f32>,
    link_error: Option<String>,
    fingerprint: u64,
    memo_scope: &str,
    tile_world: Option<[f32; 4]>,
    end_boxes: [Option<[f32; 4]>; 2],
) -> El {
    let b = fringe(geometry::painted_bounds(e, strokes), zoom);
    let live_size = [
        ((b[2] - b[0]) * zoom).max(1.0),
        ((b[3] - b[1]) * zoom).max(1.0),
    ];
    // Freehand ink is drawn in world units, so a tile at any zoom shares its drawing.
    let unit = ink::zoom_free(e);
    let draw_zoom = if unit { 1.0 } else { zoom };
    let tile_clip = tile_world.map(|tw| {
        [
            (tw[0] - b[0]) * draw_zoom,
            (tw[1] - b[1]) * draw_zoom,
            (tw[2] - b[0]) * draw_zoom,
            (tw[3] - b[1]) * draw_zoom,
        ]
    });
    let (opacity, fade) = ink::opacity_split(e, theme);
    let local = Local {
        origin: [b[0], b[1]],
        zoom: draw_zoom,
        size: if unit {
            [(b[2] - b[0]).max(1e-3), (b[3] - b[1]).max(1e-3)]
        } else {
            live_size
        },
        scroll: tile_scroll(e, scroll),
        link_error,
        unit,
        lod: ink::ink_lod(zoom),
        tile_world,
        tile_clip,
        fade,
    };
    let wrapper = el()
        .key(format!("element-{}", e.id))
        .absolute(
            (b[0] - tile_origin[0]) * zoom,
            (b[1] - tile_origin[1]) * zoom,
        )
        .size(live_size[0], live_size[1])
        .layer_opacity(opacity);
    // Pure freehand ink is already cached as pre-triangulated `Arc<Area>` pieces in `INK_SHAPES`;
    // attaching its `canvas` directly avoids an extra `rune::memo` wrapper node per tile copy.
    if e.kind == "freehand" && ink::wants_ink(e) && e.label.is_none() {
        return wrapper.children(element(
            &local, e, theme, strokes, pictures, version, mine, end_boxes,
        ));
    }
    let memo_version = match tile_world {
        Some(tw) => {
            let mut h = DefaultHasher::new();
            fingerprint.hash(&mut h);
            tw.map(f32::to_bits).hash(&mut h);
            h.finish()
        }
        None => fingerprint,
    };
    // The same memo key and version [`document`] uses, scoped by the tile's own keyed container,
    // so a rebuilt tile reuses every element whose drawing did not change.
    let body = rune::memo(format!("{memo_scope}-draw-{}", e.id), memo_version, || {
        let body = el().absolute(0.0, 0.0);
        let body = if unit {
            body.w_full().h_full()
        } else {
            body.size(local.size[0], local.size[1])
        };
        body.children(element(
            &local, e, theme, strokes, pictures, version, mine, end_boxes,
        ))
    });
    wrapper.child(body)
}

/// The cache key for one element inside a tile: the same value [`document`] memoizes its
/// drawing under, so a tile redraws exactly when the full render would.
#[allow(clippy::too_many_arguments)]
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn element_fingerprint(
    e: &Element,
    theme: &Theme,
    zoom: f32,
    scroll: Option<f32>,
    strokes: &[Vec<Point>],
    picture: Option<&Picture>,
    doc_version: u32,
    mine: Option<&crate::ink::HandProfile>,
) -> u64 {
    element_version(
        e,
        theme,
        zoom,
        tile_scroll(e, scroll),
        strokes,
        picture,
        None,
        doc_version,
        mine,
    )
}

/// Like [`element_fingerprint`], hashing both the processed picture and its fail-closed fallback.
#[allow(clippy::too_many_arguments)]
pub(crate) fn element_fingerprint_pictures(
    e: &Element,
    theme: &Theme,
    zoom: f32,
    scroll: Option<f32>,
    strokes: &[Vec<Point>],
    pictures: Option<&Pictures>,
    doc_version: u32,
    mine: Option<&crate::ink::HandProfile>,
) -> u64 {
    element_version(
        e,
        theme,
        zoom,
        tile_scroll(e, scroll),
        strokes,
        pictures.map(|p| &p.processed),
        pictures.and_then(|p| p.plain.as_ref()),
        doc_version,
        mine,
    )
}

/// The parts of one element, in painting order: an elevated box's shadow comes first.
#[allow(clippy::too_many_arguments)]
fn element(
    local: &Local,
    e: &Element,
    theme: &Theme,
    strokes: &[Vec<Point>],
    pictures: Option<&Pictures>,
    version: u32,
    mine: Option<&crate::ink::HandProfile>,
    end_boxes: [Option<[f32; 4]>; 2],
) -> Vec<El> {
    let shadow = cards::elevation(local, e).map(|shadow| turn(shadow, e));
    shadow
        .into_iter()
        .chain(parts(
            local, e, theme, strokes, pictures, version, mine, end_boxes,
        ))
        .collect()
}

/// Whether the marker fill of `e` is too intricate to clip. Such a fill is drawn as one solid
/// wash, so a caller should say so. `strokes` are the element's own paths in world units.
pub fn marker_overflows(
    e: &Element,
    strokes: &[Vec<Point>],
    version: u32,
    mine: Option<&crate::ink::HandProfile>,
) -> bool {
    if e.style.fill_style != FillStyle::Marker || !geometry::has_fill(e, version) {
        return false;
    }
    let angle = e.style.fill_angle.unwrap_or(-45.0);
    match e.kind.as_str() {
        "freehand" if ink::wants_ink(e) => e.closed && ink::marker_overflows(e, mine),
        "freehand" => {
            let regions = geometry::regions_of(e, strokes);
            !regions.is_empty() && shapes::plain_marker_overflows(&regions, 1.0, angle)
        }
        "rect" | "ellipse" | "diamond" | "triangle" if ink::wants_hand_shape(e) => {
            // The same region a hand-drawn shape fills with: its outline, in world units.
            let mut region = e.clone();
            (region.x, region.y, region.rotation) = (0.0, 0.0, 0.0);
            region.points = geometry::outline(&region, 0.06);
            (region.x, region.y, region.rotation) = (e.x, e.y, e.rotation);
            ink::marker_overflows(&region, mine)
        }
        "rect" | "ellipse" | "diamond" | "triangle" => {
            shapes::plain_marker_overflows(&[geometry::outline(e, 0.06)], 1.0, angle)
        }
        _ => false,
    }
}

/// The drawing of one element, without the shadow an elevated box casts beneath it.
#[allow(clippy::too_many_arguments)]
fn parts(
    local: &Local,
    e: &Element,
    theme: &Theme,
    strokes: &[Vec<Point>],
    pictures: Option<&Pictures>,
    version: u32,
    mine: Option<&crate::ink::HandProfile>,
    end_boxes: [Option<[f32; 4]>; 2],
) -> Vec<El> {
    match e.kind.as_str() {
        "freehand" if ink::wants_ink(e) => {
            let mut out = ink::freehand(local, e, theme, mine);
            if e.closed {
                out.extend(label(local, e, theme));
            }
            out
        }
        "freehand" => {
            let mut out = shapes::freehand(local, e, theme, strokes, version);
            if e.closed {
                out.extend(label(local, e, theme));
            }
            out
        }
        "line" | "arrow" => {
            if strokes.is_empty() {
                Vec::new()
            } else {
                shapes::connector(local, e, theme, strokes, end_boxes)
            }
        }
        "ellipse" | "diamond" | "triangle" if ink::wants_hand_shape(e) => {
            let mut out = ink::hand_shape(local, e, theme, mine);
            out.extend(label(local, e, theme));
            out
        }
        "ellipse" | "diamond" | "triangle" => {
            let mut out = shapes::outlined(
                local,
                e,
                theme.fill(e),
                theme.color(&e.style.stroke),
                shapes::line_width(e, local.zoom),
            );
            out.extend(label(local, e, theme));
            out
        }
        "text" => label(local, e, theme).into_iter().collect(),
        "sticky" => vec![turn(cards::sticky(local, e, theme), e)],
        "scene" => Vec::new(),
        "frame" if e.shape.is_some() => source_parts(local, e, theme, version, mine),
        "frame" => vec![turn(cards::frame(local, e, theme), e)],
        "lane" => vec![turn(cards::lane(local, e, theme), e)],
        kind if crate::source_element::is_source(kind) => {
            source_parts(local, e, theme, version, mine)
        }
        "database" => {
            let (body, rim) = crate::architecture::database_paths(e);
            let paths = |part: &Element| {
                geometry::svg_path(part.d.as_deref().unwrap_or(""))
                    .into_iter()
                    .map(|line| {
                        line.into_iter()
                            .map(|p| {
                                geometry::rotate(
                                    [e.x + p[0], e.y + p[1]],
                                    geometry::centre(e),
                                    e.rotation,
                                )
                            })
                            .collect()
                    })
                    .collect::<Vec<Vec<Point>>>()
            };
            let mut out = shapes::freehand(local, &body, theme, &paths(&body), version);
            out.extend(shapes::freehand(local, &rim, theme, &paths(&rim), version));
            out.extend(label(local, e, theme));
            out
        }
        "table" => cards::table(local, e, theme)
            .map(|c| turn(c, e))
            .into_iter()
            .collect(),
        "code" => cards::code(local, e, theme)
            .map(|c| turn(c, e))
            .into_iter()
            .collect(),
        "markdown" => cards::markdown(local, e, theme)
            .map(|c| turn(c, e))
            .into_iter()
            .collect(),
        "image" => cards::image_with_fallback(
            local,
            e,
            theme,
            pictures.map(|p| &p.processed),
            pictures.and_then(|p| p.plain.as_ref()),
        )
        .map(|c| turn(c, e))
        .into_iter()
        .collect(),
        kind if matches!(
            kind,
            "rect" | "ui_button" | "ui_input" | "ui_card" | "ui_modal" | "ui_navbar"
        ) && ink::wants_hand_shape(e) =>
        {
            let mut out = ink::hand_shape(local, e, theme, mine);
            out.extend(label(local, e, theme));
            out
        }
        _ => {
            let mut out = shapes::boxed(local, e, theme);
            out.extend(label(local, e, theme));
            out
        }
    }
}

/// A source element's parts: each ordinary element it expands to, drawn just as that element
/// would be. Sources ignore rotation, so their children are placed in world coordinates.
fn source_parts(
    local: &Local,
    e: &Element,
    theme: &Theme,
    version: u32,
    mine: Option<&crate::ink::HandProfile>,
) -> Vec<El> {
    let children = source_children(e, theme, version, local.link_error.as_deref());
    expanded_parts(local, &children, theme, version, mine)
}

/// Ensures error/overflow cards keep >= 4.5:1 contrast on the active paper theme.
fn adapt_error_parts(parts: &mut [Element], theme: &Theme) {
    let danger = if theme.dark { "#f87171" } else { "#c92a2a" };
    let is_danger = |c: &str| matches!(c, "#e03131" | "#c92a2a" | "#f87171");
    for part in parts {
        if is_danger(part.style.stroke.as_str()) {
            part.style.stroke = danger.to_owned();
        }
        if part.style.text_color.as_deref().is_some_and(is_danger) {
            part.style.text_color = Some(danger.to_owned());
        }
    }
}

/// The cached children of a source element, or its error card.
fn source_children(
    e: &Element,
    theme: &Theme,
    version: u32,
    link_error: Option<&str>,
) -> Rc<Vec<Element>> {
    let kind: &'static dyn crate::source_element::SourceKind = if e.kind == "frame" && e.shape.is_some()
    {
        &crate::shape::KIND
    } else {
        let Some(kind) = crate::source_element::of(e) else {
            return Rc::new(Vec::new());
        };
        kind
    };
    let ctx = crate::source_element::Ctx::new(None, theme.dark).with_theme(theme);
    expanded(expanded_key(e, theme, version, link_error), || {
        #[cfg(test)]
        EXPANDED_BUILDS.set(EXPANDED_BUILDS.get() + 1);
        match link_error {
            Some(message) => {
                let mut parts = kind.error_parts(
                    e,
                    &crate::source_element::SourceError::new(message.to_owned()),
                );
                adapt_error_parts(&mut parts, theme);
                parts
            }
            None => match kind.expand(e, &ctx, kind.reveal(e)) {
                Ok(children) => children,
                Err(err) => {
                    let mut parts = kind.error_parts(e, &err);
                    adapt_error_parts(&mut parts, theme);
                    parts
                }
            },
        }
    })
}

/// The children render builds for a source element, for the dispatcher acceptance test.
#[cfg(test)]
pub(crate) fn source_children_for_test(
    e: &Element,
    theme: &Theme,
    version: u32,
    link_error: Option<&str>,
) -> Vec<Element> {
    source_children(e, theme, version, link_error)
        .as_ref()
        .clone()
}

/// Test hooks preserving the pre-dispatcher names: both route through `source_parts`.
#[cfg(test)]
fn timeline_parts(
    local: &Local,
    e: &Element,
    theme: &Theme,
    version: u32,
    mine: Option<&crate::ink::HandProfile>,
) -> Vec<El> {
    source_parts(local, e, theme, version, mine)
}

#[cfg(test)]
fn chart_parts(
    local: &Local,
    e: &Element,
    theme: &Theme,
    version: u32,
    mine: Option<&crate::ink::HandProfile>,
) -> Vec<El> {
    source_parts(local, e, theme, version, mine)
}

/// Draws each ordinary element a timeline or chart expands to, as that element would be drawn.
fn expanded_parts(
    local: &Local,
    children: &[Element],
    theme: &Theme,
    version: u32,
    mine: Option<&crate::ink::HandProfile>,
) -> Vec<El> {
    let document = Document {
        embed_assets: false,
        embedded_assets: Default::default(),
        requires: Default::default(),
        version,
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
        elements: children.to_vec(),
        components: Vec::new(),
        tokens: Vec::new(),
        named_styles: Vec::new(),
    };
    let index = Index::new(&document);
    let tile_world = local.tile_world;
    document
        .elements
        .iter()
        .flat_map(|child| {
            let strokes = if geometry::is_path(child) {
                geometry::draw_paths(&index, child)
            } else {
                Vec::new()
            };
            if let Some(tile) = tile_world {
                let b = geometry::painted_bounds(child, &strokes);
                if b[2] < tile[0] || b[0] > tile[2] || b[3] < tile[1] || b[1] > tile[3] {
                    return Vec::new();
                }
            }
            let end_boxes = if geometry::is_connector(child) {
                geometry::connector_end_boxes(&index, child)
            } else {
                [None, None]
            };
            element(
                local, child, theme, &strokes, None, version, mine, end_boxes,
            )
        })
        .collect()
}

/// Turn an upright box the size of the element around its middle.
fn turn(card: El, e: &Element) -> El {
    if e.rotation == 0.0 {
        card
    } else {
        card.rotate(e.rotation.to_radians())
    }
}

fn label(local: &Local, e: &Element, theme: &Theme) -> Option<El> {
    if text::should_greek(geometry::font_size(e), local.zoom) {
        let bars = text::greek_in_box(e, theme.label(e), local.zoom)?;
        let [x, y] = local.at([e.x, e.y]);
        return Some(turn(bars.absolute(x, y), e));
    }
    let placed = text::place(e)?;
    let [x, y] = local.at([e.x, e.y]);
    let content = placed.el(local.zoom, theme.label(e), [0.0, 0.0]);
    Some(turn(
        el().absolute(x, y)
            .size((e.w * local.zoom).max(1.0), (e.h * local.zoom).max(1.0))
            .clip_rounded(0.0)
            .child(content),
        e,
    ))
}

fn points(strokes: &[Vec<Point>], state: &mut impl Hasher) {
    for stroke in strokes {
        stroke.len().hash(state);
        for p in stroke {
            (p[0].to_bits(), p[1].to_bits()).hash(state);
        }
    }
}

/// Hash a measured hand field by field. `Mine` used to hash its debug string, which allocated
/// inside the element loop; the bits identify it just as well.
fn hand_bits(profile: Option<&crate::ink::HandProfile>, state: &mut impl Hasher) {
    match profile {
        None => 0u8.hash(state),
        Some(profile) => {
            1u8.hash(state);
            let crate::ink::HandProfile {
                wobble,
                tremor,
                overshoot,
                closure,
                speed,
                taper_in,
                taper_out,
                pressure,
                slant,
            } = *profile;
            [
                wobble, tremor, overshoot, closure, speed, taper_in, taper_out, pressure, slant,
            ]
            .map(f32::to_bits)
            .hash(state);
        }
    }
}

/// The hash of everything one element's drawing depends on: its own fields (except where it
/// sits, which only moves the wrapper), the theme, the zoom it draws at, a card's scroll, the
/// taught hand, a connector's resolved points and an image's state. The memo key in
/// [`document`] and the key a tiled canvas caches its element nodes under are the same value,
/// so a tile redraws exactly when the full render would.
#[allow(clippy::too_many_arguments)]
fn element_version(
    e: &Element,
    theme: &Theme,
    zoom: f32,
    scroll: Option<f32>,
    strokes: &[Vec<Point>],
    picture: Option<&Picture>,
    plain: Option<&Picture>,
    doc_version: u32,
    mine: Option<&crate::ink::HandProfile>,
) -> u64 {
    // Freehand ink is drawn in world units inside its LOD tier, so a zoom change within the same
    // tier rebuilds nothing for it.
    let zoom_free = ink::zoom_free(e);
    let draw_zoom = if zoom_free { 1.0 } else { zoom };
    let mut version = DefaultHasher::new();
    fingerprint(e, &mut version);
    (
        theme,
        draw_zoom.to_bits(),
        zoom_free.then(|| ink::ink_lod(zoom)),
    )
        .hash(&mut version);
    // A scrolled card is another drawing, so its scroll is part of what it was drawn from.
    scroll.map(f32::to_bits).hash(&mut version);
    if e.kind == "freehand" || crate::source_element::is_source(&e.kind) {
        doc_version.hash(&mut version);
    }
    // The ink key holds only whether a stroke is faded, not how much, so a stroke that bakes its
    // opacity puts the fade itself in the drawing's version.
    let (_, fade) = ink::opacity_split(e, theme);
    if fade != 1.0 {
        fade.to_bits().hash(&mut version);
    }
    if e.hand == Some(Hand::Mine) {
        hand_bits(mine, &mut version);
    }
    if geometry::is_connector(e) {
        points(strokes, &mut version);
    }
    match picture {
        None => 0.hash(&mut version),
        Some(Picture::Loading) => 1.hash(&mut version),
        Some(Picture::Ready(image)) => image.id().hash(&mut version),
        Some(Picture::Broken(why)) => why.hash(&mut version),
    }
    // The fail-closed fallback picture is part of what is drawn too: when it lands while the
    // processed picture is still loading or broken, the card draws it under opaque region boxes.
    if let Some(plain) = plain {
        1u8.hash(&mut version);
        match plain {
            Picture::Loading => 1.hash(&mut version),
            Picture::Ready(image) => image.id().hash(&mut version),
            Picture::Broken(why) => why.hash(&mut version),
        }
    }
    version.finish()
}

/// Hash everything an element's picture depends on. Destructured so that a new field cannot be
/// forgotten.
fn fingerprint(e: &Element, state: &mut impl Hasher) {
    let Element {
        id,
        kind,
        // Drawn relative to itself, so moving reuses the drawing.
        x: _,
        y: _,
        w,
        h,
        label,
        style,
        points: own,
        bindings: _,
        connector,
        rotation,
        group: _,
        parent: _,
        pin,
        locked: _,
        hidden: _,
        author: _,
        stage: _,
        // Replay settings only; a scene is never painted.
        scene: _,
        component: _,
        style_ref: _,
        palette: _,
        brush,
        hand,
        smooth,
        closed,
        d,
        pressure,
        time_ms,
        tilt,
        image,
        code,
        table,
        markdown,
        lane,
        timeline,
        chart,
        diagram,
        shape,
        uml_class,
        uml_sequence,
        stencil,
        ports,
        link,
        source: _,
    } = e;
    let Style {
        stroke,
        fill,
        stroke_width,
        corner_radius,
        roughness,
        // Applied by the wrapper; a stroke that bakes it has it in its drawing's version instead.
        opacity: _,
        fill_style,
        fill_angle,
        dash,
        route,
        arrow_start,
        arrow_end,
        arrow_size,
        font,
        bold,
        italic,
        font_size,
        align,
        text_color,
        flow,
        effect,
        smart_grid,
        grid_step,
        line_spacing,
        clearance,
        avoid_crossings,
        pinned_segment,
        line_jump,
    } = style;
    let bits = |v: &Option<f32>| v.map(f32::to_bits);
    (
        id, kind, label, brush, hand, smooth, closed, d, time_ms, pin,
    )
        .hash(state);
    [w, h, rotation, stroke_width, corner_radius, roughness]
        .map(|v| v.to_bits())
        .hash(state);
    (
        stroke,
        fill,
        fill_style,
        dash,
        route,
        arrow_start,
        arrow_end,
    )
        .hash(state);
    (
        smart_grid,
        avoid_crossings,
        line_jump,
        [grid_step, line_spacing, clearance].map(|v| v.to_bits()),
        pinned_segment.map(|seg| {
            [
                seg[0][0].to_bits(),
                seg[0][1].to_bits(),
                seg[1][0].to_bits(),
                seg[1][1].to_bits(),
            ]
        }),
    )
        .hash(state);
    (
        font,
        bold,
        italic,
        align,
        text_color,
        bits(fill_angle),
        bits(font_size),
        bits(arrow_size),
    )
        .hash(state);
    crate::flow::hash_optional_flow(flow.as_ref(), state);
    crate::flow::hash_optional_effect(effect.as_ref(), state);
    connector.hash(state);
    points(std::slice::from_ref(own), state);
    for p in pressure {
        p.to_bits().hash(state);
    }
    for lean in tilt.iter().flatten() {
        lean.to_bits().hash(state);
    }
    if let Some(image) = image {
        (&image.asset, &image.alt).hash(state);
        for v in image
            .crop
            .iter()
            .chain(&image.redact)
            .chain(image.spotlight.iter())
            .flatten()
        {
            v.to_bits().hash(state);
        }
        for obscure in &image.obscure {
            obscure.rect.map(f32::to_bits).hash(state);
            obscure.kind.name().hash(state);
            obscure.strength.to_bits().hash(state);
        }
    }
    if let Some(code) = code {
        (&code.text, &code.lang, &code.title, &code.theme).hash(state);
        (
            &code.link,
            &code.highlight,
            code.line_numbers,
            code.start_line,
        )
            .hash(state);
    }
    if let Some(table) = table {
        (&table.rows, table.header).hash(state);
    }
    if let Some(markdown) = markdown {
        (&markdown.text, markdown.plain).hash(state);
    }
    lane.as_ref().map(|l| l.orientation).hash(state);
    // The replay moves `until` every frame, so it must reach the drawing.
    if let Some(chart) = chart {
        chart.text.hash(state);
        chart.reveal.map(f32::to_bits).hash(state);
    }
    if let Some(timeline) = timeline {
        timeline.text.hash(state);
        timeline.until.map(f32::to_bits).hash(state);
    }
    if let Some(diagram) = diagram {
        diagram.text.hash(state);
        diagram.lang.name().hash(state);
        diagram.placed.len().hash(state);
        for (id, at) in &diagram.placed {
            id.hash(state);
            at.map(f32::to_bits).hash(state);
        }
        diagram.direction.map(|d| d.name()).hash(state);
        diagram.reveal.map(f32::to_bits).hash(state);
    }
    if let Some(shape) = shape {
        shape.parts.len().hash(state);
        for part in &shape.parts {
            part.d.hash(state);
            (part.paint as u8).hash(state);
            part.dash.map(|d| d as u8).hash(state);
            part.width.map(f32::to_bits).hash(state);
            (part.fill_rule as u8).hash(state);
        }
        shape.keep_aspect.hash(state);
        (shape.label_at as u8).hash(state);
        shape.label_box.map(|b| b.map(f32::to_bits)).hash(state);
    }
    uml_class.hash(state);
    if let Some(sequence) = uml_sequence {
        sequence.text.hash(state);
        sequence.reveal.map(f32::to_bits).hash(state);
    }
    if let Some(stencil) = stencil {
        (&stencil.pack, &stencil.id, &stencil.version).hash(state);
    }
    ports.len().hash(state);
    for port in ports {
        (&port.name, port.at.map(f32::to_bits)).hash(state);
    }
    link.hash(state);
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod flow_render_tests {
    use super::*;
    use crate::flow::FlowClock;
    use crate::render::tiles::TileSource;
    use crate::scene::{Flow, FlowDirection, FlowLook};
    use std::collections::HashSet;

    fn arrow(flow: Option<Flow>) -> Document {
        let mut doc = Document::default();
        let mut e = Element::new("arrow", 120.0, 180.0);
        e.id = "rel".into();
        e.w = 220.0;
        e.points = vec![[0.0, 0.0], [220.0, 0.0]];
        e.style.stroke = "#112233".into();
        e.style.stroke_width = 3.0;
        e.style.flow = flow;
        doc.elements.push(e);
        doc
    }

    #[test]
    fn flow_never_changes_a_tile_key_over_time() {
        let doc = arrow(Some(Flow {
            look: FlowLook::Comet,
            direction: FlowDirection::Both,
            ..Flow::default()
        }));
        let viewport = Viewport::default();
        let size = [600.0, 400.0];
        let assets = Assets::at("/nonexistent/crtalo.assets".into()).blocking();
        let tiles = TileSource::new();
        let none = HashSet::new();
        let mut first_keys = Vec::new();
        for (index, seconds) in [0.0_f32, 1.3].into_iter().enumerate() {
            let mut context = RenderContext::new(&viewport, size, false, &assets);
            context.flow = Some(FlowFrame::new(seconds, FlowClock::Always));
            tiles.sync_content(&doc, &context, 1.0, 1.0, &none, &viewport, size);
            if index == 0 {
                first_keys = tiles.slice_keys();
                assert!(!first_keys.is_empty());
            } else {
                assert_eq!(tiles.content_gen(), 1, "flow time took a new tile snapshot");
                assert_eq!(
                    tiles.slice_keys(),
                    first_keys,
                    "flow time changed a tile key"
                );
            }
        }
    }

    #[test]
    fn flow_particles_only_render_with_a_flow_frame() {
        let flow = Flow {
            look: FlowLook::Comet,
            ..Flow::default()
        };
        let doc = arrow(Some(flow));
        let index = Index::new(&doc);
        let theme = Theme::on_paper(None, false);
        let e = &doc.elements[0];
        let frame = FlowFrame::new(1.0, FlowClock::Always);
        assert!(
            flow_element(
                &doc,
                &index,
                &theme,
                e,
                frame,
                1.0,
                "flow-rel".into(),
                |point| point,
            )
            .is_some(),
            "a flowing connector draws particles with a live frame"
        );
        let still = arrow(e.style.flow.clone());
        let still_index = Index::new(&still);
        assert!(
            flow_element(
                &still,
                &still_index,
                &theme,
                &still.elements[0],
                frame,
                1.0,
                "flow-rel".into(),
                |point| point,
            )
            .is_some()
        );
        let mut plain = doc.clone();
        plain.elements[0].style.flow = None;
        let plain_index = Index::new(&plain);
        assert!(
            flow_element(
                &plain,
                &plain_index,
                &theme,
                &plain.elements[0],
                frame,
                1.0,
                "flow-rel".into(),
                |point| point,
            )
            .is_none(),
            "no flow property means no particles"
        );
        let mut gated = doc.clone();
        gated.elements[0].style.flow.as_mut().unwrap().scenes = vec!["s2".into()];
        let gated_index = Index::new(&gated);
        let starts: Vec<(String, f32, f32)> = Vec::new();
        let hidden = FlowFrame::new(1.0, FlowClock::Scenes { starts: &starts });
        assert!(
            flow_element(
                &gated,
                &gated_index,
                &theme,
                &gated.elements[0],
                hidden,
                1.0,
                "flow-rel".into(),
                |point| point,
            )
            .is_none(),
            "a connector restricted to scenes does not flow outside them"
        );
    }

    #[test]
    fn active_drag_layer_draws_particles_for_its_connector() {
        use crate::render::tiles::active_dependents_layer;
        use rune::{Cx, Env, Runtime};

        struct Active {
            document: Document,
            viewport: Viewport,
            assets: Assets,
        }

        fn view(state: &Active, _cx: &mut Cx<Active>) -> El {
            let mut context =
                RenderContext::new(&state.viewport, [800.0, 600.0], false, &state.assets);
            context.flow = Some(FlowFrame::new(1.0, FlowClock::Always));
            el().key("root")
                .w_full()
                .h_full()
                .child(active_dependents_layer(
                    &state.document,
                    &context,
                    1.0,
                    &[0],
                ))
        }

        let state = Active {
            document: arrow(Some(Flow {
                look: FlowLook::Comet,
                ..Flow::default()
            })),
            viewport: Viewport::default(),
            assets: Assets::at("/nonexistent/crtalo.assets".into()).blocking(),
        };
        let mut rt = Runtime::new(
            state,
            view,
            (800.0, 600.0),
            Env {
                system_dark: false,
                scale: 1.0,
            },
        );
        rt.frame(0.0);
        let keys: Vec<String> = rt.elements().into_iter().filter_map(|e| e.key).collect();
        assert!(
            keys.iter().any(|key| key == "flow-dep-rel"),
            "active connector draws its own particles: {keys:?}"
        );
    }

    #[test]
    fn flow_particles_follow_the_arrowhead_trim_and_colour() {
        let flow = Flow {
            look: FlowLook::Dots,
            color: Some("#ff0000".into()),
            spacing: 20.0,
            ..Flow::default()
        };
        let doc = arrow(Some(flow));
        let index = Index::new(&doc);
        let path = connector_flow_path(&index, &doc.elements[0]);
        assert!(path.length > 0.0);
        let theme = Theme::on_paper(None, false);
        let colour = flow_color(
            &doc,
            &theme,
            &doc.elements[0].style.stroke,
            doc.elements[0].style.flow.as_ref().unwrap(),
        );
        assert!(colour.r > 0.9 && colour.g < 0.1 && colour.b < 0.1);
        let mut shapes = FlowShapes::default();
        shapes.add_particles(
            &doc,
            &theme,
            doc.elements[0].style.flow.as_ref().unwrap(),
            &doc.elements[0].style.stroke,
            1.0,
            &path,
            1.0,
            doc.elements[0].style.stroke_width,
            1.0,
            |point| point,
        );
        assert!(!shapes.is_empty());
    }
}
