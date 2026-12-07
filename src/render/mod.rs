//! Draws a document. Knows nothing about the editor.
pub mod fill;
mod ink;
pub mod layer;
pub mod overlay;

mod cards;
mod shapes;
pub(crate) use cards::{CodeTheme, code_theme};
pub(crate) mod text;

use crate::assets::{Assets, Picture};
use crate::geometry::{self, Index, Point};
use crate::scene::{Brush, Document, Element, FillStyle, Hand, Meta, Stage, Style, Viewport};
use crate::themes::Chrome;
use layer::Camera;
use rune::{Color, El, el};
use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};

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
    /// The interactive window's camera. When set, the drawings stay at the zoom they settled on and
    /// the camera scales them to the live zoom; see layer.rs. Exports leave it None.
    pub camera: Option<&'a Camera>,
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
            camera: None,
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
}

fn hex(text: &str) -> Color {
    rune::color::hex(text).unwrap_or(Color::BLACK)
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
    fn from_chrome(chrome: &Chrome) -> Self {
        Self {
            dark: chrome.dark,
            ink: chrome.ink.color(),
            muted: chrome.muted.color(),
            paper: chrome.paper.color(),
            panel: chrome.panel.color(),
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
        Self {
            dark,
            ink: hex(if dark { "#f0eef8" } else { "#282839" }),
            muted: hex(if dark { "#b8b2ca" } else { "#656378" }),
            paper: match paper {
                Some("transparent") => Color::TRANSPARENT,
                _ => explicit.unwrap_or_else(|| hex(base)),
            },
            panel: hex(if dark { "#282530" } else { "#ffffff" }),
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
    pub(crate) fn on(&self, fill: Color) -> Color {
        if fill.a < 0.1 {
            return self.ink;
        }
        let base = if self.paper.a > 0.5 {
            self.paper
        } else if self.dark {
            Color::BLACK
        } else {
            Color::WHITE
        };
        if base.mix(fill.alpha(1.0), fill.a).luminance() > 0.3 {
            hex("#282839")
        } else {
            Color::WHITE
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
}

/// Whether an element lays colour down under the ink: a marker or highlighter stroke, a hatch or
/// marker fill, a fill with no outline of its own (the fill tool's areas, or a closed stroke whose
/// line is clear or zero wide), or anything in the colour or shade stages. Real markers sit under
/// pen work, and a flat fill must never cover an outline drawn before it, so these are painted
/// first.
pub(super) fn is_wash(e: &Element) -> bool {
    if e.source
        .as_ref()
        .is_some_and(|s| s.format == "opendraw-replay")
    {
        return e.stage == Some(Stage::Colour);
    }
    matches!(e.brush, Some(Brush::Marker | Brush::Highlighter))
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

/// The order elements are painted in: frames and washes first, then everything else. Each group
/// keeps document order (and frames still come before the elements inside them), so ink always
/// lands on top of colour.
pub(crate) fn paint_order(document: &Document) -> Vec<usize> {
    let order = geometry::draw_order(document);
    // The cursor is an overlay, not a wash. Otherwise an already-finished opaque shape can
    // cover its nib and make the visible end of the pen appear far from the stroke head.
    let (drawing, cursor): (Vec<usize>, Vec<usize>) = order
        .into_iter()
        .partition(|&i| !replay_cursor(&document.elements[i]));
    let (mut back, front): (Vec<usize>, Vec<usize>) = drawing.into_iter().partition(|&i| {
        let e = &document.elements[i];
        e.kind == "frame" || is_wash(e)
    });
    back.extend(front);
    back.extend(cursor);
    back
}

fn replay_cursor(e: &Element) -> bool {
    e.source
        .as_ref()
        .is_some_and(|s| s.format == "opendraw-replay-cursor")
}

/// Draw every visible element onto `root`, in painting order. With a camera, each drawing is made
/// at the zoom the camera has settled on, and the camera scales it to the live zoom; see layer.rs.
pub fn document(root: El, document: &Document, context: &RenderContext) -> El {
    let theme = Theme::new(document, context);
    let index = Index::new(document);
    let camera = context.camera;
    // The zoom the drawings are built at. Without a camera that is the live zoom.
    let zoom = camera.map_or(context.viewport.zoom, Camera::draw_zoom);
    // With a camera, culling keeps one more window on every side, so edges stay built while panning.
    let margin = if camera.is_some() {
        context.size
    } else {
        [0.0; 2]
    };
    let mut items = Vec::new();
    for i in paint_order(document) {
        let stored = &document.elements[i];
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
        let cursor = replay_cursor(e);
        let replay_source = e.source.as_ref().filter(|s| s.format == "opendraw-replay");
        let filtered = context.only.is_some_and(|only| {
            !only.contains(&e.id)
                && !cursor
                && replay_source.is_none_or(|s| !only.contains(&s.text))
        });
        // A scene is a camera target for the replay, never ink.
        if e.hidden || filtered || e.kind == "scene" {
            continue;
        }
        let strokes = if geometry::is_path(e) {
            geometry::paths(&index, e)
        } else {
            Vec::new()
        };
        let mut b = geometry::painted_bounds(e, &strokes);
        // Texture and antialiased seams are screen-space effects; keep their pixels
        // inside the per-element canvas even when the viewport is zoomed out.
        let fringe = 2.0 / zoom.max(1e-9);
        b = [b[0] - fringe, b[1] - fringe, b[2] + fringe, b[3] + fringe];
        // Culling uses where the element is on screen now, at the live zoom.
        let live = context.viewport.zoom;
        let [x, y] = context.to_screen([b[0], b[1]]);
        let on_screen = [
            ((b[2] - b[0]) * live).max(1.0),
            ((b[3] - b[1]) * live).max(1.0),
        ];
        if x > context.size[0] + margin[0]
            || y > context.size[1] + margin[1]
            || x + on_screen[0] < -margin[0]
            || y + on_screen[1] < -margin[1]
        {
            continue;
        }
        let local = Local {
            origin: [b[0], b[1]],
            zoom,
            size: [
                ((b[2] - b[0]) * zoom).max(1.0),
                ((b[3] - b[1]) * zoom).max(1.0),
            ],
            scroll: markdown_scroll(context, e),
            link_error,
        };
        let picture = e
            .image
            .as_ref()
            .filter(|_| e.kind == "image")
            .map(|image| context.assets.picture(&image.asset));
        // What else the drawing depends on: a connector's targets, and an image's state.
        let mut version = DefaultHasher::new();
        fingerprint(e, &mut version);
        (theme, zoom.to_bits()).hash(&mut version);
        // A scrolled card is another drawing, so its scroll is part of what it was drawn from.
        local.scroll.map(f32::to_bits).hash(&mut version);
        if e.kind == "freehand" || e.kind == "timeline" || e.kind == "chart" {
            document.version.hash(&mut version);
        }
        if e.hand == Some(Hand::Mine) {
            format!("{:?}", context.mine).hash(&mut version);
        }
        if geometry::is_connector(e) {
            points(&strokes, &mut version);
        }
        match &picture {
            None => 0.hash(&mut version),
            Some(Picture::Loading) => 1.hash(&mut version),
            Some(Picture::Ready(image)) => image.id().hash(&mut version),
            Some(Picture::Broken(why)) => why.hash(&mut version),
        }
        let body = rune::memo(format!("draw-{}", e.id), version.finish(), || {
            #[cfg(test)]
            DRAWN.set(DRAWN.get() + 1);
            el().absolute(0.0, 0.0)
                .size(local.size[0], local.size[1])
                .children(element(
                    &local,
                    e,
                    &theme,
                    &strokes,
                    picture.as_ref(),
                    document.version,
                    context.mine,
                ))
        });
        let mut wrapper = el()
            .key(format!("element-{}", e.id))
            .absolute(x, y)
            .size(local.size[0], local.size[1])
            .layer_opacity(e.style.opacity)
            .child(body);
        // Scaled about its own corner, so it stays where it is placed and grows to the live zoom.
        // Only while scaling: a live scale keeps Rune from reusing the wrapper's paint, so at rest
        // the wrappers are plain and paint as they would without a camera.
        if let Some(camera) = camera.filter(|c| c.scaling()) {
            wrapper = wrapper.origin(0.0, 0.0).live_scale(camera.scale());
        }
        items.push(wrapper);
    }
    items.into_iter().fold(root, |root, item| root.child(item))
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

/// The parts of one element, in painting order: an elevated box's shadow comes first.
fn element(
    local: &Local,
    e: &Element,
    theme: &Theme,
    strokes: &[Vec<Point>],
    picture: Option<&Picture>,
    version: u32,
    mine: Option<&crate::ink::HandProfile>,
) -> Vec<El> {
    let shadow = cards::elevation(local, e).map(|shadow| turn(shadow, e));
    shadow
        .into_iter()
        .chain(parts(local, e, theme, strokes, picture, version, mine))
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
        "rect" | "ellipse" | "diamond" if ink::wants_hand_shape(e) => {
            // The same region a hand-drawn shape fills with: its outline, in world units.
            let mut region = e.clone();
            (region.x, region.y, region.rotation) = (0.0, 0.0, 0.0);
            region.points = geometry::outline(&region, 0.06);
            (region.x, region.y, region.rotation) = (e.x, e.y, e.rotation);
            ink::marker_overflows(&region, mine)
        }
        "rect" | "ellipse" | "diamond" => {
            shapes::plain_marker_overflows(&[geometry::outline(e, 0.06)], 1.0, angle)
        }
        _ => false,
    }
}

/// The drawing of one element, without the shadow an elevated box casts beneath it.
fn parts(
    local: &Local,
    e: &Element,
    theme: &Theme,
    strokes: &[Vec<Point>],
    picture: Option<&Picture>,
    version: u32,
    mine: Option<&crate::ink::HandProfile>,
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
        "line" | "arrow" => strokes
            .first()
            .map(|path| shapes::connector(local, e, theme, path))
            .unwrap_or_default(),
        "ellipse" | "diamond" if ink::wants_hand_shape(e) => {
            let mut out = ink::hand_shape(local, e, theme, mine);
            out.extend(label(local, e, theme));
            out
        }
        "ellipse" | "diamond" => {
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
        "frame" => vec![turn(cards::frame(local, e, theme), e)],
        "lane" => vec![turn(cards::lane(local, e, theme), e)],
        "timeline" => timeline_parts(local, e, theme, version, mine),
        "chart" => chart_parts(local, e, theme, version, mine),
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
        "image" => cards::image(local, e, theme, picture)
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

/// A timeline's parts: each ordinary element it expands to, drawn just as that element would be.
/// Timelines ignore rotation, so their children are placed in world coordinates.
fn timeline_parts(
    local: &Local,
    e: &Element,
    theme: &Theme,
    version: u32,
    mine: Option<&crate::ink::HandProfile>,
) -> Vec<El> {
    let children = crate::timeline::expand(e, e.timeline.as_ref().and_then(|t| t.until));
    expanded_parts(local, children, theme, version, mine)
}

/// A chart's parts: the ordinary elements it expands to, drawn as a timeline's are.
fn chart_parts(
    local: &Local,
    e: &Element,
    theme: &Theme,
    version: u32,
    mine: Option<&crate::ink::HandProfile>,
) -> Vec<El> {
    let children = match &local.link_error {
        Some(message) => crate::chart::error_parts(e, message),
        None => crate::chart::expand(e, e.chart.as_ref().and_then(|c| c.reveal)),
    };
    expanded_parts(local, children, theme, version, mine)
}

/// Draws each ordinary element a timeline or chart expands to, as that element would be drawn.
fn expanded_parts(
    local: &Local,
    children: Vec<Element>,
    theme: &Theme,
    version: u32,
    mine: Option<&crate::ink::HandProfile>,
) -> Vec<El> {
    let document = Document {
        embed_assets: false,
        embedded_assets: Default::default(),
        version,
        meta: Meta {
            title: String::new(),
            grid_size: 16.0,
            paper: None,
            palette: Vec::new(),
        },
        viewport: Viewport::default(),
        elements: children.clone(),
    };
    let index = Index::new(&document);
    children
        .iter()
        .flat_map(|child| {
            let strokes = if geometry::is_path(child) {
                geometry::paths(&index, child)
            } else {
                Vec::new()
            };
            element(local, child, theme, &strokes, None, version, mine)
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
        brush,
        hand,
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
        source: _,
    } = e;
    let Style {
        stroke,
        fill,
        stroke_width,
        corner_radius,
        roughness,
        // Applied outside the cached drawing.
        opacity: _,
        fill_style,
        fill_angle,
        dash,
        route,
        arrow_start,
        arrow_end,
        arrow_size,
        font,
        font_size,
        align,
        text_color,
    } = style;
    let bits = |v: &Option<f32>| v.map(f32::to_bits);
    (id, kind, label, brush, hand, closed, d, time_ms, pin).hash(state);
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
        font,
        align,
        text_color,
        bits(fill_angle),
        bits(font_size),
        bits(arrow_size),
    )
        .hash(state);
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
}

#[cfg(test)]
mod tests;
