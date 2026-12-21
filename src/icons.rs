#![allow(dead_code)] // Placed by the Shapes panel and script API packages.
//! Pack icons in two looks: a faithful SVG *Picture* and a hand-drawn *Ink* shape.
//!
//! An icon placed in the Picture look is an ordinary image element whose SVG asset is embedded
//! in the drawing, with its label as a separate text element grouped with it (group id
//! `icon-<uuid>`). In the Ink look the SVG is converted once into a [`ShapeData`] with one
//! `outline` part for the largest closed area and `stroke` parts for the rest; the element's
//! fill is a marker wash of the icon's dominant colour. Changing look replaces the element in
//! place, keeping its id, box, label, ports, stencil, bindings and group.
use crate::ai::IconLook;
use crate::assets::Assets;
use crate::geometry;
use crate::packs::format::{LabelAt, PackShape, Paint as PartPaint, ShapeType};
use crate::scene::{
    Align, Author, Document, Element, FillStyle, Font, Hand, ImageData, Port, ShapeData, ShapePart,
    StencilRef, Style,
};
use kurbo::{Affine, BezPath, PathEl, Shape as KurboShape};
use uuid::Uuid;

/// The stroke width a new ink icon takes when the caller gives none.
pub const DEFAULT_STROKE_WIDTH: f32 = 2.0;
/// Alpha byte of the marker wash saved on an Ink icon: translucent enough that the icon's
/// internal glyphs stay legible on both light and dark paper.
pub const MARKER_WASH_ALPHA: u8 = 0x80;

/// The style inputs for placing an icon. The caller supplies the drawing's current defaults.
#[derive(Clone, Debug)]
pub struct IconStyle {
    pub stroke: String,
    pub stroke_width: f32,
    /// `None` is the clean hand (the document's absent-hand convention).
    pub hand: Option<Hand>,
    pub opacity: f32,
    pub font: Option<Font>,
    pub font_size: Option<f32>,
    pub text_color: Option<String>,
    pub align: Option<Align>,
}

impl Default for IconStyle {
    fn default() -> Self {
        Self {
            stroke: "auto".into(),
            stroke_width: DEFAULT_STROKE_WIDTH,
            hand: None,
            opacity: 1.0,
            font: None,
            font_size: None,
            text_color: None,
            align: None,
        }
    }
}

/// The ports a pack shape declares, in element form.
pub fn ports_from_shape(shape: &PackShape) -> Vec<Port> {
    shape
        .ports
        .list()
        .into_iter()
        .map(|port| Port {
            name: port.name,
            at: port.at,
        })
        .collect()
}

/// Which look an icon element is in, or `None` when it is not a placed icon.
pub fn look_of(e: &Element) -> Option<IconLook> {
    e.stencil.as_ref()?;
    if e.kind == "image" && e.image.is_some() {
        Some(IconLook::Picture)
    } else if e.kind == "shape" && e.shape.is_some() {
        Some(IconLook::Ink)
    } else {
        None
    }
}

/// Whether `e` is a placed icon in either look.
pub fn is_icon(e: &Element) -> bool {
    look_of(e).is_some()
}

fn svg_of(shape: &PackShape) -> Result<&str, String> {
    if shape.kind != ShapeType::Icon {
        return Err(format!("{} is not an icon", shape.name));
    }
    shape
        .svg
        .as_deref()
        .ok_or_else(|| format!("{} has no SVG", shape.name))
}

/// Places one pack icon centred on `at`, in the chosen look. `size` defaults to the pack's size
/// for the shape. Returns the main element first and, for a Picture icon with a label, its
/// grouped text element second.
#[allow(clippy::too_many_arguments)]
pub fn place(
    assets: &Assets,
    pack: &str,
    version: &str,
    shape: &PackShape,
    at: [f32; 2],
    size: Option<[f32; 2]>,
    label: Option<&str>,
    look: IconLook,
    style: &IconStyle,
) -> Result<Vec<Element>, String> {
    let svg = svg_of(shape)?;
    let [w, h] = size.unwrap_or(shape.size);
    if !(w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0) {
        return Err("An icon needs a positive finite size".into());
    }
    let x = at[0] - w / 2.0;
    let y = at[1] - h / 2.0;
    let stencil = StencilRef {
        pack: pack.to_owned(),
        id: shape.id.clone(),
        version: version.to_owned(),
    };
    match look {
        IconLook::Picture => {
            picture_elements(assets, &stencil, shape, svg, x, y, w, h, label, style)
        }
        IconLook::Ink => Ok(vec![ink_element(
            &stencil, shape, svg, x, y, w, h, label, style,
        )?]),
    }
}

#[allow(clippy::too_many_arguments)]
fn picture_elements(
    assets: &Assets,
    stencil: &StencilRef,
    shape: &PackShape,
    svg: &str,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    label: Option<&str>,
    style: &IconStyle,
) -> Result<Vec<Element>, String> {
    let added = assets
        .add_bytes(svg.as_bytes())
        .map_err(|e| format!("Cannot store the icon's SVG: {e}"))?;
    let mut e = Element::new("image", x + w / 2.0, y + h / 2.0);
    e.x = x;
    e.y = y;
    e.w = w;
    e.h = h;
    e.image = Some(ImageData {
        asset: added.name,
        natural: added.natural,
        ..ImageData::default()
    });
    e.style.fill = "transparent".into();
    e.style.stroke = "transparent".into();
    e.style.stroke_width = 0.0;
    e.style.opacity = style.opacity;
    e.stencil = Some(stencil.clone());
    e.ports = ports_from_shape(shape);
    e.author = Some(Author::User);
    let label = label.filter(|text| !text.trim().is_empty());
    let has_label = label.is_some() && shape.label.at != LabelAt::None;
    if !has_label {
        return Ok(vec![e]);
    }
    let group = format!("icon-{}", Uuid::new_v4().simple());
    e.group = Some(group.clone());
    let text = label_element(
        &e,
        shape.label.at,
        shape.label.label_box,
        label.unwrap_or_default(),
        style,
        Some(group),
    );
    Ok(vec![e, text])
}

#[allow(clippy::too_many_arguments)]
fn ink_element(
    stencil: &StencilRef,
    shape: &PackShape,
    svg: &str,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    label: Option<&str>,
    style: &IconStyle,
) -> Result<Element, String> {
    let mut data = ink_shape_for(svg, [w, h], shape.keep_aspect, style.stroke_width)?;
    data.keep_aspect = shape.keep_aspect;
    data.label_at = shape.label.at;
    data.label_box = shape.label.label_box;
    let mut e = Element::new("shape", x + w / 2.0, y + h / 2.0);
    e.x = x;
    e.y = y;
    e.w = w;
    e.h = h;
    e.shape = Some(data);
    e.label = label
        .filter(|text| !text.trim().is_empty())
        .map(str::to_owned);
    e.stencil = Some(stencil.clone());
    e.ports = ports_from_shape(shape);
    e.author = Some(Author::User);
    e.hand = style.hand.filter(|hand| *hand != Hand::Clean);
    e.style = Style {
        stroke: style.stroke.clone(),
        fill: marker_wash(svg).unwrap_or_else(|| "transparent".into()),
        stroke_width: style.stroke_width.clamp(0.0, 100.0),
        corner_radius: 0.0,
        opacity: style.opacity.clamp(0.0, 1.0),
        fill_style: FillStyle::Marker,
        font: style.font,
        font_size: style.font_size,
        align: style.align,
        text_color: style.text_color.clone(),
        ..Style::default()
    };
    Ok(e)
}

/// A text element for an icon's label, laid out relative to `anchor` using the same rules as a
/// shape's own expanded label.
fn label_element(
    anchor: &Element,
    at: LabelAt,
    label_box: Option<[f32; 4]>,
    content: &str,
    style: &IconStyle,
    group: Option<String>,
) -> Element {
    let font = style.font.unwrap_or_default();
    let size = style.font_size.unwrap_or(14.0);
    let look = crate::render::text::Type {
        font,
        size,
        weight: 550.0,
        italic: false,
    };
    let (x, y, w, h, align) = match at {
        LabelAt::Inside => {
            let [bx, by, bw, bh] = label_box.unwrap_or([0.0, 0.0, 1.0, 1.0]);
            (
                anchor.x + bx * anchor.w,
                anchor.y + by * anchor.h,
                (bw * anchor.w).max(1.0),
                (bh * anchor.h).max(1.0),
                style.align.unwrap_or(Align::Center),
            )
        }
        LabelAt::Below | LabelAt::Above | LabelAt::Right => {
            let max_width = 240.0_f32.max(anchor.w);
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
            match at {
                LabelAt::Below => (
                    anchor.x + (anchor.w - width) / 2.0,
                    anchor.y + anchor.h + 6.0,
                    width,
                    height,
                    Align::Center,
                ),
                LabelAt::Above => (
                    anchor.x + (anchor.w - width) / 2.0,
                    anchor.y - 6.0 - height,
                    width,
                    height,
                    Align::Center,
                ),
                LabelAt::Right => (
                    anchor.x + anchor.w + 6.0,
                    anchor.y + (anchor.h - height) / 2.0,
                    width,
                    height,
                    Align::Left,
                ),
                _ => unreachable!(),
            }
        }
        LabelAt::None => (
            anchor.x,
            anchor.y,
            anchor.w.max(1.0),
            anchor.h.max(1.0),
            Align::Center,
        ),
    };
    let mut child = Element::new("text", x + w / 2.0, y + h / 2.0);
    child.x = x;
    child.y = y;
    child.w = w;
    child.h = h;
    child.label = Some(content.to_owned());
    child.group = group;
    child.author = Some(Author::User);
    child.style = Style {
        stroke: style.text_color.clone().unwrap_or_else(|| "auto".into()),
        fill: "transparent".into(),
        stroke_width: 0.0,
        corner_radius: 0.0,
        opacity: style.opacity,
        font: style.font,
        font_size: style.font_size,
        align: Some(align),
        text_color: style.text_color.clone(),
        ..Style::default()
    };
    child
}

/// The distinct colours an SVG uses, most used first, picking the first non-grey one as the
/// icon's dominant colour (its marker wash). `None` for a strictly grey icon.
pub fn dominant_colour(svg: &str) -> Option<String> {
    for colour in crate::svg_colors::colors(svg) {
        let Some([r, g, b, _]) = crate::import::colour::rgba(&colour) else {
            continue;
        };
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        if max - min >= 12 {
            return Some(colour);
        }
    }
    None
}

/// The marker wash for an icon: its dominant colour with a translucent alpha so the stroke
/// glyphs drawn over the wash stay readable on light and dark paper. `None` for a grey icon.
pub fn marker_wash(svg: &str) -> Option<String> {
    let colour = dominant_colour(svg)?;
    let digits = colour.strip_prefix('#')?;
    if digits.len() == 6 && digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(format!("#{digits}{MARKER_WASH_ALPHA:02x}"))
    } else {
        Some(colour)
    }
}

/// Converts an SVG icon into the unit-box `shape` data of the Ink look: every path becomes a
/// part, the largest closed path is the outline and the rest are strokes.
pub fn ink_shape(svg: &str) -> Result<ShapeData, String> {
    ink_shape_with(svg, 1.0, DEFAULT_STROKE_WIDTH)
}

/// The ink shape for an icon placed at `box`, preserving the SVG's relative stroke weights at
/// that size for the element's stroke width. `box` is the element's own `[w, h]`.
fn ink_shape_for(
    svg: &str,
    box_size: [f32; 2],
    keep_aspect: bool,
    stroke_width: f32,
) -> Result<ShapeData, String> {
    let (_, natural) = crate::assets::sniff(svg.as_bytes())
        .map_err(|e| format!("Cannot read the icon's SVG: {e}"))?;
    let (nw, nh) = (natural[0].max(1e-6), natural[1].max(1e-6));
    let sx = box_size[0].max(0.0) / nw;
    let sy = box_size[1].max(0.0) / nh;
    let scale = if keep_aspect {
        sx.min(sy)
    } else {
        (sx + sy) / 2.0
    }
    .max(1e-6);
    ink_shape_with(svg, scale, stroke_width.max(0.01))
}

fn ink_shape_with(svg: &str, scale: f32, stroke_width: f32) -> Result<ShapeData, String> {
    let (extension, natural) = crate::assets::sniff(svg.as_bytes())
        .map_err(|e| format!("Cannot read the icon's SVG: {e}"))?;
    if extension != "svg" {
        return Err("The icon is not an SVG".into());
    }
    let (nw, nh) = (natural[0].max(1e-6), natural[1].max(1e-6));
    let canvas = crate::import::svg::import(svg, Hand::Clean)?;
    let mut paths: Vec<InkPath> = Vec::new();
    for e in &canvas.elements {
        if e.kind == "text" {
            continue;
        }
        let Some(path) = normalized_path(e, nw, nh)? else {
            continue;
        };
        let part_width = path
            .source_width
            .map(|width| (width * scale / stroke_width).clamp(0.5, 6.0));
        paths.push(InkPath {
            width: part_width,
            ..path
        });
    }
    if paths.is_empty() {
        return Err("The icon has no paths to draw as ink".into());
    }
    if paths.len() > crate::shape::MAX_PARTS {
        return Err(format!(
            "The icon has {} paths; ink allows at most {}",
            paths.len(),
            crate::shape::MAX_PARTS
        ));
    }
    let total_chars: usize = paths.iter().map(|path| path.d.chars().count()).sum();
    if total_chars > crate::shape::MAX_PATH_CHARS {
        return Err("The icon's paths are too long to draw as ink".into());
    }
    let outline = paths
        .iter()
        .enumerate()
        .filter(|(_, path)| path.closed)
        .max_by(|a, b| a.1.area.total_cmp(&b.1.area))
        .map(|(i, _)| i);
    let mut parts = Vec::with_capacity(paths.len());
    if let Some(i) = outline {
        parts.push(ShapePart {
            d: paths[i].d.clone(),
            paint: PartPaint::Outline,
            width: paths[i].width,
            ..ShapePart::default()
        });
    }
    for (i, path) in paths.into_iter().enumerate() {
        if Some(i) == outline {
            continue;
        }
        parts.push(ShapePart {
            d: path.d,
            paint: PartPaint::Stroke,
            width: path.width,
            ..ShapePart::default()
        });
    }
    Ok(ShapeData {
        parts,
        keep_aspect: false,
        label_at: LabelAt::Inside,
        label_box: None,
    })
}

/// One imported SVG element as a unit-box path and what the Ink conversion needs to know about it.
struct InkPath {
    d: String,
    closed: bool,
    /// Filled area, for picking the outline.
    area: f64,
    /// The SVG element's own stroke width when it is visible, kept to preserve glyph weight.
    source_width: Option<f32>,
    /// Multiplier relative to the shape's stroke width, filled in once the box is known.
    width: Option<f32>,
}

/// One imported SVG element as a unit-box path string, whether it is closed, and its filled area
/// (for picking the outline). `None` for an element with no geometry.
fn normalized_path(e: &Element, nw: f32, nh: f32) -> Result<Option<InkPath>, String> {
    let scale = Affine::scale_non_uniform(1.0 / f64::from(nw), 1.0 / f64::from(nh));
    let to_abs = Affine::translate((f64::from(e.x), f64::from(e.y)));
    let mut closed = false;
    let path = match e.kind.as_str() {
        "freehand" => {
            let Some(source) = e.d.as_deref() else {
                return Ok(None);
            };
            let Ok(mut path) = BezPath::from_svg(source) else {
                return Ok(None);
            };
            closed = e.closed
                || path
                    .elements()
                    .iter()
                    .any(|el| matches!(el, PathEl::ClosePath));
            path.apply_affine(scale * to_abs);
            path
        }
        "rect" => {
            closed = true;
            let x0 = f64::from(e.x);
            let y0 = f64::from(e.y);
            let x1 = f64::from(e.x + e.w);
            let y1 = f64::from(e.y + e.h);
            let mut path = if e.style.corner_radius > 0.25 && e.w > 0.0 && e.h > 0.0 {
                let r = f64::from(e.style.corner_radius).min(f64::from(e.w.min(e.h)) / 2.0);
                kurbo::RoundedRect::new(x0, y0, x1, y1, r).to_path(0.05)
            } else {
                kurbo::Rect::new(x0, y0, x1, y1).to_path(0.05)
            };
            path.apply_affine(scale);
            path
        }
        "ellipse" => {
            closed = true;
            let mut path = kurbo::Ellipse::new(
                (f64::from(e.x + e.w / 2.0), f64::from(e.y + e.h / 2.0)),
                (f64::from(e.w / 2.0).max(0.0), f64::from(e.h / 2.0).max(0.0)),
                0.0,
            )
            .to_path(0.05);
            path.apply_affine(scale);
            path
        }
        "line" => {
            if e.points.len() < 2 {
                return Ok(None);
            }
            let mut path = BezPath::new();
            for (i, p) in e.points.iter().enumerate() {
                let point = kurbo::Point::new(f64::from(e.x + p[0]), f64::from(e.y + p[1]));
                if i == 0 {
                    path.move_to(point);
                } else {
                    path.line_to(point);
                }
            }
            path.apply_affine(scale);
            path
        }
        _ => {
            let Some(source) = e.d.as_deref() else {
                return Ok(None);
            };
            let Ok(path) = BezPath::from_svg(source) else {
                return Ok(None);
            };
            path
        }
    };
    if path.elements().is_empty() {
        return Ok(None);
    }
    let area = if closed {
        KurboShape::area(&path).abs()
    } else {
        0.0
    };
    let d = path.to_svg();
    if d.is_empty() {
        return Ok(None);
    }
    let stroke_visible =
        crate::import::colour::rgba(&e.style.stroke).is_some_and(|[_, _, _, alpha]| alpha > 0);
    let source_width =
        (stroke_visible && e.style.stroke_width > 0.0).then_some(e.style.stroke_width);
    Ok(Some(InkPath {
        d,
        closed,
        area,
        source_width,
        width: None,
    }))
}

/// A minimal SVG for an ink shape's own parts, used by Change look when the source pack is not
/// installed. It draws the same outline and strokes with the shape's current colours.
pub fn shape_to_svg(e: &Element) -> Result<String, String> {
    let shape = e
        .shape
        .as_ref()
        .ok_or_else(|| "This element has no shape outline".to_string())?;
    if shape.parts.is_empty() {
        return Err("This shape has no parts to draw".into());
    }
    let w = e.w.max(1.0);
    let h = e.h.max(1.0);
    let placement = if shape.keep_aspect {
        let side = w.min(h);
        Affine::new([
            f64::from(side),
            0.0,
            0.0,
            f64::from(side),
            f64::from((w - side) / 2.0),
            f64::from((h - side) / 2.0),
        ])
    } else {
        Affine::new([f64::from(w), 0.0, 0.0, f64::from(h), 0.0, 0.0])
    };
    let real_colour = |c: &str, fallback: &str| -> String {
        if c == "auto" || c == "transparent" || c.is_empty() {
            fallback.to_owned()
        } else {
            c.to_owned()
        }
    };
    let fill = real_colour(&e.style.fill, "none");
    let stroke_fallback = if fill != "none" {
        rune::color::hex(&fill)
            .filter(|c| c.a >= 0.5)
            .map(|bg| {
                let theme = crate::render::Theme::on_paper(None, false);
                crate::contrast::color_to_hex(theme.on(bg))
            })
            .unwrap_or_else(|| "currentColor".to_owned())
    } else {
        "currentColor".to_owned()
    };
    let stroke = real_colour(&e.style.stroke, &stroke_fallback);
    let sw = e.style.stroke_width.max(0.0);
    let mut body = String::new();
    for part in &shape.parts {
        let Some(d) = geometry::transform_svg_path(&part.d, placement) else {
            continue;
        };
        let d = xml_attr(&d);
        let (part_fill, part_stroke, part_width) = match part.paint {
            PartPaint::Outline => (fill.as_str(), stroke.as_str(), sw),
            PartPaint::Stroke => ("none", stroke.as_str(), sw),
            PartPaint::Ink => (stroke.as_str(), "none", 0.0),
            PartPaint::Fill => (fill.as_str(), "none", 0.0),
        };
        let width = part_width * part.width.unwrap_or(1.0);
        let rule = if part.fill_rule == crate::packs::format::FillRule::EvenOdd {
            "evenodd"
        } else {
            "nonzero"
        };
        let dash = match part.dash {
            Some(crate::packs::format::Dash::Dashed) => {
                format!(" stroke-dasharray=\"{}\"", width * 4.0)
            }
            Some(crate::packs::format::Dash::Dotted) => {
                format!(" stroke-dasharray=\"{}\"", width.max(1.0))
            }
            None => String::new(),
        };
        body.push_str(&format!(
            "<path d=\"{}\" fill=\"{}\" fill-rule=\"{}\" stroke=\"{}\" stroke-width=\"{}\"{} />",
            d, part_fill, rule, part_stroke, width, dash
        ));
    }
    Ok(format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {w} {h}\" width=\"{w}\" height=\"{h}\">{body}</svg>"
    ))
}

fn xml_attr(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            other => out.push(other),
        }
    }
    out
}

fn infer_label_placement(anchor: &Element, label: &Element) -> (LabelAt, Option<[f32; 4]>) {
    if label.x >= anchor.x + anchor.w - 0.5 {
        return (LabelAt::Right, None);
    }
    if label.y >= anchor.y + anchor.h - 0.5 {
        return (LabelAt::Below, None);
    }
    if label.y + label.h <= anchor.y + 0.5 {
        return (LabelAt::Above, None);
    }
    if anchor.w > 0.0 && anchor.h > 0.0 {
        let clamp = |v: f32| v.clamp(0.0, 1.0);
        let x = clamp((label.x - anchor.x) / anchor.w);
        let y = clamp((label.y - anchor.y) / anchor.h);
        let w = clamp(label.w / anchor.w).min(1.0 - x).max(0.01);
        let h = clamp(label.h / anchor.h).min(1.0 - y).max(0.01);
        (LabelAt::Inside, Some([x, y, w, h]))
    } else {
        (LabelAt::Inside, None)
    }
}

/// Switches a placed icon to `to` in `doc`, in place. `id` stays the same (with its bindings),
/// and box, rotation, label, ports, stencil and group are kept. For Ink to Picture, `source_svg`
/// is the original SVG when known (the pack's copy); otherwise a simple SVG is built from the
/// shape's parts. Returns the new look.
pub fn convert_look(
    assets: &Assets,
    doc: &mut Document,
    id: &str,
    to: IconLook,
    source_svg: Option<&str>,
    style: &IconStyle,
) -> Result<IconLook, String> {
    let index = doc
        .elements
        .iter()
        .position(|e| e.id == id)
        .ok_or_else(|| format!("No element called {id}"))?;
    let old = doc.elements[index].clone();
    let current = look_of(&old).ok_or_else(|| "The selected element is not an icon".to_string())?;
    if current == to {
        return Ok(current);
    }
    match (current, to) {
        (IconLook::Picture, IconLook::Ink) => {
            let image = old
                .image
                .as_ref()
                .ok_or_else(|| "The icon picture has no image".to_string())?;
            let bytes = assets
                .load(&image.asset)
                .map_err(|e| format!("Cannot read the icon's SVG: {e}"))?;
            let svg = String::from_utf8(bytes)
                .map_err(|_| "The icon's picture is not an SVG".to_string())?;
            let mut label_text: Option<String> = None;
            let mut label_style: Option<Style> = None;
            let mut placement = (LabelAt::None, None);
            let mut remove_ids: Vec<String> = Vec::new();
            if let Some(group) = old.group.as_deref() {
                for (i, e) in doc.elements.iter().enumerate() {
                    if i != index
                        && e.kind == "text"
                        && e.group.as_deref() == Some(group)
                        && !e.label.as_deref().unwrap_or("").trim().is_empty()
                    {
                        if label_text.is_none() {
                            label_text = e.label.clone();
                            label_style = Some(e.style.clone());
                            placement = infer_label_placement(&old, e);
                            remove_ids.push(e.id.clone());
                        } else if group.starts_with("icon-") {
                            remove_ids.push(e.id.clone());
                        }
                    }
                }
            }
            let mut ink_style = style.clone();
            ink_style.opacity = old.style.opacity;
            if let Some(label_style) = &label_style {
                ink_style.font = label_style.font.or(ink_style.font);
                ink_style.font_size = label_style.font_size.or(ink_style.font_size);
                ink_style.text_color = label_style.text_color.clone().or(ink_style.text_color);
                ink_style.align = label_style.align.or(ink_style.align);
            }
            let mut data = ink_shape_for(&svg, [old.w, old.h], true, ink_style.stroke_width)?;
            data.keep_aspect = true;
            data.label_at = placement.0;
            data.label_box = placement.1;
            let mut e = old.clone();
            e.kind = "shape".into();
            e.image = None;
            e.shape = Some(data);
            e.label = label_text;
            e.hand = ink_style.hand.filter(|hand| *hand != Hand::Clean);
            e.style = Style {
                stroke: ink_style.stroke.clone(),
                fill: marker_wash(&svg).unwrap_or_else(|| "transparent".into()),
                stroke_width: ink_style.stroke_width.clamp(0.0, 100.0),
                corner_radius: 0.0,
                opacity: old.style.opacity.clamp(0.0, 1.0),
                fill_style: FillStyle::Marker,
                font: ink_style.font,
                font_size: ink_style.font_size,
                align: ink_style.align,
                text_color: ink_style.text_color.clone(),
                ..Style::default()
            };
            doc.elements[index] = e;
            if !remove_ids.is_empty() {
                doc.elements
                    .retain(|e| !remove_ids.iter().any(|id| id == &e.id));
            }
            crate::ports::refresh(doc);
            Ok(IconLook::Ink)
        }
        (IconLook::Ink, IconLook::Picture) => {
            let shape_data = old
                .shape
                .clone()
                .ok_or_else(|| "The icon shape has no outline data".to_string())?;
            let svg = match source_svg {
                Some(svg) => svg.to_owned(),
                None => shape_to_svg(&old)?,
            };
            let added = assets
                .add_bytes(svg.as_bytes())
                .map_err(|e| format!("Cannot store the icon's SVG: {e}"))?;
            let label = old.label.clone().filter(|text| !text.trim().is_empty());
            let old_style = old.style.clone();
            let at = shape_data.label_at;
            let label_box = shape_data.label_box;
            let has_label = label.is_some() && at != LabelAt::None;
            let mut group = old.group.clone();
            if has_label && group.is_none() {
                group = Some(format!("icon-{}", Uuid::new_v4().simple()));
            }
            let mut e = old.clone();
            e.kind = "image".into();
            e.shape = None;
            e.label = None;
            e.image = Some(ImageData {
                asset: added.name,
                natural: added.natural,
                ..ImageData::default()
            });
            e.style = Style {
                stroke: "transparent".into(),
                fill: "transparent".into(),
                stroke_width: 0.0,
                corner_radius: 0.0,
                opacity: old_style.opacity,
                ..Style::default()
            };
            e.group = group.clone();
            doc.elements[index] = e.clone();
            if has_label {
                let label_style = IconStyle {
                    stroke: "auto".into(),
                    stroke_width: DEFAULT_STROKE_WIDTH,
                    hand: None,
                    opacity: old_style.opacity,
                    font: old_style.font,
                    font_size: old_style.font_size,
                    text_color: old_style.text_color.clone(),
                    align: old_style.align,
                };
                let text = label_element(
                    &e,
                    at,
                    label_box,
                    label.as_deref().unwrap_or_default(),
                    &label_style,
                    group,
                );
                doc.elements.insert(index + 1, text);
            }
            crate::ports::refresh(doc);
            Ok(IconLook::Picture)
        }
        _ => Ok(current),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::IconLook;
    use crate::packs::format::{LabelAt, PackLabel, PackPorts, PortsPreset, ShapeType};
    use crate::scene::{Document, Element, Hand};

    fn sample_icon_svg() -> String {
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64" width="64" height="64">
  <defs>
    <linearGradient id="bg" x1="0" y1="0" x2="1" y2="0">
      <stop offset="0" stop-color="#1d4ed8"/>
      <stop offset="1" stop-color="#60a5fa"/>
    </linearGradient>
    <symbol id="sym" viewBox="0 0 64 64"><rect x="4" y="4" width="56" height="56" rx="10" fill="url(#bg)"/><path d="M18 32h28M32 18v28" fill="none" stroke="#ffffff" stroke-width="6"/></symbol>
  </defs>
  <style>.accent { fill: #f59e0b; }</style>
  <use href="#sym"/>
  <circle class="accent" cx="50" cy="50" r="7"/>
</svg>"##
            .to_string()
    }

    fn sample_shape() -> PackShape {
        PackShape {
            id: "cloud".into(),
            name: "Cloud".into(),
            category: None,
            keywords: vec!["server".into()],
            kind: ShapeType::Icon,
            size: [64.0, 64.0],
            keep_aspect: true,
            parts: vec![],
            svg: Some(sample_icon_svg()),
            label: PackLabel {
                at: LabelAt::Below,
                label_box: None,
            },
            ports: PackPorts::Preset(PortsPreset::Box),
            style: None,
            default_relation: None,
        }
    }

    #[test]
    fn ink_conversion_makes_largest_closed_path_the_outline_and_keeps_strokes() {
        let data = ink_shape(&sample_icon_svg()).unwrap();
        assert!(data.parts.len() >= 3, "{:?}", data.parts);
        assert_eq!(data.parts[0].paint, PartPaint::Outline);
        assert!(
            data.parts
                .iter()
                .skip(1)
                .all(|p| p.paint == PartPaint::Stroke)
        );
        assert!(data.parts[0].d.len() > 10);
        // The rounded rect is the largest closed area, so it comes first; the circle fill is
        // also closed but smaller, and the cross is a stroke.
        let parts = data.parts.len();
        assert_eq!(
            data.parts
                .iter()
                .filter(|p| p.paint == PartPaint::Outline)
                .count(),
            1
        );
        assert!(
            parts == 3,
            "expected 3 paths, got {parts}: {:?}",
            data.parts
        );
    }

    #[test]
    fn dominant_colour_skips_greys_and_picks_the_colourful_fill() {
        assert_eq!(dominant_colour(&sample_icon_svg()), Some("#1d4ed8".into()));
        assert_eq!(dominant_colour("<svg/>"), None);
        assert_eq!(
            dominant_colour(
                r##"<svg viewBox="0 0 10 10"><rect width="10" height="10" fill="#333333"/></svg>"##
            ),
            None
        );
    }

    #[test]
    fn ink_wash_is_translucent_and_keeps_glyphs_readable_on_light_and_dark_paper() {
        let wash = marker_wash(&sample_icon_svg()).unwrap();
        assert_eq!(wash, "#1d4ed880");
        let component = |v: u8| {
            let c = f32::from(v) / 255.0;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        let luminance = |[r, g, b]: [u8; 3]| {
            0.2126 * component(r) + 0.7152 * component(g) + 0.0722 * component(b)
        };
        let [wr, wg, wb, wa] = crate::import::colour::rgba(&wash).unwrap();
        let a = f32::from(wa) / 255.0;
        for (name, paper, ink) in [
            ("light", [249u8, 248, 253], [40u8, 40, 57]),
            ("dark", [24u8, 22, 31], [240u8, 238, 248]),
        ] {
            let blend = |w: u8, p: u8| (f32::from(w) * a + f32::from(p) * (1.0 - a)).round() as u8;
            let background = [
                blend(wr, paper[0]),
                blend(wg, paper[1]),
                blend(wb, paper[2]),
            ];
            let (l1, l2) = (luminance(ink), luminance(background));
            let ratio = (l1.max(l2) + 0.05) / (l1.min(l2) + 0.05);
            assert!(
                ratio >= 4.5,
                "ink glyph on the {name} wash has contrast {ratio:.2}"
            );
        }
    }

    #[test]
    fn place_picture_and_ink_both_carry_stencil_ports_and_the_label() {
        let assets = Assets::untitled();
        let shape = sample_shape();
        let style = IconStyle {
            stroke: "#111827".into(),
            stroke_width: 2.5,
            hand: Some(Hand::Sketch),
            ..IconStyle::default()
        };
        let picture = place(
            &assets,
            "demo",
            "1.0.0",
            &shape,
            [100.0, 80.0],
            None,
            Some("Cloud"),
            IconLook::Picture,
            &style,
        )
        .unwrap();
        assert_eq!(picture.len(), 2);
        let image = &picture[0];
        assert_eq!(image.kind, "image");
        assert_eq!(
            (image.x, image.y, image.w, image.h),
            (68.0, 48.0, 64.0, 64.0)
        );
        assert!(image.image.as_ref().unwrap().asset.ends_with(".svg"));
        assert_eq!(image.stencil.as_ref().unwrap().pack, "demo");
        assert_eq!(image.ports.len(), 4);
        let label = &picture[1];
        assert_eq!(label.kind, "text");
        assert_eq!(label.label.as_deref(), Some("Cloud"));
        assert!(label.group.as_deref().unwrap().starts_with("icon-"));
        assert_eq!(image.group, label.group);
        let label_y = label.y;
        assert!(label_y >= image.y + image.h + 5.0);

        let ink = place(
            &assets,
            "demo",
            "1.0.0",
            &shape,
            [100.0, 80.0],
            None,
            Some("Cloud"),
            IconLook::Ink,
            &style,
        )
        .unwrap();
        assert_eq!(ink.len(), 1);
        let e = &ink[0];
        assert_eq!(e.kind, "shape");
        assert_eq!(e.label.as_deref(), Some("Cloud"));
        assert_eq!(e.hand, Some(Hand::Sketch));
        assert_eq!(e.style.fill_style, FillStyle::Marker);
        assert_eq!(e.style.fill, "#1d4ed880");
        assert_eq!(e.style.stroke, "#111827");
        assert_eq!(e.ports.len(), 4);
        assert_eq!(e.shape.as_ref().unwrap().label_at, LabelAt::Below);
        let doc = Document {
            elements: ink.clone(),
            ..Document::default()
        };
        doc.validate().unwrap();
    }

    #[test]
    fn change_look_round_trips_keeping_id_box_label_ports_group_and_bindings() {
        let assets = Assets::untitled();
        let shape = sample_shape();
        let style = IconStyle::default();
        let placed = place(
            &assets,
            "demo",
            "1.0.0",
            &shape,
            [120.0, 90.0],
            Some([80.0, 80.0]),
            Some("Service"),
            IconLook::Picture,
            &style,
        )
        .unwrap();
        let image_id = placed[0].id.clone();
        let label_id = placed[1].id.clone();
        let group = placed[0].group.clone();
        let mut doc = Document {
            elements: placed,
            ..Document::default()
        };
        let mut anchor = Element::new("rect", 400.0, 200.0);
        anchor.id = "target".into();
        let mut arrow = Element::new("arrow", 0.0, 0.0);
        arrow.id = "arrow".into();
        arrow.x = 0.0;
        arrow.y = 0.0;
        arrow.w = 100.0;
        arrow.h = 0.0;
        arrow.points = vec![[0.0, 0.0], [100.0, 0.0]];
        arrow.bindings = Some(crate::scene::Bindings {
            start_id: Some(image_id.clone()),
            start_port: Some("e".into()),
            start_anchor: Some(crate::scene::Anchor::At([1.0, 0.5])),
            ..Default::default()
        });
        doc.elements.push(anchor);
        doc.elements.push(arrow);

        let to_ink =
            convert_look(&assets, &mut doc, &image_id, IconLook::Ink, None, &style).unwrap();
        assert_eq!(to_ink, IconLook::Ink);
        assert!(doc.elements.iter().all(|e| e.id != label_id));
        let ink = doc.elements.iter().find(|e| e.id == image_id).unwrap();
        assert_eq!(ink.kind, "shape");
        assert_eq!((ink.x, ink.y, ink.w, ink.h), (80.0, 50.0, 80.0, 80.0));
        assert_eq!(ink.label.as_deref(), Some("Service"));
        assert_eq!(ink.group, group);
        assert_eq!(ink.ports.len(), 4);
        assert_eq!(
            doc.elements
                .last()
                .unwrap()
                .bindings
                .as_ref()
                .unwrap()
                .start_id
                .as_deref(),
            Some(image_id.as_str())
        );
        doc.validate().unwrap();

        let to_picture = convert_look(
            &assets,
            &mut doc,
            &image_id,
            IconLook::Picture,
            None,
            &style,
        )
        .unwrap();
        assert_eq!(to_picture, IconLook::Picture);
        let image = doc.elements.iter().find(|e| e.id == image_id).unwrap();
        assert_eq!(image.kind, "image");
        assert_eq!(
            (image.x, image.y, image.w, image.h),
            (80.0, 50.0, 80.0, 80.0)
        );
        assert!(image.group.as_deref().unwrap().starts_with("icon-"));
        assert_eq!(image.ports.len(), 4);
        let labels: Vec<_> = doc
            .elements
            .iter()
            .filter(|e| e.kind == "text" && e.group == image.group)
            .collect();
        assert_eq!(labels.len(), 1);
        assert_eq!(labels[0].label.as_deref(), Some("Service"));
        doc.validate().unwrap();
    }

    #[test]
    fn shape_to_svg_is_valid_for_change_look_without_the_pack() {
        let assets = Assets::untitled();
        let shape = sample_shape();
        let style = IconStyle::default();
        let mut doc = Document {
            elements: place(
                &assets,
                "demo",
                "1.0.0",
                &shape,
                [0.0, 0.0],
                None,
                None,
                IconLook::Ink,
                &style,
            )
            .unwrap(),
            ..Document::default()
        };
        let id = doc.elements[0].id.clone();
        let svg = shape_to_svg(&doc.elements[0]).unwrap();
        assert!(svg.starts_with("<svg"));
        assert!(svg.contains("<path"));
        let look = convert_look(
            &assets,
            &mut doc,
            &id,
            IconLook::Picture,
            Some(&svg),
            &style,
        )
        .unwrap();
        assert_eq!(look, IconLook::Picture);
        assert_eq!(doc.elements[0].kind, "image");
        doc.validate().unwrap();
    }

    #[test]
    fn shape_to_svg_uses_current_color_instead_of_hardcoded_dark_ink() {
        let mut e = Element::new("shape", 0.0, 0.0);
        e.id = "s".into();
        e.w = 48.0;
        e.h = 48.0;
        e.style.stroke = "auto".into();
        e.style.fill = "transparent".into();
        e.style.fill_style = crate::scene::FillStyle::None;
        e.shape = Some(ShapeData {
            parts: crate::shape::rect_parts(),
            ..ShapeData::default()
        });
        let svg = shape_to_svg(&e).unwrap();
        assert!(!svg.contains("#1f2430"), "unexpected hardcoded ink: {svg}");
        assert!(svg.contains("currentColor"), "expected currentColor: {svg}");
    }
}
