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

/// The CSS named colours (CSS Color Module 4: 148 names, `rebeccapurple` included), lowercase.
/// `transparent` is a keyword of its own, not a named colour, and is handled where it is written.
const NAMED: &[(&str, &str)] = &[
    ("aliceblue", "f0f8ff"),
    ("antiquewhite", "faebd7"),
    ("aqua", "00ffff"),
    ("aquamarine", "7fffd4"),
    ("azure", "f0ffff"),
    ("beige", "f5f5dc"),
    ("bisque", "ffe4c4"),
    ("black", "000000"),
    ("blanchedalmond", "ffebcd"),
    ("blue", "0000ff"),
    ("blueviolet", "8a2be2"),
    ("brown", "a52a2a"),
    ("burlywood", "deb887"),
    ("cadetblue", "5f9ea0"),
    ("chartreuse", "7fff00"),
    ("chocolate", "d2691e"),
    ("coral", "ff7f50"),
    ("cornflowerblue", "6495ed"),
    ("cornsilk", "fff8dc"),
    ("crimson", "dc143c"),
    ("cyan", "00ffff"),
    ("darkblue", "00008b"),
    ("darkcyan", "008b8b"),
    ("darkgoldenrod", "b8860b"),
    ("darkgray", "a9a9a9"),
    ("darkgreen", "006400"),
    ("darkgrey", "a9a9a9"),
    ("darkkhaki", "bdb76b"),
    ("darkmagenta", "8b008b"),
    ("darkolivegreen", "556b2f"),
    ("darkorange", "ff8c00"),
    ("darkorchid", "9932cc"),
    ("darkred", "8b0000"),
    ("darksalmon", "e9967a"),
    ("darkseagreen", "8fbc8f"),
    ("darkslateblue", "483d8b"),
    ("darkslategray", "2f4f4f"),
    ("darkslategrey", "2f4f4f"),
    ("darkturquoise", "00ced1"),
    ("darkviolet", "9400d3"),
    ("deeppink", "ff1493"),
    ("deepskyblue", "00bfff"),
    ("dimgray", "696969"),
    ("dimgrey", "696969"),
    ("dodgerblue", "1e90ff"),
    ("firebrick", "b22222"),
    ("floralwhite", "fffaf0"),
    ("forestgreen", "228b22"),
    ("fuchsia", "ff00ff"),
    ("gainsboro", "dcdcdc"),
    ("ghostwhite", "f8f8ff"),
    ("goldenrod", "daa520"),
    ("gold", "ffd700"),
    ("gray", "808080"),
    ("green", "008000"),
    ("greenyellow", "adff2f"),
    ("grey", "808080"),
    ("honeydew", "f0fff0"),
    ("hotpink", "ff69b4"),
    ("indianred", "cd5c5c"),
    ("indigo", "4b0082"),
    ("ivory", "fffff0"),
    ("khaki", "f0e68c"),
    ("lavenderblush", "fff0f5"),
    ("lavender", "e6e6fa"),
    ("lawngreen", "7cfc00"),
    ("lemonchiffon", "fffacd"),
    ("lightblue", "add8e6"),
    ("lightcoral", "f08080"),
    ("lightcyan", "e0ffff"),
    ("lightgoldenrodyellow", "fafad2"),
    ("lightgray", "d3d3d3"),
    ("lightgreen", "90ee90"),
    ("lightgrey", "d3d3d3"),
    ("lightpink", "ffb6c1"),
    ("lightsalmon", "ffa07a"),
    ("lightseagreen", "20b2aa"),
    ("lightskyblue", "87cefa"),
    ("lightslategray", "778899"),
    ("lightslategrey", "778899"),
    ("lightsteelblue", "b0c4de"),
    ("lightyellow", "ffffe0"),
    ("lime", "00ff00"),
    ("limegreen", "32cd32"),
    ("linen", "faf0e6"),
    ("magenta", "ff00ff"),
    ("maroon", "800000"),
    ("mediumaquamarine", "66cdaa"),
    ("mediumblue", "0000cd"),
    ("mediumorchid", "ba55d3"),
    ("mediumpurple", "9370db"),
    ("mediumseagreen", "3cb371"),
    ("mediumslateblue", "7b68ee"),
    ("mediumspringgreen", "00fa9a"),
    ("mediumturquoise", "48d1cc"),
    ("mediumvioletred", "c71585"),
    ("midnightblue", "191970"),
    ("mintcream", "f5fffa"),
    ("mistyrose", "ffe4e1"),
    ("moccasin", "ffe4b5"),
    ("navajowhite", "ffdead"),
    ("navy", "000080"),
    ("oldlace", "fdf5e6"),
    ("olive", "808000"),
    ("olivedrab", "6b8e23"),
    ("orange", "ffa500"),
    ("orangered", "ff4500"),
    ("orchid", "da70d6"),
    ("palegoldenrod", "eee8aa"),
    ("palegreen", "98fb98"),
    ("paleturquoise", "afeeee"),
    ("palevioletred", "db7093"),
    ("papayawhip", "ffefd5"),
    ("peachpuff", "ffdab9"),
    ("peru", "cd853f"),
    ("pink", "ffc0cb"),
    ("plum", "dda0dd"),
    ("powderblue", "b0e0e6"),
    ("purple", "800080"),
    ("rebeccapurple", "663399"),
    ("red", "ff0000"),
    ("rosybrown", "bc8f8f"),
    ("royalblue", "4169e1"),
    ("saddlebrown", "8b4513"),
    ("salmon", "fa8072"),
    ("sandybrown", "f4a460"),
    ("seagreen", "2e8b57"),
    ("seashell", "fff5ee"),
    ("sienna", "a0522d"),
    ("silver", "c0c0c0"),
    ("skyblue", "87ceeb"),
    ("slateblue", "6a5acd"),
    ("slategray", "708090"),
    ("slategrey", "708090"),
    ("snow", "fffafa"),
    ("springgreen", "00ff7f"),
    ("steelblue", "4682b4"),
    ("tan", "d2b48c"),
    ("teal", "008080"),
    ("thistle", "d8bfd8"),
    ("tomato", "ff6347"),
    ("turquoise", "40e0d0"),
    ("violet", "ee82ee"),
    ("wheat", "f5deb3"),
    ("white", "ffffff"),
    ("whitesmoke", "f5f5f5"),
    ("yellow", "ffff00"),
    ("yellowgreen", "9acd32"),
];

/// A colour as the SVG wrote it: a normalised opaque `#rrggbb`, or `currentColor`.
#[derive(Debug, PartialEq)]
enum Paint {
    Hex(String),
    Current,
}

/// The alpha a colour was written with. A `#rgba` or `#rrggbbaa` keeps its byte, and `rgb()`,
/// `rgba()`, `hsl()` and `hsla()` keep their number, so a swap writes the alpha back in the same
/// form. See [`written`].
#[derive(Clone, Copy, Debug, PartialEq)]
enum Alpha {
    Byte(u8),
    Number(f32),
}

/// One colour in a value, as byte offsets into it. `alpha` is `None` for an opaque colour.
struct Token {
    start: usize,
    end: usize,
    paint: Paint,
    alpha: Option<Alpha>,
}

fn is_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'-' || b == b'_'
}

/// The `#rrggbb` text of channels.
fn hex_string(rgb: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2])
}

/// `#rgb`, `#rgba`, `#rrggbb` or `#rrggbbaa`: its channels, and its alpha byte if it has one.
/// Each short digit stands for a doubled one: `#abc` is `#aabbcc`.
fn hex_colour(text: &str) -> Option<([u8; 3], Option<u8>)> {
    let digits = text.strip_prefix('#')?;
    if !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let digits = digits.to_ascii_lowercase();
    let pair = |i: usize| u8::from_str_radix(&digits[i..i + 2], 16).ok();
    let short = |i: usize| u8::from_str_radix(&digits[i..i + 1].repeat(2), 16).ok();
    match digits.len() {
        3 => Some(([short(0)?, short(1)?, short(2)?], None)),
        4 => Some(([short(0)?, short(1)?, short(2)?], Some(short(3)?))),
        6 => Some(([pair(0)?, pair(2)?, pair(4)?], None)),
        8 => Some(([pair(0)?, pair(2)?, pair(4)?], Some(pair(6)?))),
        _ => None,
    }
}

/// `#rgb` or `#rrggbb` as `#rrggbb`, lowercase. Colours with alpha are not swap sources: a swap
/// matches the opaque colour the file lists.
fn norm_hex(text: &str) -> Option<String> {
    match hex_colour(text)? {
        (rgb, None) => Some(hex_string(rgb)),
        _ => None,
    }
}

fn named(word: &str) -> Option<String> {
    NAMED
        .iter()
        .find(|(name, _)| *name == word)
        .map(|(_, hex)| format!("#{hex}"))
}

/// One channel of `rgb()`: a number, or a percentage of 255.
fn channel(v: &str) -> Option<u8> {
    let n = match v.strip_suffix('%') {
        Some(p) => p.parse::<f32>().ok()? * 2.55,
        None => v.parse::<f32>().ok()?,
    };
    n.is_finite().then(|| n.clamp(0.0, 255.0).round() as u8)
}

/// A value from 0 to 1 written as a number or a percentage: an alpha, saturation or lightness.
fn unit(v: &str) -> Option<f32> {
    let n = match v.strip_suffix('%') {
        Some(p) => p.parse::<f32>().ok()? / 100.0,
        None => v.parse::<f32>().ok()?,
    };
    n.is_finite().then(|| n.clamp(0.0, 1.0))
}

/// The parts of a functional colour's arguments, split at commas, slashes and spaces.
fn parts(args: &str) -> Vec<&str> {
    args.split(|c: char| c == ',' || c == '/' || c.is_whitespace())
        .filter(|p| !p.is_empty())
        .collect()
}

/// The arguments of `rgb()` or `rgba()`: three channels and an optional alpha.
fn rgb_colour(args: &str) -> Option<([u8; 3], Option<f32>)> {
    let (rgb, alpha) = match parts(args).as_slice() {
        [r, g, b] => ([*r, *g, *b], None),
        [r, g, b, a] => ([*r, *g, *b], Some(unit(a)?)),
        _ => return None,
    };
    Some((
        [channel(rgb[0])?, channel(rgb[1])?, channel(rgb[2])?],
        alpha,
    ))
}

/// The arguments of `hsl()` or `hsla()`: a hue in degrees, saturation and lightness, and an
/// optional alpha. Converted to the channels it stands for.
fn hsl_colour(args: &str) -> Option<([u8; 3], Option<f32>)> {
    let (h, s, l, alpha) = match parts(args).as_slice() {
        [h, s, l] => (*h, *s, *l, None),
        [h, s, l, a] => (*h, *s, *l, Some(unit(a)?)),
        _ => return None,
    };
    let hue = h.strip_suffix("deg").unwrap_or(h).parse::<f32>().ok()?;
    if !hue.is_finite() {
        return None;
    }
    let (s, l) = (unit(s)?, unit(l)?);
    // The standard HSL to RGB conversion, with the hue in [0, 360).
    let h = hue.rem_euclid(360.0);
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = l - c / 2.0;
    let (r, g, b) = match (h / 60.0) as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let byte = |v: f32| ((v + m) * 255.0).round().clamp(0.0, 255.0) as u8;
    Some(([byte(r), byte(g), byte(b)], alpha))
}

/// Every colour in a value (an attribute or a declaration list). `url(...)` references are
/// skipped, and `#` followed by something that is not a colour is left alone. A name is a whole
/// word: `redbox`, `#red` and `tan(` are not colours.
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
            if matches!(digits, 3 | 4 | 6 | 8)
                && !(j < b.len() && is_word(b[j]))
                && let Some((rgb, alpha)) = hex_colour(&text[i..j])
            {
                out.push(Token {
                    start: i,
                    end: j,
                    paint: Paint::Hex(hex_string(rgb)),
                    alpha: alpha.map(Alpha::Byte),
                });
            }
            i = j;
            continue;
        }
        if b[i].is_ascii_alphabetic() && (i == 0 || !(is_word(b[i - 1]) || b[i - 1] == b'#')) {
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
            if call
                && matches!(word.as_str(), "rgb" | "rgba" | "hsl" | "hsla")
                && let Some(k) = text[j..].find(')')
            {
                let end = j + k + 1;
                let args = &text[j + 1..j + k];
                let parsed = if word.starts_with("rgb") {
                    rgb_colour(args)
                } else {
                    hsl_colour(args)
                };
                if let Some((rgb, alpha)) = parsed {
                    out.push(Token {
                        start: i,
                        end,
                        paint: Paint::Hex(hex_string(rgb)),
                        alpha: alpha.map(Alpha::Number),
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
                    alpha: None,
                });
            } else if !call && let Some(hex) = named(&word) {
                out.push(Token {
                    start: i,
                    end: j,
                    paint: Paint::Hex(hex),
                    alpha: None,
                });
            }
            i = j;
            continue;
        }
        i += 1;
    }
    out
}

/// The text a swap writes for a colour that was written with `source` alpha. `to` is a checked
/// `#` colour (see [`target`]). A file's alpha wins over the swap's: an `#rgba` or `#rrggbbaa`
/// source writes 8-digit hex with its own byte, and an `rgb()`/`rgba()`/`hsl()`/`hsla()` source
/// writes `rgba()` with its own number. An opaque source takes the alpha of `to` if `to` has one,
/// so `#ff0000` swapped to `#00ff0080` is drawn at half opacity. `transparent` is written as it is.
fn written(to: &str, source: Option<Alpha>) -> String {
    if to == "transparent" {
        return to.to_owned();
    }
    let Some((rgb, to_alpha)) = hex_colour(to) else {
        return to.to_owned();
    };
    let [r, g, b] = rgb;
    match (source, to_alpha) {
        (Some(Alpha::Number(a)), _) => format!("rgba({r}, {g}, {b}, {})", number(a)),
        (Some(Alpha::Byte(byte)), _) | (None, Some(byte)) => {
            format!("{}{byte:02x}", hex_string(rgb))
        }
        (None, None) => hex_string(rgb),
    }
}

/// An alpha as CSS writes it: up to four decimals, without trailing zeros.
fn number(a: f32) -> String {
    let text = format!("{:.4}", a.clamp(0.0, 1.0));
    match text.trim_end_matches('0').trim_end_matches('.') {
        "" => "0".into(),
        trimmed => trimmed.into(),
    }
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
/// A colour's alpha is left out, so a swatch stands for its hue (the file keeps the alpha). Empty
/// when the text does not parse.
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
///
/// Alpha belongs to the file: a colour written with alpha (`#rgba`, `#rrggbbaa`, `rgb()` or
/// `rgba()` with a fourth value, `hsl()` or `hsla()` with alpha) keeps it when swapped, in the
/// same form (see [`written`]). `fill-opacity` and `stroke-opacity` are never touched.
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
                edits.push((
                    base + token.start,
                    base + token.end,
                    written(to, token.alpha),
                ));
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
            let to = written(&map["#000000"], None);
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
