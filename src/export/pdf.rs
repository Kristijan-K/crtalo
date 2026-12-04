//! A PDF from the SVG the exporter writes: one page, vector paths filled and stroked, and text in
//! the standard Helvetica, Times and Courier fonts. The SVG is ours, so the reader only needs the
//! subset `export` writes. Streams are not compressed, so the file is larger than it could be.
use base64::{Engine as _, engine::general_purpose::STANDARD};
use std::collections::BTreeMap;
use std::fmt::Write as _;

type Attrs<'a> = Vec<(&'a str, String)>;

enum Node<'a> {
    Open(&'a str, Attrs<'a>),
    Close(&'a str),
    Text(String),
}

fn unescape(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&apos;", "'")
        .replace("&quot;", "\"")
        .replace("&amp;", "&")
}

/// `name='value'` pairs. The exporter always quotes with apostrophes.
fn attrs(text: &str) -> Attrs<'_> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(eq) = rest.find('=') {
        let name = rest[..eq].trim();
        let after = &rest[eq + 1..];
        let Some(open) = after.find('\'') else { break };
        let value = &after[open + 1..];
        let Some(close) = value.find('\'') else { break };
        out.push((name, unescape(&value[..close])));
        rest = &value[close + 1..];
    }
    out
}

fn nodes(svg: &str) -> Vec<Node<'_>> {
    let mut out = Vec::new();
    let mut rest = svg;
    while let Some(start) = rest.find('<') {
        let before = &rest[..start];
        // Spaces between words are text too: a line of code is many pieces.
        if !before.is_empty() {
            out.push(Node::Text(unescape(before)));
        }
        let Some(end) = rest[start..].find('>') else {
            break;
        };
        let tag = &rest[start + 1..start + end];
        rest = &rest[start + end + 1..];
        if tag.starts_with('?') || tag.starts_with('!') {
            continue;
        }
        if let Some(name) = tag.strip_prefix('/') {
            out.push(Node::Close(name.trim()));
            continue;
        }
        let self_closing = tag.ends_with('/');
        let body = tag.trim_end_matches('/');
        let (name, list) = body.split_once(char::is_whitespace).unwrap_or((body, ""));
        out.push(Node::Open(name, attrs(list)));
        if self_closing {
            out.push(Node::Close(name));
        }
    }
    out
}

fn get<'a>(list: &'a Attrs, name: &str) -> Option<&'a str> {
    list.iter()
        .find(|(n, _)| *n == name)
        .map(|(_, v)| v.as_str())
}

fn number(list: &Attrs, name: &str) -> Option<f32> {
    get(list, name)?
        .trim()
        .parse()
        .ok()
        .filter(|v: &f32| v.is_finite())
}

/// `#rrggbb` as PDF components; `none` and anything else are not a colour.
fn rgb(text: &str) -> Option<(f32, f32, f32)> {
    let hex = text.strip_prefix('#')?;
    if hex.len() != 6 {
        return None;
    }
    let part = |i: usize| {
        u8::from_str_radix(&hex[i..i + 2], 16)
            .ok()
            .map(|v| f32::from(v) / 255.0)
    };
    Some((part(0)?, part(2)?, part(4)?))
}

/// One run of a text: its words and its own colour, if it has one.
type Piece = (String, Option<(f32, f32, f32)>);

#[derive(Clone, Copy, PartialEq)]
enum Family {
    Sans,
    Serif,
    Mono,
}

impl Family {
    fn of(text: Option<&str>) -> Self {
        match text {
            // A list of families ends in the generic one: "JetBrains Mono, monospace".
            Some(t) if t.contains("monospace") => Self::Mono,
            Some("serif") => Self::Serif,
            _ => Self::Sans,
        }
    }
    fn font(self) -> &'static str {
        match self {
            Self::Sans => "F1",
            Self::Serif => "F2",
            Self::Mono => "F3",
        }
    }
    fn base(self) -> &'static str {
        match self {
            Self::Sans => "Helvetica",
            Self::Serif => "Times-Roman",
            Self::Mono => "Courier",
        }
    }
}

/// Helvetica widths for the printable ASCII range, in thousandths of an em.
const HELVETICA: [u16; 95] = [
    278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278, 556, 556, 556,
    556, 556, 556, 556, 556, 556, 556, 278, 278, 584, 584, 584, 556, 1015, 667, 667, 722, 722, 667,
    611, 778, 722, 278, 500, 667, 556, 833, 722, 778, 667, 778, 722, 667, 611, 722, 667, 944, 667,
    667, 611, 278, 278, 278, 469, 556, 333, 556, 556, 500, 556, 556, 278, 556, 556, 222, 222, 500,
    222, 833, 556, 556, 556, 556, 333, 500, 278, 556, 500, 722, 500, 500, 500, 334, 260, 334, 584,
];

/// Measured width of `text` in the family, in user units. Times is estimated from Helvetica.
fn measure(family: Family, text: &str, size: f32) -> f32 {
    text.chars()
        .map(|c| match family {
            Family::Mono => 600.0,
            _ => {
                let code = c as u32;
                let base = if (32..=126).contains(&code) {
                    f32::from(HELVETICA[(code - 32) as usize])
                } else {
                    556.0
                };
                if family == Family::Serif {
                    base * 0.9
                } else {
                    base
                }
            }
        })
        .sum::<f32>()
        * size
        / 1000.0
}

/// A PDF string literal in WinAnsi. Characters outside Latin-1 become `?`.
fn pdf_string(text: &str) -> String {
    let mut out = String::from("(");
    for c in text.chars() {
        match c {
            '(' | ')' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            ' '..='~' => out.push(c),
            '\u{a0}'..='\u{ff}' => {
                let _ = write!(out, "\\{:03o}", c as u32);
            }
            // The WinAnsi code points for common punctuation above Latin-1.
            '\u{2026}' => out.push_str("\\205"),
            '\u{2013}' => out.push_str("\\226"),
            '\u{2014}' => out.push_str("\\227"),
            '\u{2022}' => out.push_str("\\225"),
            '\u{2018}' => out.push_str("\\221"),
            '\u{2019}' => out.push_str("\\222"),
            '\u{201c}' => out.push_str("\\223"),
            '\u{201d}' => out.push_str("\\224"),
            _ => out.push('?'),
        }
    }
    out.push(')');
    out
}

/// `rotate(a cx cy)` as a PDF matrix in the same (SVG) coordinates.
fn rotation(text: &str) -> Option<[f32; 6]> {
    let inner = text.strip_prefix("rotate(")?.strip_suffix(')')?;
    let n: Vec<f32> = inner
        .split_whitespace()
        .map(|v| v.parse().ok())
        .collect::<Option<_>>()?;
    let [angle, cx, cy] = n[..] else { return None };
    let (s, c) = angle.to_radians().sin_cos();
    Some([c, s, -s, c, cx - c * cx + s * cy, cy - s * cx - c * cy])
}

/// The path commands of an SVG `d` the exporter writes: `M x y`, `L x y` and `Z`, where a
/// command letter is attached to its first number (`M10.00`).
fn path_ops(d: &str) -> String {
    let mut out = String::new();
    let mut numbers = Vec::new();
    let mut first = true;
    for token in d.split_whitespace() {
        if token.starts_with('M') {
            first = true;
        }
        let mut text = token
            .strip_prefix(|c: char| c == 'M' || c == 'L')
            .unwrap_or(token);
        let close = match text.strip_suffix('Z') {
            Some(rest) => {
                text = rest;
                true
            }
            None => false,
        };
        if let Ok(value) = text.parse::<f32>() {
            numbers.push(value);
        }
        if numbers.len() == 2 {
            let op = if first { "m" } else { "l" };
            let _ = write!(out, "{:.3} {:.3} {op} ", numbers[0], numbers[1]);
            numbers.clear();
            first = false;
        }
        if close {
            out.push_str("h ");
        }
    }
    out
}

fn decode_image(href: &str) -> Option<(u32, u32, Vec<u8>, Vec<u8>)> {
    let (meta, data) = href.split_once("base64,")?;
    if meta.contains("svg") {
        return None;
    }
    let bytes = STANDARD.decode(data).ok()?;
    let image = image::load_from_memory(&bytes).ok()?.to_rgba8();
    let (w, h) = image.dimensions();
    let mut colour = Vec::with_capacity((w * h * 3) as usize);
    let mut alpha = Vec::with_capacity((w * h) as usize);
    for px in image.pixels() {
        colour.extend_from_slice(&px.0[..3]);
        alpha.push(px.0[3]);
    }
    Some((w, h, colour, alpha))
}

struct Images {
    list: Vec<(u32, u32, Vec<u8>, Vec<u8>)>,
}

/// Builds the page, keeping track of resources as it goes.
struct Page {
    content: String,
    alphas: BTreeMap<u32, String>,
    images: Images,
}

impl Page {
    fn alpha(&mut self, a: f32) -> String {
        let key = (a.clamp(0.0, 1.0) * 1000.0).round() as u32;
        let next = self.alphas.len();
        self.alphas
            .entry(key)
            .or_insert_with(|| format!("G{next}"))
            .clone()
    }

    fn paint(&mut self, colour: (f32, f32, f32), alpha: f32, set: &str) -> String {
        let name = self.alpha(alpha);
        let (r, g, b) = colour;
        let _ = writeln!(self.content, "{r:.4} {g:.4} {b:.4} {set} /{name} gs");
        name
    }
}

/// The page as a PDF. `svg` must be a drawing from `export::svg`.
pub fn from_svg(svg: &str) -> Result<Vec<u8>, String> {
    let nodes = nodes(svg);
    let root = nodes
        .iter()
        .find_map(|n| match n {
            Node::Open("svg", list) => Some(list),
            _ => None,
        })
        .ok_or("The drawing is not an SVG picture")?;
    let width = number(root, "width").ok_or("The picture has no width")?;
    let height = number(root, "height").ok_or("The picture has no height")?;
    let view: Vec<f32> = get(root, "viewBox")
        .unwrap_or("0 0 1 1")
        .split_whitespace()
        .filter_map(|v| v.parse().ok())
        .collect();
    let [wx, wy, ww, _] = view[..] else {
        return Err("The picture has a bad viewBox".into());
    };
    let scale = width / ww.max(1e-6);
    let mut page = Page {
        content: format!(
            "{scale} 0 0 {} {} {} cm\n",
            -scale,
            -wx * scale,
            height + wy * scale
        ),
        alphas: BTreeMap::new(),
        images: Images { list: Vec::new() },
    };
    let mut stack: Vec<f32> = Vec::new();
    let mut i = 0;
    while i < nodes.len() {
        let alpha = stack.last().copied().unwrap_or(1.0);
        match &nodes[i] {
            Node::Open("g", list) => {
                let opacity = number(list, "opacity").unwrap_or(1.0);
                page.content.push_str("q\n");
                if let Some(m) = get(list, "transform").and_then(rotation) {
                    let _ = writeln!(
                        page.content,
                        "{} {} {} {} {} {} cm",
                        m[0], m[1], m[2], m[3], m[4], m[5]
                    );
                }
                stack.push(alpha * opacity);
            }
            Node::Close("g") => {
                stack.pop();
                page.content.push_str("Q\n");
            }
            Node::Open("rect", list) => {
                if let (Some(x), Some(y), Some(w), Some(h), Some(fill)) = (
                    number(list, "x"),
                    number(list, "y"),
                    number(list, "width"),
                    number(list, "height"),
                    get(list, "fill").and_then(rgb),
                ) {
                    page.paint(fill, alpha, "rg");
                    let _ = writeln!(page.content, "{x} {y} {w} {h} re f");
                }
            }
            Node::Open("path", list) => {
                let d = get(list, "d").unwrap_or("");
                let body = path_ops(d);
                let fill = get(list, "fill").and_then(rgb);
                let stroke = get(list, "stroke").and_then(rgb);
                let transform = get(list, "transform").and_then(rotation);
                if transform.is_some() || !body.is_empty() {
                    page.content.push_str("q\n");
                    if let Some(m) = transform {
                        let _ = writeln!(
                            page.content,
                            "{} {} {} {} {} {} cm",
                            m[0], m[1], m[2], m[3], m[4], m[5]
                        );
                    }
                    if let Some(c) = fill {
                        let a = alpha * number(list, "fill-opacity").unwrap_or(1.0);
                        page.paint(c, a, "rg");
                    }
                    if let Some(c) = stroke {
                        let a = alpha * number(list, "stroke-opacity").unwrap_or(1.0);
                        page.paint(c, a, "RG");
                        let width = number(list, "stroke-width").unwrap_or(1.0);
                        let _ = writeln!(page.content, "{width} w 1 J 1 j");
                        match get(list, "stroke-dasharray") {
                            Some(dash) => {
                                let values: Vec<&str> = dash.split_whitespace().collect();
                                let _ = writeln!(page.content, "[{}] 0 d", values.join(" "));
                            }
                            None => page.content.push_str("[] 0 d\n"),
                        }
                    }
                    page.content.push_str(&body);
                    page.content
                        .push_str(match (fill.is_some(), stroke.is_some()) {
                            (true, true) => "B\n",
                            (true, false) => "f\n",
                            (false, true) => "S\n",
                            (false, false) => "n\n",
                        });
                    page.content.push_str("Q\n");
                }
            }
            Node::Open("image", list) => {
                let href = get(list, "xlink:href")
                    .or_else(|| get(list, "href"))
                    .unwrap_or("");
                if let (Some(x), Some(y), Some(w), Some(h), Some((iw, ih, colour, alphas))) = (
                    number(list, "x"),
                    number(list, "y"),
                    number(list, "width"),
                    number(list, "height"),
                    decode_image(href),
                ) {
                    let index = page.images.list.len();
                    page.images.list.push((iw, ih, colour, alphas));
                    let transform = get(list, "transform").and_then(rotation);
                    page.content.push_str("q\n");
                    if let Some(m) = transform {
                        let _ = writeln!(
                            page.content,
                            "{} {} {} {} {} {} cm",
                            m[0], m[1], m[2], m[3], m[4], m[5]
                        );
                    }
                    // Image rows run top to bottom, so the unit square is flipped back upright.
                    let _ = writeln!(page.content, "{w} 0 0 {} {x} {} cm", -h, y + h);
                    let name = page.alpha(alpha);
                    let _ = writeln!(page.content, "/{name} gs");
                    let _ = writeln!(page.content, "/Im{index} Do\nQ");
                }
            }
            Node::Open("text", list) => {
                // The text's pieces: its own text, and the text of each tspan, in order.
                let mut pieces: Vec<Piece> = Vec::new();
                let mut j = i + 1;
                while j < nodes.len() {
                    match &nodes[j] {
                        Node::Close("text") => break,
                        Node::Text(t) => pieces.push((t.clone(), None)),
                        Node::Open("tspan", inner) => {
                            let colour = get(inner, "fill").and_then(rgb);
                            if let Some(Node::Text(t)) = nodes.get(j + 1) {
                                pieces.push((t.clone(), colour));
                                j += 1;
                            }
                        }
                        _ => {}
                    }
                    j += 1;
                }
                let size = number(list, "font-size").unwrap_or(13.0);
                let family = Family::of(get(list, "font-family"));
                let colour = get(list, "fill").and_then(rgb).unwrap_or((0.0, 0.0, 0.0));
                let x = number(list, "x").unwrap_or(0.0);
                let y = number(list, "y").unwrap_or(0.0);
                let text: String = pieces.iter().map(|(t, _)| t.as_str()).collect();
                let width = measure(family, &text, size);
                let left = match get(list, "text-anchor") {
                    Some("middle") => x - width / 2.0,
                    Some("end") => x - width,
                    _ => x,
                };
                let transform = get(list, "transform").and_then(rotation);
                page.content.push_str("q\n");
                if let Some(m) = transform {
                    let _ = writeln!(
                        page.content,
                        "{} {} {} {} {} {} cm",
                        m[0], m[1], m[2], m[3], m[4], m[5]
                    );
                }
                let mut at = left;
                for (piece, own) in &pieces {
                    let (r, g, b) = own.unwrap_or(colour);
                    page.paint((r, g, b), alpha, "rg");
                    let _ = writeln!(
                        page.content,
                        "BT /{} {size} Tf 1 0 0 -1 {at:.3} {:.3} Tm {} Tj ET",
                        family.font(),
                        y + size * 0.35,
                        pdf_string(piece)
                    );
                    at += measure(family, piece, size);
                }
                page.content.push_str("Q\n");
                i = j;
            }
            _ => {}
        }
        i += 1;
    }
    Ok(assemble(page, width, height))
}

fn stream(dict: &str, data: &[u8]) -> Vec<u8> {
    let mut out = format!("<< {dict} /Length {} >>\nstream\n", data.len()).into_bytes();
    out.extend_from_slice(data);
    out.extend_from_slice(b"\nendstream");
    out
}

fn assemble(page: Page, width: f32, height: f32) -> Vec<u8> {
    // Object numbers: 1 catalog, 2 pages, 3 page, 4 content, 5 resources, 6-8 fonts, then the
    // alpha states, then each image and its alpha mask.
    let mut objects: Vec<Vec<u8>> = Vec::new();
    let mut resources_gs = String::new();
    let mut gs_objects = Vec::new();
    let base = 9usize;
    for (i, (key, name)) in page.alphas.iter().enumerate() {
        let a = *key as f32 / 1000.0;
        resources_gs.push_str(&format!("/{name} {} 0 R ", base + i));
        gs_objects.push(format!("<< /Type /ExtGState /ca {a:.3} /CA {a:.3} >>").into_bytes());
    }
    let mut images_resources = String::new();
    let mut image_objects = Vec::new();
    let mut next = base + gs_objects.len();
    for (index, (w, h, colour, alpha)) in page.images.list.iter().enumerate() {
        let mask = next + 1;
        images_resources.push_str(&format!("/Im{index} {next} 0 R "));
        image_objects.push(stream(
            &format!("/Type /XObject /Subtype /Image /Width {w} /Height {h} /ColorSpace /DeviceRGB /BitsPerComponent 8 /SMask {mask} 0 R"),
            colour,
        ));
        image_objects.push(stream(
            &format!("/Type /XObject /Subtype /Image /Width {w} /Height {h} /ColorSpace /DeviceGray /BitsPerComponent 8"),
            alpha,
        ));
        next += 2;
    }
    let resources = format!(
        "<< /Font << /F1 6 0 R /F2 7 0 R /F3 8 0 R >> /ExtGState << {resources_gs}>> /XObject << {images_resources}>> >>"
    );
    objects.push(b"<< /Type /Catalog /Pages 2 0 R >>".to_vec());
    objects.push(b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec());
    objects.push(
        format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {width} {height}] /Contents 4 0 R /Resources 5 0 R >>").into_bytes(),
    );
    objects.push(stream("", page.content.as_bytes()));
    objects.push(resources.into_bytes());
    for family in [Family::Sans, Family::Serif, Family::Mono] {
        objects.push(
            format!(
                "<< /Type /Font /Subtype /Type1 /BaseFont /{} /Encoding /WinAnsiEncoding >>",
                family.base()
            )
            .into_bytes(),
        );
    }
    objects.extend(gs_objects);
    objects.extend(image_objects);

    let mut out = b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n".to_vec();
    let mut offsets = Vec::with_capacity(objects.len());
    for (i, body) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
        out.extend_from_slice(body);
        out.extend_from_slice(b"\nendobj\n");
    }
    let xref = out.len();
    out.extend_from_slice(
        format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes(),
    );
    for offset in offsets {
        out.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objects.len() + 1
        )
        .as_bytes(),
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helvetica_table_covers_printable_ascii() {
        assert_eq!(HELVETICA.len(), 95);
        assert_eq!(measure(Family::Sans, "a", 1000.0), 556.0);
        assert_eq!(measure(Family::Mono, "abc", 10.0), 18.0);
    }

    #[test]
    fn strings_are_escaped_for_pdf() {
        assert_eq!(pdf_string("a(b)\\c"), "(a\\(b\\)\\\\c)");
        assert_eq!(pdf_string("\u{4e2d}"), "(?)");
    }

    #[test]
    fn a_small_drawing_becomes_a_one_page_pdf() {
        let svg = "<svg xmlns='http://www.w3.org/2000/svg' width='200' height='100' viewBox='0 0 200 100'>\n<rect x='0' y='0' width='200' height='100' fill='#fbf8f1'/>\n<g opacity='0.500'>\n<path d='M10.00 10.00 L90.00 10.00 L90.00 60.00 Z' fill='#e9772c' fill-opacity='0.550' stroke='none' stroke-opacity='1.000' stroke-width='2.00' stroke-linecap='round' stroke-linejoin='round'/>\n<text x='50.00' y='30.00' font-family='sans-serif' font-size='12.0' fill='#282839' text-anchor='middle' dominant-baseline='middle'>Hi (there)</text>\n</g>\n</svg>\n";
        let pdf = from_svg(svg).unwrap();
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.starts_with("%PDF-1.4"));
        assert!(text.contains("/Type /Page /"));
        assert!(text.contains("/MediaBox [0 0 200 100]"));
        assert!(text.contains("(Hi \\(there\\))"));
        assert!(text.contains("startxref"));
        assert_eq!(
            text.matches(" 0 obj\n").count(),
            text.matches("endobj").count()
        );
    }

    #[test]
    fn path_commands_are_read_with_their_letters() {
        assert_eq!(
            path_ops("M1.00 2.00 L3.00 4.00 Z"),
            "1.000 2.000 m 3.000 4.000 l h "
        );
        assert_eq!(
            path_ops("M1.00 2.00 L3.00 4.00 "),
            "1.000 2.000 m 3.000 4.000 l "
        );
        assert_eq!(
            path_ops("M1.00 2.00 L3.00 4.00 Z M5.00 6.00 L7.00 8.00 Z"),
            "1.000 2.000 m 3.000 4.000 l h 5.000 6.000 m 7.000 8.000 l h "
        );
    }

    #[test]
    fn rotations_parse() {
        let m = rotation("rotate(90.00 10.00 10.00)").unwrap();
        assert!((m[0]).abs() < 1e-5 && (m[1] - 1.0).abs() < 1e-5);
        assert!(rotation("scale(2)").is_none());
    }
}
