//! The colours of an SVG picture, and a copy of the picture with some of them swapped.
//!
//! Only colour-bearing places are read or rewritten: the paint attributes (`fill`, `stroke`,
//! `stop-color`, `flood-color`, `lighting-color`, `color`), `style` declarations, and the
//! declarations of a `<style>` sheet (comments are ignored). Selectors, text, ids and references
//! are never touched, and a swap never adds a reference to another file. A shape with no fill
//! paints black, so swapping black also sets `fill` (and `color`, for `currentColor`) on the root.
use crate::scene::{ColorSwap, ImageData};
use std::collections::HashMap;

/// The most colours one picture reports.
pub const MAX_COLORS: usize = 32;

/// Attributes whose value is a colour (or a paint, which may be a colour).
const PAINT_ATTRS: [&str; 6] = [
    "fill",
    "stroke",
    "stop-color",
    "flood-color",
    "lighting-color",
    "color",
];

/// Elements that paint their area or glyphs with `fill`, so with no fill they paint black.
const PAINTED: [&str; 7] = [
    "path", "rect", "circle", "ellipse", "polygon", "polyline", "text",
];

/// CSS named colours: the basic sixteen and the common others.
const NAMED: &[(&str, &str)] = &[
    ("black", "000000"),
    ("silver", "c0c0c0"),
    ("gray", "808080"),
    ("grey", "808080"),
    ("white", "ffffff"),
    ("maroon", "800000"),
    ("red", "ff0000"),
    ("purple", "800080"),
    ("fuchsia", "ff00ff"),
    ("magenta", "ff00ff"),
    ("green", "008000"),
    ("lime", "00ff00"),
    ("olive", "808000"),
    ("yellow", "ffff00"),
    ("navy", "000080"),
    ("blue", "0000ff"),
    ("teal", "008080"),
    ("aqua", "00ffff"),
    ("cyan", "00ffff"),
    ("orange", "ffa500"),
    ("darkorange", "ff8c00"),
    ("orangered", "ff4500"),
    ("pink", "ffc0cb"),
    ("hotpink", "ff69b4"),
    ("deeppink", "ff1493"),
    ("brown", "a52a2a"),
    ("saddlebrown", "8b4513"),
    ("sienna", "a0522d"),
    ("chocolate", "d2691e"),
    ("tan", "d2b48c"),
    ("khaki", "f0e68c"),
    ("beige", "f5f5dc"),
    ("ivory", "fffff0"),
    ("gold", "ffd700"),
    ("violet", "ee82ee"),
    ("orchid", "da70d6"),
    ("plum", "dda0dd"),
    ("indigo", "4b0082"),
    ("midnightblue", "191970"),
    ("lavender", "e6e6fa"),
    ("coral", "ff7f50"),
    ("salmon", "fa8072"),
    ("tomato", "ff6347"),
    ("crimson", "dc143c"),
    ("darkred", "8b0000"),
    ("darkgreen", "006400"),
    ("forestgreen", "228b22"),
    ("seagreen", "2e8b57"),
    ("limegreen", "32cd32"),
    ("lightgreen", "90ee90"),
    ("darkblue", "00008b"),
    ("royalblue", "4169e1"),
    ("steelblue", "4682b4"),
    ("skyblue", "87ceeb"),
    ("lightblue", "add8e6"),
    ("turquoise", "40e0d0"),
    ("slategray", "708090"),
    ("slategrey", "708090"),
    ("dimgray", "696969"),
    ("dimgrey", "696969"),
    ("darkgray", "a9a9a9"),
    ("darkgrey", "a9a9a9"),
    ("lightgray", "d3d3d3"),
    ("lightgrey", "d3d3d3"),
    ("gainsboro", "dcdcdc"),
    ("whitesmoke", "f5f5f5"),
];

/// A colour as the SVG wrote it: a normalised `#rrggbb`, or `currentColor`.
#[derive(Debug, PartialEq)]
enum Paint {
    Hex(String),
    Current,
}

/// One colour in a value, as byte offsets into it.
struct Token {
    start: usize,
    end: usize,
    paint: Paint,
}

fn is_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'-' || b == b'_'
}

/// `#rgb` or `#rrggbb` as `#rrggbb`, lowercase. Other lengths (with alpha) are not swapped.
fn norm_hex(text: &str) -> Option<String> {
    let digits = text.strip_prefix('#')?;
    if !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let digits = digits.to_ascii_lowercase();
    match digits.len() {
        // Each short digit stands for a doubled one: #abc is #aabbcc.
        3 => Some(
            digits
                .chars()
                .map(|c| format!("{c}{c}"))
                .collect::<String>(),
        )
        .map(|d| format!("#{d}")),
        6 => Some(format!("#{digits}")),
        _ => None,
    }
}

fn named(word: &str) -> Option<String> {
    NAMED
        .iter()
        .find(|(name, _)| *name == word)
        .map(|(_, hex)| format!("#{hex}"))
}

/// The arguments of `rgb(...)` (numbers or percentages) as `#rrggbb`.
fn rgb_hex(args: &str) -> Option<String> {
    let parts: Vec<&str> = args
        .split(|c: char| c == ',' || c == '/' || c.is_whitespace())
        .filter(|p| !p.is_empty())
        .collect();
    let [r, g, b] = parts.as_slice() else {
        return None;
    };
    let channel = |v: &str| -> Option<u8> {
        let n = match v.strip_suffix('%') {
            Some(p) => p.parse::<f32>().ok()? * 2.55,
            None => v.parse::<f32>().ok()?,
        };
        n.is_finite().then(|| n.clamp(0.0, 255.0).round() as u8)
    };
    Some(format!(
        "#{:02x}{:02x}{:02x}",
        channel(r)?,
        channel(g)?,
        channel(b)?
    ))
}

/// Every colour in a value (an attribute or a declaration list). `url(...)` references are
/// skipped, and `#` followed by something that is not a colour is left alone.
fn scan(text: &str) -> Vec<Token> {
    let b = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'#' {
            let mut j = i + 1;
            while j < b.len() && b[j].is_ascii_hexdigit() {
                j += 1;
            }
            let digits = j - i - 1;
            if (digits == 3 || digits == 6)
                && !(j < b.len() && is_word(b[j]))
                && let Some(hex) = norm_hex(&text[i..j])
            {
                out.push(Token {
                    start: i,
                    end: j,
                    paint: Paint::Hex(hex),
                });
            }
            i = j;
            continue;
        }
        if b[i].is_ascii_alphabetic() && (i == 0 || !is_word(b[i - 1])) {
            let mut j = i;
            while j < b.len() && is_word(b[j]) {
                j += 1;
            }
            let word = text[i..j].to_ascii_lowercase();
            let call = b.get(j) == Some(&b'(');
            if word == "url" && call {
                // A reference, not a colour: skip to its closing bracket.
                i = text[j..].find(')').map_or(b.len(), |k| j + k + 1);
                continue;
            }
            if word == "rgb"
                && call
                && let Some(k) = text[j..].find(')')
            {
                let end = j + k + 1;
                if let Some(hex) = rgb_hex(&text[j + 1..j + k]) {
                    out.push(Token {
                        start: i,
                        end,
                        paint: Paint::Hex(hex),
                    });
                }
                i = end;
                continue;
            }
            if word == "currentcolor" {
                out.push(Token {
                    start: i,
                    end: j,
                    paint: Paint::Current,
                });
            } else if let Some(hex) = named(&word) {
                out.push(Token {
                    start: i,
                    end: j,
                    paint: Paint::Hex(hex),
                });
            }
            i = j;
            continue;
        }
        i += 1;
    }
    out
}

/// The same text with every CSS comment replaced by spaces, so offsets are unchanged.
fn blank_comments(css: &str) -> String {
    let mut out = css.as_bytes().to_vec();
    let mut i = 0;
    while let Some(found) = css[i..].find("/*") {
        let start = i + found;
        let end = css[start + 2..]
            .find("*/")
            .map_or(css.len(), |k| start + 2 + k + 2);
        for byte in &mut out[start..end] {
            if *byte != b'\n' {
                *byte = b' ';
            }
        }
        i = end;
    }
    String::from_utf8(out).unwrap_or_else(|_| css.to_owned())
}

/// The declaration lists of a style sheet, as byte ranges: the text between `{` and `}`. A
/// selector (text ended by `{`) is not a declaration list, so `#fff { }` is never read as a colour.
fn declaration_ranges(css: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut start = 0;
    for (i, c) in css.bytes().enumerate() {
        match c {
            b'{' => start = i + 1,
            b'}' => {
                out.push((start, i));
                start = i + 1;
            }
            _ => {}
        }
    }
    out
}

/// The value of one property in a declaration list, if it is declared.
fn declared<'a>(declarations: &'a str, property: &str) -> Option<&'a str> {
    declarations.split(';').find_map(|decl| {
        let (name, value) = decl.split_once(':')?;
        (name.trim().eq_ignore_ascii_case(property)).then(|| value.trim())
    })
}

/// The colour a `currentColor` on this element resolves to: the nearest `color`, else black.
fn current_color(node: roxmltree::Node) -> String {
    for n in node.ancestors().filter(roxmltree::Node::is_element) {
        let own = n
            .attribute("color")
            .or_else(|| n.attribute("style").and_then(|s| declared(s, "color")));
        if let Some(value) = own
            && let Some(Token {
                paint: Paint::Hex(hex),
                ..
            }) = scan(value).into_iter().next()
        {
            return hex;
        }
    }
    "#000000".into()
}

/// The fill an element paints with, as written on it or the nearest ancestor that sets one.
fn effective_fill<'a>(node: roxmltree::Node<'a, 'a>) -> Option<&'a str> {
    node.ancestors()
        .filter(roxmltree::Node::is_element)
        .find_map(|n| {
            n.attribute("fill")
                .or_else(|| n.attribute("style").and_then(|s| declared(s, "fill")))
        })
}

fn resolve(paint: &Paint, node: roxmltree::Node) -> String {
    match paint {
        Paint::Hex(hex) => hex.clone(),
        Paint::Current => current_color(node),
    }
}

/// The distinct colours an SVG uses, lowercase `#rrggbb`, most used first, at most
/// [`MAX_COLORS`]. A shape with no fill paints black, which is included when one relies on it.
/// Empty when the text does not parse.
pub fn colors(svg: &str) -> Vec<String> {
    let Ok(xml) = roxmltree::Document::parse(svg) else {
        return Vec::new();
    };
    // Count, and remember the order of first use for ties.
    let mut tally: HashMap<String, (usize, usize)> = HashMap::new();
    let mut add = |hex: String| {
        let next = tally.len();
        tally.entry(hex).or_insert((0, next)).0 += 1;
    };
    for node in xml.descendants().filter(roxmltree::Node::is_element) {
        for attr in node.attributes() {
            if PAINT_ATTRS.contains(&attr.name()) || attr.name() == "style" {
                for token in scan(attr.value()) {
                    add(resolve(&token.paint, node));
                }
            }
        }
        if node.tag_name().name() == "style" {
            let css: String = node.children().filter_map(|c| c.text()).collect();
            let css = blank_comments(&css);
            for (start, end) in declaration_ranges(&css) {
                for token in scan(&css[start..end]) {
                    add(resolve(&token.paint, node));
                }
            }
        }
        if PAINTED.contains(&node.tag_name().name()) && effective_fill(node).is_none() {
            add("#000000".into());
        }
    }
    let mut ranked: Vec<(String, (usize, usize))> = tally.into_iter().collect();
    // Most used first; ties keep the order in which the colours first appear.
    ranked.sort_by(|a, b| b.1.0.cmp(&a.1.0).then(a.1.1.cmp(&b.1.1)));
    ranked
        .into_iter()
        .take(MAX_COLORS)
        .map(|(hex, _)| hex)
        .collect()
}

/// A swap's target as it may be written into the SVG: `transparent`, or a `#` colour made of
/// hex digits only, so it can never break out of an attribute.
fn target(to: &str) -> Option<String> {
    if to == "transparent" {
        return Some(to.to_owned());
    }
    let digits = to.strip_prefix('#')?;
    (matches!(digits.len(), 3 | 4 | 6 | 8) && digits.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| to.to_ascii_lowercase())
}

/// The swaps that can be applied, keyed by the normalised colour they replace.
fn swap_map(swaps: &[ColorSwap]) -> HashMap<String, String> {
    swaps
        .iter()
        .filter_map(|swap| Some((norm_hex(&swap.from)?, target(&swap.to)?)))
        .collect()
}

/// A start tag: its name and each attribute's name and value, as byte ranges into the text.
struct Tag {
    name: (usize, usize),
    attrs: Vec<((usize, usize), (usize, usize))>,
    /// Where the tag ends, after its `>`.
    end: usize,
    self_closing: bool,
}

fn is_name(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b':' | b'.')
}

/// The start tags of an XML text, in order. Comments, processing instructions, declarations,
/// CDATA and end tags are skipped.
fn tags(text: &str) -> Vec<Tag> {
    let b = text.as_bytes();
    let len = b.len();
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(found) = text[i..].find('<') {
        let s = i + found;
        let rest = &text[s..];
        if rest.starts_with("<!--") {
            i = rest.find("-->").map_or(len, |k| s + k + 3);
            continue;
        }
        if rest.starts_with("<![CDATA[") {
            i = rest.find("]]>").map_or(len, |k| s + k + 3);
            continue;
        }
        if rest.starts_with("<?") || rest.starts_with("<!") || rest.starts_with("</") {
            i = rest.find('>').map_or(len, |k| s + k + 1);
            continue;
        }
        let mut j = s + 1;
        while j < len && is_name(b[j]) {
            j += 1;
        }
        let name = (s + 1, j);
        let mut attrs = Vec::new();
        let mut self_closing = false;
        while j < len {
            while j < len && b[j].is_ascii_whitespace() {
                j += 1;
            }
            if j >= len {
                break;
            }
            match b[j] {
                b'>' => {
                    j += 1;
                    break;
                }
                b'/' => {
                    self_closing = true;
                    j += 1;
                    continue;
                }
                _ => {}
            }
            let ns = j;
            while j < len && is_name(b[j]) {
                j += 1;
            }
            if j == ns {
                // Not something we understand: step over it.
                j += 1;
                self_closing = false;
                continue;
            }
            let ne = j;
            while j < len && b[j].is_ascii_whitespace() {
                j += 1;
            }
            if j < len && b[j] == b'=' {
                j += 1;
                while j < len && b[j].is_ascii_whitespace() {
                    j += 1;
                }
                if j < len && (b[j] == b'"' || b[j] == b'\'') {
                    let quote = b[j];
                    let vs = j + 1;
                    let ve = b[vs..]
                        .iter()
                        .position(|&c| c == quote)
                        .map_or(len, |k| vs + k);
                    attrs.push(((ns, ne), (vs, ve)));
                    j = (ve + 1).min(len);
                }
            }
            self_closing = false;
        }
        out.push(Tag {
            name,
            attrs,
            end: j,
            self_closing,
        });
        i = j.max(s + 1);
    }
    out
}

/// A copy of `svg` with every swapped colour replaced. Matching is after normalisation, so `#FFF`,
/// `#ffffff`, `white` and `rgb(255,255,255)` are the same colour. Swapping black also sets the
/// root's `fill` and `color` when it has none, since a shape with no fill paints black. A text
/// that does not parse, or no usable swap, comes back unchanged.
pub fn recolor(svg: &str, swaps: &[ColorSwap]) -> String {
    let map = swap_map(swaps);
    if map.is_empty() {
        return svg.to_owned();
    }
    let lower = svg.to_ascii_lowercase();
    let mut edits: Vec<(usize, usize, String)> = Vec::new();
    let swap_tokens = |text: &str, base: usize, edits: &mut Vec<(usize, usize, String)>| {
        for token in scan(text) {
            if let Paint::Hex(hex) = &token.paint
                && let Some(to) = map.get(hex)
            {
                edits.push((base + token.start, base + token.end, to.clone()));
            }
        }
    };
    let uses_current_colour = lower.contains("currentcolor");
    let mut seen_root = false;
    for tag in tags(svg) {
        let name = &svg[tag.name.0..tag.name.1];
        let root = !seen_root;
        seen_root = true;
        let (mut root_fill, mut root_color) = (false, false);
        for &((ns, ne), (vs, ve)) in &tag.attrs {
            let attr = &svg[ns..ne];
            if attr == "style" {
                swap_tokens(&svg[vs..ve], vs, &mut edits);
                root_fill |= root && declared(&svg[vs..ve], "fill").is_some();
                root_color |= root && declared(&svg[vs..ve], "color").is_some();
            } else if PAINT_ATTRS.contains(&attr) {
                swap_tokens(&svg[vs..ve], vs, &mut edits);
                root_fill |= root && attr == "fill";
                root_color |= root && attr == "color";
            }
        }
        if name == "style" && !tag.self_closing {
            let base = tag.end;
            let close = lower[base..]
                .find("</style")
                .map_or(svg.len(), |k| base + k);
            let css = blank_comments(&svg[base..close]);
            for (start, end) in declaration_ranges(&css) {
                swap_tokens(&css[start..end], base + start, &mut edits);
            }
        }
        if root && name == "svg" && map.contains_key("#000000") {
            let to = &map["#000000"];
            let mut inserted = String::new();
            // Shapes with no fill take the root's, so it carries the swapped black. `color` only
            // matters to `currentColor`, so it is set only when the file uses that.
            if !root_fill {
                inserted.push_str(&format!(" fill=\"{to}\""));
            }
            if !root_color && uses_current_colour {
                inserted.push_str(&format!(" color=\"{to}\""));
            }
            if !inserted.is_empty() {
                edits.push((tag.name.1, tag.name.1, inserted));
            }
        }
    }
    edits.sort_by_key(|(start, end, _)| (*start, *end));
    let mut out = String::with_capacity(svg.len());
    let mut cursor = 0;
    for (start, end, text) in edits {
        if start < cursor {
            // Overlapping rewrites cannot come from one pass; keep the first and skip the rest.
            continue;
        }
        out.push_str(&svg[cursor..start]);
        out.push_str(&text);
        cursor = end;
    }
    out.push_str(&svg[cursor..]);
    out
}

/// The bytes of a picture with its colour swaps applied: an SVG recoloured, anything else as it is.
pub fn picture_bytes(data: &ImageData, raw: Vec<u8>) -> Vec<u8> {
    if !data.asset.ends_with(".svg") {
        return raw;
    }
    recolour_bytes(&data.colors, raw)
}

/// [`recolor`] on raw SVG bytes. Bytes that are not UTF-8, or no swaps, come back as they are.
pub fn recolour_bytes(swaps: &[ColorSwap], raw: Vec<u8>) -> Vec<u8> {
    if swaps.is_empty() {
        return raw;
    }
    match std::str::from_utf8(&raw) {
        Ok(text) => recolor(text, swaps).into_bytes(),
        Err(_) => raw,
    }
}

/// A stable hash of a colour map, order-independent and ignoring the display names. Two copies of
/// one picture with equal maps render the same, so the decoded-picture cache keys on it.
pub fn colour_key(colors: &[ColorSwap]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut pairs: Vec<(String, String)> = colors
        .iter()
        .map(|c| (c.from.to_ascii_lowercase(), c.to.to_ascii_lowercase()))
        .collect();
    pairs.sort();
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    pairs.hash(&mut hasher);
    hasher.finish()
}

#[cfg(test)]
#[path = "svg_colors_tests.rs"]
mod tests;
