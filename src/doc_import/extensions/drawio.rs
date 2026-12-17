//! X41: draw.io and mxGraph XML. One scene per diagram tab. Cells become native shapes, edges
//! become bound arrows, and nested coordinates are flattened to diagram space. Compressed bodies
//! (base64 of raw deflate of percent-encoded XML, or plain percent-encoding) are decoded with a
//! bounded inflate. Connectors bind only to cells of their own tab.

use super::build::{self, Out};
use super::markup;
use super::opc;
use super::{MAX_DEPTH, MAX_PART_BYTES, Options, ReadError, ReadUnit, UnitKind};
use crate::scene::{Align, Arrowhead, Bindings, Dash, Font, Route};
use base64::Engine;
use std::collections::{HashMap, HashSet};

/// The largest decoded diagram body.
const INFLATE_LIMIT: usize = MAX_PART_BYTES;

/// Shape kinds a draw.io style maps onto natively. Anything else becomes a rectangle and is
/// reported.
const NATIVE_SHAPES: &[&str] = &[
    "rect",
    "rectangle",
    "ellipse",
    "rhombus",
    "text",
    "cylinder",
];

pub fn read(text: &str, options: &Options) -> Result<Vec<ReadUnit>, ReadError> {
    let doc = opc::parse_xml(text)?;
    let root = doc.root_element();
    // (name, key, model XML or the decoding error)
    let mut models: Vec<(String, String, Result<String, ReadError>)> = Vec::new();
    match root.tag_name().name() {
        "mxfile" => {
            for (index, diagram) in opc::kids(root, "diagram").into_iter().enumerate() {
                let name = opc::attr(diagram, "name")
                    .map(str::to_owned)
                    .unwrap_or_else(|| format!("Page {}", index + 1));
                let key = opc::attr(diagram, "id")
                    .map(str::to_owned)
                    .unwrap_or_else(|| format!("diagram-{}", index + 1));
                let model = match opc::kid(diagram, "mxGraphModel") {
                    Some(model) => Ok(text[model.range()].to_owned()),
                    None => decode_body(&opc::text_of(diagram)),
                };
                models.push((name, key, model));
            }
        }
        "mxGraphModel" => models.push((
            "Page-1".into(),
            "page-1".into(),
            Ok(text[root.range()].to_owned()),
        )),
        _ => {
            return Err(ReadError::new(
                "not_drawio",
                "the XML root is neither mxfile nor mxGraphModel",
            ));
        }
    }
    let mut units = Vec::with_capacity(models.len());
    for (index, (name, key, model)) in models.into_iter().enumerate() {
        let ordinal = index as u32 + 1;
        let unit = match model.and_then(|xml| read_model(&xml, &key, options)) {
            Ok(mut unit) => {
                unit.name = name;
                unit.ordinal = ordinal;
                unit
            }
            Err(e) => {
                let mut out = Out::new("x41", &key);
                out.warn("diagram_unreadable", e.message.clone());
                out.unit(&key, ordinal, &name, UnitKind::Scene, None)
            }
        };
        units.push(unit);
    }
    Ok(units)
}

/// The XML of one diagram body. Plain XML passes through; otherwise the body is base64 of raw
/// deflate of percent-encoded XML, or percent-encoded XML itself.
fn decode_body(body: &str) -> Result<String, ReadError> {
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return Err(ReadError::new("diagram_empty", "the diagram has no body"));
    }
    if trimmed.starts_with('<') {
        return Ok(trimmed.to_owned());
    }
    let compact: String = trimmed
        .chars()
        .filter(|c| !c.is_ascii_whitespace())
        .collect();
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(compact.as_bytes())
        .or_else(|_| base64::engine::general_purpose::URL_SAFE.decode(compact.as_bytes()));
    if let Ok(bytes) = bytes
        && let Ok(inflated) =
            miniz_oxide::inflate::decompress_to_vec_with_limit(&bytes, INFLATE_LIMIT)
        && let Ok(xml) = String::from_utf8(inflated)
    {
        let decoded = opc::percent_decode(&xml);
        if decoded.trim_start().starts_with('<') {
            return Ok(decoded);
        }
    }
    let decoded = opc::percent_decode(trimmed);
    if decoded.trim_start().starts_with('<') {
        return Ok(decoded);
    }
    Err(ReadError::new(
        "diagram_unreadable",
        "the diagram body is neither XML nor a draw.io encoding",
    ))
}

/// One cell, read into owned form so the XML tree can be dropped.
#[derive(Clone, Debug, Default)]
struct Raw {
    id: String,
    parent: Option<String>,
    style: HashMap<String, String>,
    label: Option<String>,
    vertex: bool,
    edge: bool,
    visible: bool,
    /// x, y, width, height from `mxGeometry`.
    geom: Option<[f32; 4]>,
    /// Waypoints from `Array as="points"`, relative to the parent frame.
    points: Vec<[f32; 2]>,
    source_pt: Option<[f32; 2]>,
    target_pt: Option<[f32; 2]>,
    source: Option<String>,
    target: Option<String>,
}

fn parse_style(style: &str) -> HashMap<String, String> {
    style
        .split(';')
        .filter(|s| !s.is_empty())
        .map(|item| match item.split_once('=') {
            Some((k, v)) => (k.trim().to_owned(), v.trim().to_owned()),
            None => (item.trim().to_owned(), "1".to_owned()),
        })
        .collect()
}

fn num(map: &HashMap<String, String>, key: &str) -> Option<f32> {
    map.get(key)?.parse::<f32>().ok().filter(|v| v.is_finite())
}

fn flag(map: &HashMap<String, String>, key: &str) -> bool {
    map.get(key).is_some_and(|v| v == "1" || v == "true")
}

fn point(node: roxmltree::Node<'_, '_>) -> Option<[f32; 2]> {
    let x = opc::attr(node, "x")?.parse::<f32>().ok()?;
    let y = opc::attr(node, "y")?.parse::<f32>().ok()?;
    (x.is_finite() && y.is_finite()).then_some([x, y])
}

fn read_cells(xml: &str) -> Result<Vec<Raw>, ReadError> {
    let doc = opc::parse_xml(xml)?;
    let mut cells = Vec::new();
    for node in doc.descendants().filter(|n| n.is_element()) {
        if node.tag_name().name() != "mxCell" {
            continue;
        }
        let Some(id) = opc::attr(node, "id").map(str::to_owned) else {
            continue;
        };
        let style = parse_style(opc::attr(node, "style").unwrap_or(""));
        let mut raw = Raw {
            id,
            parent: opc::attr(node, "parent").map(str::to_owned),
            style,
            label: opc::attr(node, "value").map(str::to_owned),
            vertex: opc::attr(node, "vertex") == Some("1"),
            edge: opc::attr(node, "edge") == Some("1"),
            visible: opc::attr(node, "visible") != Some("0"),
            source: opc::attr(node, "source").map(str::to_owned),
            target: opc::attr(node, "target").map(str::to_owned),
            ..Raw::default()
        };
        // A label carried by an enclosing <object> element.
        if raw.label.is_none()
            && let Some(parent) = node.parent_element()
            && parent.tag_name().name() == "object"
        {
            raw.label = opc::attr(parent, "label").map(str::to_owned);
        }
        if let Some(geometry) = opc::kid(node, "mxGeometry") {
            let x = opc::attr(geometry, "x").and_then(|v| v.parse::<f32>().ok());
            let y = opc::attr(geometry, "y").and_then(|v| v.parse::<f32>().ok());
            let w = opc::attr(geometry, "width").and_then(|v| v.parse::<f32>().ok());
            let h = opc::attr(geometry, "height").and_then(|v| v.parse::<f32>().ok());
            if let (Some(w), Some(h)) = (w, h) {
                raw.geom = Some([x.unwrap_or(0.0), y.unwrap_or(0.0), w, h]);
            } else if x.is_some() || y.is_some() {
                raw.geom = Some([x.unwrap_or(0.0), y.unwrap_or(0.0), 0.0, 0.0]);
            }
            for array in opc::kids(geometry, "Array") {
                if opc::attr(array, "as") == Some("points") {
                    raw.points = opc::kids(array, "mxPoint")
                        .into_iter()
                        .filter_map(point)
                        .take(10_000)
                        .collect();
                }
            }
            for p in opc::kids(geometry, "mxPoint") {
                match opc::attr(p, "as") {
                    Some("sourcePoint") => raw.source_pt = point(p),
                    Some("targetPoint") => raw.target_pt = point(p),
                    _ => {}
                }
            }
        }
        cells.push(raw);
    }
    Ok(cells)
}

/// The chain of a cell's ancestors, starting at `id`, stopping at a cycle or the root.
fn chain(id: &str, cells: &HashMap<&str, &Raw>) -> Result<Vec<String>, ReadError> {
    let mut out: Vec<String> = Vec::new();
    let mut cur = Some(id.to_owned());
    while let Some(c) = cur {
        if out.len() > MAX_DEPTH {
            return Err(ReadError::new(
                "too_deep",
                "the diagram nests deeper than 128 levels",
            ));
        }
        if out.contains(&c) {
            break;
        }
        match cells.get(c.as_str()) {
            Some(raw) => {
                cur = raw.parent.clone();
                out.push(c);
            }
            None => break,
        }
    }
    Ok(out)
}

/// The diagram-space origin of a parent frame: the sum of its geometry offsets up the chain.
fn frame_origin(parent: Option<&str>, cells: &HashMap<&str, &Raw>) -> Result<[f32; 2], ReadError> {
    let Some(parent) = parent else {
        return Ok([0.0, 0.0]);
    };
    let mut origin = [0.0_f32, 0.0_f32];
    for id in chain(parent, cells)? {
        if let Some([x, y, _, _]) = cells[id.as_str()].geom {
            origin[0] += x;
            origin[1] += y;
        }
    }
    Ok(origin)
}

fn hidden(id: &str, cells: &HashMap<&str, &Raw>) -> Result<bool, ReadError> {
    for c in chain(id, cells)? {
        if !cells[c.as_str()].visible {
            return Ok(true);
        }
    }
    Ok(false)
}

fn read_model(xml: &str, key: &str, options: &Options) -> Result<ReadUnit, ReadError> {
    let cells = read_cells(xml)?;
    let mut out = Out::new("x41", key);
    let mut by_id: HashMap<&str, &Raw> = HashMap::new();
    for raw in &cells {
        if by_id.insert(raw.id.as_str(), raw).is_some() {
            out.warn("duplicate_cell_id", format!("cell id {} repeats", raw.id));
        }
    }
    // Drawing order is the document order of the cells: later cells draw on top.
    let mut element_of: HashMap<String, usize> = HashMap::new();
    let mut bind: Vec<(usize, Option<String>, Option<String>)> = Vec::new();
    let mut container_of_child: Vec<(usize, String)> = Vec::new();
    let mut group_of: Vec<(usize, String)> = Vec::new();
    let mut containers: HashSet<String> = HashSet::new();
    let mut hidden_count = 0_u32;

    for raw in &cells {
        if !raw.vertex && !raw.edge {
            continue;
        }
        if !options.include_hidden && hidden(&raw.id, &by_id)? {
            hidden_count += 1;
            continue;
        }
        let frame = frame_origin(raw.parent.as_deref(), &by_id)?;
        let parent_is_container = raw
            .parent
            .as_deref()
            .and_then(|p| by_id.get(p))
            .is_some_and(|p| p.vertex && is_container(&p.style));
        if raw.vertex {
            let Some([gx, gy, gw, gh]) = raw.geom else {
                out.warn(
                    "vertex_without_geometry",
                    format!("cell {} has no geometry", raw.id),
                );
                continue;
            };
            let rect = [frame[0] + gx, frame[1] + gy, gw.max(0.0), gh.max(0.0)];
            let kind = vertex_kind(&raw.style, &mut out);
            let kind = if is_container(&raw.style) {
                "frame"
            } else {
                kind
            };
            let id_before = out.elements.len();
            let e = out.push(kind, rect)?;
            apply_vertex_style(e, raw);
            let index = id_before;
            if is_container(&raw.style) {
                containers.insert(raw.id.clone());
            }
            element_of.insert(raw.id.clone(), index);
            if parent_is_container && let Some(parent) = raw.parent.clone() {
                container_of_child.push((index, parent));
            } else if let Some(parent) = raw.parent.as_deref()
                && by_id.get(parent).is_some_and(|p| p.vertex)
            {
                group_of.push((index, parent.to_owned()));
            }
            if let Some(html) = raw.style.get("html")
                && html == "1"
                && raw.label.as_deref().is_some_and(|l| l.contains('<'))
            {
                out.warn(
                    "html_label_flattened",
                    "an HTML label was reduced to plain text",
                );
            }
        } else if raw.edge {
            let source_known = raw.source.as_deref().filter(|s| by_id.contains_key(s));
            let target_known = raw.target.as_deref().filter(|t| by_id.contains_key(t));
            if raw.source.is_some() && source_known.is_none()
                || raw.target.is_some() && target_known.is_none()
            {
                out.warn(
                    "unbound_edge",
                    format!("edge {} has an unknown end", raw.id),
                );
            }
            let frame = frame_origin(raw.parent.as_deref(), &by_id)?;
            let mut pts: Vec<[f32; 2]> = Vec::new();
            let mut start = match (raw.source_pt, source_known.and_then(|s| by_id.get(s))) {
                (Some(p), _) => Some([frame[0] + p[0], frame[1] + p[1]]),
                (None, Some(s)) => center(s, &by_id)?,
                _ => None,
            };
            let mut end = match (raw.target_pt, target_known.and_then(|t| by_id.get(t))) {
                (Some(p), _) => Some([frame[0] + p[0], frame[1] + p[1]]),
                (None, Some(t)) => center(t, &by_id)?,
                _ => None,
            };
            // Keep an edge whose other end is missing or in another tab as an unbound arrow:
            // synthesize a short stub from the known end instead of dropping the connector.
            if start.is_none()
                && let Some(e) = end
            {
                start = Some([e[0] - 100.0, e[1]]);
            }
            if end.is_none()
                && let Some(s) = start
            {
                end = Some([s[0] + 100.0, s[1]]);
            }
            if let Some(s) = start {
                pts.push(s);
            }
            pts.extend(
                raw.points
                    .iter()
                    .map(|p| [frame[0] + p[0], frame[1] + p[1]]),
            );
            if let Some(e) = end {
                pts.push(e);
            }
            if pts.len() < 2 {
                out.warn("empty_edge", format!("edge {} has no two ends", raw.id));
                continue;
            }
            let index = out.elements.len();
            let e = path_element(&mut out, "arrow", &pts)?;
            apply_edge_style(e, raw);
            element_of.insert(raw.id.clone(), index);
            bind.push((
                index,
                source_known.map(str::to_owned),
                target_known.map(str::to_owned),
            ));
        }
    }

    // Second pass: connectors bind to the vertices of this tab, once every element exists.
    for (index, source, target) in bind {
        let start_id = source.and_then(|s| element_of.get(&s).map(|i| out.elements[*i].id.clone()));
        let end_id = target.and_then(|t| element_of.get(&t).map(|i| out.elements[*i].id.clone()));
        if start_id.is_some() || end_id.is_some() {
            out.elements[index].bindings = Some(Bindings {
                start_id,
                end_id,
                ..Bindings::default()
            });
        }
    }
    for (child, parent) in container_of_child {
        if let Some(i) = element_of.get(&parent) {
            let id = out.elements[*i].id.clone();
            out.elements[child].parent = Some(id);
        }
    }
    for (child, parent) in group_of {
        let group = format!("x41-grp-{}", build::sanitize_key(&parent));
        out.elements[child].group = Some(group.clone());
        if let Some(i) = element_of.get(&parent) {
            out.elements[*i].group = Some(group);
        }
    }
    if hidden_count > 0 {
        out.warn(
            "hidden_cells",
            format!("{hidden_count} hidden cells were left out"),
        );
    }

    let mut size = [0.0_f32, 0.0_f32];
    for e in &out.elements {
        size[0] = size[0].max(e.x + e.w);
        size[1] = size[1].max(e.y + e.h);
    }
    let size = (size[0] > 0.0 && size[1] > 0.0).then_some(size);
    Ok(out.unit(key, 1, key, UnitKind::Scene, size))
}

fn is_container(style: &HashMap<String, String>) -> bool {
    flag(style, "container") || style.contains_key("swimlane")
}

fn center(raw: &Raw, cells: &HashMap<&str, &Raw>) -> Result<Option<[f32; 2]>, ReadError> {
    let Some([x, y, w, h]) = raw.geom else {
        return Ok(None);
    };
    let frame = frame_origin(raw.parent.as_deref(), cells)?;
    Ok(Some([frame[0] + x + w / 2.0, frame[1] + y + h / 2.0]))
}

/// The native kind for a vertex style. Shapes outside the native set become rectangles.
fn vertex_kind(style: &HashMap<String, String>, out: &mut Out) -> &'static str {
    let fill = style.get("fillColor").map(String::as_str);
    let stroke = style.get("strokeColor").map(String::as_str);
    let plain_text = flag(style, "text") && fill == Some("none") && stroke == Some("none");
    if plain_text {
        return "text";
    }
    match style.get("shape").map(String::as_str) {
        None | Some("rect") | Some("rectangle") => "rect",
        Some("ellipse") => "ellipse",
        Some("rhombus") => "diamond",
        Some("cylinder") => "database",
        Some(other) => {
            if !NATIVE_SHAPES.contains(&other) {
                out.warn(
                    "approximated_shape",
                    format!("shape {other} is drawn as a rectangle"),
                );
            }
            "rect"
        }
    }
}

fn apply_vertex_style(e: &mut crate::scene::Element, raw: &Raw) {
    let s = &raw.style;
    e.style.fill = s
        .get("fillColor")
        .and_then(|v| build::colour(v))
        .unwrap_or_else(|| "#ffffff".into());
    e.style.stroke = s
        .get("strokeColor")
        .and_then(|v| build::colour(v))
        .unwrap_or_else(|| "#000000".into());
    if let Some(w) = num(s, "strokeWidth") {
        e.style.stroke_width = w.clamp(0.0, 100.0);
    }
    e.style.corner_radius = if flag(s, "rounded") { 10.0 } else { 0.0 };
    if let Some(o) = num(s, "opacity") {
        e.style.opacity = (o / 100.0).clamp(0.0, 1.0);
    }
    if let Some(r) = num(s, "rotation") {
        e.rotation = r.rem_euclid(360.0);
    }
    if flag(s, "dashed") {
        e.style.dash = Dash::Dashed;
    }
    if let Some(size) = num(s, "fontSize") {
        e.style.font_size = Some(size.clamp(1.0, 2_000.0));
    }
    if let Some(color) = s.get("fontColor").and_then(|v| build::colour(v)) {
        e.style.text_color = Some(color);
    }
    e.style.align = match s.get("align").map(String::as_str) {
        Some("left") => Some(Align::Left),
        Some("right") => Some(Align::Right),
        Some("center") => Some(Align::Center),
        _ => None,
    };
    if s.get("fontFamily")
        .is_some_and(|f| f.contains("Courier") || f.contains("mono"))
    {
        e.style.font = Some(Font::Mono);
    }
    e.label = label_of(raw);
}

fn apply_edge_style(e: &mut crate::scene::Element, raw: &Raw) {
    let s = &raw.style;
    e.style.stroke = s
        .get("strokeColor")
        .and_then(|v| build::colour(v))
        .unwrap_or_else(|| "auto".into());
    if let Some(w) = num(s, "strokeWidth") {
        e.style.stroke_width = w.clamp(0.0, 100.0);
    }
    if flag(s, "dashed") {
        e.style.dash = Dash::Dashed;
    }
    e.style.route = if s
        .get("edgeStyle")
        .is_some_and(|v| v.contains("orthogonal") || v.contains("elbow"))
    {
        Route::Elbow
    } else if flag(s, "curved") {
        Route::Curved
    } else {
        Route::Straight
    };
    e.style.arrow_start = arrowhead(s.get("startArrow").map(String::as_str));
    e.style.arrow_end = arrowhead(s.get("endArrow").map(String::as_str));
    e.label = label_of(raw);
}

/// The head drawn for a draw.io arrow name. `none` draws nothing; absence keeps the default.
fn arrowhead(name: Option<&str>) -> Option<Arrowhead> {
    Some(match name? {
        "none" => Arrowhead::None,
        "block" | "blockThin" | "classic" | "classicThin" => Arrowhead::Triangle,
        "open" | "openThin" => Arrowhead::Arrow,
        "oval" => Arrowhead::Dot,
        "diamond" | "diamondThin" => Arrowhead::Diamond,
        "dash" | "cross" => Arrowhead::Bar,
        "ERone" | "ERmandOne" => Arrowhead::ExactlyOne,
        "ERmany" | "ERoneToMany" => Arrowhead::Many,
        "ERzeroToOne" => Arrowhead::ZeroOrOne,
        "ERzeroToMany" => Arrowhead::ZeroOrMany,
        _ => Arrowhead::Arrow,
    })
}

/// The label text of a cell. HTML labels are reduced to plain text, never rendered.
fn label_of(raw: &Raw) -> Option<String> {
    let value = raw.label.as_deref()?;
    let text = if raw.style.get("html").is_some_and(|v| v == "1") {
        markup::plain(value)
    } else {
        build::clean(value, super::MAX_LABEL_BYTES)
    };
    (!text.is_empty()).then_some(text)
}

/// An element of `kind` spanning `points`, with the points stored relative to its origin.
fn path_element<'a>(
    out: &'a mut Out,
    kind: &str,
    points: &[[f32; 2]],
) -> Result<&'a mut crate::scene::Element, ReadError> {
    let mut lo = [f32::MAX, f32::MAX];
    let mut hi = [f32::MIN, f32::MIN];
    for p in points {
        lo = [lo[0].min(p[0]), lo[1].min(p[1])];
        hi = [hi[0].max(p[0]), hi[1].max(p[1])];
    }
    let e = out.push(kind, [lo[0], lo[1], hi[0] - lo[0], hi[1] - lo[1]])?;
    e.points = points
        .iter()
        .map(|p| [build::finite(p[0] - lo[0]), build::finite(p[1] - lo[1])])
        .collect();
    e.style.fill = "transparent".into();
    Ok(e)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_body_passes_through_and_percent_encoding_decodes() {
        let xml = "<mxGraphModel><root/></mxGraphModel>";
        assert_eq!(decode_body(xml).unwrap(), xml);
        let encoded = "%3CmxGraphModel%3E%3Croot%2F%3E%3C%2FmxGraphModel%3E";
        assert_eq!(decode_body(encoded).unwrap(), xml);
    }

    #[test]
    fn style_parser_reads_pairs_and_flags() {
        let s = parse_style("rounded=1;whiteSpace=wrap;html=1;fillColor=#dae8fc;");
        assert_eq!(s.get("rounded").map(String::as_str), Some("1"));
        assert_eq!(s.get("fillColor").map(String::as_str), Some("#dae8fc"));
        assert_eq!(s.get("html").map(String::as_str), Some("1"));
    }

    #[test]
    fn unreadable_body_is_an_error() {
        assert!(decode_body("not a diagram at all").is_err());
    }
}
