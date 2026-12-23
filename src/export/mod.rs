//! A document to SVG, by hand: real vector paths, no GPU. Shares colour and geometry logic with
//! the renderer so an export looks like the screen.
mod cards;
pub mod files;
mod font_metrics;
pub mod mermaid;
pub mod pages;
pub mod pdf;
mod pdf_font;
mod shadow;
pub mod spec;

use crate::geometry::{self, Index, Point};
use crate::ink::{self, StrokeInput};
use crate::render::Theme;
use crate::render::text;
use crate::scene::{Document, Element, FillStyle, Hand, ImageData, Viewport};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use std::collections::HashSet;
use std::fmt::Write as _;
use std::path::PathBuf;

pub struct Options<'a> {
    pub viewport: &'a Viewport,
    pub size: [f32; 2],
    pub dark: bool,
    pub paper: Option<&'a str>,
    pub only: Option<&'a HashSet<String>>,
    /// Folders to look for image assets in, nearest first.
    pub assets: &'a [PathBuf],
    /// The hand the person taught Crtalo, drawn for elements with `Hand::Mine`, as on screen.
    /// Without one, Mine is drawn as Sketch.
    pub mine: Option<&'a ink::HandProfile>,
}

/// The families the app draws with (see `main.rs`).
pub const APP_SANS: &str = "Inter";
pub const APP_MONO: &str =
    "JetBrains Mono, JetBrainsMono Nerd Font, JetBrainsMono NF, ui-monospace";

/// The colour as sRGB hex. Rune's colours are linear, so they are encoded here (alpha is written
/// separately as an opacity).
fn css(c: rune::Color) -> String {
    c.hex()[..7].to_owned()
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('\'', "&apos;")
}

fn world(e: &Element, p: Point) -> Point {
    geometry::rotate([e.x + p[0], e.y + p[1]], geometry::centre(e), e.rotation)
}

fn path_d(points: &[Point]) -> String {
    let mut d = String::new();
    for (i, p) in points.iter().enumerate() {
        let _ = write!(
            d,
            "{}{:.2} {:.2} ",
            if i == 0 { "M" } else { "L" },
            p[0],
            p[1]
        );
    }
    d
}

/// A filled, possibly self-intersecting polygon: SVG's own nonzero rule draws a ring correctly,
/// so (unlike the GPU renderer) nothing needs to be split first.
fn polygon(out: &mut String, points: &[Point], fill: rune::Color) {
    if points.len() < 3 || fill.a <= 0.0 {
        return;
    }
    let mut d = path_d(points);
    d.push('Z');
    let _ = writeln!(
        out,
        "<path d='{d}' fill='{}' fill-rule='nonzero' fill-opacity='{:.3}'/>",
        css(fill),
        fill.a
    );
}

/// Paint all pieces of a translucent marker layer as one nonzero path. This composites overlaps
/// once in both SVG and PDF rather than darkening the clipped polygons and their seam repairs.
fn polygon_layer(out: &mut String, pieces: &[Vec<Point>], fill: rune::Color) {
    if fill.a <= 0.0 {
        return;
    }
    let mut d = String::new();
    for piece in pieces.iter().filter(|piece| piece.len() >= 3) {
        d.push_str(&path_d(piece));
        d.push_str("Z ");
    }
    if !d.is_empty() {
        let _ = writeln!(
            out,
            "<path d='{d}' fill='{}' fill-rule='nonzero' fill-opacity='{:.3}'/>",
            css(fill),
            fill.a
        );
    }
}

/// The light wash under a marker area: its exact area, or the region itself when clipping the
/// area exceeds the budget (the renderer falls back in the same way).
fn wash_pieces(region: &[Vec<Point>]) -> Vec<Vec<Point>> {
    crate::render::fill::area(region, 0.8).unwrap_or_else(|_| ink::fill::solid_loops(region))
}

/// Stickies and frames are flat cards on screen, whatever their fill style: the renderer paints
/// their fill as a plain surface, so the export does the same.
fn flat_card(card: &mut Element) {
    card.style.fill_style = FillStyle::Solid;
}

/// A marker fill on a box or outline, drawn as the renderer lays it down: a light wash over the
/// whole area, then round-capped marks clipped to the exact boundary. `outline` is in world units.
fn marker_area(out: &mut String, outline: &[Point], fill: rune::Color, angle: f32) {
    let region = vec![outline.to_vec()];
    let (wash, marker_alpha) = ink::fill::marker_opacities(fill.a);
    polygon_layer(out, &wash_pieces(&region), fill.alpha(wash));
    let mut marks = Vec::new();
    for [a, b] in crate::render::fill::hatch(&region, 9.0, angle) {
        let mark = crate::render::fill::capsule(a, b, 5.0);
        match crate::render::fill::clipped(&region, &mark, 0.8) {
            Ok(pieces) => marks.extend(pieces),
            Err(_) => {
                // Too intricate to clip: the region itself, as one solid wash, rather than nothing.
                marks = ink::fill::solid_loops(&region);
                break;
            }
        }
    }
    polygon_layer(out, &marks, fill.alpha(marker_alpha));
}

/// The hatch the renderer draws in a fill: lines this far apart and this wide, in world units.
const HATCH_GAP: f32 = 7.0;
const HATCH_WIDTH: f32 = 1.6;

/// Paints `paint` as one layer at `alpha`. Its pieces are opaque inside a group, so where they
/// overlap the colour is not deepened, as the renderer composites a layer.
fn layer(out: &mut String, alpha: f32, paint: impl FnOnce(&mut String)) {
    if alpha <= 0.0 {
        return;
    }
    let _ = writeln!(out, "<g opacity='{alpha:.3}'>");
    paint(out);
    out.push_str("</g>\n");
}

/// A clean hatch across `region` (world points): straight, round-capped lines at `angle`, each
/// clipped to the region so none crosses its outline. These are the lines the renderer draws.
fn clean_hatch(out: &mut String, region: &[Vec<Point>], color: rune::Color, angle: f32) {
    if color.a <= 0.0 {
        return;
    }
    let mut pieces = Vec::new();
    for [a, b] in crate::render::fill::hatch(region, HATCH_GAP, angle) {
        // A line no longer than its own width is not drawn on screen either.
        if (b[0] - a[0]).hypot(b[1] - a[1]) <= HATCH_WIDTH {
            continue;
        }
        let mark = crate::render::fill::capsule(a, b, HATCH_WIDTH / 2.0);
        match crate::render::fill::clipped(region, &mark, 0.8) {
            Ok(found) => pieces.extend(found),
            // Too intricate to clip: the line as the screen draws it, round-capped and unclipped.
            Err(_) => pieces.push(mark),
        }
    }
    layer(out, color.a, |out| {
        for piece in pieces.iter().filter(|piece| piece.len() >= 3) {
            polygon(out, piece, color.alpha(1.0));
        }
    });
}

/// A hand-drawn hatch: the passes a hand makes across a closed shape, drawn as `freehand` draws
/// them and kept inside the shape's outline. `hand` is the profile of the shape's own outline.
fn hand_hatch(out: &mut String, e: &Element, color: rune::Color, hand: &ink::HandProfile) {
    if color.a <= 0.0 {
        return;
    }
    // The renderer lays the passes out in the element's own space and then places them.
    let mut own = e.clone();
    (own.x, own.y, own.rotation) = (0.0, 0.0, 0.0);
    let loops = ink::fill::region(&geometry::outline(&own, 0.06), None);
    let Some(outer) = loops.first() else {
        return;
    };
    let size = e.style.stroke_width.max(2.0);
    let mut options = ink::Hatch::pen(size);
    options.angle = e.style.fill_angle.unwrap_or(options.angle);
    let passes = ink::hatch(outer, &options, &e.id);
    // The hand's passes overshoot a little at their ends. They are clipped to the outline, as
    // the clean hatch is, so no line leaves the shape in the vector formats.
    let region = vec![geometry::outline(e, 0.1)];
    layer(out, color.a * 0.9, |out| {
        for (i, pass) in passes.iter().enumerate() {
            let seed = format!("{}-fill-{i}", e.id);
            let parts = ink_polygon(
                e,
                pass,
                None,
                false,
                crate::scene::Brush::Ink,
                hand,
                size,
                &seed,
                false,
                &[],
                &[],
                &[],
            );
            for part in &parts {
                match crate::render::fill::clipped(&region, part, 0.8) {
                    Ok(pieces) => {
                        for piece in pieces {
                            polygon(out, &piece, color.alpha(1.0));
                        }
                    }
                    // Too intricate to clip: the pass as the screen paints it, unclipped.
                    Err(_) => polygon(out, part, color.alpha(1.0)),
                }
            }
        }
    });
}

fn stroke_path(out: &mut String, points: &[Point], closed: bool, color: rune::Color, width: f32) {
    stroke_path_dashed(out, points, closed, color, width, None);
}

/// A dash pattern as the renderer draws it for an element's dash style, in SVG's `dasharray`.
fn dash_array(dash: crate::scene::Dash, width: f32) -> Option<String> {
    let unit = width.max(1.0);
    match dash {
        crate::scene::Dash::Solid => None,
        // Round caps make a zero-length dash into a dot.
        crate::scene::Dash::Dotted => Some(format!("0.01 {:.2}", unit * 2.4)),
        crate::scene::Dash::Dashed => {
            Some(format!("{:.2} {:.2}", unit * 3.0 + 2.0, unit * 2.6 + 2.0))
        }
    }
}

fn stroke_path_dashed(
    out: &mut String,
    points: &[Point],
    closed: bool,
    color: rune::Color,
    width: f32,
    dash: Option<String>,
) {
    if points.len() < 2 || color.a <= 0.0 || width <= 0.0 {
        return;
    }
    let mut d = path_d(points);
    if closed {
        d.push('Z');
    }
    let dashes = dash.map_or(String::new(), |d| format!(" stroke-dasharray='{d}'"));
    let _ = writeln!(
        out,
        "<path d='{d}' fill='none' stroke='{}' stroke-opacity='{:.3}' stroke-width='{:.2}' stroke-linecap='round' stroke-linejoin='round'{dashes}/>",
        css(color),
        color.a,
        width
    );
}

/// The profile a hand is drawn with. Only `Hand::Mine` depends on the taught hand.
fn hand_profile(hand: Hand, mine: Option<&ink::HandProfile>) -> ink::HandProfile {
    match hand {
        Hand::Mine => mine.copied().unwrap_or_else(|| ink::profile(Hand::Mine)),
        other => ink::profile(other),
    }
}

/// The painted-ink polygon of one stroke, in world coordinates.
#[allow(clippy::too_many_arguments)]
fn ink_polygon(
    e: &Element,
    points: &[[f32; 2]],
    d: Option<&str>,
    closed: bool,
    brush: crate::scene::Brush,
    hand: &ink::HandProfile,
    size: f32,
    seed: &str,
    natural: bool,
    pressure: &[f32],
    time_ms: &[u32],
    tilt: &[[f32; 2]],
) -> Vec<Vec<Point>> {
    let stroke = ink::ink(&StrokeInput {
        points,
        d,
        closed,
        brush,
        hand,
        size: size.max(0.05),
        pressure,
        time_ms,
        tilt,
        seed,
        natural,
        smooth: e.smooth.unwrap_or(true),
    });
    stroke
        .outlines()
        .into_iter()
        .map(|p| p.into_iter().map(|q| world(e, q)).collect())
        .collect()
}

fn freehand(out: &mut String, e: &Element, theme: &Theme, mine: Option<&ink::HandProfile>) {
    let hand_kind = e.hand.unwrap_or(Hand::Clean);
    let hand = hand_profile(hand_kind, mine);
    let brush = e.brush.unwrap_or(crate::scene::Brush::Ink);
    let natural = !e.time_ms.is_empty();
    if geometry::has_fill(e, 2) && e.closed && e.style.fill_style != FillStyle::None {
        let color = theme.color(&e.style.fill);
        let loops = ink::fill::region(&e.points, e.d.as_deref());
        if !loops.is_empty() && color.a > 0.0 {
            if e.style.fill_style == FillStyle::Solid {
                for polygon_points in ink::fill::solid_loops(&loops) {
                    let world_points: Vec<Point> =
                        polygon_points.iter().map(|&p| world(e, p)).collect();
                    polygon(out, &world_points, color);
                }
            } else {
                let marker = e.style.fill_style == FillStyle::Marker;
                let size = if marker {
                    ink::fill::marker_width(&loops[0], e.style.stroke_width)
                } else {
                    e.style.stroke_width.max(2.0)
                };
                let mut options = if marker {
                    ink::Hatch::marker(size)
                } else {
                    ink::Hatch::pen(size)
                };
                options.angle = e.style.fill_angle.unwrap_or(options.angle);
                options.holes = loops[1..].to_vec();
                let fill_brush = if marker {
                    crate::scene::Brush::Marker
                } else {
                    crate::scene::Brush::Ink
                };
                let region: Vec<Vec<Point>> = loops
                    .iter()
                    .map(|ring| ring.iter().map(|&p| world(e, p)).collect())
                    .collect();
                let (wash, marker_alpha) = ink::fill::marker_opacities(color.a);
                if marker {
                    polygon_layer(out, &wash_pieces(&region), color.alpha(wash));
                }
                let fill_hand = ink::fill::fill_hand(&hand);
                let mut marker_pieces = Vec::new();
                let mut overflow = false;
                for (i, pass) in ink::hatch(&loops[0], &options, &e.id).iter().enumerate() {
                    let polygon_points = ink_polygon(
                        e,
                        pass,
                        None,
                        false,
                        fill_brush,
                        if marker { &fill_hand } else { &hand },
                        size,
                        &format!("{}-fill-{i}", e.id),
                        false,
                        &[],
                        &[],
                        &[],
                    );
                    for part in &polygon_points {
                        if marker {
                            if !overflow {
                                match crate::render::fill::clipped(&region, part, 0.8) {
                                    Ok(pieces) => marker_pieces.extend(pieces),
                                    Err(_) => overflow = true,
                                }
                            }
                        } else {
                            polygon(out, part, color.alpha(color.a * 0.9));
                        }
                    }
                }
                if marker {
                    if overflow {
                        // Too intricate to clip: the region itself, as one solid wash, rather than nothing.
                        marker_pieces = ink::fill::solid_loops(&region);
                    }
                    polygon_layer(out, &marker_pieces, color.alpha(marker_alpha));
                }
            }
        }
    }
    if e.style.stroke_width > 0.0 {
        let color = theme.color(&e.style.stroke);
        if color.a > 0.0 {
            let look = ink::look(brush);
            let polygon_points = ink_polygon(
                e,
                &e.points,
                e.d.as_deref(),
                e.closed,
                brush,
                &hand,
                e.style.stroke_width,
                &e.id,
                natural,
                &e.pressure,
                &e.time_ms,
                &e.tilt,
            );
            for part in &polygon_points {
                let pressure_opacity = if brush == crate::scene::Brush::Pencil {
                    ink::brush::pencil_opacity_factor(&e.pressure)
                } else {
                    1.0
                };
                let opacity = (look.opacity_on(theme.dark) * pressure_opacity).clamp(0.0, 1.0);
                polygon(out, part, color.alpha(color.a * opacity));
            }
        }
    }
}

fn outline_element(out: &mut String, e: &Element, theme: &Theme, mine: Option<&ink::HandProfile>) {
    let kind = match e.kind.as_str() {
        "ellipse" => Some(ink::outline::Shape::Ellipse),
        "diamond" => Some(ink::outline::Shape::Diamond),
        "triangle" => Some(ink::outline::Shape::Triangle),
        "rect" | "ui_button" | "ui_input" | "ui_card" | "ui_modal" | "ui_navbar" => {
            Some(ink::outline::Shape::Rect)
        }
        _ => None,
    };
    let Some(kind) = kind else { return };
    let fill = theme.fill(e);
    if kind == ink::outline::Shape::Rect && e.hand.is_none_or(|h| h == Hand::Clean) {
        // Keep true rounded rectangles in the vector formats instead of flattening the corners
        // into line segments. Rotation is applied to the complete box, including its stroke.
        let radius = e.style.corner_radius.min(e.w / 2.0).min(e.h / 2.0).max(0.0);
        let stroke = theme.color(&e.style.stroke);
        let fill_style = e.style.fill_style;
        let angle = e.style.fill_angle.unwrap_or(-45.0);
        if fill_style == FillStyle::Marker {
            // The marks go under the native border, which keeps the box's own rounded corners.
            marker_area(out, &geometry::outline(e, 0.1), fill, angle);
        } else if fill_style == FillStyle::Hatch {
            // The lines go under the border too.
            clean_hatch(out, &[geometry::outline(e, 0.1)], fill, angle);
        }
        let fill_text = if fill.a > 0.0 && fill_style == FillStyle::Solid {
            css(fill)
        } else {
            "none".into()
        };
        let stroke_text = if stroke.a > 0.0 && e.style.stroke_width > 0.0 {
            css(stroke)
        } else {
            "none".into()
        };
        let dashes = dash_array(e.style.dash, e.style.stroke_width)
            .map_or(String::new(), |d| format!(" stroke-dasharray='{d}'"));
        let transform = if e.rotation != 0.0 {
            let c = geometry::centre(e);
            format!(
                " transform='rotate({:.2} {:.2} {:.2})'",
                e.rotation, c[0], c[1]
            )
        } else {
            String::new()
        };
        let _ = writeln!(
            out,
            "<rect x='{:.2}' y='{:.2}' width='{:.2}' height='{:.2}' rx='{radius:.2}' fill='{fill_text}' fill-opacity='{:.3}' stroke='{stroke_text}' stroke-opacity='{:.3}' stroke-width='{:.2}' stroke-linecap='round' stroke-linejoin='round'{dashes}{transform}/>",
            e.x, e.y, e.w, e.h, fill.a, stroke.a, e.style.stroke_width
        );
        return;
    }
    let outline: Vec<Point> = geometry::outline(e, 0.1);
    let angle = e.style.fill_angle.unwrap_or(-45.0);
    match e.style.fill_style {
        FillStyle::Marker => marker_area(out, &outline, fill, angle),
        FillStyle::Hatch if e.hand.is_some_and(|h| h != Hand::Clean) => {
            let hand = hand_profile(e.hand.unwrap_or(Hand::Sketch), mine);
            hand_hatch(out, e, fill, &hand);
        }
        FillStyle::Hatch => clean_hatch(out, std::slice::from_ref(&outline), fill, angle),
        FillStyle::Solid => polygon(out, &outline, fill),
        FillStyle::None => {}
    }
    if e.hand.is_some_and(|h| h != Hand::Clean) {
        let Some(width) = (e.style.stroke_width > 0.0).then_some(e.style.stroke_width) else {
            return;
        };
        let color = theme.color(&e.style.stroke);
        if color.a <= 0.0 {
            return;
        }
        let hand = hand_profile(e.hand.unwrap_or(Hand::Sketch), mine);
        let sides = ink::outline::outline(kind, e.w, e.h, e.style.corner_radius);
        for (i, side) in sides.iter().enumerate() {
            let closed = kind == ink::outline::Shape::Ellipse;
            let polygon_points = ink_polygon(
                e,
                side,
                None,
                closed,
                crate::scene::Brush::Ink,
                &hand,
                width,
                &format!("{}-side-{i}", e.id),
                false,
                &[],
                &[],
                &[],
            );
            for part in &polygon_points {
                polygon(out, part, color);
            }
        }
    } else if let Some(width) = (e.style.stroke_width > 0.0).then_some(e.style.stroke_width) {
        let color = theme.color(&e.style.stroke);
        stroke_path_dashed(
            out,
            &outline,
            true,
            color,
            width,
            dash_array(e.style.dash, width),
        );
    }
}

fn connector(out: &mut String, index: &Index, e: &Element, theme: &Theme) {
    let paths = geometry::draw_paths(index, e);
    let Some(path) = paths.first().filter(|p| p.len() >= 2) else {
        return;
    };
    let Some(width) = (e.style.stroke_width > 0.0).then_some(e.style.stroke_width) else {
        return;
    };
    let color = theme.color(&e.style.stroke);
    if color.a <= 0.0 {
        return;
    }
    let mut back = path.clone();
    back.reverse();
    let heads = geometry::heads(e);
    let ends = [
        geometry::element_head(e, heads[0], &back),
        geometry::element_head(e, heads[1], path),
    ];
    // Leave room for the head rather than painting over it.
    let body: Vec<Vec<Point>> = if paths.len() > 1 {
        geometry::connector_shafts(&paths[1..], heads, [ends[0].trim, ends[1].trim])
    } else {
        let shaft = geometry::connector_shaft(path, heads, [ends[0].trim, ends[1].trim]);
        if shaft.is_empty() {
            Vec::new()
        } else {
            vec![shaft]
        }
    };
    for part in &body {
        stroke_path_dashed(
            out,
            part,
            false,
            color,
            width,
            dash_array(e.style.dash, width),
        );
    }
    for head in &ends {
        for f in &head.paper_fills {
            polygon(out, f, theme.paper);
        }
        for s in &head.strokes {
            stroke_path(out, s, false, color, width);
        }
        for f in &head.fills {
            polygon(out, f, color);
        }
    }
    connector_label(out, index, e, theme, path);
}

/// A connector's label on its middle, on a paper patch that cuts the line behind it, and its
/// end labels beside the two ends.
fn connector_label(out: &mut String, index: &Index, e: &Element, theme: &Theme, path: &[Point]) {
    let total = geometry::path_length(path);
    if let Some(label) = text::place_on_line(e, geometry::along(path, total / 2.0)) {
        draw_connector_label(out, e, theme, &label, true);
    }
    for (_, _, placed) in geometry::connector_end_labels(e, Some(index), path) {
        draw_connector_label(out, e, theme, &placed, false);
    }
}

fn draw_connector_label(
    out: &mut String,
    e: &Element,
    theme: &Theme,
    label: &text::Placed,
    paper_patch: bool,
) {
    if paper_patch && theme.paper.a > 0.0 {
        let pad = 4.0;
        let _ = writeln!(
            out,
            "<rect x='{:.2}' y='{:.2}' width='{:.2}' height='{:.2}' fill='{}'/>",
            label.at[0] - pad,
            label.at[1] - pad / 2.0,
            label.width + pad * 2.0,
            label.height() + pad,
            css(theme.paper)
        );
    }
    cards::text_block(
        out,
        &cards::Block {
            lines: &label.lines,
            look: label.look,
            color: theme.label(e),
            align: label.align,
            left: label.at[0],
            width: label.width,
            top: label.at[1],
        },
    );
}

/// The file behind an image element, if it is there: its path among the asset folders.
pub(super) fn asset_path(e: &Element, assets: &[PathBuf]) -> Option<PathBuf> {
    let data = e.image.as_ref()?;
    if !crate::scene::valid_asset(&data.asset) {
        return None;
    }
    assets
        .iter()
        .map(|d| d.join(&data.asset))
        .find(|p| p.is_file())
}

/// The largest side, in pixels, an SVG picture is rasterized to for export.
const SVG_PICTURE_MAX_SIDE: f32 = 8_000.0;

/// The whole picture, as `[x, y, w, h]` fractions: what an uncropped picture shows.
const WHOLE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];

/// The picture of an image element as a file to embed: MIME type and bytes. A vector picture is
/// kept as it is unless a crop, blur/pixelate or redaction has to be applied to its pixels; those,
/// and every other picture, become PNG with the effects, redactions and crop applied. `None` when
/// the file is missing or cannot be read or decoded.
pub(super) fn picture_file(e: &Element, assets: &[PathBuf]) -> Option<(&'static str, Vec<u8>)> {
    let data = e.image.as_ref()?;
    let path = asset_path(e, assets)?;
    // The picture as drawn: an SVG with its colour swaps applied, whichever way it is embedded.
    let bytes = crate::svg_colors::picture_bytes(data, std::fs::read(&path).ok()?);
    let vector = data.asset.ends_with(".svg");
    if vector && !edited(data) {
        return Some(("image/svg+xml", bytes));
    }
    let crop = data.crop.unwrap_or(WHOLE);
    let mut picture = if vector {
        rasterize_svg(&bytes, [e.w, e.h], crop)?
    } else {
        crate::assets::decode_raster_rgba(&bytes).ok()?
    };
    crate::picture_fx::apply(&mut picture, data.natural, &data.obscure);
    black_out(&mut picture, &data.redact);
    let picture = crop_picture(&picture, crop);
    let mut png = std::io::Cursor::new(Vec::new());
    picture.write_to(&mut png, image::ImageFormat::Png).ok()?;
    Some(("image/png", png.into_inner()))
}

/// Whether a vector picture must be rasterized: a crop or a redaction changes its pixels, and an
/// SVG has no pixels until it is drawn.
fn edited(data: &ImageData) -> bool {
    !data.redact.is_empty()
        || !data.obscure.is_empty()
        || data.crop.is_some_and(|crop| crop != WHOLE)
}

/// The side, in pixels, an SVG picture is rasterized to: at least twice its size on the page, with
/// the whole picture drawn at `page / crop` so the crop window keeps that resolution, at the
/// picture's own aspect ratio, and at most `SVG_PICTURE_MAX_SIDE`.
fn svg_side(natural: [f32; 2], page: [f32; 2], crop: [f32; 4]) -> u32 {
    let [nw, nh] = natural;
    let [_, _, cw, ch] = crop;
    let across_w = 2.0 * page[0] / cw.max(0.001);
    let across_h = 2.0 * page[1] / ch.max(0.001);
    // The raster's longest side is `side`, so its shorter side is `side` times the ratio.
    let side = (across_w / nw).max(across_h / nh) * nw.max(nh);
    let side = if side.is_finite() { side.ceil() } else { 1.0 };
    side.clamp(1.0, SVG_PICTURE_MAX_SIDE) as u32
}

/// An SVG picture drawn the way the editor draws one: Rune's sandboxed SVG renderer, at
/// `svg_side` pixels. Rune caps its raster at 4096 pixels a side, so a larger ask comes back smaller.
fn rasterize_svg(bytes: &[u8], page: [f32; 2], crop: [f32; 4]) -> Option<image::RgbaImage> {
    let (_, natural) = crate::assets::sniff(bytes).ok()?;
    if !(natural[0] > 0.0 && natural[1] > 0.0) {
        return None;
    }
    let (w, h, rgba) = rune::image::svg_rgba(bytes, svg_side(natural, page, crop)).ok()?;
    image::RgbaImage::from_raw(w, h, rgba)
}

/// Paints each redaction black on the picture's own pixels, before the crop.
fn black_out(picture: &mut image::RgbaImage, redact: &[[f32; 4]]) {
    for rect in redact {
        let [x0, y0, x1, y1] =
            crate::picture_fx::region_pixels(*rect, picture.width(), picture.height());
        for y in y0..y1 {
            for x in x0..x1 {
                picture.put_pixel(x, y, image::Rgba([0, 0, 0, 255]));
            }
        }
    }
}

/// The part of the picture a crop keeps, at whole pixels.
fn crop_picture(picture: &image::RgbaImage, crop: [f32; 4]) -> image::RgbaImage {
    let [cx, cy, cw, ch] = crop;
    let (pw, ph) = (picture.width(), picture.height());
    let x = ((cx * pw as f32) as u32).min(pw - 1);
    let y = ((cy * ph as f32) as u32).min(ph - 1);
    let w = ((cw * pw as f32) as u32).clamp(1, pw - x);
    let h = ((ch * ph as f32) as u32).clamp(1, ph - y);
    image::imageops::crop_imm(picture, x, y, w, h).to_image()
}

fn image_element(out: &mut String, e: &Element, assets: &[PathBuf]) {
    let Some(data) = &e.image else { return };
    if !crate::scene::valid_asset(&data.asset) {
        return;
    }
    if asset_path(e, assets).is_none() {
        // Only a picture whose file is not there gets the placeholder; an unreadable one draws nothing.
        return missing_image(out, e);
    }
    let Some((mime, bytes)) = picture_file(e, assets) else {
        return;
    };
    let href = format!("data:{mime};base64,{}", STANDARD.encode(bytes));
    image_tag(out, e, &href);
    if let Some(spotlight) = data.spotlight {
        spotlight_dim(out, e, data.crop.unwrap_or(WHOLE), spotlight);
    }
}

/// The spotlight as the renderer draws it: the picture outside the lit area is dimmed by
/// translucent black. The dimming is in the picture's frame, so it turns with the picture.
fn spotlight_dim(out: &mut String, e: &Element, crop: [f32; 4], spotlight: [f32; 4]) {
    let [cx, cy, cw, ch] = crop;
    let [sx, sy, sw, sh] = spotlight;
    let (w, h) = (e.w.max(0.0), e.h.max(0.0));
    let (fw, fh) = (w / cw.max(0.001), h / ch.max(0.001));
    let l = ((sx - cx) * fw).max(0.0).min(w);
    let t = ((sy - cy) * fh).max(0.0).min(h);
    let r = ((sx + sw - cx) * fw).max(l).min(w);
    let b = ((sy + sh - cy) * fh).max(t).min(h);
    let dim = rune::Color::BLACK.alpha(crate::render::SPOTLIGHT_DIM);
    for [x0, y0, x1, y1] in [
        [0.0, 0.0, w, t],
        [0.0, b, w, h],
        [0.0, t, l, b],
        [r, t, w, b],
    ] {
        if x1 > x0 && y1 > y0 {
            let corners = [[x0, y0], [x1, y0], [x1, y1], [x0, y1]];
            polygon(out, &corners.map(|p| world(e, p)), dim);
        }
    }
}

fn image_tag(out: &mut String, e: &Element, href: &str) {
    let [x, y] = [e.x, e.y];
    let transform = if e.rotation != 0.0 {
        let c = geometry::centre(e);
        format!(
            " transform='rotate({:.2} {:.2} {:.2})'",
            e.rotation, c[0], c[1]
        )
    } else {
        String::new()
    };
    let _ = writeln!(
        out,
        "<image x='{x:.2}' y='{y:.2}' width='{:.2}' height='{:.2}' xlink:href='{href}' preserveAspectRatio='none'{transform}/>",
        e.w, e.h
    );
}

/// A picture whose file is not in the asset folder: a dashed box with its alt text, as on screen.
fn missing_image(out: &mut String, e: &Element) {
    let alt = e
        .image
        .as_ref()
        .and_then(|i| i.alt.clone())
        .unwrap_or_else(|| "Image".into());
    // A path, not a rect: the PDF writer draws strokes only on paths.
    let outline = [
        [e.x, e.y],
        [e.x + e.w, e.y],
        [e.x + e.w, e.y + e.h],
        [e.x, e.y + e.h],
    ];
    stroke_path_dashed(
        out,
        &outline,
        true,
        rune::color::hex("#8d8f98").expect("a constant colour"),
        1.5,
        Some("6 4".into()),
    );
    let mut label = e.clone();
    label.label = Some(format!("{alt}\nThe image file is missing"));
    label.kind = "rect".into();
    label.style.text_color = Some("#656378".into());
    label_text(out, &label, &Theme::on_paper(Some("#fbf8f1"), false));
}

/// An element's label, wrapped and placed as the renderer places it.
fn label_text(out: &mut String, e: &Element, theme: &Theme) {
    let Some(placed) = crate::render::text::place(e) else {
        return;
    };
    let size = placed.look.size;
    let color = theme.label(e);
    let family = match geometry::font(e) {
        crate::scene::Font::Mono => "monospace",
        crate::scene::Font::Serif => "serif",
        _ => "sans-serif",
    };
    let (anchor, x) = match placed.align {
        crate::scene::Align::Left => ("start", e.x + placed.at[0]),
        crate::scene::Align::Center => ("middle", e.x + placed.at[0] + placed.width / 2.0),
        crate::scene::Align::Right => ("end", e.x + placed.at[0] + placed.width),
    };
    let rotate = if e.rotation != 0.0 {
        let c = geometry::centre(e);
        format!(
            " transform='rotate({:.2} {:.2} {:.2})'",
            e.rotation, c[0], c[1]
        )
    } else {
        String::new()
    };
    let _ = writeln!(out, "<g{rotate}>");
    if placed.look.font == crate::scene::Font::Hand {
        cards::hand_block(
            out,
            &cards::Block {
                lines: &placed.lines,
                look: placed.look,
                color,
                align: placed.align,
                left: e.x + placed.at[0],
                width: placed.width,
                top: e.y + placed.at[1],
            },
        );
        out.push_str("</g>\n");
        return;
    }
    let line = size * crate::render::text::LINE;
    let style = if placed.look.italic {
        " font-style='italic'"
    } else {
        ""
    };
    for (i, text) in placed.lines.iter().enumerate() {
        let y = e.y + placed.at[1] + (i as f32 + 0.5) * line;
        let _ = writeln!(
            out,
            "<text x='{x:.2}' y='{y:.2}' font-family='{family}' font-size='{size:.2}' font-weight='{:.0}'{style} fill='{}' text-anchor='{anchor}' dominant-baseline='middle' xml:space='preserve'>{}</text>",
            placed.look.weight,
            css(color),
            esc(text)
        );
    }
    out.push_str("</g>\n");
}

#[allow(clippy::too_many_arguments)]
fn element_svg(
    out: &mut String,
    index: &Index,
    e: &Element,
    theme: &Theme,
    assets: &[PathBuf],
    mine: Option<&ink::HandProfile>,
    source: &crate::source_element::Ctx,
) {
    // Only validated web links are emitted into SVG exports; local file paths are never leaked.
    let web_link = e.link.as_ref().and_then(|l| match &l.target {
        crate::scene::LinkTarget::Web { url } if crate::links::validate_web_url(url).is_ok() => {
            Some((url.as_str(), l.label.as_deref()))
        }
        _ => None,
    });
    if let Some((url, lbl)) = web_link {
        out.push_str(&format!(
            "<a href='{}' target='_blank' rel='noopener noreferrer'>\n",
            esc(url)
        ));
        if let Some(lbl) = lbl {
            out.push_str(&format!("<title>{}</title>\n", esc(lbl)));
        }
    }
    match e.kind.as_str() {
        "freehand" => {
            freehand(out, e, theme, mine);
            if e.closed {
                label_text(out, e, theme);
            }
        }
        "line" | "arrow" => connector(out, index, e, theme),
        "ellipse" | "diamond" | "triangle" | "rect" | "ui_button" | "ui_input" | "ui_card"
        | "ui_modal" | "ui_navbar" => {
            shadow::element(out, e);
            outline_element(out, e, theme, mine);
            label_text(out, e, theme);
        }
        "sticky" => {
            shadow::element(out, e);
            let mut r = e.clone();
            r.kind = "rect".into();
            flat_card(&mut r);
            outline_element(out, &r, theme, mine);
            label_text(out, e, theme);
        }
        "text" => label_text(out, e, theme),
        "image" => image_element(out, e, assets),
        "table" => cards::table(out, e, theme),
        "lane" => cards::lane(out, e, theme),
        "database" => {
            let (body, rim) = crate::architecture::database_paths(e);
            freehand(out, &body, theme, mine);
            freehand(out, &rim, theme, mine);
            label_text(out, e, theme);
        }
        "code" => cards::code(out, e, theme),
        // Source elements (timeline, chart now, diagram/UML later) draw as their children.
        kind if crate::source_element::is_source(kind) => {
            let Some(kind) = crate::source_element::of(e) else {
                return;
            };
            let children = match kind.expand(e, source, kind.reveal(e)) {
                Ok(children) => children,
                Err(err) => kind.error_parts(e, &err),
            };
            for child in children {
                element_svg(out, index, &child, theme, assets, mine, source);
            }
        }
        "markdown" => cards::markdown(out, e, theme),
        "frame" => {
            let mut r = e.clone();
            r.kind = "rect".into();
            flat_card(&mut r);
            outline_element(out, &r, theme, mine);
            cards::frame_title(out, e, theme);
        }
        _ => {
            // Stickies: a labelled card.
            let mut r = e.clone();
            r.kind = "rect".into();
            outline_element(out, &r, theme, mine);
            label_text(out, e, theme);
        }
    }
    if web_link.is_some() {
        out.push_str("</a>\n");
    }
}

/// The document as one SVG image, showing `options.viewport` and `options.size`.
pub fn svg(document: &Document, options: &Options) -> String {
    svg_with(document, options, false)
}

/// `svg` for one page of a PDF with a page per scene. An element whose painted bounds miss the
/// page's view is left out, since none of it would show; an element that reaches the page is drawn
/// whole, exactly as `svg` draws it. So the page looks the same, and its PDF carries only what it
/// needs.
pub fn page_svg(document: &Document, options: &Options) -> String {
    svg_with(document, options, true)
}

/// Whether an element's painted bounds reach `view` (`[x0, y0, x1, y1]` in world units). The bounds
/// are the renderer's own, and the reach grows them by the same small fringe the renderer uses.
/// Bounds that are not finite keep the element, as it was always drawn.
fn reaches(index: &Index, e: &Element, view: [f32; 4]) -> bool {
    let b = if let Some(kind) = crate::source_element::of(e) {
        // A source element reaches beyond its box for labels and its linked table's errors.
        kind.reach(e)
    } else {
        let strokes = if geometry::is_path(e) {
            geometry::paths(index, e)
        } else {
            Vec::new()
        };
        geometry::painted_bounds(e, &strokes)
    };
    if !b.iter().all(|v| v.is_finite()) {
        return true;
    }
    const FRINGE: f32 = 2.0;
    b[0] - FRINGE <= view[2]
        && b[2] + FRINGE >= view[0]
        && b[1] - FRINGE <= view[3]
        && b[3] + FRINGE >= view[1]
}

fn svg_with(document: &Document, options: &Options, cull: bool) -> String {
    // Text is measured with the app's fonts, so lines wrap where they do on screen (the export
    // runs without the app, which is where those families are normally set).
    let _fonts = rune::text::with_families(APP_SANS, APP_MONO);
    let v = options.viewport;
    let (wx, wy) = (-v.pan_x / v.zoom, -v.pan_y / v.zoom);
    let (ww, wh) = (options.size[0] / v.zoom, options.size[1] / v.zoom);
    let view = [wx, wy, wx + ww, wy + wh];
    let theme = Theme::on_paper(
        options.paper.or(document.meta.paper.as_deref()),
        options.dark,
    );
    let mut out = String::new();
    let _ = writeln!(
        out,
        "<svg xmlns='http://www.w3.org/2000/svg' xmlns:xlink='http://www.w3.org/1999/xlink' width='{}' height='{}' viewBox='{wx:.2} {wy:.2} {ww:.2} {wh:.2}'>",
        options.size[0], options.size[1]
    );
    if theme.paper.a > 0.0 {
        let _ = writeln!(
            out,
            "<rect x='{wx:.2}' y='{wy:.2}' width='{ww:.2}' height='{wh:.2}' fill='{}'/>",
            css(theme.paper)
        );
    }
    let index = Index::new(document);
    let source = crate::source_element::Ctx::new(Some(document), options.dark);
    for i in crate::render::paint_order(document) {
        let stored = &document.elements[i];
        if stored.hidden
            || stored.kind == "scene"
            || options.only.is_some_and(|only| !only.contains(&stored.id))
        {
            continue;
        }
        let resolved = crate::geometry::resolved_pin(&index, stored);
        let e = resolved.as_ref();
        if cull && !reaches(&index, e, view) {
            continue;
        }
        let _ = writeln!(out, "<g opacity='{:.3}'>", e.style.opacity);
        element_svg(
            &mut out,
            &index,
            e,
            &theme,
            options.assets,
            options.mine,
            &source,
        );
        out.push_str("</g>\n");
    }
    out.push_str("</svg>\n");
    out
}

#[cfg(test)]
mod hatch_tests;
#[cfg(test)]
mod picture_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{Dash, Element};

    /// A folder holding one SVG picture, a red square, and the picture's asset name.
    fn red_svg_folder(tag: &str) -> (PathBuf, String) {
        let dir = std::env::temp_dir().join(format!(
            "crtalo-export-colour-{tag}-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let svg = "<svg xmlns='http://www.w3.org/2000/svg' width='200' height='100' viewBox='0 0 200 100'>\
                   <rect width='200' height='100' fill='#ff0000'/></svg>";
        let name = crate::assets::name_for(svg.as_bytes(), "svg");
        std::fs::write(dir.join(&name), svg).unwrap();
        (dir, name)
    }

    #[test]
    fn a_cropped_svg_picture_exports_as_png_in_its_swapped_colour() {
        let (dir, name) = red_svg_folder("png");
        let mut e = Element::new("image", 0.0, 0.0);
        (e.x, e.y, e.w, e.h) = (0.0, 0.0, 200.0, 100.0);
        // A crop makes the export rasterize the picture, so its pixels are what the swap changes.
        let picture = |colors: Vec<crate::scene::ColorSwap>| ImageData {
            asset: name.clone(),
            natural: [200.0, 100.0],
            crop: Some([0.25, 0.25, 0.5, 0.5]),
            colors,
            ..ImageData::default()
        };
        let mut centre = |colors| {
            e.image = Some(picture(colors));
            let (mime, bytes) = picture_file(&e, std::slice::from_ref(&dir)).unwrap();
            assert_eq!(mime, "image/png");
            let rgba = image::load_from_memory(&bytes).unwrap().to_rgba8();
            *rgba.get_pixel(rgba.width() / 2, rgba.height() / 2)
        };
        let original = centre(Vec::new());
        assert!(
            original[0] > 200 && original[2] < 60,
            "red as the file has it: {original:?}"
        );
        let swapped = centre(vec![crate::scene::ColorSwap {
            from: "#ff0000".into(),
            to: "#0000ff".into(),
            name: None,
        }]);
        assert!(
            swapped[2] > 200 && swapped[0] < 60,
            "blue after the swap: {swapped:?}"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn marker_shapes_keep_clipped_texture_with_rounded_borders_and_shadows() {
        for (kind, hand, rotation) in [
            ("rect", None, 0.0),
            ("ui_card", Some(Hand::Clean), 17.0),
            ("ellipse", None, 0.0),
            ("diamond", Some(Hand::Sketch), 22.0),
        ] {
            let mut e = Element::new(kind, 0.0, 0.0);
            (e.x, e.y, e.w, e.h) = (100.0, 100.0, 180.0, 120.0);
            e.id = format!("marker-{kind}");
            e.label = None;
            e.hand = hand;
            e.rotation = rotation;
            e.style.stroke = "#241812".into();
            e.style.stroke_width = 3.0;
            e.style.fill = "#ef7f27".into();
            e.style.fill_style = FillStyle::Marker;
            e.style.corner_radius = 24.0;
            let outline = geometry::outline(&e, 0.1);
            let mut doc = Document::default();
            doc.elements.push(e);
            let viewport = Viewport::default();
            let output = svg(
                &doc,
                &Options {
                    viewport: &viewport,
                    size: [400.0, 400.0],
                    dark: false,
                    paper: Some("#ffffff"),
                    only: None,
                    assets: &[],
                    mine: None,
                },
            );
            let xml = roxmltree::Document::parse(&output).unwrap();
            let paths: Vec<_> = xml
                .descendants()
                .filter(|n| n.has_tag_name("path") && n.attribute("fill") == Some("#ef7f27"))
                .collect();
            assert_eq!(
                paths.len(),
                2,
                "{kind} should have a wash and a marker layer"
            );
            for path in paths {
                let mut words = path.attribute("d").unwrap().split_whitespace();
                while let Some(word) = words.next() {
                    if word == "Z" {
                        continue;
                    }
                    let p = [
                        word[1..].parse::<f32>().unwrap(),
                        words.next().unwrap().parse().unwrap(),
                    ];
                    let distance = (0..outline.len())
                        .map(|i| {
                            let a = outline[i];
                            let b = outline[(i + 1) % outline.len()];
                            crate::ink::profile::segment_distance(
                                [f64::from(p[0]), f64::from(p[1])],
                                [f64::from(a[0]), f64::from(a[1])],
                                [f64::from(b[0]), f64::from(b[1])],
                            )
                        })
                        .fold(f64::INFINITY, f64::min);
                    assert!(
                        geometry::inside(p, &outline) || distance < 0.04,
                        "{kind} marker escaped at {p:?}, distance {distance}"
                    );
                }
            }
            if matches!(kind, "rect" | "ui_card") {
                assert!(
                    output.contains("rx='24.00' fill='none'"),
                    "rounded native border missing: {output}"
                );
            }
            if kind == "ui_card" {
                assert!(output.contains("data-shadow='ui_card'"));
                assert!(output.contains("transform='rotate(17.00"));
            }
            let pdf = pdf::from_svg(&output).unwrap();
            assert!(pdf.starts_with(b"%PDF-1.4"));
        }
    }

    #[test]
    fn marker_svg_polygons_stay_in_the_region_and_out_of_holes() {
        let mut e = Element::new("freehand", 100.0, 100.0);
        e.id = "marker-svg".into();
        e.x = 100.0;
        e.y = 100.0;
        e.w = 200.0;
        e.h = 180.0;
        e.d = Some("M0 0 L200 0 L200 180 L0 180 Z M70 55 L70 125 L130 125 L130 55 Z".into());
        e.closed = true;
        e.hand = Some(Hand::Loose);
        e.brush = Some(crate::scene::Brush::Marker);
        e.style.stroke = "transparent".into();
        e.style.fill = "#ef7f27".into();
        e.style.stroke_width = 12.0;
        e.style.fill_style = FillStyle::Marker;
        let mut d = Document::default();
        d.elements.push(e);
        let viewport = Viewport::default();
        let text = svg(
            &d,
            &Options {
                viewport: &viewport,
                size: [400.0, 400.0],
                dark: false,
                paper: Some("#ffffff"),
                only: None,
                assets: &[],
                mine: None,
            },
        );
        let xml = roxmltree::Document::parse(&text).unwrap();
        let paths: Vec<Vec<Point>> = xml
            .descendants()
            .filter(|n| n.has_tag_name("path") && n.attribute("fill") == Some("#ef7f27"))
            .flat_map(|n| {
                let mut words = n.attribute("d").unwrap().split_whitespace();
                let mut pieces = Vec::new();
                let mut points = Vec::new();
                while let Some(word) = words.next() {
                    if word == "Z" {
                        pieces.push(std::mem::take(&mut points));
                        continue;
                    }
                    let x = word[1..].parse().unwrap();
                    let y = words.next().unwrap().parse().unwrap();
                    points.push([x, y]);
                }
                pieces
            })
            .collect();
        assert!(!paths.is_empty());
        for y in (90..290).step_by(2) {
            for x in (90..310).step_by(2) {
                let q = [x as f32 + 0.3, y as f32 + 0.4];
                let clearly_outside = q[0] < 98.0
                    || q[0] > 302.0
                    || q[1] < 98.0
                    || q[1] > 282.0
                    || (q[0] > 172.0 && q[0] < 228.0 && q[1] > 157.0 && q[1] < 223.0);
                if clearly_outside {
                    let hit = paths.iter().find(|p| geometry::inside(q, p));
                    assert!(hit.is_none(), "colour at {q:?}: {hit:?}");
                }
            }
        }
        assert!(
            paths.iter().any(|p| geometry::inside([102.5, 120.5], p)),
            "wash reaches outline"
        );
    }

    #[test]
    fn a_pin_bound_to_a_data_point_exports_resolved_not_stale() {
        let mut chart = Element::new("chart", 100.0, 100.0);
        chart.id = "sales".into();
        (chart.w, chart.h) = (640.0, 420.0);
        chart.chart = Some(crate::scene::ChartData {
            text: "chart bar\ndata\nQ,A\nq1,50\nq2,80\n".into(),
            reveal: None,
        });
        let spot = crate::chart::mark_point(&chart, "q2").expect("q2 is shown");
        let mut pin = crate::app::annotate::make_pin(spot, 1, "#e03131");
        pin.id = "p1".into();
        pin.parent = Some("sales".into());
        pin.bindings = Some(crate::scene::Bindings {
            start_id: Some("sales".into()),
            start_anchor: Some(crate::scene::Anchor::Mark("q2".into())),
            end_id: None,
            end_anchor: None,
            ..crate::scene::Bindings::default()
        });
        // A stale stored place, as if the data had moved the mark since the pin was placed.
        (pin.x, pin.y) = (0.0, 0.0);
        let expected = geometry::outline(
            &{
                let mut resolved = pin.clone();
                (resolved.x, resolved.y) = (spot[0] - pin.w / 2.0, spot[1] - pin.h / 2.0);
                resolved
            },
            0.1,
        );
        let mut doc = Document::default();
        doc.elements.push(chart);
        doc.elements.push(pin);
        let viewport = Viewport::default();
        let result = svg(
            &doc,
            &Options {
                viewport: &viewport,
                size: [800.0, 600.0],
                dark: false,
                paper: None,
                only: None,
                assets: &[],
                mine: None,
            },
        );
        assert!(
            result.contains(&path_d(&expected)),
            "export drew the pin where it was stored, not on its data point: {result}"
        );
    }

    #[test]
    fn connector_export_keeps_a_scaled_arrowhead() {
        let mut arrow = Element::new("arrow", 0.0, 0.0);
        (arrow.x, arrow.y, arrow.w, arrow.h) = (10.0, 10.0, 100.0, 0.0);
        arrow.points = vec![[0.0, 0.0], [100.0, 0.0]];
        arrow.style.arrow_size = Some(20.0);
        let head = geometry::element_head(
            &arrow,
            crate::scene::Arrowhead::Arrow,
            &[[10.0, 10.0], [110.0, 10.0]],
        );
        let expected = path_d(&head.strokes[0]);
        let mut doc = Document::default();
        doc.elements.push(arrow);
        let viewport = Viewport::default();
        let result = svg(
            &doc,
            &Options {
                viewport: &viewport,
                size: [200.0, 100.0],
                dark: false,
                paper: None,
                only: None,
                assets: &[],
                mine: None,
            },
        );
        assert!(
            result.contains(&format!("d='{expected}'")),
            "export lost the scaled arrowhead: {result}"
        );
    }

    #[test]
    fn connectors_export_gaps_and_bridge_hops() {
        let mut h = Element::new("line", 0.0, 0.0);
        h.id = "export-h".into();
        (h.x, h.y) = (0.0, 0.0);
        h.points = vec![[0.0, 100.0], [200.0, 100.0]];
        h.style.stroke = "#000000".into();
        h.style.line_jump = crate::scene::LineJump::Gap;
        let mut v = Element::new("line", 0.0, 0.0);
        v.id = "export-v".into();
        (v.x, v.y) = (0.0, 0.0);
        v.points = vec![[100.0, 0.0], [100.0, 200.0]];
        v.style.stroke = "#000000".into();
        let mut doc = Document::default();
        doc.elements = vec![h.clone(), v];
        let viewport = Viewport::default();
        let export = |doc: &Document| {
            svg(
                doc,
                &Options {
                    viewport: &viewport,
                    size: [300.0, 250.0],
                    dark: false,
                    paper: None,
                    only: None,
                    assets: &[],
                    mine: None,
                },
            )
        };
        let gap = export(&doc);
        assert_eq!(
            gap.matches("fill='none' stroke=").count(),
            3,
            "the gapped line exports as two open paths beside the crossing line: {gap}"
        );
        assert!(
            gap.contains("M0.00 100.00 L92.00 100.00"),
            "the gap ends before the crossing: {gap}"
        );
        assert!(
            gap.contains("M108.00 100.00 L200.00 100.00"),
            "the gap resumes after the crossing: {gap}"
        );
        assert!(
            gap.contains("M100.00 0.00 L100.00 200.00"),
            "the line underneath is not cut: {gap}"
        );

        h.style.line_jump = crate::scene::LineJump::Bridge;
        doc.elements[0] = h;
        let bridge = export(&doc);
        assert_eq!(
            bridge.matches("fill='none' stroke=").count(),
            2,
            "the bridged line exports as one continuous path: {bridge}"
        );
        assert!(
            bridge.contains("100.00 92.00"),
            "the exported hop reaches its apex above the crossing: {bridge}"
        );
        assert!(
            bridge.contains("M100.00 0.00 L100.00 200.00"),
            "the line underneath is still straight: {bridge}"
        );
    }

    #[test]
    fn a_taught_hand_is_exported_for_mine_and_sketch_is_the_fallback() {
        let mut stroke = Element::new("freehand", 0.0, 0.0);
        stroke.points = (0..40)
            .map(|i| [i as f32 * 6.0, (i as f32 * 0.4).sin() * 10.0])
            .collect();
        stroke.style.stroke_width = 3.0;
        stroke.style.stroke = "#222222".into();
        let mut document = Document::default();
        document.elements.push(stroke.clone());
        let mut export = |hand: Hand, mine: Option<&ink::HandProfile>| {
            let mut e = stroke.clone();
            e.hand = Some(hand);
            document.elements[0] = e;
            let viewport = Viewport::default();
            svg(
                &document,
                &Options {
                    viewport: &viewport,
                    size: [400.0, 300.0],
                    dark: false,
                    paper: Some("#ffffff"),
                    only: None,
                    assets: &[],
                    mine,
                },
            )
        };
        let sketch = export(Hand::Sketch, None);
        let fallback = export(Hand::Mine, None);
        assert_eq!(
            fallback, sketch,
            "without a taught hand, Mine is drawn as Sketch"
        );
        let taught = ink::HandProfile {
            wobble: 6.0,
            tremor: 2.0,
            ..ink::profile(Hand::Sketch)
        };
        let mine = export(Hand::Mine, Some(&taught));
        assert_ne!(mine, sketch, "the taught hand changes the export");
        assert_eq!(
            export(Hand::Mine, Some(&taught)),
            mine,
            "the same taught hand exports the same way"
        );
    }

    #[test]
    fn one_point_freehand_dot_exports_at_its_point() {
        let make = |pressure: Vec<f32>| {
            let mut e = Element::new("freehand", 100.0, 100.0);
            e.id = "dot".into();
            (e.x, e.y, e.w, e.h) = (100.0, 100.0, 0.0, 0.0);
            e.points = vec![[30.0, 40.0]];
            e.pressure = pressure;
            e.time_ms = vec![0];
            e.brush = Some(crate::scene::Brush::Ink);
            e.style.stroke = "#222222".into();
            e.style.stroke_width = 6.0;
            let mut d = Document::default();
            d.elements.push(e);
            d
        };
        let viewport = Viewport::default();
        let out = |d: &Document| {
            svg(
                d,
                &Options {
                    viewport: &viewport,
                    size: [400.0, 300.0],
                    dark: false,
                    paper: Some("#ffffff"),
                    only: None,
                    assets: &[],
                    mine: None,
                },
            )
        };
        let parse_points = |s: &str| -> Vec<Point> {
            let xml = roxmltree::Document::parse(s).unwrap();
            let mut pts = Vec::new();
            for n in xml.descendants().filter(|n| n.has_tag_name("path")) {
                let mut words = n.attribute("d").unwrap().split_whitespace();
                while let Some(w) = words.next() {
                    if w == "Z" {
                        continue;
                    }
                    pts.push([
                        w[1..].parse().unwrap(),
                        words.next().unwrap().parse().unwrap(),
                    ]);
                }
            }
            pts
        };
        for (pressure, label) in [
            (vec![0.85f32], "heavy"),
            (vec![], "none"),
            (vec![0.12f32], "light"),
        ] {
            let d = make(pressure);
            let s = out(&d);
            let pts = parse_points(&s);
            assert!(!pts.is_empty(), "{label} no path: {s}");
            let mid = |k: usize| {
                (pts.iter().map(|p| p[k]).fold(f32::INFINITY, f32::min)
                    + pts.iter().map(|p| p[k]).fold(f32::NEG_INFINITY, f32::max))
                    / 2.0
            };
            assert!(
                (mid(0) - 130.0).abs() < 1.0 && (mid(1) - 140.0).abs() < 1.0,
                "{label} centre {} {}: {s}",
                mid(0),
                mid(1)
            );
            assert!(
                geometry::inside([130.0, 140.0], &pts),
                "{label} centre inside"
            );
            let pdf = pdf::from_svg(&s).unwrap();
            assert!(pdf.starts_with(b"%PDF-1.4"), "{label} pdf");
            assert!(pdf::inflated(&pdf).contains(" f"), "{label} pdf fill");
        }
        let heavy = parse_points(&out(&make(vec![0.85])));
        let light = parse_points(&out(&make(vec![0.12])));
        let width = |pts: &[Point]| {
            pts.iter().map(|p| p[0]).fold(f32::MIN, f32::max)
                - pts.iter().map(|p| p[0]).fold(f32::MAX, f32::min)
        };
        assert!(
            width(&heavy) > width(&light) * 1.3,
            "pressure width heavy {} light {}",
            width(&heavy),
            width(&light)
        );
        // Save round-trip preserves the one-point source.
        let d = make(vec![0.85]);
        let json = serde_json::to_string(&d).unwrap();
        let back: Document = serde_json::from_str(&json).unwrap();
        assert_eq!(back.elements[0].points, vec![[30.0, 40.0]]);
        assert_eq!(
            (
                back.elements[0].x,
                back.elements[0].y,
                back.elements[0].w,
                back.elements[0].h
            ),
            (100.0, 100.0, 0.0, 0.0)
        );
        assert_eq!(back.elements[0].pressure, vec![0.85]);
        back.validate().unwrap();
        // A plain one-point dot on a PDF page that covers its true point (but not its
        // zero-sized box origin) must not be culled.
        let mut plain = make(vec![]);
        plain.elements[0].brush = None;
        plain.elements[0].time_ms = Vec::new();
        let mut vp = Viewport::default();
        (vp.pan_x, vp.pan_y) = (-120.0, -120.0);
        let page = page_svg(
            &plain,
            &Options {
                viewport: &vp,
                size: [100.0, 100.0],
                dark: false,
                paper: Some("#ffffff"),
                only: None,
                assets: &[],
                mine: None,
            },
        );
        let pts = parse_points(&page);
        assert!(
            geometry::inside([130.0, 140.0], &pts),
            "plain dot culled from its page: {page}"
        );
    }

    #[test]
    fn colours_are_written_as_srgb_hex() {
        assert_eq!(css(rune::color::hex("#fbf8f1").unwrap()), "#fbf8f1");
        assert_eq!(css(rune::color::hex("#3a241a").unwrap()), "#3a241a");
    }

    #[test]
    fn dash_styles_follow_the_renderer() {
        assert_eq!(dash_array(Dash::Solid, 2.0), None);
        assert!(dash_array(Dash::Dashed, 2.0).is_some_and(|d| d.contains(' ')));
        assert!(dash_array(Dash::Dotted, 2.0).is_some_and(|d| d.starts_with("0.01 ")));
    }

    #[test]
    fn cards_modals_stickies_and_code_export_soft_shadows_in_both_formats() {
        let mut d = Document::default();
        for (i, kind) in ["ui_card", "ui_modal", "sticky", "code", "rect"]
            .into_iter()
            .enumerate()
        {
            let mut e = Element::new(kind, 10.0 + i as f32 * 80.0, 40.0);
            e.w = 60.0;
            e.h = 50.0;
            if kind == "code" {
                e.code = Some(crate::scene::CodeData {
                    text: "let x = 1;".into(),
                    ..Default::default()
                });
            }
            d.elements.push(e);
        }
        let viewport = Viewport::default();
        let svg = svg(
            &d,
            &Options {
                viewport: &viewport,
                size: [450.0, 150.0],
                dark: false,
                paper: Some("#ffffff"),
                only: None,
                assets: &[],
                mine: None,
            },
        );
        for kind in ["ui_card", "ui_modal", "sticky", "code"] {
            assert!(
                svg.contains(&format!("data-shadow='{kind}'")),
                "missing {kind} shadow: {svg}"
            );
        }
        assert!(!svg.contains("data-shadow='rect'"));
        let pdf = pdf::from_svg(&svg).unwrap();
        let pdf = pdf::inflated(&pdf);
        assert!(
            pdf.matches(" c\n").count() >= 300,
            "soft rounded layers are absent: {pdf}"
        );
        assert!(
            pdf.contains("/ca 0.0"),
            "shadow transparency is absent: {pdf}"
        );
    }

    #[test]
    fn shadow_rotation_opacity_and_visibility_follow_the_element() {
        let mut d = Document::default();
        let mut card = Element::new("ui_modal", 150.0, 100.0);
        card.rotation = 30.0;
        card.style.opacity = 0.4;
        d.elements.push(card.clone());
        let viewport = Viewport::default();
        let options = Options {
            viewport: &viewport,
            size: [400.0, 300.0],
            dark: false,
            paper: Some("#ffffff"),
            only: None,
            assets: &[],
            mine: None,
        };
        let output = svg(&d, &options);
        assert!(output.contains("<g opacity='0.400'>"));
        assert!(output.contains("<g data-shadow='ui_modal' transform='rotate(30.00"));
        let pdf = pdf::inflated(&pdf::from_svg(&output).unwrap());
        assert!(pdf.contains("0.8660254 0.5 -0.5 0.8660254"), "{pdf}");
        d.elements[0].hidden = true;
        assert!(!svg(&d, &options).contains("data-shadow="));
    }

    #[test]
    fn clean_rounded_boxes_remain_rounded_rects_in_vector_output() {
        let mut d = Document::default();
        let mut e = Element::new("rect", 10.0, 20.0);
        e.x = 10.0;
        e.y = 20.0;
        e.w = 40.0;
        e.h = 20.0;
        e.style.corner_radius = 50.0;
        d.elements.push(e);
        let viewport = Viewport::default();
        let svg = svg(
            &d,
            &Options {
                viewport: &viewport,
                size: [100.0, 100.0],
                dark: false,
                paper: Some("#ffffff"),
                only: None,
                assets: &[],
                mine: None,
            },
        );
        assert!(svg.contains("rx='10.00'"), "{svg}");
        let pdf = pdf::from_svg(&svg).unwrap();
        let pdf = pdf::inflated(&pdf);
        assert!(
            pdf.contains("45.523 20.000 50.000 24.477 50.000 30.000 c"),
            "{pdf}"
        );
    }

    #[test]
    fn svg_labels_preserve_spaces_that_are_used_for_text_alignment() {
        let mut d = Document::default();
        let mut e = Element::new("text", 100.0, 60.0);
        e.w = 300.0;
        e.h = 50.0;
        e.label = Some("one   two".into());
        d.elements.push(e);
        let viewport = Viewport::default();
        let output = svg(
            &d,
            &Options {
                viewport: &viewport,
                size: [400.0, 200.0],
                dark: false,
                paper: Some("#ffffff"),
                only: None,
                assets: &[],
                mine: None,
            },
        );
        let label = output
            .lines()
            .find(|line| line.contains("one   two</text>"))
            .unwrap();
        assert!(label.contains("xml:space='preserve'"), "{label}");
    }

    #[test]
    fn a_marker_fill_is_a_translucent_layer_and_labels_wrap() {
        let mut d = Document::default();
        let mut e = Element::new("rect", 0.0, 0.0);
        e.w = 120.0;
        e.h = 80.0;
        e.label = Some("one two three four five six seven eight nine ten".into());
        e.style.stroke = "#3a241a".into();
        e.style.fill = "#e9772c".into();
        d.elements.push(e);
        let viewport = crate::scene::Viewport::default();
        let text = svg(
            &d,
            &Options {
                viewport: &viewport,
                size: [400.0, 300.0],
                dark: false,
                paper: Some("#fbf8f1"),
                only: None,
                assets: &[],
                mine: None,
            },
        );
        assert!(text.contains("fill='#fbf8f1'"));
        assert!(text.matches("<text ").count() >= 2, "{text}");
    }
}

#[cfg(test)]
mod timeline_export_tests {
    use super::*;
    use crate::scene::{Document, Element, Meta, TimelineData, Viewport};

    #[test]
    fn a_timeline_exports_its_lane_titles_and_event_labels() {
        let mut e = Element::new("timeline", 380.0, 260.0);
        e.timeline = Some(TimelineData {
            text: crate::timeline::EXAMPLE.into(),
            until: None,
        });
        let document = Document {
            embed_assets: false,
            embedded_assets: Default::default(),
            requires: Default::default(),
            version: crate::scene::VERSION,
            meta: Meta {
                lineage: None,
                stamp: None,
                title: "Lives".into(),
                grid_size: 16.0,
                paper: None,
                palette: Vec::new(),
                slides: None,
                narration: None,
            },
            viewport: Viewport::default(),
            elements: vec![e],
            components: Vec::new(),
            tokens: Vec::new(),
            named_styles: Vec::new(),
        };
        let viewport = Viewport::default();
        let svg = svg(
            &document,
            &Options {
                viewport: &viewport,
                size: [800.0, 560.0],
                dark: false,
                paper: Some("#ffffff"),
                only: None,
                assets: &[],
                mine: None,
            },
        );
        for word in ["Home", "School", "Work", "Born", "Retires", "Promotion"] {
            assert!(svg.contains(word), "{word} missing from {svg}");
        }
    }
}

#[cfg(test)]
mod chart_export_tests {
    use super::*;
    use crate::scene::{ChartData, Document, Element, Meta, Viewport};

    #[test]
    fn a_chart_exports_its_title_labels_and_bars() {
        let mut e = Element::new("chart", 380.0, 260.0);
        e.chart = Some(ChartData {
            text: "chart bar\ntitle Sales by quarter\ndata\nQuarter,Sales\nQ1,120\nQ2,135\n".into(),
            reveal: None,
        });
        let document = Document {
            embed_assets: false,
            embedded_assets: Default::default(),
            requires: Default::default(),
            version: crate::scene::VERSION,
            meta: Meta {
                lineage: None,
                stamp: None,
                title: "Sales".into(),
                grid_size: 16.0,
                paper: None,
                palette: Vec::new(),
                slides: None,
                narration: None,
            },
            viewport: Viewport::default(),
            elements: vec![e],
            components: Vec::new(),
            tokens: Vec::new(),
            named_styles: Vec::new(),
        };
        let viewport = Viewport::default();
        let svg = svg(
            &document,
            &Options {
                viewport: &viewport,
                size: [800.0, 560.0],
                dark: false,
                paper: Some("#ffffff"),
                only: None,
                assets: &[],
                mine: None,
            },
        );
        for word in ["Sales by quarter", "Q1", "Q2", "100"] {
            assert!(svg.contains(word), "{word} missing from {svg}");
        }
        assert!(svg.contains("<rect"), "the bars are rectangles: {svg}");
    }
}

#[cfg(test)]
mod connector_flow_export_tests {
    use super::*;
    use crate::scene::{Dash, Document, Flow, FlowDirection, FlowLook, Viewport};

    fn arrow_doc(dash: Dash, flow: Option<Flow>) -> Document {
        let mut arrow = Element::new("arrow", 0.0, 0.0);
        arrow.id = "rel".into();
        (arrow.x, arrow.y, arrow.w, arrow.h) = (20.0, 20.0, 160.0, 0.0);
        arrow.points = vec![[0.0, 0.0], [160.0, 0.0]];
        arrow.style.stroke = "#112233".into();
        arrow.style.stroke_width = 2.0;
        arrow.style.dash = dash;
        arrow.style.flow = flow;
        let mut doc = Document::default();
        doc.elements.push(arrow);
        doc
    }

    fn arrow_svg(doc: &Document) -> String {
        let viewport = Viewport::default();
        svg(
            doc,
            &Options {
                viewport: &viewport,
                size: [240.0, 120.0],
                dark: false,
                paper: Some("#ffffff"),
                only: None,
                assets: &[],
                mine: None,
            },
        )
    }

    #[test]
    fn a_dashed_connector_exports_dashed_in_svg() {
        let solid = arrow_svg(&arrow_doc(Dash::Solid, None));
        assert!(!solid.contains("stroke-dasharray"), "{solid}");
        let dashed = arrow_svg(&arrow_doc(Dash::Dashed, None));
        assert!(
            dashed.contains("stroke-dasharray='8.00 7.20'"),
            "dashed connector exported solid: {dashed}"
        );
        let dotted = arrow_svg(&arrow_doc(Dash::Dotted, None));
        assert!(
            dotted.contains("stroke-dasharray='0.01 4.80'"),
            "dotted connector exported solid: {dotted}"
        );
    }

    #[test]
    fn still_svg_exports_never_draw_flow_particles() {
        let flow = Flow {
            look: FlowLook::Comet,
            speed: 140.0,
            spacing: 30.0,
            direction: FlowDirection::Both,
            color: Some("#ff0000".into()),
            end_color: None,
            width_pulse: 0.0,
            size: 3.0,
            scenes: Vec::new(),
            delay: 0.5,
        };
        let plain = arrow_svg(&arrow_doc(Dash::Solid, None));
        let flowing = arrow_svg(&arrow_doc(Dash::Solid, Some(flow)));
        assert_eq!(plain, flowing, "SVG drew flow particles");
        assert!(!flowing.contains("#ff0000"), "{flowing}");
    }

    #[test]
    fn still_exports_ignore_element_effects_and_new_flow_looks() {
        use crate::render::RenderContext;
        use crate::scene::{Effect, EffectKind, EffectTrigger};

        let viewport = Viewport::default();
        let assets = crate::assets::Assets::in_memory();
        let ctx = RenderContext::new(&viewport, [240.0, 120.0], false, &assets);
        assert!(ctx.flow.is_none(), "default RenderContext disables flow/effects");

        let plain_doc = arrow_doc(Dash::Solid, None);
        let plain_svg = arrow_svg(&plain_doc);

        for look in [
            FlowLook::Surge,
            FlowLook::Beam,
            FlowLook::Chevrons,
            FlowLook::Tracer,
            FlowLook::Glow,
        ] {
            let flow = Flow {
                look,
                color: Some("#ff00ff".into()),
                end_color: Some("#00ffff".into()),
                width_pulse: 0.6,
                ..Flow::default()
            };
            let mut doc = arrow_doc(Dash::Solid, Some(flow));
            doc.elements[0].style.effect = Some(Effect {
                kind: EffectKind::Glow,
                trigger: EffectTrigger::Always,
                color: Some("#00ff00".into()),
                end_color: Some("#0000ff".into()),
                ..Effect::default()
            });
            let svg_out = arrow_svg(&doc);
            assert_eq!(
                plain_svg, svg_out,
                "still SVG changed for flow look {look:?}"
            );
        }

        let mut rect_plain = Document::default();
        let mut rect = Element::new("rect", 10.0, 10.0);
        rect.id = "r".into();
        (rect.w, rect.h) = (100.0, 60.0);
        rect_plain.elements.push(rect);
        let rect_plain_svg = arrow_svg(&rect_plain);

        for kind in [
            EffectKind::Glow,
            EffectKind::Orbit,
            EffectKind::Ripple,
            EffectKind::Sheen,
            EffectKind::Vortex,
            EffectKind::Highlight,
            EffectKind::Trace,
            EffectKind::Boil,
            EffectKind::Breathe,
            EffectKind::Float,
        ] {
            let mut doc = rect_plain.clone();
            doc.elements[0].style.effect = Some(Effect {
                kind,
                trigger: EffectTrigger::Always,
                color: Some("#ff3300".into()),
                ..Effect::default()
            });
            assert_eq!(
                rect_plain_svg,
                arrow_svg(&doc),
                "still SVG changed for effect {kind:?}"
            );
        }
    }
}

#[cfg(test)]
mod connector_relation_export_tests {
    use super::*;
    use crate::scene::{Arrowhead, ConnectorExtras, Document, Element, Relation, Viewport};

    fn arrow_svg(kind: Arrowhead, extras: Option<ConnectorExtras>) -> String {
        let mut arrow = Element::new("arrow", 0.0, 0.0);
        arrow.id = "rel".into();
        (arrow.x, arrow.y, arrow.w, arrow.h) = (20.0, 60.0, 160.0, 0.0);
        arrow.points = vec![[0.0, 0.0], [160.0, 0.0]];
        arrow.style.stroke = "#112233".into();
        arrow.style.stroke_width = 2.0;
        arrow.style.arrow_start = Some(Arrowhead::None);
        arrow.style.arrow_end = Some(kind);
        arrow.connector = extras;
        let mut doc = Document::default();
        doc.elements.push(arrow);
        let viewport = Viewport::default();
        svg(
            &doc,
            &Options {
                viewport: &viewport,
                size: [220.0, 120.0],
                dark: false,
                paper: Some("#ffffff"),
                only: None,
                assets: &[],
                mine: None,
            },
        )
    }

    #[test]
    fn svg_exports_every_arrowhead() {
        let base = arrow_svg(Arrowhead::None, None);
        let mut seen = std::collections::HashSet::new();
        for &kind in Arrowhead::ALL {
            if kind == Arrowhead::None {
                continue;
            }
            let out = arrow_svg(kind, None);
            assert_ne!(out, base, "{kind:?} is drawn in SVG");
            assert!(seen.insert(out.clone()), "{kind:?} has its own head");
        }
        for kind in [Arrowhead::TriangleOpen, Arrowhead::DiamondOpen] {
            let out = arrow_svg(kind, None);
            assert!(
                out.contains("fill='#ffffff'"),
                "{kind:?} fills its hollow head with the paper colour: {out}"
            );
        }
        assert!(arrow_svg(Arrowhead::Triangle, None).contains("fill='#112233'"));
    }

    #[test]
    fn svg_exports_connector_end_labels() {
        let out = arrow_svg(
            Arrowhead::Arrow,
            Some(ConnectorExtras {
                relation: Some(Relation::Generalization),
                start_label: Some("1".into()),
                end_label: Some("0..*".into()),
            }),
        );
        assert!(out.contains(">1</text>"), "{out}");
        assert!(out.contains(">0..*</text>"), "{out}");
    }
}
