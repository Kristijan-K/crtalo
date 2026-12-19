//! Safe SVG subset. No scripts, external references, network access or file access.
use super::{build::Canvas, colour, text};
use crate::scene::{Align, Dash, Hand};
use base64::Engine as _;
use kurbo::{Affine, BezPath, PathEl, Point, Shape};
use roxmltree::Node;
use std::collections::HashMap;

const MAX_RASTER_DATA_URI_BYTES: usize = 32 * 1024 * 1024;

/// Unwraps a single `svg` or `xml` code fence, skips safe XML prolog items
/// (`<?...?>`, `<!--...-->`, and entity-free `<!DOCTYPE ...>`), and returns the
/// trimmed slice starting at `<svg` if present. Rejects `<!DOCTYPE` containing `[`
/// or `<!ENTITY`.
pub fn extract_svg(text: &str) -> Option<&str> {
    let mut s = text.strip_prefix('\u{feff}').unwrap_or(text).trim();
    for marker in ["```", "~~~"] {
        if let Some(rest) = s.strip_prefix(marker)
            && let Some((header, body)) = rest.split_once('\n')
            && let Some(end) = body.rfind(marker)
            && body[end + marker.len()..].trim().is_empty()
        {
            let lang = header.trim();
            if lang.eq_ignore_ascii_case("svg") || lang.eq_ignore_ascii_case("xml") {
                s = body[..end].trim();
                break;
            }
        }
    }
    loop {
        s = s.trim_start();
        if s.starts_with("<?") {
            let end = s.find("?>")?;
            s = &s[end + 2..];
        } else if s.starts_with("<!--") {
            let end = s.find("-->")?;
            s = &s[end + 3..];
        } else if s
            .get(..9)
            .is_some_and(|p| p.eq_ignore_ascii_case("<!doctype"))
            && s.as_bytes().get(9).is_some_and(u8::is_ascii_whitespace)
        {
            let end = find_doctype_end(s)?;
            let decl = &s[..=end];
            if decl.contains('[') || decl.to_ascii_uppercase().contains("<!ENTITY") {
                return None;
            }
            s = &s[end + 1..];
        } else {
            break;
        }
    }
    let s = s.trim();
    if s.get(..4).is_some_and(|p| p.eq_ignore_ascii_case("<svg"))
        && s.as_bytes()
            .get(4)
            .is_some_and(|b| b.is_ascii_whitespace() || *b == b'>' || *b == b'/')
    {
        Some(s)
    } else {
        None
    }
}

fn find_doctype_end(s: &str) -> Option<usize> {
    let mut quote = 0u8;
    for (i, b) in s.bytes().enumerate() {
        if quote != 0 {
            if b == quote {
                quote = 0;
            }
        } else if b == b'"' || b == b'\'' {
            quote = b;
        } else if b == b'[' {
            return None;
        } else if b == b'>' {
            return Some(i);
        }
    }
    None
}

/// Decodes an inline `data:image/...` URI into `(canonical_mime, bytes)`.
/// Supports `png`, `jpeg`/`jpg`, `webp`, and `svg+xml` (base64, utf8, or raw/percent-encoded).
/// Caps decoded bytes at 32 MiB for raster images and `MAX_SVG_BYTES` (4 MiB) for SVG.
pub fn decode_data_image_uri(text: &str) -> Option<(&'static str, Vec<u8>)> {
    let t = text.trim();
    if !t.get(..5).is_some_and(|p| p.eq_ignore_ascii_case("data:")) {
        return None;
    }
    let (meta, payload) = t[5..].split_once(',')?;
    let mut parts = meta.split(';');
    let raw_mime = parts.next()?.trim().to_ascii_lowercase();
    let mime = match raw_mime.as_str() {
        "image/png" => "image/png",
        "image/jpeg" | "image/jpg" => "image/jpeg",
        "image/webp" => "image/webp",
        "image/svg+xml" => "image/svg+xml",
        _ => return None,
    };
    let is_base64 = parts.any(|p| p.trim().eq_ignore_ascii_case("base64"));
    let cap = if mime == "image/svg+xml" {
        crate::assets::MAX_SVG_BYTES
    } else {
        MAX_RASTER_DATA_URI_BYTES
    };
    if is_base64 {
        let has_ws = payload.bytes().any(|b| b.is_ascii_whitespace());
        let bytes = if has_ws {
            let cleaned: Vec<u8> = payload
                .bytes()
                .filter(|b| !b.is_ascii_whitespace())
                .collect();
            if cleaned.len() / 4 * 3 > cap + 3 {
                return None;
            }
            base64::engine::general_purpose::STANDARD
                .decode(&cleaned)
                .ok()?
        } else {
            if payload.len() / 4 * 3 > cap + 3 {
                return None;
            }
            base64::engine::general_purpose::STANDARD
                .decode(payload.as_bytes())
                .ok()?
        };
        if bytes.is_empty() || bytes.len() > cap {
            return None;
        }
        Some((mime, bytes))
    } else if mime == "image/svg+xml" {
        if payload.len() > cap * 3 {
            return None;
        }
        let bytes = percent_decode_lenient(payload, cap)?;
        if bytes.is_empty() || std::str::from_utf8(&bytes).is_err() {
            return None;
        }
        Some((mime, bytes))
    } else {
        None
    }
}

fn percent_decode_lenient(input: &str, cap: usize) -> Option<Vec<u8>> {
    let raw = input.as_bytes();
    let mut out = Vec::with_capacity(raw.len().min(cap));
    let mut i = 0;
    while i < raw.len() {
        if raw[i] == b'%'
            && let (Some(h), Some(l)) = (
                raw.get(i + 1).and_then(|&b| hex_val(b)),
                raw.get(i + 2).and_then(|&b| hex_val(b)),
            )
        {
            out.push((h << 4) | l);
            i += 3;
        } else {
            out.push(raw[i]);
            i += 1;
        }
        if out.len() > cap {
            return None;
        }
    }
    Some(out)
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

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
    fill_set: bool,
    stroke: String,
    width: f32,
    opacity: f32,
    dash: Dash,
    font: f32,
}
impl Default for Paint {
    fn default() -> Self {
        Self {
            fill: "auto".into(),
            fill_set: false,
            stroke: "transparent".into(),
            width: 1.0,
            opacity: 1.0,
            dash: Dash::Solid,
            font: 16.0,
        }
    }
}

/// The most `use` references one icon may nest.
const MAX_USE_DEPTH: usize = 8;
/// The most SVG elements one import reads.
const MAX_SVG_ELEMENTS: usize = 5_000;
/// The deepest element nesting one import reads.
const MAX_SVG_NESTING: usize = 32;
const GRADIENT_WARNING: &str = "SVG gradients are drawn as a flat average colour";
const SELECTOR_WARNING: &str = "Some SVG style rules use selectors that are not supported";

fn url_id(value: &str) -> Option<String> {
    let lower = value.to_ascii_lowercase();
    let start = lower.find("url(")?;
    let rest = &value[start + 4..];
    let end = rest.find(')')?;
    let target = rest[..end].trim().trim_matches(['\'', '"']).trim();
    target
        .strip_prefix('#')
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
}

fn parse_paint_value(
    value: &str,
    gradients: &HashMap<String, String>,
    warnings: &mut Vec<String>,
) -> Option<String> {
    if value.to_ascii_lowercase().contains("url(") {
        if let Some(id) = url_id(value)
            && let Some(colour) = gradients.get(&id)
        {
            warn(warnings, GRADIENT_WARNING);
            return Some(colour.clone());
        }
        // A paint server followed by a fallback colour uses the fallback.
        if let Some(close) = value.find(')') {
            let fallback = value[close + 1..].trim();
            if !fallback.is_empty()
                && let Some(colour) = colour::css(fallback)
            {
                warn(
                    warnings,
                    "SVG paint servers other than gradients are not supported",
                );
                return Some(colour);
            }
        }
        warn(
            warnings,
            "SVG paint servers other than gradients are not supported",
        );
        return None;
    }
    colour::css(value)
}

fn apply(
    p: &mut Paint,
    key: &str,
    value: &str,
    gradients: &HashMap<String, String>,
    warnings: &mut Vec<String>,
) {
    match key.trim() {
        "fill" | "stroke" => {
            if let Some(c) = parse_paint_value(value, gradients, warnings) {
                if key.trim() == "fill" {
                    p.fill = c;
                    p.fill_set = true;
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

fn apply_style_text(
    p: &mut Paint,
    style: &str,
    gradients: &HashMap<String, String>,
    warnings: &mut Vec<String>,
    ignore_clip: bool,
) {
    for part in style.split(';') {
        let Some((key, value)) = part.split_once(':') else {
            continue;
        };
        let key = key.trim();
        if ignore_clip && key.eq_ignore_ascii_case("clip-path") {
            continue;
        }
        let value = value.trim();
        let value = value.strip_suffix("!important").unwrap_or(value).trim();
        apply(p, key, value, gradients, warnings);
    }
}

fn apply_node_paint(
    node: Node<'_, '_>,
    paint: &mut Paint,
    sheets: &StyleSheets,
    gradients: &HashMap<String, String>,
    warnings: &mut Vec<String>,
    ignore_clip: bool,
) {
    for attr in node.attributes() {
        if ignore_clip && attr.name().eq_ignore_ascii_case("clip-path") {
            continue;
        }
        apply(paint, attr.name(), attr.value(), gradients, warnings);
    }
    if let Some(class_attr) = node.attribute("class") {
        let classes: Vec<&str> = class_attr.split_whitespace().collect();
        for rule in &sheets.rules {
            if classes.contains(&rule.class.as_str()) {
                for (key, value) in &rule.declarations {
                    apply(paint, key, value, gradients, warnings);
                }
            }
        }
    }
    if let Some(style) = node.attribute("style") {
        apply_style_text(paint, style, gradients, warnings, ignore_clip);
    }
}

fn style_declaration(node: Node<'_, '_>, property: &str) -> Option<String> {
    let style = node.attribute("style")?;
    for part in style.split(';') {
        let (key, value) = part.split_once(':')?;
        if key.trim().eq_ignore_ascii_case(property) {
            let value = value.trim();
            return Some(
                value
                    .strip_suffix("!important")
                    .unwrap_or(value)
                    .trim()
                    .to_owned(),
            );
        }
    }
    None
}

fn href_of(node: Node<'_, '_>) -> Option<String> {
    node.attributes()
        .find(|a| {
            let name = a.name();
            name == "href" || name == "xlink:href" || name.ends_with(":href")
        })
        .map(|a| a.value().trim().to_owned())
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

// ---- Style sheets (simple class selectors only) ----

#[derive(Clone, Default)]
struct StyleSheets {
    rules: Vec<ClassRule>,
}
#[derive(Clone)]
struct ClassRule {
    class: String,
    declarations: Vec<(String, String)>,
}

fn strip_css_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        if let Some(end) = rest[start + 2..].find("*/") {
            rest = &rest[start + 2 + end + 2..];
        } else {
            rest = "";
            break;
        }
        out.push(' ');
    }
    out.push_str(rest);
    out
}

fn simple_class_selector(selector: &str) -> Option<&str> {
    let class = selector.strip_prefix('.')?;
    (!class.is_empty()
        && class
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_') || !c.is_ascii()))
    .then_some(class)
}

fn matching_brace(bytes: &[u8], open: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut i = open;
    while i < bytes.len() {
        match bytes[i] {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn parse_stylesheets(root: Node<'_, '_>, warnings: &mut Vec<String>) -> StyleSheets {
    let mut sheets = StyleSheets::default();
    let mut unsupported = false;
    for node in root.descendants().filter(Node::is_element) {
        if node.tag_name().name() != "style" {
            continue;
        }
        let css: String = node.children().filter_map(|c| c.text()).collect();
        let css = strip_css_comments(&css);
        let bytes = css.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i >= bytes.len() {
                break;
            }
            if bytes[i] == b'@' {
                unsupported = true;
                let Some(open_rel) = css[i..].find('{') else {
                    break;
                };
                let open = i + open_rel;
                let Some(close) = matching_brace(bytes, open) else {
                    break;
                };
                i = close + 1;
                continue;
            }
            let Some(open_rel) = css[i..].find('{') else {
                break;
            };
            let open = i + open_rel;
            let Some(close) = matching_brace(bytes, open) else {
                break;
            };
            let selector = &css[i..open];
            let body = &css[open + 1..close];
            i = close + 1;
            let mut declarations = Vec::new();
            for part in body.split(';') {
                let Some((key, value)) = part.split_once(':') else {
                    continue;
                };
                let key = key.trim();
                if key.is_empty() {
                    continue;
                }
                let value = value.trim();
                let value = value.strip_suffix("!important").unwrap_or(value).trim();
                declarations.push((key.to_owned(), value.to_owned()));
            }
            if declarations.is_empty() {
                continue;
            }
            for sel in selector.split(',') {
                let sel = sel.trim();
                if sel.is_empty() {
                    continue;
                }
                if let Some(class) = simple_class_selector(sel) {
                    sheets.rules.push(ClassRule {
                        class: class.to_owned(),
                        declarations: declarations.clone(),
                    });
                } else {
                    unsupported = true;
                }
            }
        }
    }
    if unsupported {
        warn(warnings, SELECTOR_WARNING);
    }
    sheets
}

// ---- Gradients as flat average colours ----

fn property_from_classes(
    node: Node<'_, '_>,
    property: &str,
    sheets: &StyleSheets,
) -> Option<String> {
    let class_attr = node.attribute("class")?;
    let classes: Vec<&str> = class_attr.split_whitespace().collect();
    let mut found = None;
    for rule in &sheets.rules {
        if classes.contains(&rule.class.as_str()) {
            for (key, value) in &rule.declarations {
                if key.eq_ignore_ascii_case(property) {
                    found = Some(value.clone());
                }
            }
        }
    }
    found
}

fn declared_property(node: Node<'_, '_>, property: &str, sheets: &StyleSheets) -> Option<String> {
    node.attribute(property)
        .map(str::to_owned)
        .or_else(|| property_from_classes(node, property, sheets))
        .or_else(|| style_declaration(node, property))
}

fn gradient_colour(
    node: Node<'_, '_>,
    ids: &HashMap<String, Node<'_, '_>>,
    sheets: &StyleSheets,
    seen: &mut Vec<String>,
    depth: usize,
) -> Option<String> {
    if depth > MAX_USE_DEPTH {
        return None;
    }
    let mut sum = [0.0f64; 4];
    let mut count = 0usize;
    for child in node.children().filter(Node::is_element) {
        if child.tag_name().name() != "stop" {
            continue;
        }
        let colour_text = declared_property(child, "stop-color", sheets)
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_else(|| "#000000".to_owned());
        let Some([r, g, b, a]) = colour::rgba(&colour_text) else {
            continue;
        };
        let opacity = declared_property(child, "stop-opacity", sheets)
            .and_then(|v| v.trim().parse::<f64>().ok())
            .unwrap_or(1.0)
            .clamp(0.0, 1.0);
        sum[0] += f64::from(r);
        sum[1] += f64::from(g);
        sum[2] += f64::from(b);
        sum[3] += f64::from(a) * opacity;
        count += 1;
    }
    if count > 0 {
        let avg = sum.map(|v| (v / count as f64).round().clamp(0.0, 255.0) as u8);
        return Some(if avg[3] == 255 {
            format!("#{:02x}{:02x}{:02x}", avg[0], avg[1], avg[2])
        } else {
            format!("#{:02x}{:02x}{:02x}{:02x}", avg[0], avg[1], avg[2], avg[3])
        });
    }
    let href = href_of(node)?;
    let id = href.strip_prefix('#')?;
    if seen.iter().any(|s| s == id) {
        return None;
    }
    let target = ids.get(id)?;
    if !matches!(
        target.tag_name().name(),
        "linearGradient" | "radialGradient"
    ) {
        return None;
    }
    seen.push(id.to_owned());
    let colour = gradient_colour(*target, ids, sheets, seen, depth + 1);
    seen.pop();
    colour
}

fn collect_gradients(
    root: Node<'_, '_>,
    ids: &HashMap<String, Node<'_, '_>>,
    sheets: &StyleSheets,
) -> HashMap<String, String> {
    let mut gradients = HashMap::new();
    for node in root.descendants().filter(Node::is_element) {
        if !matches!(node.tag_name().name(), "linearGradient" | "radialGradient") {
            continue;
        }
        let Some(id) = node.attribute("id") else {
            continue;
        };
        let mut seen = vec![id.to_owned()];
        if let Some(colour) = gradient_colour(node, ids, sheets, &mut seen, 0) {
            gradients.insert(id.to_owned(), colour);
        }
    }
    gradients
}

// ---- Full-viewBox root clip-path ----

fn root_frame(root: Node<'_, '_>) -> [f64; 4] {
    if let Some(v) = root.attribute("viewBox") {
        let n = nums(v);
        if let [x, y, w, h] = n.as_slice()
            && *w > 0.0
            && *h > 0.0
        {
            return [*x, *y, *w, *h];
        }
    }
    let w = number(root.attribute("width"), 300.0);
    let h = number(root.attribute("height"), 150.0);
    [
        0.0,
        0.0,
        if w > 0.0 { w } else { 300.0 },
        if h > 0.0 { h } else { 150.0 },
    ]
}

fn root_clip_is_full_viewbox(root: Node<'_, '_>, ids: &HashMap<String, Node<'_, '_>>) -> bool {
    let clip_attr = root
        .attribute("clip-path")
        .map(str::to_owned)
        .or_else(|| style_declaration(root, "clip-path"));
    let Some(value) = clip_attr else {
        return false;
    };
    let Some(id) = url_id(&value) else {
        return false;
    };
    let Some(clip) = ids.get(&id) else {
        return false;
    };
    if clip.tag_name().name() != "clipPath" {
        return false;
    }
    let frame = root_frame(root);
    let mut clip_mat = Affine::IDENTITY;
    if let Some(t) = clip.attribute("transform") {
        match transform(t) {
            Some(m) => clip_mat *= m,
            None => return false,
        }
    }
    let mut union: Option<[f64; 4]> = None;
    let mut count = 0usize;
    for child in clip.children().filter(Node::is_element) {
        let tag = child.tag_name().name();
        if !matches!(tag, "rect" | "path" | "polygon") {
            return false;
        }
        let Some(d) = path_data(child) else {
            return false;
        };
        let Ok(mut path) = BezPath::from_svg(&d) else {
            return false;
        };
        let mut m = clip_mat;
        if let Some(t) = child.attribute("transform") {
            match transform(t) {
                Some(a) => m *= a,
                None => return false,
            }
        }
        path.apply_affine(m);
        let b = path.bounding_box();
        let bbox_area = b.width() * b.height();
        if !bbox_area.is_finite() || bbox_area <= 0.0 {
            return false;
        }
        let area = path.area().abs();
        if area < bbox_area * 0.99 {
            return false;
        }
        count += 1;
        union = Some(match union {
            None => [b.x0, b.y0, b.x1, b.y1],
            Some(u) => [
                u[0].min(b.x0),
                u[1].min(b.y0),
                u[2].max(b.x1),
                u[3].max(b.y1),
            ],
        });
    }
    if count == 0 {
        return false;
    }
    let Some(u) = union else {
        return false;
    };
    let eps = frame[2].abs().max(frame[3]).abs().max(1.0) * 1e-4;
    u[0] <= frame[0] + eps
        && u[1] <= frame[1] + eps
        && u[2] >= frame[0] + frame[2] - eps
        && u[3] >= frame[1] + frame[3] - eps
}

fn parse_viewbox(text: &str) -> Option<[f64; 4]> {
    let n = nums(text);
    if let [x, y, w, h] = n.as_slice()
        && *w > 0.0
        && *h > 0.0
    {
        Some([*x, *y, *w, *h])
    } else {
        None
    }
}

fn fit_view(
    view: [f64; 4],
    width: f64,
    height: f64,
    preserve: &str,
    warnings: &mut Vec<String>,
) -> Affine {
    let [vx, vy, vw, vh] = view;
    let sx = width / vw;
    let sy = height / vh;
    if !sx.is_finite() || !sy.is_finite() || sx <= 0.0 || sy <= 0.0 {
        return Affine::IDENTITY;
    }
    if preserve.trim().starts_with("none") {
        return Affine::scale_non_uniform(sx, sy) * Affine::translate((-vx, -vy));
    }
    let scale = if preserve.contains("slice") {
        warn(warnings, "SVG viewBox slice clipping is not supported");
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
    Affine::translate(((width - vw * scale) * ax, (height - vh * scale) * ay))
        * Affine::scale(scale)
        * Affine::translate((-vx, -vy))
}

struct Renderer<'a, 'i> {
    root: Node<'a, 'i>,
    ids: HashMap<String, Node<'a, 'i>>,
    gradients: HashMap<String, String>,
    sheets: StyleSheets,
    ignore_root_clip: bool,
    canvas: Canvas,
    seen: usize,
    stack: Vec<String>,
}

impl<'a, 'i> Renderer<'a, 'i> {
    fn visit_children(
        &mut self,
        node: Node<'a, 'i>,
        mat: Affine,
        paint: &Paint,
        hidden: bool,
        depth: usize,
    ) -> Result<bool, String> {
        for child in node.children().filter(Node::is_element) {
            if !self.visit(child, mat, paint, hidden, depth + 1)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn visit(
        &mut self,
        node: Node<'a, 'i>,
        parent_mat: Affine,
        parent_paint: &Paint,
        parent_hidden: bool,
        depth: usize,
    ) -> Result<bool, String> {
        if self.seen >= MAX_SVG_ELEMENTS {
            warn(
                &mut self.canvas.warnings,
                "SVG was truncated after 5000 elements",
            );
            return Ok(false);
        }
        self.seen += 1;
        let tag = node.tag_name().name();
        if tag == "style" {
            return Ok(true);
        }
        if matches!(
            tag,
            "defs"
                | "clipPath"
                | "mask"
                | "pattern"
                | "symbol"
                | "linearGradient"
                | "radialGradient"
                | "filter"
                | "marker"
                | "title"
                | "desc"
                | "metadata"
        ) {
            return Ok(true);
        }
        if depth > MAX_SVG_NESTING {
            warn(&mut self.canvas.warnings, "SVG nesting was truncated");
            return Ok(true);
        }
        if tag == "textPath" {
            warn(
                &mut self.canvas.warnings,
                "SVG text on a path is not supported",
            );
            return Ok(true);
        }
        if tag == "image" {
            warn(&mut self.canvas.warnings, "SVG images are not imported");
            return Ok(true);
        }
        let is_root = node == self.root;
        let mut mat = parent_mat;
        if let Some(t) = node.attribute("transform") {
            if let Some(m) = transform(t) {
                mat *= m;
            } else {
                warn(
                    &mut self.canvas.warnings,
                    "An SVG transform was not supported",
                );
            }
        }
        let mut paint = parent_paint.clone();
        let hidden = parent_hidden
            || node.attribute("display") == Some("none")
            || node.attribute("visibility") == Some("hidden");
        let ignore_clip = is_root && self.ignore_root_clip;
        {
            let sheets = &self.sheets;
            let gradients = &self.gradients;
            let warnings = &mut self.canvas.warnings;
            apply_node_paint(node, &mut paint, sheets, gradients, warnings, ignore_clip);
        }
        if hidden {
            return Ok(true);
        }
        if tag == "use" {
            let Some(href) = href_of(node) else {
                return Ok(true);
            };
            let Some(id) = href.strip_prefix('#') else {
                warn(
                    &mut self.canvas.warnings,
                    "SVG images and use references are not imported",
                );
                return Ok(true);
            };
            let Some(target) = self.ids.get(id).copied() else {
                warn(
                    &mut self.canvas.warnings,
                    "An SVG use reference was not found",
                );
                return Ok(true);
            };
            if self.stack.iter().any(|s| s == id) {
                return Err("SVG use references form a cycle".into());
            }
            if self.stack.len() >= MAX_USE_DEPTH {
                return Err("SVG use references are nested too deeply".into());
            }
            let x = number(node.attribute("x"), 0.0);
            let y = number(node.attribute("y"), 0.0);
            let use_mat = mat * Affine::translate((x, y));
            self.stack.push(id.to_owned());
            let result = if target.tag_name().name() == "symbol" {
                let mut sym_mat = use_mat;
                let mut sym_paint = paint.clone();
                if let Some(vb) = target.attribute("viewBox").and_then(parse_viewbox) {
                    let width = number(node.attribute("width"), vb[2]);
                    let height = number(node.attribute("height"), vb[3]);
                    let preserve = node
                        .attribute("preserveAspectRatio")
                        .or_else(|| target.attribute("preserveAspectRatio"))
                        .unwrap_or("xMidYMid meet");
                    let fit = fit_view(vb, width, height, preserve, &mut self.canvas.warnings);
                    sym_mat *= fit;
                }
                if let Some(t) = target.attribute("transform") {
                    if let Some(m) = transform(t) {
                        sym_mat *= m;
                    } else {
                        warn(
                            &mut self.canvas.warnings,
                            "An SVG transform was not supported",
                        );
                    }
                }
                {
                    let sheets = &self.sheets;
                    let gradients = &self.gradients;
                    let warnings = &mut self.canvas.warnings;
                    apply_node_paint(target, &mut sym_paint, sheets, gradients, warnings, false);
                }
                let sym_hidden = hidden
                    || target.attribute("display") == Some("none")
                    || target.attribute("visibility") == Some("hidden");
                if sym_hidden {
                    Ok(true)
                } else {
                    self.visit_children(target, sym_mat, &sym_paint, sym_hidden, depth + 1)
                }
            } else {
                self.visit(target, use_mat, &paint, hidden, depth + 1)
            };
            self.stack.pop();
            return result;
        }
        if tag == "text" {
            if node
                .descendants()
                .any(|d| d.is_element() && d.has_tag_name("textPath"))
            {
                return Ok(true);
            }
            let content = node
                .descendants()
                .filter_map(|d| d.text().filter(|_| d.is_text()))
                .collect::<String>();
            if content.trim().is_empty() {
                return Ok(true);
            }
            let p = mat
                * Point::new(
                    number(node.attribute("x"), 0.0),
                    number(node.attribute("y"), 0.0),
                );
            if !p.x.is_finite()
                || !p.y.is_finite()
                || p.x.abs() > 900_000.0
                || p.y.abs() > 900_000.0
            {
                return Ok(true);
            }
            let size = paint.font;
            let [w, h] = text::block(&content, size, 1_000.0);
            // text-anchor puts the start, middle or end of the text at x.
            let (left, align) = match anchor(node) {
                Some("middle") => (p.x as f32 - (w + 4.0) / 2.0, Align::Center),
                Some("end") => (p.x as f32 - (w + 4.0), Align::Right),
                _ => (p.x as f32, Align::Left),
            };
            let ink = if paint.fill_set {
                paint.fill.as_str()
            } else {
                "auto"
            };
            let e = self.canvas.text_in(
                [left, p.y as f32 - size, w + 4.0, h + 4.0],
                &content,
                size,
                ink,
            );
            if !paint.fill_set {
                e.style.text_color = None;
            }
            e.style.opacity = paint.opacity;
            e.style.align = Some(align);
            return Ok(true);
        }
        if let Some(d) = path_data(node) {
            if d.len() > 100_000 {
                warn(&mut self.canvas.warnings, "An SVG path was too large");
                return Ok(true);
            }
            let Ok(path) = BezPath::from_svg(&d) else {
                warn(&mut self.canvas.warnings, "An invalid SVG path was skipped");
                return Ok(true);
            };
            let path = mat * path;
            let bounds = path.bounding_box();
            if [bounds.x0, bounds.y0, bounds.x1, bounds.y1]
                .iter()
                .any(|v| !v.is_finite() || v.abs() > 900_000.0)
            {
                warn(
                    &mut self.canvas.warnings,
                    "An SVG shape had out-of-range coordinates",
                );
                return Ok(true);
            }
            let closed = path
                .elements()
                .iter()
                .any(|e| matches!(e, PathEl::ClosePath));
            let local = Affine::translate((-bounds.x0, -bounds.y0)) * path;
            let d = local.to_svg();
            if d.len() > 200_000 {
                warn(&mut self.canvas.warnings, "An SVG path was too large");
                return Ok(true);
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
                        number(node.attribute("x1"), 0.0),
                        number(node.attribute("y1"), 0.0),
                    );
                let to = mat
                    * Point::new(
                        number(node.attribute("x2"), 0.0),
                        number(node.attribute("y2"), 0.0),
                    );
                self.canvas.path(
                    "line",
                    &[[from.x as f32, from.y as f32], [to.x as f32, to.y as f32]],
                    false,
                )
            } else {
                self.canvas.add(kind, rect)
            };
            if kind == "freehand" {
                e.d = Some(d);
                e.closed = closed;
            }
            if kind == "rect" {
                let rx = number(node.attribute("rx"), number(node.attribute("ry"), 0.0));
                e.style.corner_radius = (rx * mat.as_coeffs()[0].abs())
                    .clamp(0.0, f64::from(rect[2].min(rect[3]) / 2.0))
                    as f32;
            }
            e.style.fill = paint.fill.clone();
            e.style.stroke = paint.stroke.clone();
            e.style.stroke_width = paint.width;
            e.style.opacity = paint.opacity;
            e.style.dash = paint.dash;
        }
        self.visit_children(node, mat, &paint, hidden, depth + 1)
    }
}

pub fn import(s: &str, hand: Hand) -> Result<Canvas, String> {
    let s = extract_svg(s).unwrap_or(s);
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
            let href = {
                let name = a.name();
                name == "href" || name.ends_with(":href")
            };
            if a.name().starts_with("on")
                || matches!(a.name(), "src" | "srcset")
                || href && !val.starts_with('#') && !val.is_empty()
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
    let mut ids: HashMap<String, Node<'_, '_>> = HashMap::new();
    for n in xml.descendants().filter(Node::is_element) {
        if let Some(id) = n.attribute("id") {
            ids.entry(id.to_owned()).or_insert(n);
        }
    }
    let mut warnings = Vec::new();
    let sheets = parse_stylesheets(root, &mut warnings);
    let gradients = collect_gradients(root, &ids, &sheets);
    let ignore_root_clip = root_clip_is_full_viewbox(root, &ids);
    canvas.warnings = warnings;
    let mut renderer = Renderer {
        root,
        ids,
        gradients,
        sheets,
        ignore_root_clip,
        canvas,
        seen: 0,
        stack: Vec::new(),
    };
    let _ = renderer.visit(root, view, &Paint::default(), false, 0)?;
    Ok(renderer.canvas)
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

    #[test]
    fn extract_svg_handles_bom_fences_prolog_and_rejects_entity_doctype() {
        assert_eq!(
            extract_svg("\u{feff}  <svg viewBox='0 0 1 1'></svg>  "),
            Some("<svg viewBox='0 0 1 1'></svg>")
        );
        assert_eq!(
            extract_svg(
                "```svg\n<?xml version=\"1.0\"?>\n<!-- hi -->\n<!DOCTYPE svg PUBLIC \"-//W3C//DTD SVG 1.1//EN\" \"http://www.w3.org/Graphics/SVG/1.1/DTD/svg11.dtd\">\n<SVG/>\n```"
            ),
            Some("<SVG/>")
        );
        assert_eq!(
            extract_svg("~~~xml\n<svg xmlns='http://www.w3.org/2000/svg'></svg>\n~~~"),
            Some("<svg xmlns='http://www.w3.org/2000/svg'></svg>")
        );
        assert_eq!(
            extract_svg("```rust\n<svg/>\n```"),
            None,
            "non-svg/xml fence must not be unwrapped"
        );
        assert_eq!(
            extract_svg("<!DOCTYPE svg [<!ENTITY x 'boom'>]><svg/>"),
            None
        );
        assert_eq!(extract_svg("<!DOCTYPE svg <!ENTITY x 'boom'>><svg/>"), None);
        assert_eq!(extract_svg("<svgx></svgx>"), None);
        assert_eq!(extract_svg("<?xml version='1.0'?><html/>"), None);
    }

    #[test]
    fn use_resolves_local_symbols_with_transforms_and_refuses_cycles_and_deep_chains() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="0 0 100 100" width="100" height="100"><defs><symbol id="dot" viewBox="0 0 10 10"><rect width="10" height="10"/></symbol></defs><use href="#dot" x="10" y="20" width="20" height="20"/><use xlink:href="#dot" x="50" y="60" width="40" height="40" transform="translate(0 0)"/></svg>"##;
        let c = import(svg, Hand::Clean).unwrap();
        assert_eq!(c.elements.len(), 2, "{:?}", c.warnings);
        let first = &c.elements[0];
        assert_eq!(
            (first.x, first.y, first.w, first.h),
            (10.0, 20.0, 20.0, 20.0)
        );
        let second = &c.elements[1];
        assert_eq!(
            (second.x, second.y, second.w, second.h),
            (50.0, 60.0, 40.0, 40.0)
        );

        let cycle = r##"<svg viewBox="0 0 10 10"><g id="a"><use href="#b"/></g><g id="b"><use href="#a"/></g><use href="#a"/></svg>"##;
        let err = import(cycle, Hand::Clean).err().unwrap();
        assert!(err.contains("cycle"), "{err}");
        let external = r#"<svg xmlns:xlink="http://www.w3.org/1999/xlink"><use xlink:href="https://example.com/a.svg#x"/></svg>"#;
        assert!(
            import(external, Hand::Clean).is_err(),
            "external use is refused"
        );

        let mut deep = String::from(r#"<svg viewBox="0 0 10 10">"#);
        for i in 0..10 {
            deep.push_str(&format!(r#"<g id="g{i}"><use href='#g{}'/></g>"#, i + 1));
        }
        deep.push_str(r#"<rect id="g10" width="10" height="10"/></svg>"#);
        let err = import(&deep, Hand::Clean).err().unwrap();
        assert!(err.contains("deeply"), "{err}");
    }

    #[test]
    fn gradients_become_a_flat_average_with_one_warning() {
        let svg = r##"<svg viewBox="0 0 100 100"><defs><linearGradient id="g"><stop offset="0" stop-color="#ff0000"/><stop offset="1" style="stop-color:#0000ff"/></linearGradient><linearGradient id="h" href="#g"/></defs><rect width="100" height="100" fill="url(#g)"/><rect width="20" height="20" fill="url('#h')"/></svg>"##;
        let c = import(svg, Hand::Clean).unwrap();
        assert_eq!(c.elements.len(), 2);
        assert_eq!(c.elements[0].style.fill, "#800080");
        assert_eq!(c.elements[1].style.fill, "#800080");
        assert_eq!(
            c.warnings.iter().filter(|w| *w == GRADIENT_WARNING).count(),
            1,
            "{:?}",
            c.warnings
        );
        // A paint server with a fallback colour uses the fallback.
        let fallback = r##"<svg viewBox="0 0 10 10"><rect width="10" height="10" fill="url(#missing) #00ff00"/></svg>"##;
        let c = import(fallback, Hand::Clean).unwrap();
        assert_eq!(c.elements[0].style.fill, "#00ff00");
    }

    #[test]
    fn style_sheets_apply_simple_class_selectors_and_skip_others() {
        let svg = r##"<svg viewBox="0 0 100 100"><style>.cls-1 { fill: #ff0000; stroke: #00ff00; stroke-width: 2 } .cls-2{fill:#0000ff} .a .b{fill:#ffffff} .cls-3:hover{fill:#123456}</style><rect class="cls-1" width="10" height="10" fill="#000000"/><rect class="cls-2" x="20" width="10" height="10"/><rect class="cls-3" x="40" width="10" height="10" fill="#abcdef"/></svg>"##;
        let c = import(svg, Hand::Clean).unwrap();
        assert_eq!(c.elements.len(), 3);
        assert_eq!(c.elements[0].style.fill, "#ff0000");
        assert_eq!(c.elements[0].style.stroke, "#00ff00");
        assert_eq!(c.elements[0].style.stroke_width, 2.0);
        assert_eq!(c.elements[1].style.fill, "#0000ff");
        // Unsupported selectors are skipped, leaving the presentation attribute.
        assert_eq!(c.elements[2].style.fill, "#abcdef");
        assert!(
            c.warnings.iter().any(|w| w == SELECTOR_WARNING),
            "{:?}",
            c.warnings
        );
    }

    #[test]
    fn a_full_viewbox_root_clip_path_is_ignored_and_others_warn() {
        let full = r##"<svg viewBox="0 0 64 64" clip-path="url(#clip0)"><defs><clipPath id="clip0"><rect width="64" height="64"/></clipPath></defs><rect width="64" height="64" fill="#123456"/></svg>"##;
        let c = import(full, Hand::Clean).unwrap();
        assert_eq!(c.elements.len(), 1);
        assert_eq!(c.elements[0].style.fill, "#123456");
        assert!(
            !c.warnings.iter().any(|w| w.contains("clipping")),
            "{:?}",
            c.warnings
        );
        let full_path = r##"<svg viewBox="0 0 64 64" clip-path="url(#clip0)"><defs><clipPath id="clip0"><path d="M0 0h64v64H0z"/></clipPath></defs><rect width="64" height="64" fill="#123456"/></svg>"##;
        let c = import(full_path, Hand::Clean).unwrap();
        assert!(!c.warnings.iter().any(|w| w.contains("clipping")));
        let partial = r##"<svg viewBox="0 0 64 64" clip-path="url(#clip0)"><defs><clipPath id="clip0"><rect width="32" height="64"/></clipPath></defs><rect width="64" height="64" fill="#123456"/></svg>"##;
        let c = import(partial, Hand::Clean).unwrap();
        assert!(
            c.warnings.iter().any(|w| w.contains("clipping")),
            "{:?}",
            c.warnings
        );
    }

    #[test]
    fn decode_data_image_uri_handles_raster_and_svg_and_caps() {
        let (mime, bytes) = decode_data_image_uri("data:image/png;base64,iVBORw0K\nGgo=").unwrap();
        assert_eq!(mime, "image/png");
        assert_eq!(&bytes[..4], b"\x89PNG");

        let (mime, bytes) = decode_data_image_uri("data:image/jpg;base64,/9j/4AAQ").unwrap();
        assert_eq!(mime, "image/jpeg");
        assert_eq!(bytes, vec![0xff, 0xd8, 0xff, 0xe0, 0x00, 0x10]);

        let (mime, bytes) = decode_data_image_uri("data:image/webp;base64,UklGRg==").unwrap();
        assert_eq!(mime, "image/webp");
        assert_eq!(&bytes, b"RIFF");

        let (mime, bytes) = decode_data_image_uri("data:image/svg+xml;base64,PHN2Zy8+").unwrap();
        assert_eq!(mime, "image/svg+xml");
        assert_eq!(bytes, b"<svg/>");

        let (mime, bytes) =
            decode_data_image_uri("data:image/svg+xml;utf8,<svg width=\"100%\"/>").unwrap();
        assert_eq!(mime, "image/svg+xml");
        assert_eq!(bytes, b"<svg width=\"100%\"/>");

        let (mime, bytes) =
            decode_data_image_uri("data:image/svg+xml,%3Csvg%20width%3D%22100%25%22%2F%3E")
                .unwrap();
        assert_eq!(mime, "image/svg+xml");
        assert_eq!(bytes, b"<svg width=\"100%\"/>");

        assert!(decode_data_image_uri("data:text/plain;base64,SGVsbG8=").is_none());
        assert!(decode_data_image_uri("data:image/png;base64,!!!invalid!!!").is_none());
        assert!(decode_data_image_uri("data:image/png,raw").is_none());

        let too_big_svg = format!(
            "data:image/svg+xml;utf8,<svg>{}</svg>",
            "a".repeat(crate::assets::MAX_SVG_BYTES + 1)
        );
        assert!(decode_data_image_uri(&too_big_svg).is_none());
    }
}
