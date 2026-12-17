//! Shared bounded ODF package helpers for ODP (X44) and ODS (X45): mimetype and manifest
//! checks, style resolution, length conversion to 96-units-per-inch world coordinates, text
//! extraction and draw:transform parsing. Nothing here fetches or resolves external content.

use super::ReadError;
use super::build;
use super::opc::{self, Package};
use crate::scene::{Align, Dash, Font};
use std::collections::{HashMap, HashSet};

pub const ODP_MIME: &str = "application/vnd.oasis.opendocument.presentation";
pub const ODS_MIME: &str = "application/vnd.oasis.opendocument.spreadsheet";

/// Resolved visual properties from an ODF style chain.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Props {
    pub fill: Option<String>,
    pub stroke: Option<String>,
    pub stroke_width: Option<f32>,
    pub opacity: Option<f32>,
    pub corner_radius: Option<f32>,
    pub dash: Option<Dash>,
    pub font_size: Option<f32>,
    pub font_color: Option<String>,
    pub font: Option<Font>,
    pub align: Option<Align>,
    pub page_width: Option<f32>,
    pub page_height: Option<f32>,
    pub margin_left: Option<f32>,
    pub margin_top: Option<f32>,
    pub margin_right: Option<f32>,
    pub margin_bottom: Option<f32>,
    pub data_style: Option<String>,
}

impl Props {
    fn apply(&mut self, other: Props) {
        if other.fill.is_some() {
            self.fill = other.fill;
        }
        if other.stroke.is_some() {
            self.stroke = other.stroke;
        }
        if other.stroke_width.is_some() {
            self.stroke_width = other.stroke_width;
        }
        if other.opacity.is_some() {
            self.opacity = other.opacity;
        }
        if other.corner_radius.is_some() {
            self.corner_radius = other.corner_radius;
        }
        if other.dash.is_some() {
            self.dash = other.dash;
        }
        if other.font_size.is_some() {
            self.font_size = other.font_size;
        }
        if other.font_color.is_some() {
            self.font_color = other.font_color;
        }
        if other.font.is_some() {
            self.font = other.font;
        }
        if other.align.is_some() {
            self.align = other.align;
        }
        if other.page_width.is_some() {
            self.page_width = other.page_width;
        }
        if other.page_height.is_some() {
            self.page_height = other.page_height;
        }
        if other.margin_left.is_some() {
            self.margin_left = other.margin_left;
        }
        if other.margin_top.is_some() {
            self.margin_top = other.margin_top;
        }
        if other.margin_right.is_some() {
            self.margin_right = other.margin_right;
        }
        if other.margin_bottom.is_some() {
            self.margin_bottom = other.margin_bottom;
        }
        if other.data_style.is_some() {
            self.data_style = other.data_style;
        }
    }
}

/// A named ODF style table resolved through `style:parent-style-name` links.
#[derive(Clone, Debug, Default)]
pub struct StyleTable {
    raw: HashMap<String, (Option<String>, Props)>,
}

impl StyleTable {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds every `style:style` in `doc` to the table.
    pub fn add_doc(&mut self, doc: &roxmltree::Document<'_>) {
        for node in doc
            .descendants()
            .filter(|n| n.is_element() && n.tag_name().name() == "style")
        {
            let Some(name) = opc::attr(node, "name").map(str::to_owned) else {
                continue;
            };
            let parent = opc::attr(node, "parent-style-name").map(str::to_owned);
            let mut props = Props::default();
            if let Some(data) = opc::attr(node, "data-style-name") {
                props.data_style = Some(data.to_owned());
            }
            for child in node.children().filter(|c| c.is_element()) {
                apply_property_node(child, &mut props);
            }
            self.raw.insert(name, (parent, props));
        }
    }

    pub fn resolve(&self, name: Option<&str>) -> Props {
        let mut chain: Vec<Props> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        let mut cur = name.map(str::to_owned);
        while let Some(n) = cur {
            if chain.len() >= 32 || !seen.insert(n.clone()) {
                break;
            }
            let Some((parent, props)) = self.raw.get(&n) else {
                break;
            };
            chain.push(props.clone());
            cur = parent.clone();
        }
        let mut out = Props::default();
        for props in chain.into_iter().rev() {
            out.apply(props);
        }
        out
    }
}

/// Applies the attributes of a property element (`style:graphic-properties`,
/// `style:paragraph-properties`, `style:text-properties`, ...) to `props`.
pub fn apply_property_node(node: roxmltree::Node<'_, '_>, props: &mut Props) {
    match node.tag_name().name() {
        "graphic-properties" | "drawing-page-properties" => {
            if let Some(fill) = opc::attr(node, "fill") {
                match fill {
                    "none" => props.fill = Some("transparent".into()),
                    "solid" | "hatch" | "bitmap" | "gradient" => {}
                    _ => {}
                }
            }
            if let Some(c) = opc::attr(node, "fill-color").and_then(build::colour) {
                props.fill = Some(c);
            }
            if let Some(stroke) = opc::attr(node, "stroke") {
                match stroke {
                    "none" => props.stroke = Some("transparent".into()),
                    "dash" | "dotted" => props.dash = Some(Dash::Dashed),
                    "solid" => {}
                    _ => {}
                }
            }
            if let Some(c) = opc::attr(node, "stroke-color").and_then(build::colour) {
                props.stroke = Some(c);
            }
            if let Some(w) = opc::attr(node, "stroke-width").and_then(length) {
                props.stroke_width = Some(w.clamp(0.0, 100.0));
            }
            if let Some(dash) = opc::attr(node, "stroke-dash") {
                let lowered = dash.to_ascii_lowercase();
                if lowered.contains("dot") {
                    props.dash = Some(Dash::Dotted);
                } else if !lowered.is_empty() && lowered != "none" {
                    props.dash = Some(Dash::Dashed);
                } else if lowered == "none" {
                    props.dash = Some(Dash::Solid);
                }
            }
            if let Some(o) = opc::attr(node, "opacity").and_then(fraction) {
                props.opacity = Some(o);
            }
            if let Some(o) = opc::attr(node, "fill-opacity").and_then(fraction)
                && props.opacity.is_none()
            {
                props.opacity = Some(o);
            }
            if let Some(o) = opc::attr(node, "stroke-opacity").and_then(fraction)
                && props.opacity.is_none()
            {
                props.opacity = Some(o);
            }
            if let Some(r) = opc::attr(node, "border-radius").and_then(length) {
                props.corner_radius = Some(r.clamp(0.0, 1_000.0));
            }
        }
        "paragraph-properties" => {
            if let Some(align) = opc::attr(node, "text-align") {
                props.align = match align {
                    "left" | "start" => Some(Align::Left),
                    "right" | "end" => Some(Align::Right),
                    "center" => Some(Align::Center),
                    _ => None,
                };
            }
            if let Some(v) = opc::attr(node, "margin-left").and_then(length) {
                props.margin_left = Some(v);
            }
            if let Some(v) = opc::attr(node, "margin-top").and_then(length) {
                props.margin_top = Some(v);
            }
            if let Some(v) = opc::attr(node, "margin-right").and_then(length) {
                props.margin_right = Some(v);
            }
            if let Some(v) = opc::attr(node, "margin-bottom").and_then(length) {
                props.margin_bottom = Some(v);
            }
        }
        "text-properties" => {
            if let Some(size) = opc::attr(node, "font-size").and_then(length) {
                props.font_size = Some(size.clamp(1.0, 2_000.0));
            }
            if let Some(c) = opc::attr(node, "color").and_then(build::colour) {
                props.font_color = Some(c);
            }
            if let Some(family) = opc::attr(node, "font-family") {
                let lower = family.to_ascii_lowercase();
                let font = if lower.contains("mono") || lower.contains("courier") {
                    Font::Mono
                } else if lower.contains("serif") && !lower.contains("sans") {
                    Font::Serif
                } else if lower.contains("comic") || lower.contains("hand") {
                    Font::Hand
                } else {
                    Font::Sans
                };
                props.font = Some(font);
            }
        }
        "table-cell-properties" => {
            if let Some(c) = opc::attr(node, "background-color").and_then(build::colour) {
                props.fill = Some(c);
            }
        }
        "page-layout-properties" => {
            if let Some(v) = opc::attr(node, "page-width").and_then(length) {
                props.page_width = Some(v.clamp(1.0, 1_000_000.0));
            }
            if let Some(v) = opc::attr(node, "page-height").and_then(length) {
                props.page_height = Some(v.clamp(1.0, 1_000_000.0));
            }
            if let Some(v) = opc::attr(node, "margin-left").and_then(length) {
                props.margin_left = Some(v);
            }
            if let Some(v) = opc::attr(node, "margin-top").and_then(length) {
                props.margin_top = Some(v);
            }
            if let Some(v) = opc::attr(node, "margin-right").and_then(length) {
                props.margin_right = Some(v);
            }
            if let Some(v) = opc::attr(node, "margin-bottom").and_then(length) {
                props.margin_bottom = Some(v);
            }
        }
        _ => {}
    }
}

/// A length in world units (96 per inch). Percentages and malformed values return `None`.
pub fn length(value: &str) -> Option<f32> {
    let s = value.trim();
    if s.is_empty() || s.ends_with('%') {
        return None;
    }
    let split = s
        .find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-' || c == '+'))
        .unwrap_or(s.len());
    let (num, unit) = s.split_at(split);
    let n = num.parse::<f64>().ok().filter(|v| v.is_finite())?;
    let factor = match unit.trim().to_ascii_lowercase().as_str() {
        "" | "px" => 1.0,
        "cm" => 96.0 / 2.54,
        "mm" => 96.0 / 25.4,
        "in" => 96.0,
        "pt" => 96.0 / 72.0,
        "pc" => 16.0,
        _ => return None,
    };
    let out = (n * factor) as f32;
    out.is_finite()
        .then(|| out.clamp(-1_000_000.0, 1_000_000.0))
}

/// `50%` or a unitless fraction, clamped to 0..=1.
pub fn fraction(value: &str) -> Option<f32> {
    let s = value.trim();
    if let Some(p) = s.strip_suffix('%') {
        let v = p.trim().parse::<f32>().ok()?;
        return Some((v / 100.0).clamp(0.0, 1.0));
    }
    let v = s.parse::<f32>().ok()?;
    Some(if v > 1.0 {
        (v / 100.0).clamp(0.0, 1.0)
    } else {
        v.clamp(0.0, 1.0)
    })
}

/// Text of a shape or frame, paragraphs separated by newlines. Notes and annotations are skipped.
pub fn text_of(node: roxmltree::Node<'_, '_>) -> String {
    let mut paras: Vec<String> = Vec::new();
    collect_blocks(node, &mut paras);
    build::clean(&paras.join("\n"), super::MAX_LABEL_BYTES)
}

fn collect_blocks(node: roxmltree::Node<'_, '_>, paras: &mut Vec<String>) {
    for child in node.children() {
        if child.is_text() {
            let t = child.text().unwrap_or("").trim();
            if !t.is_empty() {
                paras.push(t.to_owned());
            }
            continue;
        }
        if !child.is_element() {
            continue;
        }
        match child.tag_name().name() {
            "p" | "h" => {
                let mut s = String::new();
                collect_inline(child, &mut s);
                let s = build::clean(&s, super::MAX_LABEL_BYTES);
                if !s.trim().is_empty() {
                    paras.push(s);
                }
            }
            "list" => {
                for item in child
                    .children()
                    .filter(|n| n.is_element() && n.tag_name().name() == "list-item")
                {
                    let mut s = String::new();
                    collect_inline(item, &mut s);
                    let s = build::clean(&s, super::MAX_LABEL_BYTES);
                    if !s.trim().is_empty() {
                        paras.push(format!("- {}", s.replace('\n', " ")));
                    }
                }
            }
            "annotation" | "notes" => {}
            _ => collect_blocks(child, paras),
        }
    }
}

fn collect_inline(node: roxmltree::Node<'_, '_>, out: &mut String) {
    for child in node.children() {
        if child.is_text() {
            out.push_str(child.text().unwrap_or(""));
            continue;
        }
        if !child.is_element() {
            continue;
        }
        match child.tag_name().name() {
            "s" => {
                let count = opc::attr(child, "c")
                    .and_then(|v| v.parse::<usize>().ok())
                    .unwrap_or(1)
                    .clamp(1, 256);
                for _ in 0..count {
                    out.push(' ');
                }
            }
            "tab" => out.push('\t'),
            "line-break" => out.push('\n'),
            "annotation" | "note" => {}
            _ => collect_inline(child, out),
        }
    }
}

/// Parses the translate and rotate functions of an ODF `draw:transform` value. Returns
/// `(translate_x, translate_y, rotation_degrees)`. Scaling and skew are ignored with `None`.
pub fn parse_transform(value: &str) -> Option<(f32, f32, f32)> {
    let mut tx = 0.0_f32;
    let mut ty = 0.0_f32;
    let mut rot = 0.0_f32;
    let mut rest = value.trim();
    let mut any = false;
    while !rest.is_empty() {
        let open = rest.find('(')?;
        let name = rest[..open].trim();
        let close = rest[open + 1..].find(')')? + open + 1;
        let args = &rest[open + 1..close];
        let parts: Vec<&str> = args
            .split([',', ' '])
            .filter(|s| !s.trim().is_empty())
            .collect();
        match name {
            "translate" => {
                if let Some(x) = parts.first().and_then(|p| length(p)) {
                    tx += x;
                    any = true;
                }
                if let Some(y) = parts.get(1).and_then(|p| length(p)) {
                    ty += y;
                    any = true;
                }
            }
            "rotate" => {
                if let Some(a) = parts
                    .first()
                    .and_then(|p| p.trim().trim_end_matches("deg").parse::<f32>().ok())
                    .filter(|v| v.is_finite())
                {
                    rot += a;
                    rot = rot.rem_euclid(360.0);
                    any = true;
                }
            }
            _ => {}
        }
        rest = rest[close + 1..].trim_start();
    }
    any.then_some((tx, ty, rot))
}

/// Validates the ODF mimetype and manifest: encrypted packages are refused and manifest paths
/// may not escape the package. Returns manifest media types keyed by full path.
pub fn check_package(
    package: &Package<'_>,
    expected_mime: &str,
) -> Result<HashMap<String, String>, ReadError> {
    if let Some(mime) = package.text("mimetype")?
        && mime.trim() != expected_mime
    {
        return Err(ReadError::new(
            "wrong_format",
            format!("the package mimetype is {}", mime.trim()),
        ));
    }
    let mut media = HashMap::new();
    let Some(manifest) = package.text("META-INF/manifest.xml")? else {
        return Ok(media);
    };
    let doc = opc::parse_xml(&manifest)?;
    for node in doc.descendants().filter(|n| n.is_element()) {
        match node.tag_name().name() {
            "encryption-data" => {
                return Err(ReadError::new(
                    "unsupported_protection",
                    "encrypted ODF packages are not supported",
                ));
            }
            "file-entry" => {
                let Some(path) = opc::attr(node, "full-path") else {
                    continue;
                };
                let path = path.trim_start_matches('/');
                if path.is_empty() {
                    continue;
                }
                if path.split('/').any(|seg| seg == ".." || seg.is_empty())
                    || path.starts_with('/')
                    || path.contains(['\\', '\0'])
                {
                    return Err(ReadError::new(
                        "path_escape",
                        "a manifest entry is not a normal package path",
                    ));
                }
                if let Some(mt) = opc::attr(node, "media-type") {
                    media.insert(path.to_owned(), mt.to_owned());
                }
            }
            _ => {}
        }
    }
    Ok(media)
}

/// Resolves an internal ODF `xlink:href` against `content.xml`. Only package-local hrefs are
/// accepted; URLs and schemes return `None`.
pub fn local_href(href: &str) -> Option<String> {
    let href = href.trim();
    if href.is_empty()
        || href.starts_with('#')
        || href.contains(':')
        || href.contains('\\')
        || href.starts_with("//")
    {
        return None;
    }
    opc::resolve("content.xml", href).ok()
}
