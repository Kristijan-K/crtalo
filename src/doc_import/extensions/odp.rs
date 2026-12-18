//! X44: OpenDocument Presentation (`.odp`). Reads bounded ODF content/styles through the shared
//! OPC package, page layouts and master decorations, groups, local media and speaker notes into
//! native scene units. Scripts, macros and external media are skipped.

use super::build::{self, Out};
use super::odf::{self, Props, StyleTable};
use super::opc::{self, Package};
use super::{MAX_ELEMENTS_PER_UNIT, MAX_LABEL_BYTES, Options, ReadError, ReadUnit, UnitKind};
use crate::scene::{Element, ImageData, MAX_SCENE_NOTES};
use std::collections::HashMap;

const DEFAULT_PAGE: [f32; 2] = [960.0, 720.0];

#[derive(Clone, Debug, Default)]
struct Shape {
    kind: String,
    rect: [f32; 4],
    points: Option<Vec<[f32; 2]>>,
    closed: bool,
    props: Props,
    label: Option<String>,
    href: Option<String>,
    alt: String,
    rotation: f32,
    group: Option<String>,
}

#[derive(Clone, Debug, Default)]
struct MasterInfo {
    layout: Option<String>,
    props: Props,
    shapes: Vec<Shape>,
    warnings: Vec<(&'static str, String)>,
}

pub fn read(package: &Package<'_>, options: &Options) -> Result<Vec<ReadUnit>, ReadError> {
    let media = odf::check_package(package, odf::ODP_MIME)?;
    let content_xml = package.required_text("content.xml")?;
    let content = opc::parse_xml(&content_xml)?;
    let presentation = if content.root_element().tag_name().name() == "presentation" {
        content.root_element()
    } else {
        content
            .descendants()
            .find(|n| n.is_element() && n.tag_name().name() == "presentation")
            .ok_or_else(|| ReadError::new("not_odp", "the content has no presentation body"))?
    };
    let styles_xml = package.text("styles.xml")?;
    let styles_doc = styles_xml.as_deref().map(opc::parse_xml).transpose()?;

    let mut styles = StyleTable::new();
    styles.add_doc(&content);
    if let Some(doc) = &styles_doc {
        styles.add_doc(doc);
    }
    let mut layouts: HashMap<String, Props> = HashMap::new();
    collect_layouts(&content, &mut layouts);
    if let Some(doc) = &styles_doc {
        collect_layouts(doc, &mut layouts);
    }

    let mut masters: HashMap<String, MasterInfo> = HashMap::new();
    let mut collect_masters = |doc: &roxmltree::Document<'_>| -> Result<(), ReadError> {
        for node in doc
            .descendants()
            .filter(|n| n.is_element() && n.tag_name().name() == "master-page")
        {
            let Some(name) = opc::attr(node, "name").map(str::to_owned) else {
                continue;
            };
            let layout = opc::attr(node, "page-layout-name").map(str::to_owned);
            let mut props = Props::default();
            let style_name = opc::attr(node, "style-name");
            merge_props(&mut props, &styles.resolve(style_name));
            if let Some(layout_props) = layout.as_deref().and_then(|l| layouts.get(l)) {
                merge_props(&mut props, layout_props);
            }
            let mut shapes = Vec::new();
            let mut warnings = Vec::new();
            parse_children(
                node,
                &styles,
                [0.0, 0.0, 0.0],
                None,
                options,
                &mut shapes,
                &mut warnings,
            )?;
            masters.insert(
                name,
                MasterInfo {
                    layout,
                    props,
                    shapes,
                    warnings,
                },
            );
        }
        Ok(())
    };
    collect_masters(&content)?;
    if let Some(doc) = &styles_doc {
        collect_masters(doc)?;
    }

    let mut units: Vec<ReadUnit> = Vec::new();
    let mut media_cache: HashMap<String, Option<Vec<u8>>> = HashMap::new();
    let mut hidden_pages = 0u32;
    let default_master = masters.keys().min().cloned();
    let pages: Vec<_> = presentation
        .children()
        .filter(|n| n.is_element() && n.tag_name().name() == "page")
        .collect();
    for (index, page) in pages.into_iter().enumerate() {
        let ordinal = index as u32 + 1;
        let hidden = matches!(opc::attr(page, "display"), Some("none"))
            || matches!(opc::attr(page, "visibility"), Some("hidden"));
        if hidden && !options.include_hidden {
            hidden_pages += 1;
            continue;
        }
        let name = opc::attr(page, "name")
            .map(str::to_owned)
            .unwrap_or_else(|| format!("Slide {ordinal}"));
        let page_style = styles.resolve(opc::attr(page, "style-name"));
        let master_name = opc::attr(page, "master-page-name")
            .map(str::to_owned)
            .or_else(|| default_master.clone());
        let master = master_name.as_deref().and_then(|m| masters.get(m));
        let mut props = Props::default();
        if let Some(master) = master {
            merge_props(&mut props, &master.props);
            if let Some(layout) = master.layout.as_deref().and_then(|l| layouts.get(l)) {
                merge_props(&mut props, layout);
            }
        } else if let Some(layout) = layouts.values().next() {
            merge_props(&mut props, layout);
        }
        merge_props(&mut props, &page_style);
        let width = props
            .page_width
            .unwrap_or(DEFAULT_PAGE[0])
            .clamp(1.0, 1_000_000.0);
        let height = props
            .page_height
            .unwrap_or(DEFAULT_PAGE[1])
            .clamp(1.0, 1_000_000.0);
        let size = [width, height];

        let key = format!("page-{ordinal}");
        let mut out = Out::new("x44", &key);
        // Background and master decorations paint beneath the page content.
        if let Some(fill) = props.fill.as_deref()
            && fill != "transparent"
            && let Ok(bg) = out.push("rect", [0.0, 0.0, width, height])
        {
            bg.label = None;
            bg.locked = true;
            bg.style.stroke = "transparent".into();
            bg.style.fill = fill.to_owned();
            bg.style.corner_radius = 0.0;
        }
        if let Some(master) = master {
            for (code, detail) in &master.warnings {
                out.warn(code, detail);
            }
            for shape in &master.shapes {
                render_shape(&mut out, shape, package, &media, &mut media_cache, options)?;
            }
        }
        let mut shapes = Vec::new();
        let mut warnings = Vec::new();
        parse_children(
            page,
            &styles,
            [0.0, 0.0, 0.0],
            None,
            options,
            &mut shapes,
            &mut warnings,
        )?;
        for (code, detail) in warnings {
            out.warn(code, detail);
        }
        if shapes.len() > MAX_ELEMENTS_PER_UNIT {
            return Err(ReadError::new(
                "too_many_elements",
                "a slide holds too many objects",
            ));
        }
        for shape in &shapes {
            render_shape(&mut out, shape, package, &media, &mut media_cache, options)?;
        }
        reject_scripts(page, &mut out);

        let notes = page
            .children()
            .find(|n| n.is_element() && n.tag_name().name() == "notes")
            .map(odf::text_of)
            .filter(|t| !t.trim().is_empty());
        let mut unit = out.unit(&key, ordinal, &name, UnitKind::Scene, Some(size));
        if let Some(notes) = notes {
            let char_count = notes.chars().count();
            let notes = if char_count > MAX_SCENE_NOTES {
                unit.warnings.push(super::Warning {
                    code: "notes_truncated",
                    count: 1,
                    detail: format!("speaker notes were cut to {MAX_SCENE_NOTES} characters"),
                });
                notes.chars().take(MAX_SCENE_NOTES).collect()
            } else {
                notes
            };
            unit.notes = Some(notes);
        }
        units.push(unit);
    }
    if hidden_pages > 0
        && let Some(first) = units.first_mut()
    {
        super::build::add_warning(
            &mut first.warnings,
            "hidden_pages",
            hidden_pages,
            "hidden slides are not included unless include_hidden is set",
        );
    }
    Ok(units)
}

fn collect_layouts(doc: &roxmltree::Document<'_>, out: &mut HashMap<String, Props>) {
    for node in doc
        .descendants()
        .filter(|n| n.is_element() && n.tag_name().name() == "page-layout")
    {
        let Some(name) = opc::attr(node, "name").map(str::to_owned) else {
            continue;
        };
        let mut props = Props::default();
        for child in node.children().filter(|c| c.is_element()) {
            odf::apply_property_node(child, &mut props);
        }
        out.insert(name, props);
    }
}

fn merge_props(into: &mut Props, from: &Props) {
    if from.fill.is_some() {
        into.fill = from.fill.clone();
    }
    if from.stroke.is_some() {
        into.stroke = from.stroke.clone();
    }
    if from.stroke_width.is_some() {
        into.stroke_width = from.stroke_width;
    }
    if from.opacity.is_some() {
        into.opacity = from.opacity;
    }
    if from.corner_radius.is_some() {
        into.corner_radius = from.corner_radius;
    }
    if from.dash.is_some() {
        into.dash = from.dash;
    }
    if from.font_size.is_some() {
        into.font_size = from.font_size;
    }
    if from.font_color.is_some() {
        into.font_color = from.font_color.clone();
    }
    if from.font.is_some() {
        into.font = from.font;
    }
    if from.align.is_some() {
        into.align = from.align;
    }
    if from.page_width.is_some() {
        into.page_width = from.page_width;
    }
    if from.page_height.is_some() {
        into.page_height = from.page_height;
    }
    if from.margin_left.is_some() {
        into.margin_left = from.margin_left;
    }
    if from.margin_top.is_some() {
        into.margin_top = from.margin_top;
    }
    if from.margin_right.is_some() {
        into.margin_right = from.margin_right;
    }
    if from.margin_bottom.is_some() {
        into.margin_bottom = from.margin_bottom;
    }
    if from.data_style.is_some() {
        into.data_style = from.data_style.clone();
    }
}

fn reject_scripts(node: roxmltree::Node<'_, '_>, out: &mut Out) {
    let scripts = node
        .descendants()
        .filter(|n| {
            n.is_element()
                && matches!(
                    n.tag_name().name(),
                    "script" | "event-listener" | "event-listeners"
                )
        })
        .count();
    let links = node
        .descendants()
        .filter(|n| {
            n.is_element()
                && n.tag_name().name() == "image"
                && opc::attr(*n, "href").is_some_and(|h| h.contains(':') || h.starts_with("//"))
        })
        .count();
    if scripts > 0 {
        out.warn(
            "scripts_skipped",
            format!("{scripts} embedded scripts or event listeners were not read"),
        );
    }
    if links > 0 {
        out.warn(
            "external_media_skipped",
            format!("{links} external media references were not loaded"),
        );
    }
}

fn parse_children(
    node: roxmltree::Node<'_, '_>,
    styles: &StyleTable,
    offset: [f32; 3],
    group: Option<String>,
    options: &Options,
    shapes: &mut Vec<Shape>,
    warnings: &mut Vec<(&'static str, String)>,
) -> Result<(), ReadError> {
    for child in node.children().filter(|n| n.is_element()) {
        match child.tag_name().name() {
            "g" => {
                let mut next_offset = offset;
                if let Some(transform) = opc::attr(child, "transform") {
                    if transform.contains("scale")
                        || transform.contains("skew")
                        || transform.contains("matrix")
                    {
                        warnings.push((
                            "transform_approximated",
                            "group scale, skew or matrix transforms were approximated".into(),
                        ));
                    }
                    if let Some((tx, ty, rot)) = odf::parse_transform(transform) {
                        next_offset[0] += tx;
                        next_offset[1] += ty;
                        next_offset[2] = (next_offset[2] + rot).rem_euclid(360.0);
                    }
                }
                let id = opc::attr(child, "id")
                    .map(|s| format!("x44-grp-{}", build::sanitize_key(s)))
                    .unwrap_or_else(|| {
                        format!(
                            "x44-grp-{}",
                            build::sanitize_key(&format!("g{}", shapes.len()))
                        )
                    });
                if group.is_some() {
                    warnings.push((
                        "nested_groups_flattened",
                        "nested draw groups share one native group".into(),
                    ));
                }
                parse_children(
                    child,
                    styles,
                    next_offset,
                    Some(id),
                    options,
                    shapes,
                    warnings,
                )?;
            }
            "rect" | "ellipse" | "circle" | "custom-shape" | "path" | "line" | "polyline"
            | "polygon" | "connector" | "measure" | "frame" => {
                if let Some(shape) = parse_shape(
                    child,
                    styles,
                    offset,
                    group.as_deref(),
                    options,
                    shapes.len(),
                    warnings,
                ) {
                    shapes.push(shape);
                }
            }
            "notes" => {}
            "header" | "footer" => {
                parse_children(
                    child,
                    styles,
                    offset,
                    group.clone(),
                    options,
                    shapes,
                    warnings,
                )?;
            }
            _ => {}
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn parse_shape(
    node: roxmltree::Node<'_, '_>,
    styles: &StyleTable,
    offset: [f32; 3],
    group: Option<&str>,
    options: &Options,
    seq: usize,
    warnings: &mut Vec<(&'static str, String)>,
) -> Option<Shape> {
    let hidden = matches!(opc::attr(node, "display"), Some("none"))
        || matches!(opc::attr(node, "visibility"), Some("hidden"));
    if hidden && !options.include_hidden {
        warnings.push(("hidden_shapes", "hidden objects were left out".into()));
        return None;
    }
    let props = styles.resolve(opc::attr(node, "style-name"));
    let mut x = opc::attr(node, "x").and_then(odf::length).unwrap_or(0.0);
    let mut y = opc::attr(node, "y").and_then(odf::length).unwrap_or(0.0);
    let mut w = opc::attr(node, "width")
        .and_then(odf::length)
        .unwrap_or(0.0)
        .abs();
    let mut h = opc::attr(node, "height")
        .and_then(odf::length)
        .unwrap_or(0.0)
        .abs();
    let mut rotation = offset[2];
    if let Some(transform) = opc::attr(node, "transform") {
        if transform.contains("scale") || transform.contains("skew") || transform.contains("matrix")
        {
            warnings.push((
                "transform_approximated",
                "scale, skew or matrix transforms were approximated".into(),
            ));
        }
        if let Some((tx, ty, rot)) = odf::parse_transform(transform) {
            x += tx;
            y += ty;
            rotation = (rotation + rot).rem_euclid(360.0);
        }
    }
    x += offset[0];
    y += offset[1];
    let tag = node.tag_name().name();
    let mut points: Option<Vec<[f32; 2]>> = None;
    let mut closed = false;
    let mut href = None;
    let mut alt = String::new();
    let kind;
    match tag {
        "ellipse" => kind = "ellipse".to_owned(),
        "circle" => {
            kind = "ellipse".to_owned();
            let cx = opc::attr(node, "cx").and_then(odf::length).unwrap_or(0.0) + offset[0];
            let cy = opc::attr(node, "cy").and_then(odf::length).unwrap_or(0.0) + offset[1];
            let r = opc::attr(node, "r")
                .or_else(|| opc::attr(node, "radius"))
                .and_then(odf::length)
                .unwrap_or(0.0)
                .abs();
            x = cx - r;
            y = cy - r;
            w = 2.0 * r;
            h = 2.0 * r;
        }
        "line" => {
            kind = "line".to_owned();
            let x1 = opc::attr(node, "x1").and_then(odf::length).unwrap_or(0.0) + offset[0];
            let y1 = opc::attr(node, "y1").and_then(odf::length).unwrap_or(0.0) + offset[1];
            let x2 = opc::attr(node, "x2").and_then(odf::length).unwrap_or(0.0) + offset[0];
            let y2 = opc::attr(node, "y2").and_then(odf::length).unwrap_or(0.0) + offset[1];
            points = Some(vec![[x1, y1], [x2, y2]]);
        }
        "polyline" | "polygon" => {
            kind = "line".to_owned();
            closed = tag == "polygon";
            let pts = opc::attr(node, "points").unwrap_or("");
            let parsed = parse_points(pts, offset);
            points = Some(parsed);
        }
        "frame" => {
            let image = node
                .children()
                .find(|n| n.is_element() && n.tag_name().name() == "image")
                .or_else(|| {
                    node.descendants()
                        .find(|n| n.is_element() && n.tag_name().name() == "image")
                });
            let text = odf::text_of(node);
            if let Some(img) = image {
                kind = "image".to_owned();
                href = opc::attr(img, "href").map(str::to_owned);
                alt = node
                    .descendants()
                    .find(|n| n.is_element() && matches!(n.tag_name().name(), "title" | "desc"))
                    .map(opc::text_of)
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(text);
            } else {
                let filled = props
                    .fill
                    .as_deref()
                    .is_some_and(|f| f != "transparent" && f != "none");
                kind = if filled {
                    "rect".to_owned()
                } else {
                    "text".to_owned()
                };
                if text.trim().is_empty() {
                    return None;
                }
                let mut shape = Shape {
                    kind,
                    rect: [x, y, w, h],
                    points: None,
                    closed: false,
                    props,
                    label: Some(text),
                    href: None,
                    alt: String::new(),
                    rotation,
                    group: group.map(str::to_owned),
                };
                if shape.rect[2] <= 0.0 {
                    shape.rect[2] = 240.0;
                }
                if shape.rect[3] <= 0.0 {
                    shape.rect[3] = 48.0;
                }
                return Some(shape);
            }
        }
        "custom-shape" | "path" | "connector" | "measure" => {
            warnings.push((
                "shape_approximated",
                format!("{tag} geometry is drawn as a rectangle"),
            ));
            kind = "rect".to_owned();
        }
        _ => kind = "rect".to_owned(),
    }
    let text = if kind == "image" {
        String::new()
    } else {
        odf::text_of(node)
    };
    let label = (!text.trim().is_empty()).then_some(text);
    if points.is_some() && (w <= 0.0 || h <= 0.0) {
        let pts = points.as_ref().expect("checked");
        let mut lo = [f32::MAX, f32::MAX];
        let mut hi = [f32::MIN, f32::MIN];
        for p in pts {
            lo = [lo[0].min(p[0]), lo[1].min(p[1])];
            hi = [hi[0].max(p[0]), hi[1].max(p[1])];
        }
        if lo[0] <= hi[0] {
            x = lo[0];
            y = lo[1];
            w = hi[0] - lo[0];
            h = hi[1] - lo[1];
        }
    }
    let _ = seq;
    Some(Shape {
        kind,
        rect: [x, y, w, h],
        points,
        closed,
        props,
        label,
        href,
        alt,
        rotation,
        group: group.map(str::to_owned),
    })
}

fn parse_points(raw: &str, offset: [f32; 3]) -> Vec<[f32; 2]> {
    let tokens: Vec<&str> = raw
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|s| !s.trim().is_empty())
        .collect();
    let mut out = Vec::new();
    for pair in tokens.chunks(2) {
        if pair.len() < 2 {
            break;
        }
        let (Some(px), Some(py)) = (odf::length(pair[0]), odf::length(pair[1])) else {
            continue;
        };
        out.push([px + offset[0], py + offset[1]]);
        if out.len() >= 10_000 {
            break;
        }
    }
    out
}

fn render_shape(
    out: &mut Out,
    shape: &Shape,
    package: &Package<'_>,
    media: &HashMap<String, String>,
    cache: &mut HashMap<String, Option<Vec<u8>>>,
    options: &Options,
) -> Result<(), ReadError> {
    let _ = options;
    let idx = if shape.kind == "image" {
        let Some(href) = shape.href.as_deref() else {
            out.warn("missing_media", "an image frame has no href");
            return Ok(());
        };
        let Some(name) = odf::local_href(href) else {
            out.warn(
                "external_media_skipped",
                "an image link is external and was not loaded",
            );
            return Ok(());
        };
        if let Some(mt) = media.get(&name)
            && !mt.starts_with("image/")
        {
            out.warn(
                "unsupported_media",
                format!("embedded file {name} is not an image ({mt})"),
            );
            return Ok(());
        }
        if !cache.contains_key(&name) {
            let bytes = package.bytes(&name)?;
            cache.insert(name.clone(), bytes);
        }
        let Some(bytes) = cache.get(&name).and_then(|b| b.as_ref()) else {
            out.warn("missing_media", format!("media part {name} is missing"));
            return Ok(());
        };
        let Some((asset, natural)) = out.asset(bytes) else {
            return Ok(());
        };
        let mut rect = shape.rect;
        if rect[2] <= 0.0 || rect[3] <= 0.0 {
            rect[2] = natural[0];
            rect[3] = natural[1];
        }
        out.push(
            "image",
            [
                build::finite(rect[0]),
                build::finite(rect[1]),
                build::finite(rect[2]),
                build::finite(rect[3]),
            ],
        )?;
        let idx = out.elements.len() - 1;
        out.elements[idx].style.stroke = "transparent".into();
        out.elements[idx].style.fill = "transparent".into();
        out.elements[idx].style.corner_radius = 0.0;
        out.elements[idx].image = Some(ImageData {
            asset,
            natural,
            alt: (!shape.alt.trim().is_empty())
                .then(|| build::clip(&build::clean(&shape.alt, 512), 512)),
            ..ImageData::default()
        });
        idx
    } else if let (Some(points), "line") = (&shape.points, shape.kind.as_str()) {
        let mut lo = [f32::MAX, f32::MAX];
        let mut hi = [f32::MIN, f32::MIN];
        for p in points {
            lo = [lo[0].min(p[0]), lo[1].min(p[1])];
            hi = [hi[0].max(p[0]), hi[1].max(p[1])];
        }
        if points.is_empty() {
            return Ok(());
        }
        let rect = [lo[0], lo[1], hi[0] - lo[0], hi[1] - lo[1]];
        out.push(
            "line",
            [
                build::finite(rect[0]),
                build::finite(rect[1]),
                build::finite(rect[2]),
                build::finite(rect[3]),
            ],
        )?;
        let idx = out.elements.len() - 1;
        let e = &mut out.elements[idx];
        e.points = points
            .iter()
            .map(|p| [build::finite(p[0] - lo[0]), build::finite(p[1] - lo[1])])
            .collect();
        e.closed = shape.closed;
        e.style.fill = "transparent".into();
        idx
    } else {
        let rect = shape.rect;
        out.push(
            &shape.kind,
            [
                build::finite(rect[0]),
                build::finite(rect[1]),
                build::finite(rect[2]),
                build::finite(rect[3]),
            ],
        )?;
        let idx = out.elements.len() - 1;
        out.elements[idx].label = shape
            .label
            .as_deref()
            .map(|l| build::clean(l, MAX_LABEL_BYTES));
        idx
    };
    let e: &mut Element = &mut out.elements[idx];
    apply_props(e, &shape.props);
    if shape.rotation != 0.0 {
        e.rotation = shape.rotation.rem_euclid(360.0);
    }
    if let Some(group) = &shape.group {
        e.group = Some(build::clip(group, 128));
    }
    Ok(())
}

fn apply_props(e: &mut Element, props: &Props) {
    if let Some(fill) = &props.fill
        && e.kind != "image"
        && e.kind != "line"
        && e.kind != "text"
    {
        e.style.fill = fill.clone();
    }
    if let Some(stroke) = &props.stroke {
        if e.style.fill == "transparent" && stroke.eq_ignore_ascii_case("#000000") {
            e.style.stroke = "auto".into();
        } else {
            e.style.stroke = stroke.clone();
        }
    }
    if let Some(w) = props.stroke_width {
        e.style.stroke_width = w.clamp(0.0, 100.0);
    }
    if let Some(o) = props.opacity {
        e.style.opacity = o.clamp(0.0, 1.0);
    }
    if let Some(r) = props.corner_radius {
        e.style.corner_radius = r.clamp(0.0, 1_000.0);
    }
    if let Some(d) = props.dash {
        e.style.dash = d;
    }
    if let Some(size) = props.font_size {
        e.style.font_size = Some(size);
    }
    if let Some(color) = &props.font_color {
        if e.style.fill == "transparent" && color.eq_ignore_ascii_case("#000000") {
            e.style.text_color = None;
        } else {
            e.style.text_color = Some(color.clone());
        }
    }
    if let Some(font) = props.font {
        e.style.font = Some(font);
    }
    if let Some(align) = props.align {
        e.style.align = Some(align);
    }
}
