//! Vector `shape` elements: path parts in a unit box, drawn in the element's box.
//!
//! A shape is a source element (DS1): its saved data is [`ShapeData`], and it expands into
//! ordinary freehand and text children when drawn, replayed, exported or inspected. Every pack
//! shape and every hand-made vector stencil goes through this one path, so hand styles, fills,
//! hit-testing, connectors, booleans and replays all see the same geometry.
use crate::geometry::Point;
use crate::packs::format::{Dash as PartDash, FillRule, LabelAt, Paint};
use crate::scene::{Align, Dash, Element, FillStyle, ShapeData, ShapePart, Style};
use crate::source_element::{Ctx, SourceError, SourceKind};
use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;

/// Largest allowed number of parts one shape may save (`docs/next/shape-packs.md` §2).
pub const MAX_PARTS: usize = 64;
/// Largest allowed total count of path data characters across a shape's parts.
pub const MAX_PATH_CHARS: usize = 200_000;
/// Cache size for flattened shape outlines.
const OUTLINE_CACHE_LIMIT: usize = 4_096;

/// The affine transform from a shape's unit box to the element's box. With `keep_aspect`
/// the unit box is scaled uniformly to the shorter side and centred; otherwise it stretches.
fn placement(e: &Element) -> (f32, f32, f32, f32) {
    let w = e.w.max(0.0);
    let h = e.h.max(0.0);
    if e.shape.as_ref().is_some_and(|s| s.keep_aspect) {
        let s = w.min(h);
        (s, s, (w - s) / 2.0, (h - s) / 2.0)
    } else {
        (w, h, 0.0, 0.0)
    }
}

fn affine(e: &Element) -> kurbo::Affine {
    let (sx, sy, tx, ty) = placement(e);
    kurbo::Affine::new([
        f64::from(sx),
        0.0,
        0.0,
        f64::from(sy),
        f64::from(tx),
        f64::from(ty),
    ])
}

/// One part's path data scaled into the element's local box coordinates.
fn part_d(e: &Element, part: &ShapePart) -> Option<String> {
    crate::geometry::transform_svg_path(&part.d, affine(e))
}

/// Flattened rings of a shape's outline part, in the element's local (untranslated,
/// unrotated) box coordinates. The fill rule is the outline part's fill rule.
pub(crate) fn outline_rings(e: &Element) -> Option<(Rc<Vec<Vec<Point>>>, FillRule)> {
    let shape = e.shape.as_ref()?;
    let part = shape.parts.iter().find(|p| p.paint == Paint::Outline)?;
    let mut key_hasher = DefaultHasher::new();
    e.w.to_bits().hash(&mut key_hasher);
    e.h.to_bits().hash(&mut key_hasher);
    shape.keep_aspect.hash(&mut key_hasher);
    part.d.hash(&mut key_hasher);
    (part.fill_rule == FillRule::EvenOdd).hash(&mut key_hasher);
    let key = key_hasher.finish();
    OUTLINES.with_borrow_mut(|cache| {
        if let Some(found) = cache.get(&key) {
            return Some((found.clone(), part.fill_rule));
        }
        let data = part_d(e, part)?;
        let rings: Vec<Vec<Point>> = crate::geometry::svg_path(&data)
            .into_iter()
            .filter(|ring| ring.len() >= 2)
            .map(|mut ring| {
                if ring.len() >= 3 && ring.first() == ring.last() {
                    ring.pop();
                }
                ring
            })
            .collect();
        if rings.is_empty() {
            return None;
        }
        if cache.len() >= OUTLINE_CACHE_LIMIT {
            cache.clear();
        }
        let rings = Rc::new(rings);
        cache.insert(key, rings.clone());
        Some((rings, part.fill_rule))
    })
}

thread_local! {
    static OUTLINES: RefCell<HashMap<u64, Rc<Vec<Vec<Point>>>>> = RefCell::new(HashMap::new());
}

fn scene_dash(dash: Option<PartDash>) -> Option<Dash> {
    match dash {
        Some(PartDash::Dashed) => Some(Dash::Dashed),
        Some(PartDash::Dotted) => Some(Dash::Dotted),
        None => None,
    }
}

fn resolve_fill(e: &Element, theme: &crate::render::Theme) -> String {
    let raw = e.style.fill.trim();
    if raw.eq_ignore_ascii_case("paper") {
        crate::contrast::color_to_hex(theme.paper)
    } else {
        e.style.fill.clone()
    }
}

pub(crate) fn solid_fill_color(e: &Element, theme: &crate::render::Theme) -> Option<rune::Color> {
    if e.style.fill_style == FillStyle::None {
        return None;
    }
    let raw = e.style.fill.trim();
    if raw.is_empty() || raw.eq_ignore_ascii_case("transparent") || raw.eq_ignore_ascii_case("none")
    {
        return None;
    }
    let color = if raw.eq_ignore_ascii_case("paper") {
        theme.paper
    } else {
        theme.fill(e)
    };
    (color.a >= 0.5).then_some(color)
}

fn contrasting_inner_stroke(
    e: &Element,
    solid_fill: Option<rune::Color>,
    theme: &crate::render::Theme,
) -> String {
    if let Some(bg) = solid_fill {
        let is_theme_ink = e.style.stroke == "auto" || e.style.stroke == "ink";
        if is_theme_ink {
            return crate::contrast::color_to_hex(theme.on(bg));
        }
    }
    e.style.stroke.clone()
}

/// The ordinary elements a shape expands into: one freehand per part and, when present, a
/// text label placed per the shape's label placement. Uses the default light theme when no
/// active theme is supplied; prefer [`expand_with_theme`] when rendering.
pub fn expand(e: &Element) -> Result<Vec<Element>, SourceError> {
    expand_with_theme(e, &crate::render::Theme::on_paper(None, false))
}

/// Expands a shape using `theme` to keep inner pictogram strokes/ink and inside labels readable
/// against opaque fills on both light and dark themes.
pub fn expand_with_theme(
    e: &Element,
    theme: &crate::render::Theme,
) -> Result<Vec<Element>, SourceError> {
    let Some(shape) = e.shape.as_ref() else {
        return Err(SourceError::new("this shape has no outline data"));
    };
    let solid_fill = solid_fill_color(e, theme);
    let inner_stroke = contrasting_inner_stroke(e, solid_fill, theme);
    let resolved_fill = resolve_fill(e, theme);
    let mut children = Vec::new();
    for (i, part) in shape.parts.iter().enumerate() {
        let Some(d) = part_d(e, part) else {
            return Err(SourceError::new(format!(
                "line {}: part {} has a path that cannot be placed in the box",
                i + 1,
                i + 1
            )));
        };
        let mut child = Element::new("freehand", 0.0, 0.0);
        child.id = format!("{}/part-{i}", e.id);
        child.x = e.x;
        child.y = e.y;
        child.w = e.w;
        child.h = e.h;
        child.d = Some(d);
        child.brush = e.brush;
        child.hand = e.hand;
        child.points.clear();
        let mut style = e.style.clone();
        style.corner_radius = 0.0;
        style.flow = None;
        style.fill_angle = None;
        let multiplier = part.width.unwrap_or(1.0);
        match part.paint {
            Paint::Outline => {
                child.closed = true;
                style.stroke = e.style.stroke.clone();
                style.fill = resolved_fill.clone();
                style.fill_style = e.style.fill_style;
                style.stroke_width = e.style.stroke_width * multiplier;
                style.dash = scene_dash(part.dash).unwrap_or(e.style.dash);
            }
            Paint::Stroke => {
                child.closed = false;
                style.stroke = inner_stroke.clone();
                style.fill = "transparent".into();
                style.fill_style = FillStyle::None;
                style.stroke_width = e.style.stroke_width * multiplier;
                style.dash = scene_dash(part.dash).unwrap_or(e.style.dash);
            }
            Paint::Ink => {
                child.closed = true;
                style.stroke = "transparent".into();
                style.stroke_width = 0.0;
                style.fill = inner_stroke.clone();
                style.fill_style = FillStyle::Solid;
                style.dash = Dash::Solid;
            }
            Paint::Fill => {
                child.closed = true;
                style.stroke = "transparent".into();
                style.stroke_width = 0.0;
                style.fill = resolved_fill.clone();
                style.fill_style = e.style.fill_style;
                style.dash = Dash::Solid;
            }
        }
        child.style = style;
        children.push(child);
    }
    if let Some(label) = label_child(e, shape, solid_fill, theme) {
        children.push(label);
    }
    Ok(children)
}

fn label_child(
    e: &Element,
    shape: &ShapeData,
    solid_fill: Option<rune::Color>,
    theme: &crate::render::Theme,
) -> Option<Element> {
    if shape.label_at == LabelAt::None {
        return None;
    }
    let content = e.label.as_deref()?;
    if content.trim().is_empty() {
        return None;
    }
    let look = crate::render::text::Type {
        font: crate::geometry::font(e),
        size: crate::geometry::font_size(e),
        weight: 550.0,
        italic: crate::render::text::italic(e),
    };
    let (x, y, w, h, align) = match shape.label_at {
        LabelAt::Inside => {
            let [bx, by, bw, bh] = shape.label_box.unwrap_or([0.0, 0.0, 1.0, 1.0]);
            (
                e.x + bx * e.w,
                e.y + by * e.h,
                (bw * e.w).max(1.0),
                (bh * e.h).max(1.0),
                e.style.align.unwrap_or(Align::Center),
            )
        }
        LabelAt::Below | LabelAt::Above | LabelAt::Right => {
            let max_width = 240.0_f32.max(e.w);
            let wrapped = crate::render::text::wrap(content, look, max_width, 8);
            let width = wrapped
                .lines
                .iter()
                .map(|line| crate::render::text::advance(line, look))
                .fold(1.0_f32, f32::max)
                .ceil()
                .max(8.0);
            let height =
                (wrapped.lines.len().max(1) as f32 * look.size * crate::render::text::LINE)
                    .ceil()
                    .max(1.0);
            match shape.label_at {
                LabelAt::Below => (
                    e.x + (e.w - width) / 2.0,
                    e.y + e.h + 6.0,
                    width,
                    height,
                    Align::Center,
                ),
                LabelAt::Above => (
                    e.x + (e.w - width) / 2.0,
                    e.y - 6.0 - height,
                    width,
                    height,
                    Align::Center,
                ),
                LabelAt::Right => (
                    e.x + e.w + 6.0,
                    e.y + (e.h - height) / 2.0,
                    width,
                    height,
                    Align::Left,
                ),
                _ => unreachable!(),
            }
        }
        LabelAt::None => return None,
    };
    let mut child = Element::new("text", 0.0, 0.0);
    child.id = format!("{}/label", e.id);
    child.x = x;
    child.y = y;
    child.w = w;
    child.h = h;
    child.label = Some(content.to_owned());
    let mut style = Style::default();
    let text_color = if shape.label_at == LabelAt::Inside && e.style.text_color.is_none() {
        solid_fill.map(|bg| crate::contrast::color_to_hex(theme.on(bg)))
    } else {
        e.style.text_color.clone()
    };
    style.stroke = text_color.clone().unwrap_or_else(|| "auto".into());
    style.fill = "transparent".into();
    style.stroke_width = 0.0;
    style.opacity = e.style.opacity;
    style.font = e.style.font;
    style.font_size = e.style.font_size;
    style.align = Some(align);
    style.text_color = text_color;
    child.style = style;
    Some(child)
}

/// The box a shape paints, including its external label when it has one.
pub(crate) fn reach(e: &Element) -> [f32; 4] {
    let mut b = [e.x, e.y, e.x + e.w, e.y + e.h];
    let theme = crate::render::Theme::on_paper(None, false);
    if let Some(label) = e
        .shape
        .as_ref()
        .and_then(|shape| label_child(e, shape, None, &theme))
    {
        b = [
            b[0].min(label.x),
            b[1].min(label.y),
            b[2].max(label.x + label.w),
            b[3].max(label.y + label.h),
        ];
    }
    b
}

/// The shape as a registered source element.
pub const KIND: ShapeKind = ShapeKind;
pub struct ShapeKind;

impl SourceKind for ShapeKind {
    fn kind(&self) -> &'static str {
        "shape"
    }

    fn title(&self) -> &'static str {
        "Shape"
    }

    fn source<'e>(&self, _e: &'e Element) -> Option<&'e str> {
        None
    }

    fn source_mut<'e>(&self, _e: &'e mut Element) -> Option<&'e mut String> {
        None
    }

    fn set_source(&self, _e: &mut Element, _text: String) -> Result<Vec<String>, SourceError> {
        Err(SourceError::new(
            "a shape has outline data, not source text",
        ))
    }

    fn clear(&self, e: &mut Element) {
        e.shape = None;
        e.stencil = None;
    }

    fn expand(
        &self,
        e: &Element,
        ctx: &Ctx,
        _reveal: Option<f32>,
    ) -> Result<Vec<Element>, SourceError> {
        expand_with_theme(e, &ctx.resolved_theme())
    }

    fn error_parts(&self, e: &Element, err: &SourceError) -> Vec<Element> {
        let frame = Element {
            id: format!("{}/error", e.id),
            kind: "rect".into(),
            x: e.x,
            y: e.y,
            w: e.w,
            h: e.h,
            style: Style {
                stroke: "#c92a2a".into(),
                fill: "transparent".into(),
                stroke_width: 1.5,
                corner_radius: 10.0,
                ..Style::default()
            },
            ..Element::default()
        };
        let text = Element {
            id: format!("{}/error-text", e.id),
            kind: "text".into(),
            x: e.x + 12.0,
            y: e.y + 12.0,
            w: (e.w - 24.0).max(24.0),
            h: (e.h - 24.0).max(24.0),
            label: Some(format!("Shape error: {}", err.full())),
            style: Style {
                stroke: "transparent".into(),
                fill: "transparent".into(),
                stroke_width: 0.0,
                font_size: Some(14.0),
                align: Some(Align::Left),
                text_color: Some("#c92a2a".into()),
                ..Style::default()
            },
            ..Element::default()
        };
        vec![frame, text]
    }

    fn uses_own_fill(&self) -> bool {
        false
    }

    fn reach(&self, e: &Element) -> [f32; 4] {
        reach(e)
    }

    fn max_chars(&self) -> usize {
        MAX_PATH_CHARS
    }
}

/// A shape element with `parts` in its unit box, at `[x, y]` with `[w, h]`.
#[allow(dead_code)]
pub fn element(id: &str, x: f32, y: f32, w: f32, h: f32, shape: ShapeData) -> Element {
    let mut e = Element::new("shape", 0.0, 0.0);
    e.id = id.to_owned();
    e.x = x;
    e.y = y;
    e.w = w;
    e.h = h;
    e.style.stroke = "auto".into();
    e.style.fill = "transparent".into();
    e.style.corner_radius = 0.0;
    e.shape = Some(shape);
    e
}

/// Builds a shape's document data from a path shape in a pack, with its named ports.
#[allow(dead_code)]
pub fn from_pack_shape(
    _pack: &str,
    _version: &str,
    shape: &crate::packs::format::PackShape,
) -> ShapeData {
    ShapeData {
        parts: shape
            .parts
            .iter()
            .map(|part| ShapePart {
                d: part.d.clone(),
                paint: part.paint,
                dash: part.dash,
                width: part.width,
                fill_rule: part.fill_rule,
            })
            .collect(),
        keep_aspect: shape.keep_aspect,
        label_at: shape.label.at,
        label_box: shape.label.label_box,
    }
}

/// Handy for tests and callers that create a shape from raw parts: the unit-box outline part
/// used by most stencils.
#[allow(dead_code)]
pub fn rect_parts() -> Vec<ShapePart> {
    vec![ShapePart {
        d: "M0 0 L1 0 L1 1 L0 1 Z".into(),
        paint: Paint::Outline,
        ..ShapePart::default()
    }]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::Point;
    use crate::scene::{Document, Element, Port, ShapeData, ShapePart, StencilRef};

    fn square() -> ShapePart {
        ShapePart {
            d: "M0 0 L1 0 L1 1 L0 1 Z".into(),
            paint: Paint::Outline,
            ..ShapePart::default()
        }
    }

    fn shape_elem(id: &str, x: f32, y: f32, w: f32, h: f32) -> Element {
        let mut e = element(
            id,
            x,
            y,
            w,
            h,
            ShapeData {
                parts: vec![square()],
                ..ShapeData::default()
            },
        );
        e.style.stroke = "#112233".into();
        e.style.fill = "#ddeeff".into();
        e.style.stroke_width = 2.0;
        e
    }

    fn bounds(points: &[Point]) -> [f32; 4] {
        points.iter().fold(
            [
                f32::INFINITY,
                f32::INFINITY,
                f32::NEG_INFINITY,
                f32::NEG_INFINITY,
            ],
            |b, p| {
                [
                    b[0].min(p[0]),
                    b[1].min(p[1]),
                    b[2].max(p[0]),
                    b[3].max(p[1]),
                ]
            },
        )
    }

    #[test]
    fn shape_round_trips_through_save_and_load() {
        let mut e = Element::new("shape", 0.0, 0.0);
        e.id = "s1".into();
        e.x = 20.0;
        e.y = 30.0;
        e.w = 80.0;
        e.h = 80.0;
        e.label = Some("Task".into());
        e.shape = Some(ShapeData {
            parts: vec![
                square(),
                ShapePart {
                    d: "M0.2 0.2 L0.8 0.8".into(),
                    paint: Paint::Stroke,
                    dash: Some(PartDash::Dashed),
                    width: Some(1.5),
                    fill_rule: FillRule::NonZero,
                },
                ShapePart {
                    d: "M0.4 0.5 L0.6 0.5".into(),
                    paint: Paint::Ink,
                    dash: None,
                    width: None,
                    fill_rule: FillRule::EvenOdd,
                },
            ],
            keep_aspect: true,
            label_at: LabelAt::Inside,
            label_box: Some([0.1, 0.1, 0.8, 0.2]),
        });
        e.stencil = Some(StencilRef {
            pack: "bpmn".into(),
            id: "task".into(),
            version: "1.0.0".into(),
        });
        e.ports = vec![
            Port {
                name: "n".into(),
                at: [0.5, 0.0],
            },
            Port {
                name: "e".into(),
                at: [1.0, 0.5],
            },
        ];
        let doc = Document {
            elements: vec![e],
            ..Document::default()
        };
        doc.validate().expect("the shape document validates");
        let json = serde_json::to_string(&doc).expect("serialize");
        let loaded: Document = serde_json::from_str(&json).expect("deserialize");
        loaded.validate().expect("the loaded document validates");
        assert_eq!(doc, loaded);
        assert!(json.contains("shape"));
        assert!(json.contains("stencil"));
        assert!(json.contains("ports"));
    }

    #[test]
    fn shape_expands_parts_and_label_with_paint_colours() {
        let mut e = Element::new("shape", 0.0, 0.0);
        e.id = "glyph".into();
        e.x = 100.0;
        e.y = 50.0;
        e.w = 100.0;
        e.h = 100.0;
        e.label = Some("Decision".into());
        e.hand = Some(crate::scene::Hand::Sketch);
        e.brush = Some(crate::scene::Brush::Marker);
        e.style.stroke = "#112233".into();
        e.style.fill = "#ddeeff".into();
        e.style.stroke_width = 2.0;
        e.style.fill_style = FillStyle::Solid;
        e.shape = Some(ShapeData {
            parts: vec![
                square(),
                ShapePart {
                    d: "M0.2 0.2 L0.8 0.8".into(),
                    paint: Paint::Stroke,
                    width: Some(3.0),
                    ..ShapePart::default()
                },
                ShapePart {
                    d: "M0.4 0.5 L0.6 0.5".into(),
                    paint: Paint::Ink,
                    ..ShapePart::default()
                },
                ShapePart {
                    d: "M0.3 0.3 L0.7 0.3 L0.7 0.7 Z".into(),
                    paint: Paint::Fill,
                    ..ShapePart::default()
                },
            ],
            label_at: LabelAt::Below,
            ..ShapeData::default()
        });
        let children = expand(&e).expect("shape expands");
        assert_eq!(children.len(), 5);
        let freehands: Vec<&Element> = children.iter().filter(|c| c.kind == "freehand").collect();
        assert_eq!(freehands.len(), 4);
        assert_eq!(freehands[0].hand, Some(crate::scene::Hand::Sketch));
        assert_eq!(freehands[0].brush, Some(crate::scene::Brush::Marker));
        assert_eq!(freehands[0].style.fill, "#ddeeff");
        assert_eq!(freehands[0].style.stroke, "#112233");
        assert_eq!(freehands[0].style.stroke_width, 2.0);
        assert!(freehands[0].closed);
        assert_eq!(freehands[1].style.stroke_width, 6.0);
        assert_eq!(freehands[1].style.fill, "transparent");
        assert_eq!(freehands[1].style.fill_style, FillStyle::None);
        assert!(!freehands[1].closed);
        assert_eq!(freehands[2].style.fill, "#112233");
        assert_eq!(freehands[2].style.stroke, "transparent");
        assert_eq!(freehands[2].style.stroke_width, 0.0);
        assert_eq!(freehands[3].style.fill, "#ddeeff");
        assert_eq!(freehands[3].style.stroke, "transparent");
        assert_eq!(freehands[3].style.stroke_width, 0.0);

        // The path is in the element's local box coordinates.
        let strokes = crate::geometry::svg_path(freehands[0].d.as_deref().unwrap());
        let points: Vec<Point> = strokes.into_iter().flatten().collect();
        let b = bounds(&points);
        assert!(
            (b[0] - 0.0).abs() < 0.01 && (b[2] - 100.0).abs() < 0.01,
            "{b:?}"
        );
        assert!(
            (b[1] - 0.0).abs() < 0.01 && (b[3] - 100.0).abs() < 0.01,
            "{b:?}"
        );

        let label = children.iter().find(|c| c.kind == "text").unwrap();
        assert_eq!(label.label.as_deref(), Some("Decision"));
        assert!((label.y - (e.y + e.h + 6.0)).abs() < 0.01);
        let center = label.x + label.w / 2.0;
        assert!((center - (e.x + e.w / 2.0)).abs() < 0.5, "{center}");
        assert!(label.h > 0.0);
        assert_eq!(label.style.opacity, e.style.opacity);
    }

    #[test]
    fn inside_label_box_uses_fractions_and_none_hides_label() {
        let mut e = shape_elem("s", 100.0, 100.0, 200.0, 100.0);
        e.label = Some("Inside".into());
        e.shape.as_mut().unwrap().label_at = LabelAt::Inside;
        e.shape.as_mut().unwrap().label_box = Some([0.25, 0.25, 0.5, 0.5]);
        let children = expand(&e).unwrap();
        let label = children.iter().find(|c| c.kind == "text").unwrap();
        assert_eq!(
            (label.x, label.y, label.w, label.h),
            (150.0, 125.0, 100.0, 50.0)
        );
        assert_eq!(label.style.align, Some(Align::Center));

        e.shape.as_mut().unwrap().label_at = LabelAt::None;
        assert!(expand(&e).unwrap().iter().all(|c| c.kind != "text"));
    }

    #[test]
    fn keep_aspect_scales_uniformly_and_centres() {
        let mut e = shape_elem("s", 10.0, 20.0, 200.0, 100.0);
        e.shape.as_mut().unwrap().keep_aspect = true;
        let children = expand(&e).unwrap();
        let d = children[0].d.as_deref().unwrap();
        let points: Vec<Point> = crate::geometry::svg_path(d).into_iter().flatten().collect();
        let b = bounds(&points);
        assert!(
            (b[0] - 50.0).abs() < 0.01 && (b[2] - 150.0).abs() < 0.01,
            "{b:?}"
        );
        assert!(
            (b[1] - 0.0).abs() < 0.01 && (b[3] - 100.0).abs() < 0.01,
            "{b:?}"
        );
        let outline = crate::geometry::outline(&e, 0.05);
        let b = bounds(&outline);
        assert!(
            (b[0] - 60.0).abs() < 0.05 && (b[2] - 160.0).abs() < 0.05,
            "{b:?}"
        );
        assert!(
            (b[1] - 20.0).abs() < 0.05 && (b[3] - 120.0).abs() < 0.05,
            "{b:?}"
        );
    }

    #[test]
    fn shape_outline_contains_hits_edges_and_rotation() {
        let mut e = shape_elem("diamond", 100.0, 100.0, 200.0, 200.0);
        e.shape.as_mut().unwrap().parts = vec![ShapePart {
            d: "M0.5 0 L1 0.5 L0.5 1 L0 0.5 Z".into(),
            paint: Paint::Outline,
            ..ShapePart::default()
        }];
        let doc = Document {
            elements: vec![e.clone()],
            ..Document::default()
        };
        assert_eq!(
            crate::geometry::hit(&doc, 200.0, 200.0).as_deref(),
            Some("diamond")
        );
        assert_eq!(crate::geometry::hit(&doc, 105.0, 105.0), None);
        let right = crate::geometry::edge(&e, [500.0, 200.0]);
        assert!(
            (right[0] - 300.0).abs() < 0.5 && (right[1] - 200.0).abs() < 0.5,
            "{right:?}"
        );
        let top = crate::geometry::edge(&e, [200.0, -100.0]);
        assert!(
            (top[0] - 200.0).abs() < 0.5 && (top[1] - 100.0).abs() < 0.5,
            "{top:?}"
        );
        // A rotated shape still hits its centre and an unrotated corner is now outside.
        let mut rotated = e.clone();
        rotated.rotation = 45.0;
        let rdoc = Document {
            elements: vec![rotated],
            ..Document::default()
        };
        assert_eq!(
            crate::geometry::hit(&rdoc, 200.0, 200.0).as_deref(),
            Some("diamond")
        );
        assert_eq!(crate::geometry::hit(&rdoc, 105.0, 105.0), None);
    }

    #[test]
    fn unfilled_shape_hits_interior_while_unfilled_frame_hits_only_near_its_line() {
        let mut s = shape_elem("stroke", 100.0, 100.0, 200.0, 200.0);
        s.style.fill = "transparent".into();
        s.style.fill_style = FillStyle::None;
        let doc = Document {
            elements: vec![s.clone()],
            ..Document::default()
        };
        assert!(crate::geometry::hit(&doc, 200.0, 100.0).is_some());
        assert!(
            crate::geometry::hit(&doc, 200.0, 200.0).is_some(),
            "unfilled shape interior is clickable so users can select, drag, or double-click to label"
        );

        let mut f = s;
        f.kind = "frame".into();
        let fdoc = Document {
            elements: vec![f],
            ..Document::default()
        };
        assert!(crate::geometry::hit(&fdoc, 200.0, 100.0).is_some());
        assert!(
            crate::geometry::hit(&fdoc, 200.0, 105.0).is_some(),
            "within 6 px of the line"
        );
        assert_eq!(crate::geometry::hit(&fdoc, 200.0, 120.0), None);
    }

    #[test]
    fn even_odd_shape_hole_is_not_hit() {
        let mut e = shape_elem("donut", 0.0, 0.0, 100.0, 100.0);
        e.shape.as_mut().unwrap().parts = vec![ShapePart {
            d: "M0 0 L1 0 L1 1 L0 1 Z M0.25 0.25 L0.75 0.25 L0.75 0.75 L0.25 0.75 Z".into(),
            paint: Paint::Outline,
            fill_rule: FillRule::EvenOdd,
            ..ShapePart::default()
        }];
        let doc = Document {
            elements: vec![e],
            ..Document::default()
        };
        assert!(crate::geometry::hit(&doc, 10.0, 50.0).is_some());
        assert_eq!(
            crate::geometry::hit(&doc, 50.0, 50.0),
            None,
            "the hole is not hit"
        );
    }

    #[test]
    fn shape_takes_part_in_boolean_union() {
        let shape = shape_elem("box", 0.0, 0.0, 100.0, 100.0);
        let mut circle = Element::new("ellipse", 0.0, 0.0);
        circle.id = "circle".into();
        circle.x = 0.0;
        circle.y = 0.0;
        circle.w = 100.0;
        circle.h = 100.0;
        let doc = Document {
            elements: vec![shape, circle],
            ..Document::default()
        };
        let mut n = 0;
        let outcome = crate::boolean_ops::apply(
            &doc,
            &["box".to_string(), "circle".to_string()],
            crate::boolean_ops::BooleanOp::Union,
            &mut || {
                n += 1;
                format!("result{n}")
            },
        )
        .expect("shape and ellipse combine");
        assert_eq!(outcome.result_ids.len(), 1);
        let result = &outcome.document.elements[0];
        assert_eq!(result.kind, "freehand");
        assert!(result.closed);
        assert!(result.shape.is_none());
    }

    #[test]
    fn invalid_shapes_ports_and_stencils_are_refused() {
        let ok = Document {
            elements: vec![shape_elem("s", 0.0, 0.0, 50.0, 50.0)],
            ..Document::default()
        };
        ok.validate().expect("valid shape");

        let mut missing = ok.clone();
        missing.elements[0].shape = None;
        assert!(missing.validate().is_err());

        let mut two_outlines = ok.clone();
        two_outlines.elements[0]
            .shape
            .as_mut()
            .unwrap()
            .parts
            .push(square());
        assert!(two_outlines.validate().is_err());

        let mut outline_not_first = ok.clone();
        let parts = &mut outline_not_first.elements[0].shape.as_mut().unwrap().parts;
        parts.insert(
            0,
            ShapePart {
                d: "M0 0 L1 0".into(),
                paint: Paint::Stroke,
                ..ShapePart::default()
            },
        );
        assert!(outline_not_first.validate().is_err());

        let mut bad_box = ok.clone();
        bad_box.elements[0].shape.as_mut().unwrap().label_box = Some([0.8, 0.0, 0.5, 1.0]);
        assert!(bad_box.validate().is_err());

        let mut arrow = Element::new("arrow", 0.0, 0.0);
        arrow.ports = vec![Port {
            name: "e".into(),
            at: [1.0, 0.5],
        }];
        assert!(
            Document {
                elements: vec![arrow],
                ..Document::default()
            }
            .validate()
            .is_err()
        );

        let mut dup = ok.clone();
        let e = &mut dup.elements[0];
        e.ports = vec![
            Port {
                name: "e".into(),
                at: [1.0, 0.5],
            },
            Port {
                name: "E".into(),
                at: [0.0, 0.5],
            },
        ];
        assert!(dup.validate().is_err());

        let mut long_stencil = ok.clone();
        long_stencil.elements[0].stencil = Some(StencilRef {
            pack: "x".repeat(41),
            id: "s".into(),
            version: "1".into(),
        });
        assert!(long_stencil.validate().is_err());
    }

    #[test]
    fn shape_and_port_edits_change_spatial_and_render_hashes() {
        let mut e = shape_elem("s", 10.0, 10.0, 80.0, 80.0);
        e.ports = vec![Port {
            name: "e".into(),
            at: [1.0, 0.5],
        }];
        let doc = Document {
            elements: vec![e.clone()],
            ..Document::default()
        };
        let spatial = crate::spatial::DocCache::cached(&doc).fingerprint();
        let theme = crate::render::Theme::on_paper(None, false);
        let render = crate::render::element_fingerprint(&e, &theme, 1.0, None, &[], None, 2, None);

        let mut moved_port = doc.clone();
        moved_port.elements[0].ports[0].at = [0.5, 1.0];
        assert_ne!(
            crate::spatial::DocCache::cached(&moved_port).fingerprint(),
            spatial
        );
        let moved = &moved_port.elements[0];
        assert_ne!(
            crate::render::element_fingerprint(moved, &theme, 1.0, None, &[], None, 2, None),
            render
        );

        let mut changed_shape = doc.clone();
        changed_shape.elements[0].shape.as_mut().unwrap().parts[0].d =
            "M0 0 L1 0.2 L1 1 L0 1 Z".into();
        assert_ne!(
            crate::spatial::DocCache::cached(&changed_shape).fingerprint(),
            spatial
        );

        let mut changed_stencil = doc.clone();
        changed_stencil.elements[0].stencil = Some(StencilRef {
            pack: "p".into(),
            id: "i".into(),
            version: "1".into(),
        });
        assert_ne!(
            crate::spatial::DocCache::cached(&changed_stencil).fingerprint(),
            spatial
        );
    }

    #[test]
    fn shape_binding_keeps_port_anchor_when_shape_resized() {
        let mut shape = shape_elem("box", 100.0, 100.0, 100.0, 100.0);
        shape.ports = vec![Port {
            name: "e".into(),
            at: [1.0, 0.5],
        }];
        let mut arrow = Element::new("arrow", 0.0, 0.0);
        arrow.id = "arr".into();
        arrow.points = vec![[0.0, 0.0], [10.0, 0.0]];
        let mut doc = Document {
            elements: vec![shape, arrow],
            ..Document::default()
        };
        crate::ports::bind(
            &mut doc,
            "arr",
            crate::components::End::End,
            "box",
            Some("e"),
        )
        .unwrap();
        let before = crate::geometry::arrow_points(&doc, &doc.elements[1]);
        assert!((before[1][0] - 200.0).abs() < 0.01 && (before[1][1] - 150.0).abs() < 0.01);
        doc.elements[0].w = 200.0;
        let after = crate::geometry::arrow_points(&doc, &doc.elements[1]);
        assert!((after[1][0] - 300.0).abs() < 0.01 && (after[1][1] - 150.0).abs() < 0.01);
    }

    #[test]
    fn dark_theme_adapts_inner_pictogram_strokes_ink_and_inside_labels() {
        let dark = crate::render::Theme::on_paper(None, true);
        let mut e = shape_elem("aws-like", 0.0, 0.0, 80.0, 80.0);
        e.label = Some("Service".into());
        e.style.fill = "#fbe4cc".into();
        e.style.fill_style = FillStyle::Solid;
        e.style.stroke = "auto".into();
        e.style.text_color = None;
        e.shape = Some(ShapeData {
            parts: vec![
                square(),
                ShapePart {
                    d: "M0.2 0.2 L0.8 0.8".into(),
                    paint: Paint::Stroke,
                    ..ShapePart::default()
                },
                ShapePart {
                    d: "M0.4 0.4 L0.6 0.4 L0.6 0.6 Z".into(),
                    paint: Paint::Ink,
                    ..ShapePart::default()
                },
            ],
            label_at: LabelAt::Inside,
            ..ShapeData::default()
        });
        let children = expand_with_theme(&e, &dark).unwrap();
        let bg = rune::color::hex("#fbe4cc").unwrap();
        // Outer outline remains "auto" (follows theme ink against dark paper).
        assert_eq!(children[0].style.stroke, "auto");
        // Inner stroke and ink parts contrast strongly against the pastel fill.
        let inner_stroke = rune::color::hex(&children[1].style.stroke).unwrap();
        assert!(
            crate::render::Theme::contrast_ratio(inner_stroke, bg) >= 4.5,
            "inner stroke {} lacks contrast on #fbe4cc",
            children[1].style.stroke
        );
        let inner_ink = rune::color::hex(&children[2].style.fill).unwrap();
        assert!(
            crate::render::Theme::contrast_ratio(inner_ink, bg) >= 4.5,
            "inner ink {} lacks contrast on #fbe4cc",
            children[2].style.fill
        );
        // Inside label contrasts strongly against the pastel fill on dark themes.
        let label = children.iter().find(|c| c.kind == "text").unwrap();
        let label_color = label.style.text_color.as_deref().unwrap();
        let label_rgb = rune::color::hex(label_color).unwrap();
        assert!(
            crate::render::Theme::contrast_ratio(label_rgb, bg) >= 4.5,
            "inside label {label_color} lacks contrast on #fbe4cc"
        );
    }

    #[test]
    fn paper_fill_follows_dark_and_light_theme_paper() {
        let dark = crate::render::Theme::on_paper(None, true);
        let light = crate::render::Theme::on_paper(None, false);
        let mut e = shape_elem("flow", 0.0, 0.0, 120.0, 60.0);
        e.label = Some("Step".into());
        e.style.fill = "paper".into();
        e.style.fill_style = FillStyle::Solid;
        e.style.stroke = "auto".into();
        e.style.text_color = None;
        e.shape = Some(ShapeData {
            parts: vec![square()],
            label_at: LabelAt::Inside,
            ..ShapeData::default()
        });

        let dark_children = expand_with_theme(&e, &dark).unwrap();
        assert_eq!(
            dark_children[0].style.fill,
            crate::contrast::color_to_hex(dark.paper)
        );
        let dark_label = dark_children.iter().find(|c| c.kind == "text").unwrap();
        let dark_label_rgb =
            rune::color::hex(dark_label.style.text_color.as_deref().unwrap()).unwrap();
        assert!(crate::render::Theme::contrast_ratio(dark_label_rgb, dark.paper) >= 4.5);

        let light_children = expand_with_theme(&e, &light).unwrap();
        assert_eq!(
            light_children[0].style.fill,
            crate::contrast::color_to_hex(light.paper)
        );
    }
}
