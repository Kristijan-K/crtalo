//! Safe SVG subset. No scripts, external references, network access or file access.
use super::{build::Canvas, colour, text};
use crate::scene::{Align, Dash, Hand};
use kurbo::{Affine, BezPath, PathEl, Point, Shape};
use roxmltree::Node;

fn number(s: Option<&str>, default: f64) -> f64 {
    s.and_then(|s| s.trim().trim_end_matches("px").parse::<f64>().ok())
        .filter(|v| v.is_finite() && v.abs() <= 500_000.0)
        .unwrap_or(default)
}
fn nums(s: &str) -> Vec<f64> {
    s.split(|c: char| c == ',' || c.is_whitespace())
        .filter_map(|x| x.parse::<f64>().ok())
        .filter(|x| x.is_finite() && x.abs() <= 500_000.0)
        .take(16)
        .collect()
}
fn transform(mut s: &str) -> Option<Affine> {
    let mut result = Affine::IDENTITY;
    let mut count = 0;
    while !s.trim().is_empty() {
        s = s.trim_start_matches(|c: char| c.is_whitespace() || c == ',');
        if s.is_empty() {
            break;
        }
        let open = s.find('(')?;
        let close = s[open + 1..].find(')')? + open + 1;
        let name = s[..open].trim();
        let n = nums(&s[open + 1..close]);
        let m = match (name, n.as_slice()) {
            ("translate", [x]) => Affine::translate((*x, 0.0)),
            ("translate", [x, y]) => Affine::translate((*x, *y)),
            ("scale", [x]) => Affine::scale(*x),
            ("scale", [x, y]) => Affine::scale_non_uniform(*x, *y),
            ("rotate", [a]) => Affine::rotate(a.to_radians()),
            ("rotate", [a, x, y]) => Affine::rotate_about(a.to_radians(), (*x, *y)),
            ("skewX", [a]) => Affine::skew(a.to_radians().tan(), 0.0),
            ("skewY", [a]) => Affine::skew(0.0, a.to_radians().tan()),
            ("matrix", [a, b, c, d, e, f]) => Affine::new([*a, *b, *c, *d, *e, *f]),
            _ => return None,
        };
        result *= m;
        s = &s[close + 1..];
        count += 1;
        if count > 64 {
            return None;
        }
    }
    Some(result)
}
#[derive(Clone)]
struct Paint {
    fill: String,
    stroke: String,
    width: f32,
    opacity: f32,
    dash: Dash,
    font: f32,
}
impl Default for Paint {
    fn default() -> Self {
        Self {
            fill: "#000000".into(),
            stroke: "transparent".into(),
            width: 1.0,
            opacity: 1.0,
            dash: Dash::Solid,
            font: 16.0,
        }
    }
}
fn apply(p: &mut Paint, key: &str, value: &str, warnings: &mut Vec<String>) {
    match key.trim() {
        "fill" | "stroke" => {
            if value.contains("url(") {
                warn(
                    warnings,
                    "SVG gradients and paint servers are not supported",
                );
            } else if let Some(c) = colour::css(value) {
                if key.trim() == "fill" {
                    p.fill = c;
                } else {
                    p.stroke = c;
                }
            }
        }
        "stroke-width" => p.width = number(Some(value), 1.0).clamp(0.0, 100.0) as f32,
        "opacity" => p.opacity *= number(Some(value), 1.0).clamp(0.0, 1.0) as f32,
        "fill-opacity" => {
            p.fill = colour::fade(&p.fill, number(Some(value), 1.0).clamp(0.0, 1.0) as f32)
        }
        "stroke-opacity" => {
            p.stroke = colour::fade(&p.stroke, number(Some(value), 1.0).clamp(0.0, 1.0) as f32)
        }
        "stroke-dasharray" if value != "none" => p.dash = Dash::Dashed,
        "font-size" => p.font = number(Some(value), 16.0).clamp(1.0, 2_000.0) as f32,
        "filter" | "clip-path" | "mask" if value != "none" => warn(
            warnings,
            "SVG filters, masks and clipping are not supported",
        ),
        _ => {}
    }
}
fn warn(warnings: &mut Vec<String>, message: &str) {
    if !warnings.iter().any(|w| w == message) {
        warnings.push(message.into());
    }
}

/// The text-anchor that applies to a text element: the nearest attribute or style that sets it.
fn anchor<'a>(n: Node<'a, '_>) -> Option<&'a str> {
    n.ancestors().filter(Node::is_element).find_map(|a| {
        a.attribute("text-anchor").or_else(|| {
            a.attribute("style")?.split(';').find_map(|part| {
                let (key, value) = part.split_once(':')?;
                (key.trim() == "text-anchor").then(|| value.trim())
            })
        })
    })
}

fn path_data(n: Node<'_, '_>) -> Option<String> {
    let a = |key| number(n.attribute(key), 0.0);
    Some(match n.tag_name().name() {
        "path" => n.attribute("d")?.to_owned(),
        "rect" => {
            let (x, y, w, h) = (a("x"), a("y"), a("width"), a("height"));
            if w <= 0.0 || h <= 0.0 {
                return None;
            }
            format!("M{x},{y} h{w} v{h} h{} Z", -w)
        }
        "circle" | "ellipse" => {
            let (x, y) = (a("cx"), a("cy"));
            let (rx, ry) = if n.has_tag_name("circle") {
                (a("r"), a("r"))
            } else {
                (a("rx"), a("ry"))
            };
            if rx <= 0.0 || ry <= 0.0 {
                return None;
            }
            format!(
                "M{},{} A{},{} 0 1 0 {},{} A{},{} 0 1 0 {},{} Z",
                x - rx,
                y,
                rx,
                ry,
                x + rx,
                y,
                rx,
                ry,
                x - rx,
                y
            )
        }
        "line" => format!("M{},{} L{},{}", a("x1"), a("y1"), a("x2"), a("y2")),
        "polyline" | "polygon" => {
            let points = n.attribute("points")?;
            format!(
                "M{}{}",
                points,
                if n.has_tag_name("polygon") { " Z" } else { "" }
            )
        }
        _ => return None,
    })
}
fn external_url(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    let mut remaining = lower.as_str();
    while let Some(i) = remaining.find("url(") {
        remaining = &remaining[i + 4..];
        let Some(end) = remaining.find(')') else {
            return true;
        };
        let target = remaining[..end].trim().trim_matches(['\'', '"']).trim();
        if !target.starts_with('#') {
            return true;
        }
        remaining = &remaining[end + 1..];
    }
    false
}
pub fn import(s: &str, hand: Hand) -> Result<Canvas, String> {
    super::preflight::xml(s)?;
    let xml = roxmltree::Document::parse(s).map_err(|e| format!("Invalid SVG: {e}"))?;
    let root = xml.root_element();
    if root.tag_name().name() != "svg" {
        return Err("Not an SVG document".into());
    }
    for n in xml.descendants().filter(Node::is_element) {
        if n.tag_name().name().eq_ignore_ascii_case("script") {
            return Err("SVG scripts are not allowed".into());
        }
        if n.tag_name().name().eq_ignore_ascii_case("style") {
            let css = n.text().unwrap_or("").to_ascii_lowercase();
            if css.contains("@import") || external_url(&css) {
                return Err("SVG external references are not allowed".into());
            }
        }
        for a in n.attributes() {
            let val = a.value().trim();
            if a.name().starts_with("on")
                || matches!(a.name(), "href" | "src" | "srcset")
                    && !val.starts_with('#')
                    && !val.is_empty()
                || val.to_ascii_lowercase().contains("@import")
                || external_url(val)
            {
                return Err("SVG external references and scripts are not allowed".into());
            }
        }
    }
    let mut canvas = Canvas::new(hand);
    let mut view = Affine::IDENTITY;
    if let Some(v) = root.attribute("viewBox") {
        let n = nums(v);
        if let [x, y, w, h] = n.as_slice()
            && *w > 0.0
            && *h > 0.0
        {
            let width = number(root.attribute("width"), *w);
            let height = number(root.attribute("height"), *h);
            let preserve = root
                .attribute("preserveAspectRatio")
                .unwrap_or("xMidYMid meet");
            let sx = width / w;
            let sy = height / h;
            if sx.is_finite() && sy.is_finite() && sx > 0.0 && sy > 0.0 {
                if preserve.trim().starts_with("none") {
                    view = Affine::scale_non_uniform(sx, sy) * Affine::translate((-x, -y));
                } else {
                    let scale = if preserve.contains("slice") {
                        warn(
                            &mut canvas.warnings,
                            "SVG viewBox slice clipping is not supported",
                        );
                        sx.max(sy)
                    } else {
                        sx.min(sy)
                    };
                    let ax = if preserve.contains("xMin") {
                        0.0
                    } else if preserve.contains("xMax") {
                        1.0
                    } else {
                        0.5
                    };
                    let ay = if preserve.contains("YMin") {
                        0.0
                    } else if preserve.contains("YMax") {
                        1.0
                    } else {
                        0.5
                    };
                    view = Affine::translate(((width - w * scale) * ax, (height - h * scale) * ay))
                        * Affine::scale(scale)
                        * Affine::translate((-x, -y));
                }
            }
        }
    }
    let mut seen = 0;
    for n in root.descendants().filter(Node::is_element) {
        seen += 1;
        if seen > 5_000 {
            warn(
                &mut canvas.warnings,
                "SVG was truncated after 5000 elements",
            );
            break;
        }
        let tag = n.tag_name().name();
        if tag == "style" {
            warn(&mut canvas.warnings, "SVG stylesheets are not supported");
            continue;
        }
        if matches!(tag, "linearGradient" | "radialGradient" | "filter") {
            warn(
                &mut canvas.warnings,
                "SVG gradients and filters are not supported",
            );
            continue;
        }
        if n.ancestors().any(|p| {
            p.is_element()
                && matches!(
                    p.tag_name().name(),
                    "defs" | "clipPath" | "mask" | "pattern" | "symbol"
                )
        }) {
            continue;
        }
        if tag == "textPath" {
            warn(&mut canvas.warnings, "SVG text on a path is not supported");
            continue;
        }
        if tag == "image" || tag == "use" {
            warn(
                &mut canvas.warnings,
                "SVG images and use references are not imported",
            );
            continue;
        }
        let mut chain: Vec<_> = n.ancestors().filter(Node::is_element).take(32).collect();
        if chain.len() == 32 {
            warn(&mut canvas.warnings, "SVG nesting was truncated");
            continue;
        }
        chain.reverse();
        let mut mat = view;
        let mut paint = Paint::default();
        let mut hidden = false;
        for parent in chain {
            if let Some(t) = parent.attribute("transform") {
                if let Some(m) = transform(t) {
                    mat *= m;
                } else {
                    warn(&mut canvas.warnings, "An SVG transform was not supported");
                }
            }
            if parent.attribute("display") == Some("none")
                || parent.attribute("visibility") == Some("hidden")
            {
                hidden = true;
            }
            for attr in parent.attributes() {
                apply(&mut paint, attr.name(), attr.value(), &mut canvas.warnings);
            }
            if let Some(style) = parent.attribute("style") {
                for part in style.split(';') {
                    if let Some((key, value)) = part.split_once(':') {
                        apply(&mut paint, key, value.trim(), &mut canvas.warnings);
                    }
                }
            }
        }
        if hidden {
            continue;
        }
        if tag == "text" {
            if n.descendants()
                .any(|d| d.is_element() && d.has_tag_name("textPath"))
            {
                continue;
            }
            let content = n
                .descendants()
                .filter_map(|d| d.text().filter(|_| d.is_text()))
                .collect::<String>();
            if content.trim().is_empty() {
                continue;
            }
            let p = mat * Point::new(number(n.attribute("x"), 0.0), number(n.attribute("y"), 0.0));
            if !p.x.is_finite()
                || !p.y.is_finite()
                || p.x.abs() > 900_000.0
                || p.y.abs() > 900_000.0
            {
                continue;
            }
            let size = paint.font;
            let [w, h] = text::block(&content, size, 1_000.0);
            // text-anchor puts the start, middle or end of the text at x.
            let (left, align) = match anchor(n) {
                Some("middle") => (p.x as f32 - (w + 4.0) / 2.0, Align::Center),
                Some("end") => (p.x as f32 - (w + 4.0), Align::Right),
                _ => (p.x as f32, Align::Left),
            };
            let e = canvas.text_in(
                [left, p.y as f32 - size, w + 4.0, h + 4.0],
                &content,
                size,
                &paint.fill,
            );
            e.style.opacity = paint.opacity;
            e.style.align = Some(align);
            continue;
        }
        let Some(d) = path_data(n) else {
            continue;
        };
        if d.len() > 100_000 {
            warn(&mut canvas.warnings, "An SVG path was too large");
            continue;
        }
        let Ok(path) = BezPath::from_svg(&d) else {
            warn(&mut canvas.warnings, "An invalid SVG path was skipped");
            continue;
        };
        let path = mat * path;
        let bounds = path.bounding_box();
        if [bounds.x0, bounds.y0, bounds.x1, bounds.y1]
            .iter()
            .any(|v| !v.is_finite() || v.abs() > 900_000.0)
        {
            warn(
                &mut canvas.warnings,
                "An SVG shape had out-of-range coordinates",
            );
            continue;
        }
        let closed = path
            .elements()
            .iter()
            .any(|e| matches!(e, PathEl::ClosePath));
        let local = Affine::translate((-bounds.x0, -bounds.y0)) * path;
        let d = local.to_svg();
        if d.len() > 200_000 {
            warn(&mut canvas.warnings, "An SVG path was too large");
            continue;
        }
        let [_, b, c, _, _, _] = mat.as_coeffs();
        let axis_aligned = b.abs() < 1e-10 && c.abs() < 1e-10;
        let rect = [
            bounds.x0 as f32,
            bounds.y0 as f32,
            bounds.width() as f32,
            bounds.height() as f32,
        ];
        let kind = if axis_aligned && tag == "rect" {
            "rect"
        } else if axis_aligned && matches!(tag, "circle" | "ellipse") {
            "ellipse"
        } else if tag == "line" {
            "line"
        } else {
            "freehand"
        };
        let e = if kind == "line" {
            let from = mat
                * Point::new(
                    number(n.attribute("x1"), 0.0),
                    number(n.attribute("y1"), 0.0),
                );
            let to = mat
                * Point::new(
                    number(n.attribute("x2"), 0.0),
                    number(n.attribute("y2"), 0.0),
                );
            canvas.path(
                "line",
                &[[from.x as f32, from.y as f32], [to.x as f32, to.y as f32]],
                false,
            )
        } else {
            canvas.add(kind, rect)
        };
        if kind == "freehand" {
            e.d = Some(d);
            e.closed = closed;
        }
        if kind == "rect" {
            let rx = number(n.attribute("rx"), number(n.attribute("ry"), 0.0));
            e.style.corner_radius = (rx * mat.as_coeffs()[0].abs())
                .clamp(0.0, f64::from(rect[2].min(rect[3]) / 2.0))
                as f32;
        }
        e.style.fill = paint.fill;
        e.style.stroke = paint.stroke;
        e.style.stroke_width = paint.width;
        e.style.opacity = paint.opacity;
        e.style.dash = paint.dash;
    }
    Ok(canvas)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn viewbox_respects_nonuniform_and_alignment() {
        let c = import(r#"<svg viewBox="0 0 100 100" width="200" height="100" preserveAspectRatio="none"><rect x="10" y="10" width="20" height="20"/></svg>"#, Hand::Clean).unwrap();
        let e = &c.elements[0];
        assert_eq!((e.x, e.y, e.w, e.h), (20.0, 10.0, 40.0, 20.0));
        let c = import(r#"<svg viewBox="0 0 100 100" width="200" height="100" preserveAspectRatio="xMaxYMin meet"><rect x="0" y="0" width="10" height="10"/></svg>"#, Hand::Clean).unwrap();
        assert_eq!(c.elements[0].x, 100.0);
    }

    #[test]
    fn text_anchor_sets_where_the_text_sits() {
        let c = import(r#"<svg viewBox="0 0 200 100" width="200" height="100"><text x="100" y="50" text-anchor="middle" font-size="16">Hi</text><text x="180" y="80" style="text-anchor:end" font-size="16">Yo</text><g text-anchor="middle"><text x="50" y="90" font-size="16">Go</text></g><text x="10" y="20" font-size="16">Left</text></svg>"#, Hand::Clean).unwrap();
        let (mid, end, grouped, start) = (
            &c.elements[0],
            &c.elements[1],
            &c.elements[2],
            &c.elements[3],
        );
        assert_eq!(mid.style.align, Some(Align::Center));
        assert!((mid.x + mid.w / 2.0 - 100.0).abs() < 0.01, "{}", mid.x);
        assert_eq!(end.style.align, Some(Align::Right));
        assert!((end.x + end.w - 180.0).abs() < 0.01, "{}", end.x + end.w);
        assert_eq!(grouped.style.align, Some(Align::Center));
        assert!((grouped.x + grouped.w / 2.0 - 50.0).abs() < 0.01);
        assert_eq!(start.style.align, Some(Align::Left));
        assert!((start.x - 10.0).abs() < 0.01);
    }

    #[test]
    fn transforms_style_paths_and_blocks_external_content() {
        let svg = r##"<svg viewBox="0 0 100 100" width="200" height="200"><g transform="translate(10 5)" fill="#ff0000"><path d="M0 0 L10 0 L10 10 Z"/></g></svg>"##;
        let c = import(svg, Hand::Clean).unwrap();
        assert_eq!(
            (
                c.elements[0].x,
                c.elements[0].y,
                c.elements[0].w,
                c.elements[0].h
            ),
            (20.0, 10.0, 20.0, 20.0)
        );
        assert_eq!(c.elements[0].style.fill, "#ff0000");
        assert!(c.elements[0].d.is_some());
        assert!(import("<svg><script>alert(1)</script></svg>", Hand::Clean).is_err());
        assert!(
            import(
                "<svg><image href=\"https://example.com/a.png\"/></svg>",
                Hand::Clean
            )
            .is_err()
        );
    }
}
