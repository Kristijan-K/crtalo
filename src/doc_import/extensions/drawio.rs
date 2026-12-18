//! X41: draw.io and mxGraph XML. One scene per diagram tab. Cells become native shapes, edges
//! become bound arrows, embedded images and custom vector stencils become native shapes or SVG
//! assets, and nested coordinates are flattened to diagram space. Compressed bodies (base64 of
//! raw deflate of percent-encoded XML, or plain percent-encoding) are decoded with a bounded
//! inflate. Connectors bind only to cells of their own tab.

use super::build::{self, Out};
use super::markup;
use super::opc;
use super::{MAX_ASSET_BYTES, MAX_DEPTH, MAX_PART_BYTES, Options, ReadError, ReadUnit, UnitKind};
use crate::scene::{Align, Arrowhead, Bindings, Dash, Font, ImageData, Route};
use base64::Engine;
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;

/// The largest decoded diagram body.
const INFLATE_LIMIT: usize = MAX_PART_BYTES;
/// The largest decoded custom stencil XML.
const STENCIL_INFLATE_LIMIT: usize = 512 * 1024;

/// Shape kinds a draw.io style maps onto natively. Anything else becomes a rectangle and is
/// reported.
const NATIVE_SHAPES: &[&str] = &[
    "rect",
    "rectangle",
    "ellipse",
    "rhombus",
    "text",
    "cylinder",
    "image",
    "umlEntity",
    "umlBoundary",
    "umlControl",
];

pub fn read(text: &str, options: &Options) -> Result<Vec<ReadUnit>, ReadError> {
    let decoded;
    let text = if let Some(xml) = super::decode_drawio_clipboard(text) {
        decoded = xml;
        decoded.as_str()
    } else {
        text
    };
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
    if let Some(xml) = inflate_encoded(trimmed, INFLATE_LIMIT) {
        return Ok(xml);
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

fn inflate_encoded(encoded: &str, limit: usize) -> Option<String> {
    let compact: String = encoded
        .chars()
        .filter(|c| !c.is_ascii_whitespace())
        .collect();
    let bytes = decode_base64(&compact)?;
    let inflated = miniz_oxide::inflate::decompress_to_vec_with_limit(&bytes, limit).ok()?;
    let xml = String::from_utf8(inflated).ok()?;
    let decoded = opc::percent_decode(&xml);
    decoded.trim_start().starts_with('<').then_some(decoded)
}

fn decode_base64(input: &str) -> Option<Vec<u8>> {
    let compact: String = input
        .chars()
        .filter(|c| !c.is_ascii_whitespace())
        .collect();
    base64::engine::general_purpose::STANDARD
        .decode(compact.as_bytes())
        .or_else(|_| base64::engine::general_purpose::STANDARD_NO_PAD.decode(compact.as_bytes()))
        .or_else(|_| base64::engine::general_purpose::URL_SAFE.decode(compact.as_bytes()))
        .or_else(|_| base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(compact.as_bytes()))
        .ok()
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
    /// Whether `mxGeometry` has `relative="1"` (edge labels and relative child anchors).
    relative: bool,
    /// `<mxPoint as="offset"/>` inside `mxGeometry`.
    offset: Option<[f32; 2]>,
    /// Waypoints from `Array as="points"`, relative to the parent frame.
    points: Vec<[f32; 2]>,
    source_pt: Option<[f32; 2]>,
    target_pt: Option<[f32; 2]>,
    source: Option<String>,
    target: Option<String>,
}

/// Parses a semicolon-separated draw.io style string, keeping `data:...;base64,...` URIs intact.
fn parse_style(style: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let mut items = style.split(';').peekable();
    while let Some(item) = items.next() {
        let trimmed = item.trim();
        if trimmed.is_empty() {
            continue;
        }
        match trimmed.split_once('=') {
            Some((k, v)) => {
                let key = k.trim().to_owned();
                let mut value = v.trim().to_owned();
                // Re-join `image=data:image/png;base64,...` where `;base64,...` was split on `;`.
                if key == "image"
                    && value.starts_with("data:")
                    && !value.contains(',')
                    && let Some(next) = items.peek()
                {
                    let next_t = next.trim();
                    if next_t.contains(',') && !next_t.starts_with("image=") {
                        value.push(';');
                        value.push_str(next_t);
                        items.next();
                    }
                }
                map.insert(key, value);
            }
            None => {
                map.insert(trimmed.to_owned(), "1".to_owned());
            }
        }
    }
    map
}

fn num(map: &HashMap<String, String>, key: &str) -> Option<f32> {
    map.get(key)?.parse::<f32>().ok().filter(|v| v.is_finite())
}

fn flag(map: &HashMap<String, String>, key: &str) -> bool {
    map.get(key).is_some_and(|v| v == "1" || v == "true")
}

fn point(node: roxmltree::Node<'_, '_>) -> Option<[f32; 2]> {
    let x = opc::attr(node, "x")
        .and_then(|v| v.parse::<f32>().ok())
        .unwrap_or(0.0);
    let y = opc::attr(node, "y")
        .and_then(|v| v.parse::<f32>().ok())
        .unwrap_or(0.0);
    if opc::attr(node, "x").is_none() && opc::attr(node, "y").is_none() {
        return None;
    }
    (x.is_finite() && y.is_finite()).then_some([x, y])
}

fn read_cells(xml: &str) -> Result<Vec<Raw>, ReadError> {
    let doc = opc::parse_xml(xml)?;
    let mut cells = Vec::new();
    for node in doc.descendants().filter(|n| n.is_element()) {
        if node.tag_name().name() != "mxCell" {
            continue;
        }
        // draw.io wraps tagged/linked/metadata cells in <UserObject> or <object>, placing `id`
        // and `label` on the wrapper rather than on the inner <mxCell>.
        let wrapper = node
            .parent_element()
            .filter(|p| matches!(p.tag_name().name(), "object" | "UserObject"));
        let Some(id) = opc::attr(node, "id")
            .or_else(|| wrapper.and_then(|w| opc::attr(w, "id")))
            .map(str::to_owned)
        else {
            continue;
        };
        let style = parse_style(opc::attr(node, "style").unwrap_or(""));
        let label = opc::attr(node, "value")
            .or_else(|| wrapper.and_then(|w| opc::attr(w, "label")))
            .map(str::to_owned);
        let visible = opc::attr(node, "visible") != Some("0")
            && wrapper.is_none_or(|w| opc::attr(w, "visible") != Some("0"));
        let mut raw = Raw {
            id,
            parent: opc::attr(node, "parent").map(str::to_owned),
            style,
            label,
            vertex: opc::attr(node, "vertex") == Some("1"),
            edge: opc::attr(node, "edge") == Some("1"),
            visible,
            source: opc::attr(node, "source").map(str::to_owned),
            target: opc::attr(node, "target").map(str::to_owned),
            ..Raw::default()
        };
        if let Some(geometry) = opc::kid(node, "mxGeometry") {
            raw.relative = opc::attr(geometry, "relative") == Some("1");
            let x = opc::attr(geometry, "x").and_then(|v| v.parse::<f32>().ok());
            let y = opc::attr(geometry, "y").and_then(|v| v.parse::<f32>().ok());
            let w = opc::attr(geometry, "width").and_then(|v| v.parse::<f32>().ok());
            let h = opc::attr(geometry, "height").and_then(|v| v.parse::<f32>().ok());
            if let (Some(w), Some(h)) = (w, h) {
                raw.geom = Some([x.unwrap_or(0.0), y.unwrap_or(0.0), w, h]);
            } else if x.is_some() || y.is_some() || raw.relative {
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
                    Some("offset") => raw.offset = point(p),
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
        let cell = cells[id.as_str()];
        if !cell.relative
            && let Some([x, y, _, _]) = cell.geom
        {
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

/// Computes the polyline points of an edge in diagram space.
fn compute_edge_points(raw: &Raw, by_id: &HashMap<&str, &Raw>) -> Result<Vec<[f32; 2]>, ReadError> {
    let source_known = raw.source.as_deref().filter(|s| by_id.contains_key(s));
    let target_known = raw.target.as_deref().filter(|t| by_id.contains_key(t));
    let frame = frame_origin(raw.parent.as_deref(), by_id)?;
    let mut pts: Vec<[f32; 2]> = Vec::new();
    let mut start = match (raw.source_pt, source_known.and_then(|s| by_id.get(s))) {
        (Some(p), _) => Some([frame[0] + p[0], frame[1] + p[1]]),
        (None, Some(s)) => center(s, by_id)?,
        _ => None,
    };
    let mut end = match (raw.target_pt, target_known.and_then(|t| by_id.get(t))) {
        (Some(p), _) => Some([frame[0] + p[0], frame[1] + p[1]]),
        (None, Some(t)) => center(t, by_id)?,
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
    for p in &raw.points {
        let pt = [frame[0] + p[0], frame[1] + p[1]];
        if pts
            .last()
            .is_none_or(|prev| (prev[0] - pt[0]).abs() > 0.01 || (prev[1] - pt[1]).abs() > 0.01)
        {
            pts.push(pt);
        }
    }
    if let Some(e) = end
        && pts
            .last()
            .is_none_or(|prev| (prev[0] - e[0]).abs() > 0.01 || (prev[1] - e[1]).abs() > 0.01)
    {
        pts.push(e);
    }
    Ok(pts)
}

/// Evaluates a point along a polyline at normalized parameter `t` in `[0, 1]` and perpendicular
/// distance `perp` (matching mxGraph's `mxGraphView.getPoint` convention).
fn point_along_polyline(pts: &[[f32; 2]], t: f32, perp: f32) -> [f32; 2] {
    if pts.is_empty() {
        return [0.0, 0.0];
    }
    if pts.len() == 1 {
        return pts[0];
    }
    let mut seg_lens = Vec::with_capacity(pts.len() - 1);
    let mut total = 0.0_f32;
    for w in pts.windows(2) {
        let dx = w[1][0] - w[0][0];
        let dy = w[1][1] - w[0][1];
        let len = dx.hypot(dy);
        seg_lens.push((len, dx, dy));
        total += len;
    }
    if total <= 1e-4 {
        return pts[0];
    }
    let target = t.clamp(0.0, 1.0) * total;
    let mut acc = 0.0_f32;
    for (i, &(len, dx, dy)) in seg_lens.iter().enumerate() {
        if acc + len >= target || i + 1 == seg_lens.len() {
            let local = if len > 1e-4 {
                ((target - acc) / len).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let px = pts[i][0] + dx * local;
            let py = pts[i][1] + dy * local;
            if perp.abs() > 1e-4 && len > 1e-4 {
                let nx = -dy / len;
                let ny = dx / len;
                return [px + nx * perp, py + ny * perp];
            }
            return [px, py];
        }
        acc += len;
    }
    *pts.last().unwrap_or(&[0.0, 0.0])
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

    // Pre-compute edge endpoints and polylines so edge-label children can position themselves
    // along their parent edge regardless of XML order, and so invisible wrappers that are bound
    // by an edge are kept.
    let mut edge_endpoints: HashSet<&str> = HashSet::new();
    let mut edge_polylines: HashMap<&str, Vec<[f32; 2]>> = HashMap::new();
    for raw in &cells {
        if raw.edge {
            if let Some(s) = raw.source.as_deref() {
                edge_endpoints.insert(s);
            }
            if let Some(t) = raw.target.as_deref() {
                edge_endpoints.insert(t);
            }
            if options.include_hidden || !hidden(&raw.id, &by_id)? {
                edge_polylines.insert(raw.id.as_str(), compute_edge_points(raw, &by_id)?);
            }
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
        let parent_cell = raw.parent.as_deref().and_then(|p| by_id.get(p)).copied();
        let parent_is_container = parent_cell.is_some_and(|p| p.vertex && is_container(&p.style));

        if raw.vertex {
            let rect = if raw.relative
                && let Some(parent) = parent_cell
                && parent.edge
            {
                let Some(pts) = edge_polylines.get(parent.id.as_str()) else {
                    continue;
                };
                if pts.is_empty() {
                    continue;
                }
                let [gx, gy, gw, gh] = raw.geom.unwrap_or([0.0, 0.0, 0.0, 0.0]);
                let t = (gx + 1.0) * 0.5;
                let anchor = point_along_polyline(pts, t, gy);
                let [ox, oy] = raw.offset.unwrap_or([0.0, 0.0]);
                if gw > 0.0 && gh > 0.0 {
                    [anchor[0] + ox, anchor[1] + oy, gw, gh]
                } else {
                    let text = label_of(raw).unwrap_or_default();
                    let font_size = effective_font_size(raw).unwrap_or(12.0);
                    let est_w = (text.lines().map(|l| l.chars().count()).max().unwrap_or(1) as f32
                        * font_size
                        * 0.6
                        + 12.0)
                        .clamp(24.0, 320.0);
                    let est_h = build::text_height(&text, est_w, font_size).max(font_size * 1.4);
                    [
                        anchor[0] + ox - est_w / 2.0,
                        anchor[1] + oy - est_h / 2.0,
                        est_w,
                        est_h,
                    ]
                }
            } else {
                let Some([gx, gy, gw, gh]) = raw.geom else {
                    out.warn(
                        "vertex_without_geometry",
                        format!("cell {} has no geometry", raw.id),
                    );
                    continue;
                };
                let frame = frame_origin(raw.parent.as_deref(), &by_id)?;
                [frame[0] + gx, frame[1] + gy, gw.max(0.0), gh.max(0.0)]
            };

            let pushed_index = emit_vertex(&mut out, raw, rect, edge_endpoints.contains(raw.id.as_str()))?;
            if let Some(index) = pushed_index {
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
            let pts = edge_polylines
                .get(raw.id.as_str())
                .cloned()
                .unwrap_or_default();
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

/// Emits one vertex cell as an image, decoded stencil, native shape, or skips purely invisible
/// wrapper boxes. Returns the index of the primary emitted element, if any.
fn emit_vertex(
    out: &mut Out,
    raw: &Raw,
    rect: [f32; 4],
    is_edge_endpoint: bool,
) -> Result<Option<usize>, ReadError> {
    let label = label_of(raw);

    // 1. Embedded image (`image=data:image/...` or external URL).
    if let Some(uri) = raw.style.get("image").map(String::as_str) {
        let trimmed = uri.trim();
        if trimmed.starts_with("data:") {
            if let Some((asset, natural)) = decode_data_image(out, trimmed) {
                let index = out.elements.len();
                let e = out.push("image", rect)?;
                e.style.fill = "transparent".into();
                e.style.stroke = "transparent".into();
                if let Some(o) = num(&raw.style, "opacity") {
                    e.style.opacity = (o / 100.0).clamp(0.0, 1.0);
                }
                if let Some(r) = num(&raw.style, "rotation") {
                    e.rotation = r.rem_euclid(360.0);
                }
                e.image = Some(ImageData {
                    asset,
                    natural,
                    alt: label.clone(),
                    ..ImageData::default()
                });
                return Ok(Some(index));
            }
        } else if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
            out.warn(
                "external_image_skipped",
                "an external draw.io image URL was skipped",
            );
            if label.is_none() && !is_edge_endpoint {
                return Ok(None);
            }
        }
    }

    // 2. Custom compressed vector stencil (`shape=stencil(...)`).
    if let Some(stencil_b64) = raw
        .style
        .get("shape")
        .and_then(|s| s.strip_prefix("stencil("))
        .and_then(|s| s.strip_suffix(')'))
        && rect[2] > 0.0
        && rect[3] > 0.0
        && let Some(emitted) = emit_stencil(out, raw, rect, stencil_b64, label.as_deref())?
    {
        return Ok(emitted);
    }

    // 3. Regular native shape / text / container.
    let (fill, stroke) = resolve_vertex_colors(&raw.style);
    let container = is_container(&raw.style);
    if !container
        && !is_edge_endpoint
        && label.is_none()
        && fill == "transparent"
        && stroke == "transparent"
    {
        return Ok(None);
    }

    let kind = if container {
        "frame"
    } else {
        vertex_kind(&raw.style, &fill, &stroke, out)
    };
    let rect = fit_label_rect(kind, raw, label.as_deref(), rect);
    let index = out.elements.len();
    let e = out.push(kind, rect)?;
    apply_vertex_style(e, raw, fill, stroke, label);
    Ok(Some(index))
}

/// Ensures text boxes and edge-label pills are large enough for Crtalo's text placer (`LINE = 1.3`,
/// and up to 16 px horizontal inset on `"rect"` shapes) so tight draw.io boxes never drop or
/// truncate their labels.
fn fit_label_rect(kind: &str, raw: &Raw, label: Option<&str>, rect: [f32; 4]) -> [f32; 4] {
    let Some(text) = label else {
        return rect;
    };
    if !flag(&raw.style, "text") {
        return rect;
    }
    let font_size = effective_font_size(raw).unwrap_or(14.0).clamp(1.0, 2_000.0);
    let line_h = font_size * 1.3;
    let lines = text.lines().count().max(1) as f32;
    let [x, y, w, h] = rect;
    if kind == "rect" {
        // Edge-label pill (`labelBackgroundColor`): Crtalo's rect text room subtracts up to 16 px
        // horizontally and 8 px vertically, so expand symmetrically around the original centre.
        let max_chars = text
            .lines()
            .map(|l| l.chars().count())
            .max()
            .unwrap_or(1) as f32;
        let min_w = (max_chars * font_size * 0.65 + 24.0).min(480.0);
        let new_w = (w + 18.0).max(min_w);
        let new_h = h.max(lines * line_h + 10.0);
        let dx = (new_w - w) * 0.5;
        let dy = (new_h - h) * 0.5;
        [x - dx, y - dy, new_w, new_h]
    } else if kind == "text" {
        // Plain text box: keep draw.io's width so card titles still wrap inside their card, and
        // ensure enough height for Crtalo's `1.3` line height so wrapped lines are not clipped.
        let est_lines = text
            .lines()
            .map(|l| {
                let lw = l.chars().count().max(1) as f32 * font_size * 0.56;
                if w > 0.0 {
                    (lw / w).ceil().max(1.0)
                } else {
                    1.0
                }
            })
            .sum::<f32>()
            .max(lines);
        let new_h = h.max(est_lines * line_h + 2.0);
        [x, y, w, new_h]
    } else {
        rect
    }
}

fn decode_data_image(out: &mut Out, uri: &str) -> Option<(String, [f32; 2])> {
    let rest = uri.strip_prefix("data:")?;
    let (meta, payload) = rest.split_once(',')?;
    let meta_lower = meta.to_ascii_lowercase();
    if !meta_lower.starts_with("image/") {
        out.warn("unsupported_image", "non-image data URI skipped");
        return None;
    }
    if payload.len() > MAX_ASSET_BYTES.saturating_mul(2) {
        out.warn("asset_too_large", "an embedded image exceeds 32 MiB");
        return None;
    }
    if meta_lower.contains("svg+xml") {
        let bytes = if meta_lower.contains(";base64")
            || (!payload.trim_start().starts_with('<') && !payload.trim_start().starts_with('%'))
        {
            decode_base64(payload)?
        } else {
            opc::percent_decode(payload).into_bytes()
        };
        return out.svg_asset(&bytes);
    }
    // draw.io omits `;base64` on raster data URIs (`data:image/png,iVBOR...`).
    let bytes = decode_base64(payload)?;
    out.asset(&bytes)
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

/// Resolves effective fill and stroke colours, honouring `fillOpacity=0`, `strokeOpacity=0`,
/// `strokeWidth=0`, `group` and `text` transparent defaults, and `labelBackgroundColor`.
fn resolve_vertex_colors(s: &HashMap<String, String>) -> (String, String) {
    let is_text = flag(s, "text");
    let is_group = flag(s, "group");
    let default_transparent = is_text || is_group;

    let mut fill = s
        .get("fillColor")
        .and_then(|v| build::colour(v))
        .unwrap_or_else(|| {
            if default_transparent {
                "transparent".into()
            } else {
                "#ffffff".into()
            }
        });
    if num(s, "fillOpacity").is_some_and(|o| o <= 0.0) {
        fill = "transparent".into();
    }
    // Edge labels and annotated text cells carry a pill fill in `labelBackgroundColor`.
    if fill == "transparent"
        && is_text
        && let Some(bg) = s
            .get("labelBackgroundColor")
            .and_then(|v| build::colour(v))
            .filter(|c| c != "transparent" && c != "auto")
    {
        fill = bg;
    }

    let mut stroke = s
        .get("strokeColor")
        .and_then(|v| build::colour(v))
        .unwrap_or_else(|| {
            if default_transparent {
                "transparent".into()
            } else if fill == "transparent" {
                "auto".into()
            } else {
                "#000000".into()
            }
        });
    if fill == "transparent" && stroke.eq_ignore_ascii_case("#000000") {
        stroke = "auto".into();
    }
    if num(s, "strokeOpacity").is_some_and(|o| o <= 0.0)
        || num(s, "strokeWidth").is_some_and(|w| w <= 0.0)
    {
        stroke = "transparent".into();
    }
    (fill, stroke)
}

/// The native kind for a vertex style. Shapes outside the native set become rectangles.
fn vertex_kind(
    style: &HashMap<String, String>,
    fill: &str,
    stroke: &str,
    out: &mut Out,
) -> &'static str {
    if flag(style, "text") && fill == "transparent" && stroke == "transparent" {
        return "text";
    }
    match style.get("shape").map(String::as_str) {
        Some("rect") | Some("rectangle") => "rect",
        Some("ellipse") | Some("umlEntity") | Some("umlBoundary") | Some("umlControl") => "ellipse",
        Some("rhombus") => "diamond",
        Some("cylinder") => "database",
        None => {
            if flag(style, "ellipse") {
                "ellipse"
            } else if flag(style, "rhombus") {
                "diamond"
            } else if flag(style, "cylinder") {
                "database"
            } else {
                "rect"
            }
        }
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

fn apply_vertex_style(
    e: &mut crate::scene::Element,
    raw: &Raw,
    fill: String,
    stroke: String,
    label: Option<String>,
) {
    let s = &raw.style;
    e.style.fill = fill;
    e.style.stroke = stroke;
    if let Some(w) = num(s, "strokeWidth") {
        e.style.stroke_width = w.clamp(0.0, 100.0);
    }
    if flag(s, "rounded") {
        e.style.corner_radius = if flag(s, "text") { 4.0 } else { 10.0 };
    } else {
        e.style.corner_radius = 0.0;
    }
    if let Some(o) = num(s, "opacity") {
        e.style.opacity = (o / 100.0).clamp(0.0, 1.0);
    }
    if let Some(r) = num(s, "rotation") {
        e.rotation = r.rem_euclid(360.0);
    }
    if flag(s, "dashed") {
        e.style.dash = Dash::Dashed;
    }
    apply_text_style(e, raw, label);
}

fn apply_text_style(e: &mut crate::scene::Element, raw: &Raw, label: Option<String>) {
    let s = &raw.style;
    let html = raw
        .label
        .as_deref()
        .map(extract_html_style)
        .unwrap_or_default();
    if let Some(size) = num(s, "fontSize").or(html.font_size) {
        e.style.font_size = Some(size.clamp(1.0, 2_000.0));
    }
    if let Some(color) = s
        .get("fontColor")
        .and_then(|v| build::colour(v))
        .or(html.color)
    {
        if e.style.fill == "transparent" && color.eq_ignore_ascii_case("#000000") {
            e.style.text_color = None;
        } else {
            e.style.text_color = Some(color);
        }
    }
    e.style.align = match s.get("align").map(String::as_str) {
        Some("left") => Some(Align::Left),
        Some("right") => Some(Align::Right),
        Some("center") => Some(Align::Center),
        _ => html.align,
    };
    if s.get("fontFamily")
        .is_some_and(|f| f.contains("Courier") || f.contains("mono"))
    {
        e.style.font = Some(Font::Mono);
    }
    e.label = label;
}

fn effective_font_size(raw: &Raw) -> Option<f32> {
    num(&raw.style, "fontSize")
        .or_else(|| raw.label.as_deref().and_then(|l| extract_html_style(l).font_size))
}

#[derive(Default)]
struct HtmlTextStyle {
    font_size: Option<f32>,
    color: Option<String>,
    align: Option<Align>,
}

/// Extracts `font-size`, `color` and `text-align` from inline HTML tags (such as Visio-exported
/// `<div style="font-size: 1px"><p style="text-align:left"><font style="font-size:12px;color:#000">`)
/// when the cell's draw.io style omits them.
fn extract_html_style(html: &str) -> HtmlTextStyle {
    let mut out = HtmlTextStyle::default();
    if !html.contains('<') {
        return out;
    }
    let mut rest = html;
    while let Some(open) = rest.find('<') {
        rest = &rest[open + 1..];
        let Some(close) = rest.find('>') else {
            break;
        };
        let tag = &rest[..close];
        rest = &rest[close + 1..];
        if tag.starts_with('/') || tag.starts_with('!') {
            continue;
        }
        if let Some(style_val) = html_attr(tag, "style") {
            for decl in style_val.split(';') {
                let Some((k, v)) = decl.split_once(':') else {
                    continue;
                };
                let k = k.trim().to_ascii_lowercase();
                let v = v.trim();
                match k.as_str() {
                    "font-size" => {
                        if let Some(px) = parse_css_px(v)
                            && px > 2.0
                        {
                            out.font_size = Some(px);
                        }
                    }
                    "color" => {
                        if let Some(c) = build::colour(v) {
                            out.color = Some(c);
                        }
                    }
                    "text-align" => match v.to_ascii_lowercase().as_str() {
                        "left" | "start" => out.align = Some(Align::Left),
                        "right" | "end" => out.align = Some(Align::Right),
                        "center" => out.align = Some(Align::Center),
                        _ => {}
                    },
                    _ => {}
                }
            }
        }
        if let Some(color_attr) = html_attr(tag, "color")
            && let Some(c) = build::colour(color_attr)
        {
            out.color = Some(c);
        }
    }
    out
}

fn html_attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let lower = tag.to_ascii_lowercase();
    let needle = format!("{name}=");
    let mut offset = 0usize;
    while let Some(pos) = lower[offset..].find(&needle) {
        let start = offset + pos;
        let boundary = start == 0
            || tag.as_bytes()[start - 1].is_ascii_whitespace()
            || tag.as_bytes()[start - 1] == b';';
        offset = start + needle.len();
        if !boundary {
            continue;
        }
        let val = tag[offset..].trim_start();
        if let Some(quote) = val.bytes().next().filter(|b| *b == b'"' || *b == b'\'') {
            let inner = &val[1..];
            let end = inner.find(quote as char)?;
            return Some(&inner[..end]);
        }
        let end = val
            .find(|c: char| c.is_ascii_whitespace() || c == '/')
            .unwrap_or(val.len());
        return Some(&val[..end]);
    }
    None
}

fn parse_css_px(value: &str) -> Option<f32> {
    let v = value.trim().to_ascii_lowercase();
    if let Some(num) = v.strip_suffix("px") {
        num.trim().parse::<f32>().ok().filter(|n| n.is_finite())
    } else if let Some(num) = v.strip_suffix("pt") {
        num.trim()
            .parse::<f32>()
            .ok()
            .filter(|n| n.is_finite())
            .map(|n| n * (4.0 / 3.0))
    } else {
        v.parse::<f32>().ok().filter(|n| n.is_finite())
    }
}

// ---------------------------------------------------------------------------
// Custom vector stencils (`shape=stencil(...)`)
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct StencilPaint {
    fill: String,
    stroke: String,
    stroke_width: f32,
    opacity: f32,
}

#[derive(Clone, Debug)]
enum StencilCmd {
    Move(f32, f32),
    Line(f32, f32),
    Curve(f32, f32, f32, f32, f32, f32),
    Quad(f32, f32, f32, f32),
    Arc {
        rx: f32,
        ry: f32,
        x_rot: f32,
        large_arc: bool,
        sweep: bool,
        x: f32,
        y: f32,
    },
    Close,
}

#[derive(Clone, Debug)]
struct StencilOp {
    cmds: Vec<StencilCmd>,
    fill: Option<String>,
    stroke: Option<String>,
    stroke_width: f32,
    opacity: f32,
    dashed: bool,
    bounds: [f32; 4], // min_x, min_y, max_x, max_y in cell-local world units
    hint_rect: Option<f32>, // corner radius if built from <rect>/<roundrect>
    hint_ellipse: bool,
}

/// Decodes a draw.io `shape=stencil(...)` into either a native editable shape (`rect`/`ellipse`)
/// at the stencil's actual sub-bounds or a tightly-cropped vector SVG asset.
///
/// Returns `Ok(Some(None))` when the stencil decoded cleanly and intentionally painted nothing,
/// `Ok(Some(Some(idx)))` when it emitted an element, or `Ok(None)` to fall back to the generic
/// rectangle path when decoding fails.
fn emit_stencil(
    out: &mut Out,
    raw: &Raw,
    rect: [f32; 4],
    b64: &str,
    label: Option<&str>,
) -> Result<Option<Option<usize>>, ReadError> {
    let Some(xml) = inflate_encoded(b64, STENCIL_INFLATE_LIMIT) else {
        return Ok(None);
    };
    let Ok(doc) = opc::parse_xml(&xml) else {
        return Ok(None);
    };
    let root = doc.root_element();
    if root.tag_name().name() != "shape" {
        return Ok(None);
    }
    let sw = opc::attr(root, "w")
        .and_then(|v| v.parse::<f32>().ok())
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or(100.0);
    let sh = opc::attr(root, "h")
        .and_then(|v| v.parse::<f32>().ok())
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or(100.0);

    let (base_fill, base_stroke) = resolve_vertex_colors(&raw.style);
    let base_sw = num(&raw.style, "strokeWidth").unwrap_or(1.0).clamp(0.0, 100.0);
    let base_opacity = num(&raw.style, "opacity")
        .map(|o| (o / 100.0).clamp(0.0, 1.0))
        .unwrap_or(1.0);
    let dashed = flag(&raw.style, "dashed");

    let mut state = StencilPaint {
        fill: base_fill,
        stroke: base_stroke,
        stroke_width: base_sw,
        opacity: base_opacity,
    };
    let mut stack: Vec<StencilPaint> = Vec::new();
    let mut ops: Vec<StencilOp> = Vec::new();

    for section in root.children().filter(|n| n.is_element()) {
        if !matches!(section.tag_name().name(), "background" | "foreground") {
            continue;
        }
        let mut pending: Option<(Vec<StencilCmd>, [f32; 4], Option<f32>, bool)> = None;
        for node in section.children().filter(|n| n.is_element()) {
            match node.tag_name().name() {
                "save" => stack.push(state.clone()),
                "restore" => {
                    if let Some(prev) = stack.pop() {
                        state = prev;
                    }
                }
                "fillcolor" => {
                    if let Some(c) = opc::attr(node, "color").and_then(build::colour) {
                        state.fill = c;
                    }
                }
                "strokecolor" => {
                    if let Some(c) = opc::attr(node, "color").and_then(build::colour) {
                        state.stroke = c;
                    }
                }
                "strokewidth" => {
                    if let Some(w) = opc::attr(node, "width")
                        .and_then(|v| v.parse::<f32>().ok())
                        .filter(|v| v.is_finite())
                    {
                        state.stroke_width = w.clamp(0.0, 100.0);
                    }
                }
                "alpha" => {
                    if let Some(a) = opc::attr(node, "alpha")
                        .and_then(|v| v.parse::<f32>().ok())
                        .filter(|v| v.is_finite())
                    {
                        state.opacity = (state.opacity * a).clamp(0.0, 1.0);
                    }
                }
                "path" => {
                    let (cmds, bounds) = parse_stencil_path(node, sw, sh, rect[2], rect[3]);
                    if !cmds.is_empty() && bounds[0] <= bounds[2] && bounds[1] <= bounds[3] {
                        pending = Some((cmds, bounds, None, false));
                    }
                }
                "rect" | "roundrect" => {
                    let sx = stencil_num(node, "x").unwrap_or(0.0) / sw * rect[2];
                    let sy = stencil_num(node, "y").unwrap_or(0.0) / sh * rect[3];
                    let rw = stencil_num(node, "w").unwrap_or(0.0) / sw * rect[2];
                    let rh = stencil_num(node, "h").unwrap_or(0.0) / sh * rect[3];
                    let radius = if node.tag_name().name() == "roundrect" {
                        let arc = stencil_num(node, "arcsize").unwrap_or(0.15);
                        (rw.min(rh) * arc).clamp(0.0, rw.min(rh) * 0.5)
                    } else {
                        0.0
                    };
                    if rw > 0.0 && rh > 0.0 {
                        let cmds = vec![
                            StencilCmd::Move(sx, sy),
                            StencilCmd::Line(sx + rw, sy),
                            StencilCmd::Line(sx + rw, sy + rh),
                            StencilCmd::Line(sx, sy + rh),
                            StencilCmd::Close,
                        ];
                        pending = Some((cmds, [sx, sy, sx + rw, sy + rh], Some(radius), false));
                    }
                }
                "ellipse" => {
                    let sx = stencil_num(node, "x").unwrap_or(0.0) / sw * rect[2];
                    let sy = stencil_num(node, "y").unwrap_or(0.0) / sh * rect[3];
                    let rw = stencil_num(node, "w").unwrap_or(0.0) / sw * rect[2];
                    let rh = stencil_num(node, "h").unwrap_or(0.0) / sh * rect[3];
                    if rw > 0.0 && rh > 0.0 {
                        pending = Some((Vec::new(), [sx, sy, sx + rw, sy + rh], None, true));
                    }
                }
                "fill" | "stroke" | "fillstroke" => {
                    let Some((cmds, bounds, hint_rect, hint_ellipse)) = pending.take() else {
                        continue;
                    };
                    let do_fill = matches!(node.tag_name().name(), "fill" | "fillstroke");
                    let do_stroke = matches!(node.tag_name().name(), "stroke" | "fillstroke");
                    let fill = (do_fill && state.fill != "transparent")
                        .then(|| state.fill.clone());
                    let stroke = (do_stroke
                        && state.stroke != "transparent"
                        && state.stroke_width > 0.0)
                        .then(|| state.stroke.clone());
                    if fill.is_some() || stroke.is_some() {
                        ops.push(StencilOp {
                            cmds,
                            fill,
                            stroke,
                            stroke_width: state.stroke_width,
                            opacity: state.opacity,
                            dashed,
                            bounds,
                            hint_rect,
                            hint_ellipse,
                        });
                    }
                }
                _ => {}
            }
        }
    }

    if ops.is_empty() {
        return Ok(Some(None));
    }

    // Fast-path 1: single simple rectangle, rounded rectangle, or ellipse → native editable shape.
    if ops.len() == 1 {
        let op = &ops[0];
        let bw = (op.bounds[2] - op.bounds[0]).max(0.0);
        let bh = (op.bounds[3] - op.bounds[1]).max(0.0);
        let sub_rect = [rect[0] + op.bounds[0], rect[1] + op.bounds[1], bw, bh];

        if let Some(radius) = op.hint_rect.or_else(|| classify_rect_stencil(op)) {
            let index = out.elements.len();
            let e = out.push("rect", sub_rect)?;
            e.style.fill = op.fill.clone().unwrap_or_else(|| "transparent".into());
            e.style.stroke = op.stroke.clone().unwrap_or_else(|| "transparent".into());
            e.style.stroke_width = op.stroke_width;
            e.style.corner_radius = radius;
            e.style.opacity = op.opacity;
            if op.dashed {
                e.style.dash = Dash::Dashed;
            }
            if let Some(r) = num(&raw.style, "rotation") {
                e.rotation = r.rem_euclid(360.0);
            }
            apply_text_style(e, raw, label.map(str::to_owned));
            return Ok(Some(Some(index)));
        }

        if op.hint_ellipse || classify_ellipse_stencil(op) {
            let index = out.elements.len();
            let e = out.push("ellipse", sub_rect)?;
            e.style.fill = op.fill.clone().unwrap_or_else(|| "transparent".into());
            e.style.stroke = op.stroke.clone().unwrap_or_else(|| "transparent".into());
            e.style.stroke_width = op.stroke_width;
            e.style.opacity = op.opacity;
            if op.dashed {
                e.style.dash = Dash::Dashed;
            }
            if let Some(r) = num(&raw.style, "rotation") {
                e.rotation = r.rem_euclid(360.0);
            }
            apply_text_style(e, raw, label.map(str::to_owned));
            return Ok(Some(Some(index)));
        }
    }

    // General path: render the vector stencil to a tightly-cropped self-contained SVG asset.
    let mut min_x = f32::MAX;
    let mut min_y = f32::MAX;
    let mut max_x = f32::MIN;
    let mut max_y = f32::MIN;
    let mut max_sw = 0.0_f32;
    for op in &ops {
        min_x = min_x.min(op.bounds[0]);
        min_y = min_y.min(op.bounds[1]);
        max_x = max_x.max(op.bounds[2]);
        max_y = max_y.max(op.bounds[3]);
        if op.stroke.is_some() {
            max_sw = max_sw.max(op.stroke_width);
        }
    }
    let pad = (max_sw * 0.5).ceil();
    let ox = min_x - pad;
    let oy = min_y - pad;
    let svg_w = (max_x - min_x + 2.0 * pad).max(1.0);
    let svg_h = (max_y - min_y + 2.0 * pad).max(1.0);

    let mut svg = String::with_capacity(512);
    let _ = write!(
        svg,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{svg_w:.2}\" height=\"{svg_h:.2}\" viewBox=\"0 0 {svg_w:.2} {svg_h:.2}\">"
    );
    for op in &ops {
        let fill = op.fill.as_deref().unwrap_or("none");
        let stroke = op.stroke.as_deref().unwrap_or("none");
        if op.hint_ellipse {
            let cx = (op.bounds[0] + op.bounds[2]) * 0.5 - ox;
            let cy = (op.bounds[1] + op.bounds[3]) * 0.5 - oy;
            let rx = (op.bounds[2] - op.bounds[0]) * 0.5;
            let ry = (op.bounds[3] - op.bounds[1]) * 0.5;
            let _ = write!(
                svg,
                "<ellipse cx=\"{cx:.2}\" cy=\"{cy:.2}\" rx=\"{rx:.2}\" ry=\"{ry:.2}\" fill=\"{fill}\" stroke=\"{stroke}\" stroke-width=\"{:.2}\"",
                op.stroke_width
            );
            if op.opacity < 0.999 {
                let _ = write!(svg, " opacity=\"{:.3}\"", op.opacity);
            }
            svg.push_str("/>");
            continue;
        }
        let mut d = String::new();
        for cmd in &op.cmds {
            match *cmd {
                StencilCmd::Move(x, y) => {
                    let _ = write!(d, "M{:.2} {:.2} ", x - ox, y - oy);
                }
                StencilCmd::Line(x, y) => {
                    let _ = write!(d, "L{:.2} {:.2} ", x - ox, y - oy);
                }
                StencilCmd::Curve(x1, y1, x2, y2, x3, y3) => {
                    let _ = write!(
                        d,
                        "C{:.2} {:.2} {:.2} {:.2} {:.2} {:.2} ",
                        x1 - ox,
                        y1 - oy,
                        x2 - ox,
                        y2 - oy,
                        x3 - ox,
                        y3 - oy
                    );
                }
                StencilCmd::Quad(x1, y1, x2, y2) => {
                    let _ = write!(
                        d,
                        "Q{:.2} {:.2} {:.2} {:.2} ",
                        x1 - ox,
                        y1 - oy,
                        x2 - ox,
                        y2 - oy
                    );
                }
                StencilCmd::Arc {
                    rx,
                    ry,
                    x_rot,
                    large_arc,
                    sweep,
                    x,
                    y,
                } => {
                    let _ = write!(
                        d,
                        "A{:.2} {:.2} {:.2} {} {} {:.2} {:.2} ",
                        rx,
                        ry,
                        x_rot,
                        u8::from(large_arc),
                        u8::from(sweep),
                        x - ox,
                        y - oy
                    );
                }
                StencilCmd::Close => d.push_str("Z "),
            }
        }
        let _ = write!(
            svg,
            "<path d=\"{}\" fill=\"{fill}\" stroke=\"{stroke}\" stroke-width=\"{:.2}\" stroke-linejoin=\"round\" stroke-linecap=\"round\"",
            d.trim_end(),
            op.stroke_width
        );
        if op.dashed && op.stroke.is_some() {
            svg.push_str(" stroke-dasharray=\"6 4\"");
        }
        if op.opacity < 0.999 {
            let _ = write!(svg, " opacity=\"{:.3}\"", op.opacity);
        }
        svg.push_str("/>");
    }
    svg.push_str("</svg>");

    let Some((asset, natural)) = out.svg_asset(svg.as_bytes()) else {
        return Ok(None);
    };
    let index = out.elements.len();
    let e = out.push("image", [rect[0] + ox, rect[1] + oy, svg_w, svg_h])?;
    e.style.fill = "transparent".into();
    e.style.stroke = "transparent".into();
    if let Some(r) = num(&raw.style, "rotation") {
        e.rotation = r.rem_euclid(360.0);
    }
    e.image = Some(ImageData {
        asset,
        natural,
        alt: label.map(str::to_owned),
        ..ImageData::default()
    });
    if let Some(text) = label {
        let t = out.push("text", rect)?;
        t.style.fill = "transparent".into();
        t.style.stroke = "transparent".into();
        apply_text_style(t, raw, Some(text.to_owned()));
    }
    Ok(Some(Some(index)))
}

fn stencil_num(node: roxmltree::Node<'_, '_>, attr: &str) -> Option<f32> {
    opc::attr(node, attr)?
        .parse::<f32>()
        .ok()
        .filter(|v| v.is_finite())
}

fn parse_stencil_path(
    node: roxmltree::Node<'_, '_>,
    sw: f32,
    sh: f32,
    gw: f32,
    gh: f32,
) -> (Vec<StencilCmd>, [f32; 4]) {
    let sx = gw / sw;
    let sy = gh / sh;
    let mut cmds = Vec::new();
    let mut bounds = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
    let mut grow = |x: f32, y: f32| {
        bounds[0] = bounds[0].min(x);
        bounds[1] = bounds[1].min(y);
        bounds[2] = bounds[2].max(x);
        bounds[3] = bounds[3].max(y);
    };
    for child in node.children().filter(|n| n.is_element()) {
        match child.tag_name().name() {
            "move" => {
                if let (Some(x), Some(y)) = (stencil_num(child, "x"), stencil_num(child, "y")) {
                    let (wx, wy) = (x * sx, y * sy);
                    grow(wx, wy);
                    cmds.push(StencilCmd::Move(wx, wy));
                }
            }
            "line" => {
                if let (Some(x), Some(y)) = (stencil_num(child, "x"), stencil_num(child, "y")) {
                    let (wx, wy) = (x * sx, y * sy);
                    grow(wx, wy);
                    cmds.push(StencilCmd::Line(wx, wy));
                }
            }
            "curve" => {
                if let (Some(x1), Some(y1), Some(x2), Some(y2), Some(x3), Some(y3)) = (
                    stencil_num(child, "x1"),
                    stencil_num(child, "y1"),
                    stencil_num(child, "x2"),
                    stencil_num(child, "y2"),
                    stencil_num(child, "x3"),
                    stencil_num(child, "y3"),
                ) {
                    let (wx1, wy1) = (x1 * sx, y1 * sy);
                    let (wx2, wy2) = (x2 * sx, y2 * sy);
                    let (wx3, wy3) = (x3 * sx, y3 * sy);
                    grow(wx1, wy1);
                    grow(wx2, wy2);
                    grow(wx3, wy3);
                    cmds.push(StencilCmd::Curve(wx1, wy1, wx2, wy2, wx3, wy3));
                }
            }
            "quad" => {
                if let (Some(x1), Some(y1), Some(x2), Some(y2)) = (
                    stencil_num(child, "x1"),
                    stencil_num(child, "y1"),
                    stencil_num(child, "x2"),
                    stencil_num(child, "y2"),
                ) {
                    let (wx1, wy1) = (x1 * sx, y1 * sy);
                    let (wx2, wy2) = (x2 * sx, y2 * sy);
                    grow(wx1, wy1);
                    grow(wx2, wy2);
                    cmds.push(StencilCmd::Quad(wx1, wy1, wx2, wy2));
                }
            }
            "arc" => {
                if let (Some(rx), Some(ry), Some(x), Some(y)) = (
                    stencil_num(child, "rx"),
                    stencil_num(child, "ry"),
                    stencil_num(child, "x"),
                    stencil_num(child, "y"),
                ) {
                    let (wrx, wry) = (rx.abs() * sx, ry.abs() * sy);
                    let (wx, wy) = (x * sx, y * sy);
                    let x_rot = stencil_num(child, "x-axis-rotation").unwrap_or(0.0);
                    let large_arc = opc::attr(child, "large-arc-flag") == Some("1");
                    let sweep = opc::attr(child, "sweep-flag") == Some("1");
                    grow(wx, wy);
                    cmds.push(StencilCmd::Arc {
                        rx: wrx,
                        ry: wry,
                        x_rot,
                        large_arc,
                        sweep,
                        x: wx,
                        y: wy,
                    });
                }
            }
            "close" => cmds.push(StencilCmd::Close),
            _ => {}
        }
    }
    (cmds, bounds)
}

/// Recognises a single-contour axis-aligned rectangle or rounded rectangle stencil path, returning
/// its corner radius in world units.
fn classify_rect_stencil(op: &StencilOp) -> Option<f32> {
    let [min_x, min_y, max_x, max_y] = op.bounds;
    let bw = max_x - min_x;
    let bh = max_y - min_y;
    if bw <= 0.1 || bh <= 0.1 {
        return None;
    }
    let tol = (bw.max(bh) * 0.015).max(0.75);
    let on_edge = |x: f32, y: f32| {
        (x - min_x).abs() <= tol
            || (x - max_x).abs() <= tol
            || (y - min_y).abs() <= tol
            || (y - max_y).abs() <= tol
    };
    let mut moves = 0usize;
    let mut lines = 0usize;
    let mut arcs = 0usize;
    let mut radius_sum = 0.0_f32;
    let mut cur = [0.0_f32, 0.0_f32];
    for cmd in &op.cmds {
        match *cmd {
            StencilCmd::Move(x, y) => {
                moves += 1;
                if moves > 1 || !on_edge(x, y) {
                    return None;
                }
                cur = [x, y];
            }
            StencilCmd::Line(x, y) => {
                // Must be axis-aligned and lie on the bounding box perimeter.
                if (x - cur[0]).abs() > tol && (y - cur[1]).abs() > tol {
                    return None;
                }
                if !on_edge(x, y) {
                    return None;
                }
                lines += 1;
                cur = [x, y];
            }
            StencilCmd::Arc {
                rx,
                ry,
                large_arc,
                x,
                y,
                ..
            } => {
                if large_arc || !on_edge(x, y) {
                    return None;
                }
                let r = (rx + ry) * 0.5;
                if r > bw.min(bh) * 0.55 {
                    return None;
                }
                arcs += 1;
                radius_sum += r;
                cur = [x, y];
            }
            StencilCmd::Close => {}
            StencilCmd::Curve(..) | StencilCmd::Quad(..) => return None,
        }
    }
    if moves == 1 && ((lines == 4 && arcs == 0) || (lines == 4 && arcs == 4) || (lines == 3 && arcs == 4)) {
        let radius = if arcs > 0 {
            (radius_sum / arcs as f32).clamp(0.0, bw.min(bh) * 0.5)
        } else {
            0.0
        };
        Some(radius)
    } else {
        None
    }
}

/// Recognises a 4-cubic-bezier ellipse/circle stencil path (as exported by Visio/draw.io).
fn classify_ellipse_stencil(op: &StencilOp) -> bool {
    let [min_x, min_y, max_x, max_y] = op.bounds;
    let bw = max_x - min_x;
    let bh = max_y - min_y;
    if bw <= 0.1 || bh <= 0.1 {
        return false;
    }
    let cx = (min_x + max_x) * 0.5;
    let cy = (min_y + max_y) * 0.5;
    let tol = (bw.max(bh) * 0.03).max(1.0);
    let is_cardinal = |x: f32, y: f32| {
        ((x - cx).abs() <= tol && ((y - min_y).abs() <= tol || (y - max_y).abs() <= tol))
            || ((y - cy).abs() <= tol && ((x - min_x).abs() <= tol || (x - max_x).abs() <= tol))
    };
    let mut moves = 0usize;
    let mut curves = 0usize;
    let mut start = None;
    let mut end = None;
    for cmd in &op.cmds {
        match *cmd {
            StencilCmd::Move(x, y) => {
                moves += 1;
                if moves > 1 || !is_cardinal(x, y) {
                    return false;
                }
                start = Some([x, y]);
            }
            StencilCmd::Curve(_, _, _, _, x3, y3) => {
                if !is_cardinal(x3, y3) {
                    return false;
                }
                curves += 1;
                end = Some([x3, y3]);
            }
            StencilCmd::Close => {}
            _ => return false,
        }
    }
    if moves == 1
        && curves == 4
        && let (Some(s), Some(e)) = (start, end)
    {
        (s[0] - e[0]).abs() <= tol && (s[1] - e[1]).abs() <= tol
    } else {
        false
    }
}

fn apply_edge_style(e: &mut crate::scene::Element, raw: &Raw) {
    let s = &raw.style;
    let raw_stroke = s
        .get("strokeColor")
        .and_then(|v| build::colour(v))
        .unwrap_or_else(|| "auto".into());
    e.style.stroke = if raw_stroke.eq_ignore_ascii_case("#000000") {
        "auto".into()
    } else {
        raw_stroke
    };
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
    apply_text_style(e, raw, label_of(raw));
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
    let text = if raw.style.get("html").is_some_and(|v| v == "1") || value.contains('<') {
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
    fn style_parser_reads_pairs_flags_and_base64_data_uris() {
        let s = parse_style(
            "rounded=1;whiteSpace=wrap;html=1;fillColor=#dae8fc;image=data:image/png;base64,iVBORw0KGgo=",
        );
        assert_eq!(s.get("rounded").map(String::as_str), Some("1"));
        assert_eq!(s.get("fillColor").map(String::as_str), Some("#dae8fc"));
        assert_eq!(s.get("html").map(String::as_str), Some("1"));
        assert_eq!(
            s.get("image").map(String::as_str),
            Some("data:image/png;base64,iVBORw0KGgo=")
        );
    }

    #[test]
    fn unreadable_body_is_an_error() {
        assert!(decode_body("not a diagram at all").is_err());
    }

    #[test]
    fn html_inline_style_ignores_1px_wrapper_and_extracts_font_and_color() {
        let html = r#"<div style="font-size: 1px"><p style="text-align:left;"><font style="font-size:22.5px;color:#032D60">System Landscape</font></p></div>"#;
        let parsed = extract_html_style(html);
        assert!((parsed.font_size.unwrap() - 22.5).abs() < 0.01);
        assert_eq!(parsed.color.as_deref(), Some("#032d60"));
        assert_eq!(parsed.align, Some(Align::Left));
    }
}
