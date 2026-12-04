//! A document to SVG, by hand: real vector paths, no GPU. Shares colour and geometry logic with
//! the renderer so an export looks like the screen.
use crate::geometry::{self, Index, Point};
use crate::ink::{self, StrokeInput};
use crate::render::Theme;
use crate::scene::{Document, Element, FillStyle, Hand, Viewport};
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
}

fn css(c: rune::Color) -> String {
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}", b(c.r), b(c.g), b(c.b))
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

fn stroke_path(out: &mut String, points: &[Point], closed: bool, color: rune::Color, width: f32) {
    if points.len() < 2 || color.a <= 0.0 || width <= 0.0 {
        return;
    }
    let mut d = path_d(points);
    if closed {
        d.push('Z');
    }
    let _ = writeln!(
        out,
        "<path d='{d}' fill='none' stroke='{}' stroke-opacity='{:.3}' stroke-width='{:.2}' stroke-linecap='round' stroke-linejoin='round'/>",
        css(color),
        color.a,
        width
    );
}

fn hand_profile(hand: Hand) -> ink::HandProfile {
    ink::profile(hand)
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
) -> Vec<Point> {
    let stroke = ink::ink(&StrokeInput {
        points,
        d,
        closed,
        brush,
        hand,
        size: size.max(0.05),
        pressure,
        time_ms,
        seed,
        natural,
    });
    stroke
        .outline_polygon()
        .into_iter()
        .map(|p| world(e, p))
        .collect()
}

fn freehand(out: &mut String, e: &Element, theme: &Theme) {
    let hand_kind = e.hand.unwrap_or(Hand::Clean);
    let hand = hand_profile(hand_kind);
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
                    ink::fill::marker_size(&loops[0]).max(1.0)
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
                let alpha = color.a * if marker { 0.75 } else { 0.9 };
                for (i, pass) in ink::hatch(&loops[0], &options, &e.id).iter().enumerate() {
                    let polygon_points = ink_polygon(
                        e,
                        pass,
                        None,
                        false,
                        fill_brush,
                        &hand,
                        size,
                        &format!("{}-fill-{i}", e.id),
                        false,
                        &[],
                        &[],
                    );
                    polygon(out, &polygon_points, color.alpha(alpha));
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
            );
            polygon(out, &polygon_points, color.alpha(color.a * look.opacity));
        }
    }
}

fn outline_element(out: &mut String, e: &Element, theme: &Theme) {
    let kind = match e.kind.as_str() {
        "ellipse" => Some(ink::outline::Shape::Ellipse),
        "diamond" => Some(ink::outline::Shape::Diamond),
        "rect" | "ui_button" | "ui_input" | "ui_card" | "ui_modal" | "ui_navbar" => {
            Some(ink::outline::Shape::Rect)
        }
        _ => None,
    };
    let Some(kind) = kind else { return };
    let fill = theme.fill(e);
    let outline: Vec<Point> = geometry::outline(e, 0.1);
    polygon(out, &outline, fill);
    if e.hand.is_some_and(|h| h != Hand::Clean) {
        let Some(width) = (e.style.stroke_width > 0.0).then_some(e.style.stroke_width) else {
            return;
        };
        let color = theme.color(&e.style.stroke);
        if color.a <= 0.0 {
            return;
        }
        let hand = hand_profile(e.hand.unwrap_or(Hand::Sketch));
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
            );
            polygon(out, &polygon_points, color);
        }
    } else if let Some(width) = (e.style.stroke_width > 0.0).then_some(e.style.stroke_width) {
        let color = theme.color(&e.style.stroke);
        stroke_path(out, &outline, true, color, width);
    }
}

/// The part of a polyline between two lengths along it.
fn slice(points: &[Point], from: f32, to: f32) -> Vec<Point> {
    let mut out = vec![geometry::along(points, from)];
    let mut done = 0.0;
    for w in points.windows(2) {
        done += (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1]);
        if done > from && done < to {
            out.push(w[1]);
        }
    }
    out.push(geometry::along(points, to));
    out
}

fn connector(out: &mut String, index: &Index, e: &Element, theme: &Theme) {
    let paths = geometry::paths(index, e);
    let Some(path) = paths.first() else { return };
    let Some(width) = (e.style.stroke_width > 0.0).then_some(e.style.stroke_width) else {
        return;
    };
    let color = theme.color(&e.style.stroke);
    if color.a <= 0.0 {
        return;
    }
    let total = geometry::path_length(path);
    let mut back = path.clone();
    back.reverse();
    let heads = geometry::heads(e);
    let ends = [
        geometry::head(heads[0], &back, width),
        geometry::head(heads[1], path, width),
    ];
    // Leave room for the head rather than painting over it.
    let (start, end) = (
        ends[0].trim.min(total * 0.45),
        ends[1].trim.min(total * 0.45),
    );
    let body = if start > 0.0 || end > 0.0 {
        slice(path, start, total - end)
    } else {
        path.clone()
    };
    stroke_path(out, &body, false, color, width);
    for head in &ends {
        for s in &head.strokes {
            stroke_path(out, s, false, color, width);
        }
        for f in &head.fills {
            polygon(out, f, color);
        }
    }
}

fn image_element(out: &mut String, e: &Element, assets: &[PathBuf]) {
    let Some(data) = &e.image else { return };
    if !crate::scene::valid_asset(&data.asset) {
        return;
    }
    let Some(path) = assets
        .iter()
        .map(|d| d.join(&data.asset))
        .find(|p| p.is_file())
    else {
        return;
    };
    let Ok(bytes) = std::fs::read(&path) else {
        return;
    };
    let Ok(decoded) = image::load_from_memory(&bytes) else {
        return;
    };
    let mut rgba = decoded.to_rgba8();
    let (nw, nh) = (rgba.width() as f32, rgba.height() as f32);
    for [rx, ry, rw, rh] in &data.redact {
        let (x0, y0) = ((rx * nw) as u32, (ry * nh) as u32);
        let (x1, y1) = (((rx + rw) * nw) as u32, ((ry + rh) * nh) as u32);
        for y in y0.min(rgba.height())..y1.min(rgba.height()) {
            for x in x0.min(rgba.width())..x1.min(rgba.width()) {
                rgba.put_pixel(x, y, image::Rgba([0, 0, 0, 255]));
            }
        }
    }
    let [cx, cy, cw, ch] = data.crop.unwrap_or([0.0, 0.0, 1.0, 1.0]);
    let crop_rect = (
        (cx * nw).clamp(0.0, nw) as u32,
        (cy * nh).clamp(0.0, nh) as u32,
        (cw * nw).clamp(1.0, nw) as u32,
        (ch * nh).clamp(1.0, nh) as u32,
    );
    let cropped =
        image::imageops::crop_imm(&rgba, crop_rect.0, crop_rect.1, crop_rect.2, crop_rect.3)
            .to_image();
    let mut png = std::io::Cursor::new(Vec::new());
    if cropped.write_to(&mut png, image::ImageFormat::Png).is_err() {
        return;
    }
    let href = format!(
        "data:image/png;base64,{}",
        STANDARD.encode(png.into_inner())
    );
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

fn label_text(out: &mut String, e: &Element, theme: &Theme) {
    let Some(label) = e.label.as_deref().filter(|t| !t.trim().is_empty()) else {
        return;
    };
    let size = geometry::font_size(e);
    let color = theme.label(e);
    let family = match geometry::font(e) {
        crate::scene::Font::Mono => "monospace",
        crate::scene::Font::Serif => "serif",
        _ => "sans-serif",
    };
    let cx = e.x + e.w / 2.0;
    let mut y = e.y + e.h / 2.0 - (label.lines().count() as f32 - 1.0) * size * 0.65;
    for line in label.lines().take(200) {
        let _ = writeln!(
            out,
            "<text x='{cx:.2}' y='{y:.2}' font-family='{family}' font-size='{size:.1}' fill='{}' text-anchor='middle' dominant-baseline='middle'>{}</text>",
            css(color),
            esc(line)
        );
        y += size * 1.3;
    }
}

fn element_svg(out: &mut String, index: &Index, e: &Element, theme: &Theme, assets: &[PathBuf]) {
    match e.kind.as_str() {
        "freehand" => {
            freehand(out, e, theme);
            if e.closed {
                label_text(out, e, theme);
            }
        }
        "line" | "arrow" => connector(out, index, e, theme),
        "ellipse" | "diamond" | "rect" | "ui_button" | "ui_input" | "ui_card" | "ui_modal"
        | "ui_navbar" => {
            outline_element(out, e, theme);
            label_text(out, e, theme);
        }
        "text" => label_text(out, e, theme),
        "image" => image_element(out, e, assets),
        _ => {
            // Sticky notes, frames, code and tables: a labelled card is a reasonable export.
            let mut r = e.clone();
            r.kind = "rect".into();
            outline_element(out, &r, theme);
            label_text(out, e, theme);
        }
    }
}

/// The document as one SVG image, showing `options.viewport` and `options.size`.
pub fn svg(document: &Document, options: &Options) -> String {
    let v = options.viewport;
    let (wx, wy) = (-v.pan_x / v.zoom, -v.pan_y / v.zoom);
    let (ww, wh) = (options.size[0] / v.zoom, options.size[1] / v.zoom);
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
    for i in geometry::draw_order(document) {
        let e = &document.elements[i];
        if e.hidden || options.only.is_some_and(|only| !only.contains(&e.id)) {
            continue;
        }
        let _ = writeln!(out, "<g opacity='{:.3}'>", e.style.opacity);
        element_svg(&mut out, &index, e, &theme, options.assets);
        out.push_str("</g>\n");
    }
    out.push_str("</svg>\n");
    out
}
