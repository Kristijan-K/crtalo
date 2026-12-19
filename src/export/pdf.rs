//! A PDF from the SVG the exporter writes: one page, vector paths filled and stroked, and text in
//! the standard Helvetica, Times and Courier fonts. The SVG is ours, so the reader only needs the
//! subset `export` writes. Streams are not compressed, so the file is larger than it could be.
use super::{font_metrics, pdf_font};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use std::collections::{BTreeMap, BTreeSet};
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
}

/// The four standard-14 faces per family, in resource order. Helvetica's obliques use the same
/// advances as their upright counterparts; every Courier face has a 600-unit advance.
const BASE_FONTS: [&str; 12] = [
    "Helvetica",
    "Helvetica-Bold",
    "Helvetica-Oblique",
    "Helvetica-BoldOblique",
    "Times-Roman",
    "Times-Bold",
    "Times-Italic",
    "Times-BoldItalic",
    "Courier",
    "Courier-Bold",
    "Courier-Oblique",
    "Courier-BoldOblique",
];

#[derive(Clone, Copy)]
struct Face {
    family: Family,
    bold: bool,
    italic: bool,
}

impl Face {
    #[cfg(test)]
    fn normal(family: Family) -> Self {
        Self {
            family,
            bold: false,
            italic: false,
        }
    }

    fn of(list: &Attrs) -> Self {
        let weight = get(list, "font-weight").unwrap_or("normal");
        Self {
            family: Family::of(get(list, "font-family")),
            bold: weight == "bold"
                || weight == "bolder"
                || weight.parse::<f32>().is_ok_and(|w| w > 500.0),
            italic: matches!(get(list, "font-style"), Some("italic" | "oblique")),
        }
    }

    fn index(self) -> usize {
        let family = match self.family {
            Family::Sans => 0,
            Family::Serif => 4,
            Family::Mono => 8,
        };
        family + usize::from(self.bold) + 2 * usize::from(self.italic)
    }

    fn widths(self) -> Option<&'static [u16; 224]> {
        match (self.family, self.bold, self.italic) {
            (Family::Sans, false, _) => Some(&font_metrics::HELVETICA),
            (Family::Sans, true, _) => Some(&font_metrics::HELVETICA_BOLD),
            (Family::Serif, false, false) => Some(&font_metrics::TIMES_ROMAN),
            (Family::Serif, true, false) => Some(&font_metrics::TIMES_BOLD),
            (Family::Serif, false, true) => Some(&font_metrics::TIMES_ITALIC),
            (Family::Serif, true, true) => Some(&font_metrics::TIMES_BOLDITALIC),
            (Family::Mono, _, _) => None,
        }
    }
}

/// Convert once for both the PDF string and its advance. Unsupported characters are '?'.
fn winansi(c: char) -> u8 {
    match c {
        ' '..='~' | '\u{a0}'..='\u{ff}' => c as u8,
        '€' => 0x80,
        '‚' => 0x82,
        'ƒ' => 0x83,
        '„' => 0x84,
        '…' => 0x85,
        '†' => 0x86,
        '‡' => 0x87,
        'ˆ' => 0x88,
        '‰' => 0x89,
        'Š' => 0x8a,
        '‹' => 0x8b,
        'Œ' => 0x8c,
        'Ž' => 0x8e,
        '‘' => 0x91,
        '’' => 0x92,
        '“' => 0x93,
        '”' => 0x94,
        '•' => 0x95,
        '–' => 0x96,
        '—' => 0x97,
        '˜' => 0x98,
        '™' => 0x99,
        'š' => 0x9a,
        '›' => 0x9b,
        'œ' => 0x9c,
        'ž' => 0x9e,
        'Ÿ' => 0x9f,
        _ => b'?',
    }
}

/// Measured width of the exact WinAnsi bytes written, in user units.
fn measure(face: Face, text: &str, size: f32) -> f32 {
    let widths = face.widths();
    let units: u32 = text
        .chars()
        .map(|c| {
            let byte = winansi(c);
            u32::from(widths.map_or(600, |table| table[usize::from(byte - 32)]))
        })
        .sum();
    units as f32 * size / 1000.0
}

/// A PDF string literal in WinAnsi; unsupported characters become `?`.
fn pdf_string(text: &str) -> String {
    let mut out = String::from("(");
    for c in text.chars() {
        match winansi(c) {
            b'(' | b')' | b'\\' => {
                out.push('\\');
                out.push(c);
            }
            byte @ b' '..=b'~' => out.push(char::from(byte)),
            byte => {
                let _ = write!(out, "\\{byte:03o}");
            }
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

/// A circular rounded rectangle. The cubic quarter-circle approximation uses the same clamped
/// radius as the renderer, and degenerates to a sharp rect when the radius is negligible.
fn rect_ops(x: f32, y: f32, w: f32, h: f32, radius: f32) -> String {
    let r = radius.min(w / 2.0).min(h / 2.0).max(0.0);
    if r < 0.01 {
        return format!("{x:.3} {y:.3} {w:.3} {h:.3} re\n");
    }
    const KAPPA: f32 = 0.552_284_7;
    let k = r * KAPPA;
    let (right, bottom) = (x + w, y + h);
    format!(
        "{:.3} {y:.3} m\n{:.3} {y:.3} l\n{:.3} {y:.3} {right:.3} {:.3} {right:.3} {:.3} c\n\
         {right:.3} {:.3} l\n{right:.3} {:.3} {:.3} {bottom:.3} {:.3} {bottom:.3} c\n\
         {:.3} {bottom:.3} l\n{:.3} {bottom:.3} {x:.3} {:.3} {x:.3} {:.3} c\n\
         {x:.3} {:.3} l\n{x:.3} {:.3} {:.3} {y:.3} {:.3} {y:.3} c\nh\n",
        x + r,
        right - r,
        right - r + k,
        y + r - k,
        y + r,
        bottom - r,
        bottom - r + k,
        right - r + k,
        right - r,
        x + r,
        x + r - k,
        bottom - r + k,
        bottom - r,
        y + r,
        y + r - k,
        x + r - k,
        x + r,
    )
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

/// A picture in a `data:` URL as the PDF's pixels: width, height, colour and alpha. An SVG is
/// rasterized for the page at its size there, as its raster in the editor is.
fn decode_image(href: &str, page: [f32; 2]) -> Option<(u32, u32, Vec<u8>, Vec<u8>)> {
    let (meta, data) = href.split_once("base64,")?;
    let bytes = STANDARD.decode(data).ok()?;
    let image = if meta.contains("svg") {
        super::rasterize_svg(&bytes, page, super::WHOLE)?
    } else {
        image::load_from_memory(&bytes).ok()?.to_rgba8()
    };
    let (w, h) = image.dimensions();
    let mut colour = Vec::with_capacity((w * h * 3) as usize);
    let mut alpha = Vec::with_capacity((w * h) as usize);
    for px in image.pixels() {
        colour.extend_from_slice(&px.0[..3]);
        alpha.push(px.0[3]);
    }
    Some((w, h, colour, alpha))
}

/// A picture as the PDF stores it: width, height, colour bytes (RGB) and alpha bytes.
type Picture = (u32, u32, Vec<u8>, Vec<u8>);

struct Images {
    list: Vec<Picture>,
}

/// Builds the page, keeping track of resources as it goes.
struct Page {
    content: String,
    alphas: BTreeMap<u32, String>,
    images: Images,
    forms: Vec<String>,
    view: [f32; 4],
    /// What each bundled face (regular, semibold) sets on this page, if anything.
    bundled: [Option<Usage>; 2],
}

/// The glyphs a page sets in one bundled face, and the character each one draws.
#[derive(Default)]
struct Usage {
    glyphs: BTreeSet<u16>,
    chars: BTreeMap<u16, char>,
}

/// A group with opacity must composite its contents first, then apply opacity once. This also
/// prevents a card's own shadow showing through its face when the element is translucent.
struct Group {
    alpha: f32,
    saved: Option<(String, f32)>,
}

impl Page {
    fn alpha(&mut self, a: f32) -> String {
        // Shadow layers are individually faint; millesimal quantization loses their soft edges.
        let key = (a.clamp(0.0, 1.0) * 100_000.0).round() as u32;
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

impl Page {
    /// `text` as glyph IDs in a bundled face, for a hex string. The glyphs are recorded so that
    /// the face's subset carries them and its ToUnicode map says what they draw.
    fn glyph_string(&mut self, index: usize, text: &str) -> String {
        let Some(font) = pdf_font::bundled(index) else {
            return "<>".into();
        };
        let usage = self.bundled[index.min(1)].get_or_insert_with(Usage::default);
        let mut out = String::from("<");
        for (glyph, c) in bundled_glyphs(font, text) {
            usage.glyphs.insert(glyph);
            usage.chars.entry(glyph).or_insert(c);
            let _ = write!(out, "{glyph:04X}");
        }
        out.push('>');
        out
    }
}

/// The bundled face (0 regular, 1 semibold) that sets a line: the one used when the standard fonts
/// cannot write one of the line's characters and the bundled face can. Other lines keep the
/// standard font, so their output does not change.
fn bundled_face(face: Face, text: &str) -> Option<usize> {
    let index = usize::from(face.bold);
    let font = pdf_font::bundled(index)?;
    text.chars()
        .any(|c| c != '?' && winansi(c) == b'?' && font.glyph(c).is_some())
        .then_some(index)
}

/// The glyph that draws each character of a line in a bundled face. A character the face lacks is
/// drawn as '?', as the standard fonts draw it.
fn bundled_glyphs(font: &pdf_font::Font<'_>, text: &str) -> Vec<(u16, char)> {
    let question = font.glyph('?').unwrap_or(0);
    text.chars()
        .map(|c| match font.glyph(c) {
            Some(glyph) => (glyph, c),
            None => (question, '?'),
        })
        .collect()
}

/// A six-letter tag for a subset, as PDF names subset fonts (it only has to differ between subsets).
fn subset_tag(glyphs: &BTreeSet<u16>) -> String {
    let hash = glyphs
        .iter()
        .fold(0xcbf2_9ce4_8422_2325u64, |hash, &glyph| {
            (hash ^ u64::from(glyph)).wrapping_mul(0x0000_0100_0000_01b3)
        });
    (0..6)
        .map(|i| char::from(b'A' + ((hash >> (5 * i)) % 26) as u8))
        .collect()
}

/// The width of a line in a bundled face, in user units.
fn bundled_width(index: usize, text: &str, size: f32) -> f32 {
    let Some(font) = pdf_font::bundled(index) else {
        return 0.0;
    };
    let units: f32 = bundled_glyphs(font, text)
        .iter()
        .map(|&(glyph, _)| font.advance(glyph))
        .sum();
    units * size / 1000.0
}

/// The page as a PDF. `svg` must be a drawing from `export::svg`.
pub fn from_svg(svg: &str) -> Result<Vec<u8>, String> {
    from_svgs(&[(svg.to_owned(), None)])
}

/// A PDF with one page per drawing, in order. Each drawing is an SVG from `export::svg`, and keeps
/// its own size, so each page has its own MediaBox. A title becomes the page's bookmark in the PDF's
/// outline; a page without one has none.
pub fn from_svgs(pages: &[(String, Option<String>)]) -> Result<Vec<u8>, String> {
    if pages.is_empty() {
        return Err("There is no drawing to write".into());
    }
    let mut built = Vec::with_capacity(pages.len());
    for (svg, title) in pages {
        let (page, width, height) = page_from_svg(svg)?;
        built.push(Built {
            page,
            width,
            height,
            title: title.clone(),
        });
    }
    Ok(assemble(built))
}

/// The page an SVG drawing makes, and its size.
fn page_from_svg(svg: &str) -> Result<(Page, f32, f32), String> {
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
    let [wx, wy, ww, wh] = view[..] else {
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
        forms: Vec::new(),
        view: [wx, wy, wx + ww, wy + wh],
        bundled: [None, None],
    };
    let mut stack: Vec<Group> = Vec::new();
    let mut i = 0;
    while i < nodes.len() {
        let alpha = stack.last().map_or(1.0, |group| group.alpha);
        match &nodes[i] {
            Node::Open("g", list) => {
                let opacity = number(list, "opacity").unwrap_or(1.0).clamp(0.0, 1.0);
                let saved =
                    (opacity < 1.0).then(|| (std::mem::take(&mut page.content), alpha * opacity));
                page.content.push_str("q\n");
                if let Some(m) = get(list, "transform").and_then(rotation) {
                    let _ = writeln!(
                        page.content,
                        "{} {} {} {} {} {} cm",
                        m[0], m[1], m[2], m[3], m[4], m[5]
                    );
                }
                stack.push(Group {
                    alpha: if saved.is_some() { 1.0 } else { alpha },
                    saved,
                });
            }
            Node::Close("g") => {
                page.content.push_str("Q\n");
                if let Some(Group {
                    saved: Some((previous, opacity)),
                    ..
                }) = stack.pop()
                {
                    let form = std::mem::replace(&mut page.content, previous);
                    let index = page.forms.len();
                    page.forms.push(form);
                    let state = page.alpha(opacity);
                    let _ = writeln!(page.content, "q /{state} gs /Fm{index} Do Q");
                }
            }
            Node::Open("rect", list) => {
                if let (Some(x), Some(y), Some(w), Some(h)) = (
                    number(list, "x"),
                    number(list, "y"),
                    number(list, "width"),
                    number(list, "height"),
                ) {
                    let body = rect_ops(x, y, w, h, number(list, "rx").unwrap_or(0.0));
                    page.content.push_str("q\n");
                    if let Some(m) = get(list, "transform").and_then(rotation) {
                        let _ = writeln!(
                            page.content,
                            "{} {} {} {} {} {} cm",
                            m[0], m[1], m[2], m[3], m[4], m[5]
                        );
                    }
                    if let Some(fill) = get(list, "fill").and_then(rgb) {
                        page.paint(
                            fill,
                            alpha * number(list, "fill-opacity").unwrap_or(1.0),
                            "rg",
                        );
                        page.content.push_str(&body);
                        page.content.push_str("f\n");
                    }
                    if let Some(stroke) = get(list, "stroke").and_then(rgb) {
                        page.paint(
                            stroke,
                            alpha * number(list, "stroke-opacity").unwrap_or(1.0),
                            "RG",
                        );
                        let width = number(list, "stroke-width").unwrap_or(1.0);
                        let _ = writeln!(page.content, "{width} w 1 J 1 j");
                        match get(list, "stroke-dasharray") {
                            Some(dash) => {
                                let _ = writeln!(page.content, "[{dash}] 0 d");
                            }
                            None => page.content.push_str("[] 0 d\n"),
                        }
                        page.content.push_str(&body);
                        page.content.push_str("S\n");
                    }
                    page.content.push_str("Q\n");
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
                if let (Some(x), Some(y), Some(w), Some(h)) = (
                    number(list, "x"),
                    number(list, "y"),
                    number(list, "width"),
                    number(list, "height"),
                ) && let Some((iw, ih, colour, alphas)) = decode_image(href, [w, h])
                {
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
                let face = Face::of(list);
                let colour = get(list, "fill").and_then(rgb).unwrap_or((0.0, 0.0, 0.0));
                let x = number(list, "x").unwrap_or(0.0);
                let y = number(list, "y").unwrap_or(0.0);
                let text: String = pieces.iter().map(|(t, _)| t.as_str()).collect();
                // A line the standard fonts cannot write is set in the bundled face, when that face
                // can write it. Other lines keep the standard font.
                let bundled = bundled_face(face, &text);
                let width = match bundled {
                    Some(index) => bundled_width(index, &text, size),
                    None => measure(face, &text, size),
                };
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
                    if let Some(index) = bundled {
                        let glyphs = page.glyph_string(index, piece);
                        // The bundled Inter faces are upright; a synthetic oblique text matrix
                        // slants italic lines when WinAnsi falls back to the bundled face.
                        let matrix = if face.italic {
                            "1 0 0.21256 -1"
                        } else {
                            "1 0 0 -1"
                        };
                        let _ = writeln!(
                            page.content,
                            "BT /FE{} {size} Tf {matrix} {at:.3} {:.3} Tm {glyphs} Tj ET",
                            index + 1,
                            y + size * 0.35
                        );
                        at += bundled_width(index, piece, size);
                        continue;
                    }
                    let _ = writeln!(
                        page.content,
                        "BT /F{} {size} Tf 1 0 0 -1 {at:.3} {:.3} Tm {} Tj ET",
                        face.index() + 1,
                        y + size * 0.35,
                        pdf_string(piece)
                    );
                    at += measure(face, piece, size);
                }
                page.content.push_str("Q\n");
                i = j;
            }
            _ => {}
        }
        i += 1;
    }
    Ok((page, width, height))
}

/// The zlib level for stream data: the default, which compresses a photo's pixels well at a speed
/// that keeps an export quick.
const DEFLATE_LEVEL: u8 = 6;

/// A stream object: its dictionary entries, then its data. The data is zlib-compressed with
/// `/FlateDecode` when that makes it smaller, and `/Length` is the length written. Other entries are
/// as given, so a font program's `/Length1` stays its uncompressed length, as PDF asks.
fn stream(dict: &str, data: &[u8]) -> Vec<u8> {
    let packed = miniz_oxide::deflate::compress_to_vec_zlib(data, DEFLATE_LEVEL);
    let (filter, body) = if packed.len() < data.len() {
        ("/Filter /FlateDecode ", packed.as_slice())
    } else {
        ("", data)
    };
    let mut out = format!("<< {dict} {filter}/Length {} >>\nstream\n", body.len()).into_bytes();
    out.extend_from_slice(body);
    out.extend_from_slice(b"\nendstream");
    out
}

/// One page on its way into the file: its content and resources, its size and its bookmark.
struct Built {
    page: Page,
    width: f32,
    height: f32,
    title: Option<String>,
}

/// Where a page's objects are, in the file's numbering.
struct Layout {
    page: usize,
    content: usize,
    resources: usize,
    /// The first alpha state. The states are consecutive.
    alphas: usize,
    /// The first transparency form. Each takes one object.
    forms: usize,
}

/// A PDF string for a bookmark title: ASCII as a literal, anything else as UTF-16BE behind a byte
/// order mark, in hex, so no character needs escaping.
fn text_string(text: &str) -> String {
    if text.is_ascii() {
        return pdf_string(text);
    }
    let mut out = String::from("<FEFF");
    for unit in text.encode_utf16() {
        let _ = write!(out, "{unit:04X}");
    }
    out.push('>');
    out
}

/// Object numbers: 1 is the catalog and 2 the pages tree. The first page is 3 (page), 4 (content)
/// and 5 (resources); the twelve base fonts follow at 6 to 17, shared by every page. So a one-page
/// file is numbered as it always was. Each later page takes three numbers, then its alpha states,
/// its pictures (two each, unless an earlier page already has the picture) and its forms. The
/// bundled faces come after the pages, one subset each carrying the glyphs of every page, and the
/// outline (when a page has a title) comes last.
fn assemble(pages: Vec<Built>) -> Vec<u8> {
    let mut next = 6 + BASE_FONTS.len();
    let mut layout = Vec::with_capacity(pages.len());
    // A picture that several pages draw is one image, not one copy per page: the first page that
    // draws it takes its two objects (the picture and its alpha mask), and later pages name them.
    // Pictures are compared whole, so only identical ones share. `pictures` pairs each distinct
    // picture with its first object, and `picture_of[p]` lists the objects page `p` names, in order.
    let mut pictures: Vec<(&Picture, usize)> = Vec::new();
    let mut picture_of: Vec<Vec<usize>> = Vec::with_capacity(pages.len());
    for (i, built) in pages.iter().enumerate() {
        let (page, content, resources) = if i == 0 {
            (3, 4, 5)
        } else {
            let at = next;
            next += 3;
            (at, at + 1, at + 2)
        };
        let alphas = next;
        next += built.page.alphas.len();
        let mut named = Vec::with_capacity(built.page.images.list.len());
        for image in &built.page.images.list {
            let at = match pictures.iter().find(|(known, _)| *known == image) {
                Some(&(_, at)) => at,
                None => {
                    pictures.push((image, next));
                    next += 2;
                    next - 2
                }
            };
            named.push(at);
        }
        picture_of.push(named);
        let forms = next;
        next += built.page.forms.len();
        layout.push(Layout {
            page,
            content,
            resources,
            alphas,
            forms,
        });
    }
    // The glyphs and characters of each bundled face, merged over the pages, so one subset covers
    // every page that sets the face.
    let mut union: [Option<Usage>; 2] = [None, None];
    for built in &pages {
        for (index, usage) in built.page.bundled.iter().enumerate() {
            let Some(usage) = usage else { continue };
            let merged = union[index].get_or_insert_with(Usage::default);
            merged.glyphs.extend(&usage.glyphs);
            for (&glyph, &c) in &usage.chars {
                merged.chars.entry(glyph).or_insert(c);
            }
        }
    }
    // Each bundled face in use is five objects: a Type 0 font, its CID font, the descriptor, the
    // font program (the subset) and the ToUnicode map.
    let mut faces: [Option<usize>; 2] = [None, None];
    for (index, face) in faces.iter_mut().enumerate() {
        if union[index].is_some() && pdf_font::bundled(index).is_some() {
            *face = Some(next);
            next += 5;
        }
    }
    let titled: Vec<usize> = (0..pages.len())
        .filter(|&i| pages[i].title.is_some())
        .collect();
    let outline = (!titled.is_empty()).then_some(next);
    if outline.is_some() {
        next += 1 + titled.len();
    }
    let mut objects: Vec<Vec<u8>> = vec![Vec::new(); next - 1];

    objects[0] = match outline {
        Some(root) => {
            format!("<< /Type /Catalog /Pages 2 0 R /Outlines {root} 0 R /PageMode /UseOutlines >>")
        }
        None => "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
    }
    .into_bytes();
    let kids: Vec<String> = layout.iter().map(|l| format!("{} 0 R", l.page)).collect();
    objects[1] = format!(
        "<< /Type /Pages /Kids [{}] /Count {} >>",
        kids.join(" "),
        pages.len()
    )
    .into_bytes();
    for (i, name) in BASE_FONTS.iter().enumerate() {
        objects[5 + i] = format!(
            "<< /Type /Font /Subtype /Type1 /BaseFont /{name} /Encoding /WinAnsiEncoding >>"
        )
        .into_bytes();
    }

    for ((built, at), named) in pages.iter().zip(&layout).zip(&picture_of) {
        let page = &built.page;
        let mut font_resources: String = BASE_FONTS
            .iter()
            .enumerate()
            .map(|(i, _)| format!("/F{} {} 0 R ", i + 1, i + 6))
            .collect();
        for (index, face) in faces.iter().enumerate() {
            if let (Some(first), Some(_)) = (face, &page.bundled[index]) {
                font_resources.push_str(&format!("/FE{} {first} 0 R ", index + 1));
            }
        }
        let mut resources_gs = String::new();
        for (i, (key, name)) in page.alphas.iter().enumerate() {
            resources_gs.push_str(&format!("/{name} {} 0 R ", at.alphas + i));
            let a = *key as f32 / 100_000.0;
            objects[at.alphas + i - 1] =
                format!("<< /Type /ExtGState /ca {a:.5} /CA {a:.5} >>").into_bytes();
        }
        let mut xobjects = String::new();
        for (index, picture) in named.iter().enumerate() {
            xobjects.push_str(&format!("/Im{index} {picture} 0 R "));
        }
        let [x0, y0, x1, y1] = page.view;
        for (index, form) in page.forms.iter().enumerate() {
            let number = at.forms + index;
            xobjects.push_str(&format!("/Fm{index} {number} 0 R "));
            objects[number - 1] = stream(
                &format!(
                    "/Type /XObject /Subtype /Form /BBox [{x0} {y0} {x1} {y1}] /Group << /S /Transparency /I true /K false >> /Resources {} 0 R",
                    at.resources
                ),
                form.as_bytes(),
            );
        }
        objects[at.page - 1] = format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {} {}] /Contents {} 0 R /Resources {} 0 R >>",
            built.width, built.height, at.content, at.resources
        )
        .into_bytes();
        objects[at.content - 1] = stream("", page.content.as_bytes());
        objects[at.resources - 1] = format!(
            "<< /Font << {font_resources}>> /ExtGState << {resources_gs}>> /XObject << {xobjects}>> >>"
        )
        .into_bytes();
    }

    for &(data, picture) in &pictures {
        let (w, h, colour, alpha) = data;
        objects[picture - 1] = stream(
            &format!(
                "/Type /XObject /Subtype /Image /Width {w} /Height {h} /ColorSpace /DeviceRGB /BitsPerComponent 8 /SMask {} 0 R",
                picture + 1
            ),
            colour,
        );
        objects[picture] = stream(
            &format!(
                "/Type /XObject /Subtype /Image /Width {w} /Height {h} /ColorSpace /DeviceGray /BitsPerComponent 8"
            ),
            alpha,
        );
    }

    for (index, face) in faces.iter().enumerate() {
        let (Some(first), Some(usage), Some(font)) =
            (face, union[index].as_ref(), pdf_font::bundled(index))
        else {
            continue;
        };
        let first = *first;
        // A subset that cannot be made embeds the whole face, under the same glyph IDs.
        let name = format!("{}+{}", subset_tag(&usage.glyphs), pdf_font::name(index));
        let program = font
            .subset(&usage.glyphs)
            .unwrap_or_else(|| font.file().to_vec());
        let (type0, cid, descriptor, file, unicode) =
            (first, first + 1, first + 2, first + 3, first + 4);
        let widths: String = usage
            .glyphs
            .iter()
            .map(|&glyph| format!("{glyph} [{:.1}] ", font.advance(glyph)))
            .collect();
        let [bx0, by0, bx1, by1] = font.bbox;
        objects[type0 - 1] = format!("<< /Type /Font /Subtype /Type0 /BaseFont /{name} /Encoding /Identity-H /DescendantFonts [{cid} 0 R] /ToUnicode {unicode} 0 R >>").into_bytes();
        objects[cid - 1] = format!("<< /Type /Font /Subtype /CIDFontType2 /BaseFont /{name} /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> /FontDescriptor {descriptor} 0 R /DW 1000 /W [{widths}] /CIDToGIDMap /Identity >>").into_bytes();
        objects[descriptor - 1] = format!("<< /Type /FontDescriptor /FontName /{name} /Flags 32 /FontBBox [{bx0:.0} {by0:.0} {bx1:.0} {by1:.0}] /ItalicAngle 0 /Ascent {:.0} /Descent {:.0} /CapHeight {:.0} /StemV 80 /FontFile2 {file} 0 R >>", font.ascent, font.descent, font.cap_height).into_bytes();
        objects[file - 1] = stream(&format!("/Length1 {}", program.len()), &program);
        objects[unicode - 1] = stream("", pdf_font::to_unicode(&usage.chars).as_bytes());
    }

    // The outline: a root, then one item per titled page, in page order, each jumping to its page.
    if let Some(root) = outline {
        objects[root - 1] = format!(
            "<< /Type /Outlines /First {} 0 R /Last {} 0 R /Count {} >>",
            root + 1,
            root + titled.len(),
            titled.len()
        )
        .into_bytes();
        for (k, &i) in titled.iter().enumerate() {
            let item = root + 1 + k;
            let title = pages[i].title.as_deref().unwrap_or_default();
            let mut body = format!(
                "<< /Title {} /Parent {root} 0 R /Dest [{} 0 R /Fit]",
                text_string(title),
                layout[i].page
            );
            if k > 0 {
                body.push_str(&format!(" /Prev {} 0 R", item - 1));
            }
            if k + 1 < titled.len() {
                body.push_str(&format!(" /Next {} 0 R", item + 1));
            }
            body.push_str(" >>");
            objects[item - 1] = body.into_bytes();
        }
    }
    debug_assert!(objects.iter().all(|body| !body.is_empty()));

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

/// The first place `needle` occurs in `haystack` at or after `from`.
#[cfg(test)]
fn find(haystack: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    haystack[from..]
        .windows(needle.len())
        .position(|w| w == needle)
        .map(|p| p + from)
}

/// The PDF as text, with each compressed stream's data decoded, so a test can read the content
/// streams. The raw bytes are what a reader gets; this is for tests only.
#[cfg(test)]
pub(crate) fn inflated(pdf: &[u8]) -> String {
    let mut out = Vec::with_capacity(pdf.len());
    let mut at = 0;
    while let Some(head) = find(pdf, b"\nstream\n", at) {
        let body = head + "\nstream\n".len();
        let object = pdf[..head]
            .windows(5)
            .rposition(|w| w == b" obj\n")
            .unwrap_or(0);
        let dict = String::from_utf8_lossy(&pdf[object..head]).into_owned();
        let length: usize = dict
            .split("/Length ")
            .nth(1)
            .and_then(|rest| rest.split_whitespace().next())
            .and_then(|n| n.parse().ok())
            .expect("a stream names its length");
        let data = &pdf[body..body + length];
        out.extend_from_slice(&pdf[at..body]);
        if dict.contains("/FlateDecode") {
            let decoded = miniz_oxide::inflate::decompress_to_vec_zlib(data)
                .expect("a FlateDecode stream inflates");
            out.extend_from_slice(&decoded);
        } else {
            out.extend_from_slice(data);
        }
        at = body + length;
    }
    out.extend_from_slice(&pdf[at..]);
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_svg_picture_reaches_the_pdf_in_its_swapped_colour() {
        use crate::scene::{ColorSwap, Document, Element, ImageData};
        let dir = std::env::temp_dir().join(format!(
            "crtalo-pdf-colour-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let svg = "<svg xmlns='http://www.w3.org/2000/svg' width='200' height='100' viewBox='0 0 200 100'>\
                   <rect width='200' height='100' fill='#ff0000'/></svg>";
        let name = crate::assets::name_for(svg.as_bytes(), "svg");
        std::fs::write(dir.join(&name), svg).unwrap();
        let mut e = Element::new("image", 0.0, 0.0);
        (e.x, e.y, e.w, e.h) = (0.0, 0.0, 200.0, 100.0);
        e.id = "pic".into();
        e.image = Some(ImageData {
            asset: name,
            natural: [200.0, 100.0],
            colors: vec![ColorSwap {
                from: "#ff0000".into(),
                to: "#0000ff".into(),
                name: None,
            }],
            ..ImageData::default()
        });
        let mut doc = Document::default();
        doc.elements.push(e);
        let folders = [dir.clone()];
        let viewport = crate::scene::Viewport::default();
        let output = crate::export::svg(
            &doc,
            &crate::export::Options {
                viewport: &viewport,
                size: [400.0, 300.0],
                dark: false,
                paper: Some("#ffffff"),
                only: None,
                assets: &folders,
                mine: None,
            },
        );
        // The PDF rasterizes the picture from the same data URL the SVG export embeds.
        let start = output.find("data:image/svg+xml;base64,").expect("embedded");
        let href: String = output[start..]
            .chars()
            .take_while(|c| *c != '\'' && *c != '"')
            .collect();
        let (w, h, colour, _) = decode_image(&href, [200.0, 100.0]).expect("decodes");
        let at = (((h / 2) * w + w / 2) * 3) as usize;
        let pixel = &colour[at..at + 3];
        assert!(
            pixel[2] > 200 && pixel[0] < 60,
            "blue in the PDF: {pixel:?}"
        );
        assert!(from_svg(&output).is_ok(), "the PDF builds");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn helvetica_table_covers_printable_ascii() {
        assert_eq!(font_metrics::HELVETICA.len(), 224);
        assert_eq!(measure(Face::normal(Family::Sans), "a", 1000.0), 556.0);
        assert_eq!(measure(Face::normal(Family::Mono), "abc", 10.0), 18.0);
    }

    #[test]
    fn standard_font_widths_match_winansi_and_the_rendered_fallback() {
        // Adobe core-font AFM widths, including Latin-1, WinAnsi punctuation, and the '?' used
        // for unsupported Unicode. Alignment must measure exactly what pdf_string will emit.
        assert_eq!(
            measure(Face::normal(Family::Serif), "Wi.é—中", 1000.0),
            3360.0
        );
        assert_eq!(measure(Face::normal(Family::Sans), "é—中", 1000.0), 2112.0);
        assert_eq!(measure(Face::normal(Family::Mono), "é—中", 1000.0), 1800.0);
        for (family, bold, italic, expected) in [
            (Family::Serif, false, false, 1222.0),
            (Family::Serif, true, false, 1278.0),
            (Family::Serif, false, true, 1111.0),
            (Family::Serif, true, true, 1167.0),
            (Family::Sans, false, false, 1166.0),
            (Family::Sans, true, true, 1222.0),
            (Family::Mono, true, true, 1200.0),
        ] {
            assert_eq!(
                measure(
                    Face {
                        family,
                        bold,
                        italic
                    },
                    "Wi",
                    1000.0
                ),
                expected
            );
        }
        assert_eq!(pdf_string("€Œé—中"), "(\\200\\214\\351\\227?)");
    }

    #[test]
    fn pdf_uses_bold_italic_times_metrics_for_alignment_and_spans() {
        let svg = "<svg width='200' height='100' viewBox='0 0 200 100'><text x='100' y='50' font-family='serif' font-size='10' font-weight='bold' font-style='italic' text-anchor='middle'>W<tspan fill='#ff0000'>i</tspan></text></svg>";
        let pdf = from_svg(svg).unwrap();
        let text = inflated(&pdf);
        // Times-BoldItalic: W=889, i=278, so left=94.165 and the second run starts at 103.055.
        assert!(text.contains("/BaseFont /Times-BoldItalic"), "{text}");
        assert!(text.contains("94.165 53.500 Tm (W)"), "{text}");
        assert!(text.contains("103.055 53.500 Tm (i)"), "{text}");
        // CSS weights above 500 select the heavier face when only regular and bold exist.
        assert!(Face::of(&attrs("font-family='serif' font-weight='550'")).bold);
        assert!(!Face::of(&attrs("font-family='serif' font-weight='500'")).bold);
    }

    #[test]
    fn pdf_rounded_rects_have_circular_cubics_with_clamped_radius() {
        let svg = "<svg width='100' height='100' viewBox='0 0 100 100'><rect x='10' y='20' width='40' height='20' rx='50' fill='#ff0000'/></svg>";
        let pdf = from_svg(svg).unwrap();
        let text = inflated(&pdf);
        assert!(text.contains("20.000 20.000 m"), "{text}");
        assert!(
            text.contains("45.523 20.000 50.000 24.477 50.000 30.000 c"),
            "{text}"
        );
        assert_eq!(text.matches(" c\n").count(), 4, "{text}");
        assert_eq!(
            rect_ops(10.0, 20.0, 40.0, 20.0, 0.0),
            "10.000 20.000 40.000 20.000 re\n"
        );
        assert_eq!(
            rect_ops(10.0, 20.0, 40.0, 20.0, 50.0),
            rect_ops(10.0, 20.0, 40.0, 20.0, 10.0)
        );
    }

    #[test]
    fn translucent_groups_composite_shadows_before_applying_element_opacity() {
        // The translucent element contains a shadow and an opaque face. Multiplying the opacity
        // of both independently makes the shadow show through the face (unlike SVG and PNG).
        let svg = "<svg width='100' height='100' viewBox='0 0 100 100'><g opacity='0.5'><rect x='10' y='10' width='50' height='50' rx='8' fill='#000000' fill-opacity='0.1'/><rect x='10' y='10' width='50' height='50' rx='8' fill='#ffffff'/></g></svg>";
        let pdf = from_svg(svg).unwrap();
        let pdf = inflated(&pdf);
        assert!(pdf.contains("/S /Transparency"), "{pdf}");
        assert!(pdf.contains("/I true"), "{pdf}");
        assert!(pdf.contains("/Fm0 Do"), "{pdf}");
        assert!(pdf.contains("/ca 0.50000"), "{pdf}");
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
        let text = inflated(&pdf);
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

    /// The text each bundled-face line of a PDF copies back to: its glyphs, through the ToUnicode map.
    fn copied(pdf: &str) -> Vec<String> {
        let mut map = std::collections::HashMap::new();
        let mut in_map = false;
        for line in pdf.lines() {
            if line.ends_with("beginbfchar") {
                in_map = true;
            } else if line == "endbfchar" {
                in_map = false;
            } else if in_map {
                let mut parts = line.split(' ');
                let glyph = parts.next().unwrap().trim_matches(['<', '>']);
                let text = parts.next().unwrap().trim_matches(['<', '>']);
                let units: Vec<u16> = text
                    .as_bytes()
                    .chunks(4)
                    .map(|c| u16::from_str_radix(std::str::from_utf8(c).unwrap(), 16).unwrap())
                    .collect();
                let c = char::decode_utf16(units).next().unwrap().unwrap();
                map.insert(u16::from_str_radix(glyph, 16).unwrap(), c);
            }
        }
        let mut lines = Vec::new();
        for line in pdf.lines() {
            if let Some(at) = line.find("Tm <") {
                let hex = &line[at + 4..];
                let hex = &hex[..hex.find('>').unwrap()];
                lines.push(
                    hex.as_bytes()
                        .chunks(4)
                        .map(|c| {
                            let glyph = u16::from_str_radix(std::str::from_utf8(c).unwrap(), 16);
                            map[&glyph.unwrap()]
                        })
                        .collect(),
                );
            }
        }
        lines
    }

    fn one_line(text: &str, attributes: &str) -> String {
        let svg = format!(
            "<svg width='400' height='60' viewBox='0 0 400 60'><text x='10' y='30' font-family='sans-serif' font-size='16' fill='#000000'{attributes}>{text}</text></svg>"
        );
        inflated(&from_svg(&svg).unwrap())
    }

    #[test]
    fn croatian_text_is_set_in_the_bundled_face_and_copies_back() {
        let text = "Kosutić Šibenik Đakovo žir č";
        let pdf = one_line(text, "");
        assert!(
            pdf.contains("/Subtype /Type0") && pdf.contains("/Encoding /Identity-H"),
            "{pdf}"
        );
        assert!(
            pdf.contains("/Subtype /CIDFontType2") && pdf.contains("/FontFile2"),
            "{pdf}"
        );
        assert!(
            pdf.contains("/CIDToGIDMap /Identity") && pdf.contains("/ToUnicode"),
            "{pdf}"
        );
        assert!(pdf.contains("+Inter-Regular"), "{pdf}");
        assert_eq!(
            copied(&pdf),
            vec![text.to_owned()],
            "the text does not copy back"
        );
    }

    #[test]
    fn bold_croatian_text_uses_the_semibold_face() {
        let pdf = one_line("Đakovo", " font-weight='bold'");
        assert!(pdf.contains("+Inter-SemiBold"), "{pdf}");
        assert!(pdf.contains("/FE2 "), "{pdf}");
        assert_eq!(copied(&pdf), vec!["Đakovo".to_owned()]);
    }

    #[test]
    fn a_line_no_bundled_face_can_write_keeps_the_standard_font() {
        let pdf = one_line("中文", "");
        assert!(!pdf.contains("/Type0"), "{pdf}");
        assert!(pdf.contains("(??)"), "{pdf}");
        // Croatian letters decide the face, and the characters it lacks are drawn as '?'.
        let pdf = one_line("čaj 中", "");
        assert_eq!(copied(&pdf), vec!["čaj ?".to_owned()]);
        // Plain text keeps the standard fonts exactly.
        let pdf = one_line("Plain text", "");
        assert!(
            !pdf.contains("/Type0") && pdf.contains("/F1 16 Tf"),
            "{pdf}"
        );
    }

    #[test]
    fn a_bundled_line_is_aligned_by_the_widths_it_is_written_with() {
        let width = bundled_width(0, "čž", 16.0);
        let svg = "<svg width='400' height='60' viewBox='0 0 400 60'><text x='100' y='30' font-family='sans-serif' font-size='16' text-anchor='middle'>čž</text></svg>";
        let pdf = inflated(&from_svg(svg).unwrap());
        let left = format!("{:.3} ", 100.0 - width / 2.0);
        assert!(pdf.contains(&left), "no line starts at {left}: {pdf}");
    }

    /// The in-use entries of a PDF's cross-reference table, as (object number, byte offset).
    fn xref_entries(pdf: &[u8]) -> Vec<(usize, usize)> {
        // Byte offsets: the file has binary bytes, so it is not read as text until the table.
        let at = pdf.windows(10).rposition(|w| w == b"startxref\n").unwrap() + 10;
        let xref: usize = std::str::from_utf8(&pdf[at..])
            .unwrap()
            .lines()
            .next()
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        let table = std::str::from_utf8(&pdf[xref..]).unwrap();
        assert!(
            table.starts_with("xref\n"),
            "startxref does not point at the table"
        );
        let mut lines = table.lines().skip(1);
        let count: usize = lines
            .next()
            .unwrap()
            .split_whitespace()
            .nth(1)
            .unwrap()
            .parse()
            .unwrap();
        lines
            .take(count)
            .enumerate()
            .filter_map(|(number, line)| {
                let mut fields = line.split_whitespace();
                let offset: usize = fields.next()?.parse().ok()?;
                (fields.nth(1) == Some("n")).then_some((number, offset))
            })
            .collect()
    }

    /// A drawing `w` by `h` with a box and a line of text, for page tests.
    fn page_svg(w: u32, h: u32, text: &str) -> String {
        format!(
            "<svg xmlns='http://www.w3.org/2000/svg' width='{w}' height='{h}' viewBox='0 0 {w} {h}'><rect x='5' y='5' width='20' height='10' fill='#e9772c'/><text x='10' y='{}' font-family='sans-serif' font-size='12' fill='#000000'>{text}</text></svg>",
            h / 2
        )
    }

    #[test]
    fn three_pages_have_their_own_sizes_outline_and_valid_offsets() {
        let pages = vec![
            (page_svg(200, 100, "One"), Some("Intro".to_owned())),
            (page_svg(120, 240, "Two"), Some("Detail (é)".to_owned())),
            (page_svg(300, 150, "Three"), Some("Last".to_owned())),
        ];
        let pdf = from_svgs(&pages).unwrap();
        let text = inflated(&pdf);
        assert!(
            text.contains("/Type /Pages /Kids [3 0 R 19 0 R 23 0 R] /Count 3"),
            "{text}"
        );
        assert_eq!(text.matches("/Type /Page ").count(), 3, "{text}");
        for size in ["[0 0 200 100]", "[0 0 120 240]", "[0 0 300 150]"] {
            assert!(
                text.contains(&format!("/MediaBox {size}")),
                "{size} missing: {text}"
            );
        }
        // The outline: a root and three items, each titled and pointing at its own page.
        assert!(
            text.contains("/Type /Outlines /First 28 0 R /Last 30 0 R /Count 3"),
            "{text}"
        );
        assert!(
            text.contains("/Outlines 27 0 R /PageMode /UseOutlines"),
            "{text}"
        );
        assert!(
            text.contains("/Title (Intro) /Parent 27 0 R /Dest [3 0 R /Fit] /Next 29 0 R"),
            "{text}"
        );
        assert!(
            text.contains("/Title <FEFF00440065")
                && text.contains("/Dest [19 0 R /Fit] /Prev 28 0 R /Next 30 0 R"),
            "{text}"
        );
        assert!(
            text.contains("/Title (Last) /Parent 27 0 R /Dest [23 0 R /Fit] /Prev 29 0 R"),
            "{text}"
        );
        // Every in-use offset points at its own object, and the table covers the whole file.
        let entries = xref_entries(&pdf);
        assert_eq!(entries.len(), 30, "{text}");
        for (number, offset) in entries {
            let head = format!("{number} 0 obj\n");
            assert!(
                pdf[offset..].starts_with(head.as_bytes()),
                "object {number} is not at {offset}"
            );
        }
    }

    #[test]
    fn a_one_page_drawing_has_no_outline_and_one_page() {
        let pdf = from_svg(&page_svg(200, 100, "Only")).unwrap();
        let text = inflated(&pdf);
        assert!(
            text.contains("/Pages 2 0 R >>") && !text.contains("/Outlines"),
            "{text}"
        );
        assert!(text.contains("/Kids [3 0 R] /Count 1"), "{text}");
    }

    #[test]
    fn a_bundled_face_is_embedded_once_and_its_glyphs_from_every_page_copy_back() {
        let pages = vec![
            (page_svg(200, 100, "Đakovo"), None),
            (page_svg(200, 100, "čir"), None),
        ];
        let pdf = from_svgs(&pages).unwrap();
        let text = inflated(&pdf);
        assert_eq!(
            text.matches("/FontFile2").count(),
            1,
            "the face is embedded once: {text}"
        );
        assert_eq!(text.matches("/Subtype /Type0").count(), 1, "{text}");
        // Both pages name the one bundled font in their own resources.
        // Resource references are `/FE1 n 0 R`; the content's `/FE1 16 Tf` is not one.
        let references = text
            .split("/FE1 ")
            .skip(1)
            .filter(|rest| {
                let mut words = rest.split_whitespace();
                words.next().is_some_and(|n| n.parse::<u32>().is_ok())
                    && words.next() == Some("0")
                    && words.next() == Some("R")
            })
            .count();
        assert_eq!(references, 2, "{text}");
        assert_eq!(copied(&text), vec!["Đakovo".to_owned(), "čir".to_owned()]);
        assert_eq!(
            xref_entries(&pdf).len(),
            text.matches(" 0 obj\n").count(),
            "every object is in the table"
        );
    }

    #[test]
    fn an_empty_list_of_pages_is_refused() {
        assert!(from_svgs(&[]).is_err());
    }

    /// A drawing with a noisy 160 by 120 picture at its top left. The noise does not compress, so a
    /// copy of the picture costs about its raw size, and a test can tell one copy from three.
    fn photo_svg() -> String {
        let (pw, ph) = (160u32, 120u32);
        let mut state = 1u32;
        let picture = image::RgbaImage::from_fn(pw, ph, |_, _| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            image::Rgba([
                (state >> 24) as u8,
                (state >> 16) as u8,
                (state >> 8) as u8,
                255,
            ])
        });
        let mut png = std::io::Cursor::new(Vec::new());
        picture.write_to(&mut png, image::ImageFormat::Png).unwrap();
        format!(
            "<svg xmlns='http://www.w3.org/2000/svg' xmlns:xlink='http://www.w3.org/1999/xlink' width='200' height='150' viewBox='0 0 200 150'><image x='10' y='10' width='{pw}' height='{ph}' xlink:href='data:image/png;base64,{}'/></svg>",
            STANDARD.encode(png.into_inner())
        )
    }

    #[test]
    fn a_picture_on_two_pages_is_one_image_that_both_pages_name() {
        let pages = vec![
            (photo_svg(), Some("One".to_owned())),
            (page_svg(200, 150, "Two"), Some("Two".to_owned())),
            (photo_svg(), Some("Three".to_owned())),
        ];
        let pdf = from_svgs(&pages).unwrap();
        let text = inflated(&pdf);
        // One picture and its alpha mask, not one pair for each page that draws it.
        assert_eq!(text.matches("/Subtype /Image").count(), 2, "{text}");
        // The two pages that draw it name the same object for it: `/Im0 n 0 R` in their resources.
        // The content's `/Im0 Do` is not a reference, so only a number after the name counts.
        let named: Vec<&str> = text
            .match_indices("/Im0 ")
            .filter_map(|(at, _)| text[at + 5..].split_whitespace().next())
            .filter(|word| word.parse::<u32>().is_ok())
            .collect();
        assert_eq!(named.len(), 2, "{text}");
        assert_eq!(named[0], named[1], "{text}");
        assert_eq!(
            xref_entries(&pdf).len(),
            text.matches(" 0 obj\n").count(),
            "every object is in the table"
        );
    }

    #[test]
    fn a_photo_on_three_pages_costs_about_one_copy_not_three() {
        let one = from_svg(&photo_svg()).unwrap().len();
        let three = from_svgs(&[
            (photo_svg(), None),
            (photo_svg(), None),
            (photo_svg(), None),
        ])
        .unwrap()
        .len();
        // Each page used to embed its own copy, so three pages cost about three times one. Shared,
        // they cost about one: at least twice as small as three copies.
        assert!(
            three * 2 <= one * 3,
            "{three} bytes for three pages, {one} for one"
        );
    }

    /// The dictionary text, data, and the `/Length` a stream object was written with.
    fn parts(object: &[u8]) -> (String, Vec<u8>, usize) {
        let start = find(object, b"stream\n", 0).unwrap() + "stream\n".len();
        let dict = String::from_utf8_lossy(&object[..start]).into_owned();
        let end = find(object, b"\nendstream", start).unwrap();
        let length = dict
            .split("/Length ")
            .nth(1)
            .unwrap()
            .split_whitespace()
            .next()
            .unwrap()
            .parse()
            .unwrap();
        (dict, object[start..end].to_vec(), length)
    }

    #[test]
    fn a_compressed_stream_inflates_to_what_was_written_with_its_own_length() {
        let content = "BT /F1 12 Tf 1 0 0 1 10 10 Tm (Hello) Tj ET\n".repeat(200);
        let object = stream("", content.as_bytes());
        let (dict, data, length) = parts(&object);
        assert!(dict.contains("/Filter /FlateDecode"), "{dict}");
        assert_eq!(length, data.len(), "/Length is the compressed length");
        assert!(data.len() < content.len() / 4, "{} bytes", data.len());
        let inflated = miniz_oxide::inflate::decompress_to_vec_zlib(&data).unwrap();
        assert_eq!(inflated, content.as_bytes());
    }

    #[test]
    fn a_tiny_stream_stays_raw_and_a_font_keeps_its_uncompressed_length() {
        let tiny = stream("", b"q Q\n");
        let (dict, data, length) = parts(&tiny);
        assert!(!dict.contains("/Filter"), "{dict}");
        assert_eq!((data.as_slice(), length), (b"q Q\n".as_slice(), 4));

        // A font program's Length1 is the size it has once decoded, whatever its stored size is.
        let program = vec![7u8; 4000];
        let font = stream(&format!("/Length1 {}", program.len()), &program);
        let (dict, data, length) = parts(&font);
        assert!(
            dict.contains("/Length1 4000") && dict.contains("/FlateDecode"),
            "{dict}"
        );
        assert_eq!(length, data.len());
        assert_eq!(
            miniz_oxide::inflate::decompress_to_vec_zlib(&data).unwrap(),
            program
        );
    }

    #[test]
    fn a_large_raster_is_at_least_three_times_smaller_than_its_raw_pixels() {
        // A 864 by 1152 picture with smooth gradients, as a photo's sky or a scanned page is.
        let (w, h) = (864u32, 1152u32);
        let picture = image::RgbaImage::from_fn(w, h, |x, y| {
            image::Rgba([
                (x * 255 / w) as u8,
                (y * 255 / h) as u8,
                ((x + y) * 255 / (w + h)) as u8,
                255,
            ])
        });
        let mut png = std::io::Cursor::new(Vec::new());
        picture.write_to(&mut png, image::ImageFormat::Png).unwrap();
        let svg = format!(
            "<svg xmlns='http://www.w3.org/2000/svg' xmlns:xlink='http://www.w3.org/1999/xlink' width='{w}' height='{h}' viewBox='0 0 {w} {h}'><image x='0' y='0' width='{w}' height='{h}' xlink:href='data:image/png;base64,{}'/></svg>",
            STANDARD.encode(png.into_inner())
        );
        let pdf = from_svg(&svg).unwrap();
        // Before compression each pixel was three bytes of colour and one of alpha, uncompressed.
        let raw = (w * h * 4) as usize;
        assert!(
            pdf.len() * 3 < raw,
            "{} bytes for {raw} bytes of raw pixels",
            pdf.len()
        );
        assert!(String::from_utf8_lossy(&pdf).contains("/FlateDecode"));
        // The colour stream still decodes to every pixel, in order: three bytes each.
        let at = find(&pdf, b"/DeviceRGB", 0).unwrap();
        let object = pdf[..at].windows(5).rposition(|w| w == b" obj\n").unwrap();
        let (_, data, _) = parts(&pdf[object..]);
        let rgb = miniz_oxide::inflate::decompress_to_vec_zlib(&data).unwrap();
        assert_eq!(rgb.len(), (w * h * 3) as usize);
        assert_eq!(&rgb[..3], &[0, 0, 0], "the first pixel is black");
        assert!(inflated(&pdf).contains("/Im0 Do"));
    }

    #[test]
    fn rotations_parse() {
        let m = rotation("rotate(90.00 10.00 10.00)").unwrap();
        assert!((m[0]).abs() < 1e-5 && (m[1] - 1.0).abs() < 1e-5);
        assert!(rotation("scale(2)").is_none());
    }
}
