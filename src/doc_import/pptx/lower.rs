//! Native Crtalo lowering of one `SlideIR` (Smart Import §5.2/§8.1).
//!
//! Everything is converted to ordinary editable Crtalo elements at 96 world units per inch
//! (`pt × 4/3`): a locked slide-sized background rectangle, editable text and shapes, lines and
//! bound connectors, native tables and charts, and images stored through `crate::assets::Assets`.
//! The scene element carries the slide label, notes and a Cut transition. Unsupported objects and
//! fidelity approximations are reported as issues; missing fallback rendering is always explicit.

use std::collections::{HashMap, HashSet};

use crate::assets::Assets;
use crate::chart::{self, Kind as ChartOutKind};
use crate::scene::{
    Align, Anchor, Arrowhead, Author, Bindings, ChartData, Dash, Element, FillStyle, Font, ImageData,
    Route, SceneSettings, Style, TableData, Transition, MAX_SCENE_NOTES,
};

use super::color::Rgba;
use super::error::PptxError;
use super::ir::{Node, Origin, Paragraph, Payload, Run, ShapeData, SlideIR};
use super::package::Deck;
use super::part::PartSource;
use super::render::Unavailable;
use super::transform::{self, Affine};
use super::{AssetRef, ConvertOptions, Issue, IssueSeverity, SlideConversion};

/// World units per point: 96 units/inch ÷ 72 points/inch.
pub const PT_TO_WORLD: f64 = 96.0 / 72.0;

pub(super) fn lower_slide<S: PartSource>(
    source: &S,
    assets: &Assets,
    deck: &Deck,
    ir: &SlideIR,
    options: &ConvertOptions,
) -> Result<SlideConversion, PptxError> {
    if options.origin.iter().any(|v| !v.is_finite() || v.abs() > 900_000.0) {
        return Err(PptxError::new("invalid_options", "slide origin"));
    }
    let origin = options.origin;
    let size_world = [
        (ir.size_pt[0] * PT_TO_WORLD) as f32,
        (ir.size_pt[1] * PT_TO_WORLD) as f32,
    ];
    let mut issues: Vec<Issue> = Vec::new();
    for d in deck.diags.iter().chain(ir.diags.iter()) {
        issues.push(issue(
            d.code,
            severity_for(d.code),
            Some(ir.ordinal),
            d.detail.clone(),
        ));
    }
    if ir.hidden {
        issues.push(issue(
            "hidden_slide_excluded_by_default",
            IssueSeverity::Info,
            Some(ir.ordinal),
            format!("hidden slide kept at ordinal {}", ir.ordinal),
        ));
    }

    let notes = if options.include_notes {
        match ir.notes.as_deref().filter(|n| !n.trim().is_empty()) {
            Some(text) if text.chars().count() <= MAX_SCENE_NOTES => Some(text.to_string()),
            Some(text) => {
                if !issues.iter().any(|i| i.code == "notes_too_long") {
                    issues.push(issue(
                        "notes_too_long",
                        IssueSeverity::Warning,
                        Some(ir.ordinal),
                        format!(
                            "{} characters; scene limit is {MAX_SCENE_NOTES}; shorten or exclude",
                            text.chars().count()
                        ),
                    ));
                }
                None
            }
            None => None,
        }
    } else {
        None
    };

    let mut scene = Element::new("scene", 0.0, 0.0);
    scene.id = fresh_id("scene");
    scene.x = origin[0];
    scene.y = origin[1];
    scene.w = size_world[0];
    scene.h = size_world[1];
    scene.label = Some(ir.label.clone());
    scene.author = Some(Author::Import);
    scene.hidden = ir.hidden;
    scene.scene = Some(SceneSettings {
        order: options.scene_order,
        transition: Transition::Slide,
        notes,
        ..SceneSettings::default()
    });

    let mut elements = Vec::new();
    let mut assets_out: Vec<AssetRef> = Vec::new();
    let mut asset_names: HashSet<String> = HashSet::new();

    // The locked slide-sized background sits beneath every content element.
    let mut background = Element::new("rect", 0.0, 0.0);
    background.id = fresh_id("el");
    background.x = origin[0];
    background.y = origin[1];
    background.w = size_world[0];
    background.h = size_world[1];
    background.locked = true;
    background.author = Some(Author::Import);
    background.hidden = ir.hidden;
    let (bg_rgb, bg_alpha) = ir
        .background
        .map(|c| (c.rgb, c.alpha))
        .unwrap_or(([255, 255, 255], 1.0));
    background.style = Style {
        stroke: "transparent".into(),
        fill: rgb_hex(bg_rgb),
        stroke_width: 0.0,
        corner_radius: 0.0,
        opacity: bg_alpha.clamp(0.0, 1.0) as f32,
        fill_style: FillStyle::Solid,
        ..Style::default()
    };
    elements.push(background);

    // Group bookkeeping: Crtalo has a single flat group field, so nested groups flatten into the
    // outermost group and report the lost nested editing semantics once per slide.
    let group_parent: HashMap<String, Option<String>> = ir
        .nodes
        .iter()
        .filter(|n| matches!(n.payload, Payload::Group))
        .map(|n| (n.key.clone(), n.parent_group.clone()))
        .collect();
    let group_hidden: HashMap<String, bool> = ir
        .nodes
        .iter()
        .filter(|n| matches!(n.payload, Payload::Group))
        .map(|n| (n.key.clone(), n.hidden))
        .collect();
    if group_parent.values().any(Option::is_some) {
        issues.push(issue(
            "nested_group_flattened",
            IssueSeverity::Warning,
            Some(ir.ordinal),
            "subgroup edit semantics are lost after flattening",
        ));
    }
    let mut group_ids: HashMap<String, String> = HashMap::new();

    // Per-slide caches and warnings.
    let mut image_cache: HashMap<String, Option<AssetRef>> = HashMap::new();
    let mut warned_fonts: HashSet<String> = HashSet::new();
    let mut source_ids: HashMap<(Origin, u32), usize> = HashMap::new();
    let mut pending: Vec<PendingConnector> = Vec::new();

    for node in &ir.nodes {
        if matches!(node.payload, Payload::Group) {
            continue;
        }
        let is_hidden = ir.hidden || node.hidden || group_hidden_any(node, &group_parent, &group_hidden);
        let group = node.parent_group.as_deref().map(|parent| {
            let root = root_group(parent, &group_parent);
            group_ids
                .entry(root)
                .or_insert_with(|| format!("grp_{}", uuid_simple()))
                .clone()
        });

        match &node.payload {
            Payload::Shape(data) => {
                let Some(bbox) = bbox_of(node, origin) else {
                    issues.push(issue("invalid_geometry", IssueSeverity::Warning, Some(ir.ordinal), node.key.clone()));
                    continue;
                };
                if bbox.shear > 0.01 {
                    issues.push(issue(
                        "shear_approximated",
                        IssueSeverity::Warning,
                        Some(ir.ordinal),
                        format!("non-orthogonal transform on {}", node.key),
                    ));
                }
                if bbox.flipped {
                    issues.push(issue(
                        "mirror_approximated",
                        IssueSeverity::Warning,
                        Some(ir.ordinal),
                        format!("flip cannot be expressed natively on {}", node.key),
                    ));
                }
                let has_text = data.text.is_some();
                let is_text_box = has_text && data.fill.is_none() && data.stroke.is_none();
                let mut label = data.text.as_ref().map(|p| paragraphs_text(p));
                let (kind, mut corner) = if is_text_box {
                    ("text", 0.0)
                } else {
                    preset_kind(&data.preset, &mut issues, ir.ordinal, &node.key)
                };
                let mut style = shape_style(data, is_text_box);
                if has_text {
                    let first = first_run(data.text.as_deref().unwrap_or(&[]));
                    let mut text_issue = TextIssue::default();
                    apply_text_style(&mut style, first, data.text.as_deref(), &mut warned_fonts, &mut issues, ir.ordinal);
                    if let Some(p) = data.text.as_deref() {
                        if mixed_runs(p) {
                            text_issue.mixed = true;
                        }
                    }
                    if let Some(r) = first {
                        if r.bold {
                            text_issue.bold = true;
                        }
                        if r.italic {
                            text_issue.italic = true;
                        }
                    }
                    if text_issue.any() {
                        issues.push(issue(
                            "text_format_approximated",
                            IssueSeverity::Warning,
                            Some(ir.ordinal),
                            format!("{} on {}", text_issue.describe(), node.key),
                        ));
                    }
                    if let Some(v) = data.vertical.as_deref().filter(|v| *v != "horz") {
                        if kind == "text" {
                            let (new_w, new_h, add) = match v {
                                "vert270" => (bbox.h, bbox.w, 270.0),
                                "vert" => (bbox.h, bbox.w, 90.0),
                                _ => {
                                    issues.push(issue(
                                        "text_orientation_approximated",
                                        IssueSeverity::Warning,
                                        Some(ir.ordinal),
                                        format!("{v} on {}", node.key),
                                    ));
                                    (bbox.w, bbox.h, 0.0)
                                }
                            };
                            let mut element = make_element(kind, &bbox, new_w, new_h, (bbox.rotation + add).rem_euclid(360.0), is_hidden);
                            element.style = style;
                            element.label = label.take();
                            element.group = group;
                            element.author = Some(Author::Import);
                            push_text_overflow(&mut issues, &element, ir.ordinal);
                            record_source(&mut source_ids, node.origin, node.source_id, elements.len(), &mut issues, ir.ordinal);
                            elements.push(element);
                            continue;
                        }
                        issues.push(issue(
                            "text_orientation_approximated",
                            IssueSeverity::Warning,
                            Some(ir.ordinal),
                            format!("{v} on {}", node.key),
                        ));
                    }
                }
                let mut element = make_element(kind, &bbox, bbox.w, bbox.h, bbox.rotation, is_hidden);
                if kind == "rect" && data.preset == "roundRect" {
                    corner = (bbox.w.min(bbox.h) * 0.166_67).max(0.0);
                }
                style.corner_radius = corner;
                element.style = style;
                element.label = label;
                element.group = group;
                element.author = Some(Author::Import);
                if kind == "text" {
                    push_text_overflow(&mut issues, &element, ir.ordinal);
                }
                let idx = elements.len();
                record_source(&mut source_ids, node.origin, node.source_id, idx, &mut issues, ir.ordinal);
                elements.push(element);
            }
            Payload::CustomPath { paths, .. } => {
                issues.push(issue(
                    "unsupported_object",
                    IssueSeverity::Warning,
                    Some(ir.ordinal),
                    format!("custom_geometry with {paths} paths on {}", node.key),
                ));
                push_fallback(&mut issues, ir.ordinal, "custom geometry");
            }
            Payload::Connector { preset, start, end, stroke, dash, start_head, end_head } => {
                if node.transform.iter().any(|v| !v.is_finite()) {
                    issues.push(issue("invalid_geometry", IssueSeverity::Warning, Some(ir.ordinal), node.key.clone()));
                    continue;
                }
                let p0 = point_of(node.transform, node.rect.w, node.rect.h, origin, 0.0, 0.0);
                let p1 = point_of(node.transform, node.rect.w, node.rect.h, origin, node.rect.w, node.rect.h);
                let (x, y, w, h, local) = line_box(p0, p1);
                let start_h = map_head(start_head.as_deref(), &mut issues, ir.ordinal, &node.key);
                let end_h = map_head(end_head.as_deref(), &mut issues, ir.ordinal, &node.key);
                let has_head = start_h != Arrowhead::None || end_h != Arrowhead::None;
                let kind = if has_head { "arrow" } else { "line" };
                let mut element = Element::new(kind, 0.0, 0.0);
                element.id = fresh_id("el");
                element.x = x;
                element.y = y;
                element.w = w;
                element.h = h;
                element.points = local;
                element.rotation = 0.0;
                element.hidden = is_hidden;
                element.group = group;
                element.author = Some(Author::Import);
                let resolved_dash = map_dash(dash.as_deref(), &mut issues, ir.ordinal, &node.key);
                let route = map_route(preset, &mut issues, ir.ordinal, &node.key);
                let mut style = Style {
                    stroke: "transparent".into(),
                    fill: "transparent".into(),
                    stroke_width: 0.0,
                    corner_radius: 8.0,
                    opacity: 1.0,
                    fill_style: FillStyle::None,
                    dash: resolved_dash,
                    route,
                    arrow_start: None,
                    arrow_end: None,
                    font_size: None,
                    align: None,
                    text_color: None,
                    ..Style::default()
                };
                if let Some(s) = stroke {
                    style.stroke = rgba_hex(s.color);
                    style.stroke_width = world_width(s.width_pt, &mut issues, ir.ordinal, &node.key);
                    style.opacity = s.color.alpha.clamp(0.0, 1.0) as f32;
                }
                if has_head {
                    style.arrow_start = Some(start_h);
                    style.arrow_end = Some(end_h);
                }
                element.style = style;
                let idx = elements.len();
                pending.push(PendingConnector {
                    index: idx,
                    origin: node.origin,
                    start: *start,
                    end: *end,
                    key: node.key.clone(),
                });
                elements.push(element);
            }
            Payload::Picture { image_part, crop } => {
                let Some(bbox) = bbox_of(node, origin) else {
                    issues.push(issue("invalid_geometry", IssueSeverity::Warning, Some(ir.ordinal), node.key.clone()));
                    continue;
                };
                if bbox.flipped {
                    issues.push(issue(
                        "mirror_approximated",
                        IssueSeverity::Warning,
                        Some(ir.ordinal),
                        format!("flip cannot be expressed natively on {}", node.key),
                    ));
                }
                let Some(part) = image_part.as_deref() else {
                    issues.push(issue(
                        "image_missing",
                        IssueSeverity::Warning,
                        Some(ir.ordinal),
                        format!("no embedded image on {}", node.key),
                    ));
                    continue;
                };
                if !image_cache.contains_key(part) {
                    let resolved = match source.read_part(part)? {
                        None => {
                            issues.push(issue(
                                "image_missing",
                                IssueSeverity::Warning,
                                Some(ir.ordinal),
                                format!("{part} not found in package"),
                            ));
                            None
                        }
                        Some(bytes) => match crate::assets::sniff(&bytes) {
                            Err(e) => {
                                issues.push(issue(
                                    "image_invalid",
                                    IssueSeverity::Warning,
                                    Some(ir.ordinal),
                                    format!("{part}: {e}"),
                                ));
                                None
                            }
                            Ok(_) => match assets.add_bytes(&bytes) {
                                Ok(added) => {
                                    let reference = AssetRef {
                                        name: added.name.clone(),
                                        natural: added.natural,
                                        source_part: part.to_string(),
                                    };
                                    if asset_names.insert(added.name) {
                                        assets_out.push(reference.clone());
                                    }
                                    Some(reference)
                                }
                                Err(e) => {
                                    return Err(PptxError::new(
                                        "asset_store_failed",
                                        format!("{part}: {e}"),
                                    ));
                                }
                            },
                        },
                    };
                    image_cache.insert(part.to_string(), resolved);
                }
                let Some(asset) = image_cache.get(part).cloned().flatten() else {
                    continue;
                };
                let crop_value = match picture_crop(*crop) {
                    Some(c) => Some(c),
                    None => {
                        issues.push(issue(
                            "image_crop_invalid",
                            IssueSeverity::Warning,
                            Some(ir.ordinal),
                            format!("invalid crop on {}", node.key),
                        ));
                        None
                    }
                };
                let mut element = make_element("image", &bbox, bbox.w, bbox.h, bbox.rotation, is_hidden);
                element.image = Some(ImageData {
                    asset: asset.name.clone(),
                    natural: asset.natural,
                    crop: crop_value,
                    alt: (!node.name.trim().is_empty()).then(|| node.name.clone()),
                    ..ImageData::default()
                });
                element.style = Style {
                    stroke: "transparent".into(),
                    fill: "transparent".into(),
                    stroke_width: 0.0,
                    corner_radius: 0.0,
                    opacity: 1.0,
                    fill_style: FillStyle::None,
                    ..Style::default()
                };
                element.group = group;
                element.author = Some(Author::Import);
                let idx = elements.len();
                record_source(&mut source_ids, node.origin, node.source_id, idx, &mut issues, ir.ordinal);
                elements.push(element);
            }
            Payload::Table(grid) => {
                let Some(bbox) = bbox_of(node, origin) else {
                    issues.push(issue("invalid_geometry", IssueSeverity::Warning, Some(ir.ordinal), node.key.clone()));
                    continue;
                };
                if bbox.flipped {
                    issues.push(issue(
                        "mirror_approximated",
                        IssueSeverity::Warning,
                        Some(ir.ordinal),
                        format!("flip cannot be expressed natively on {}", node.key),
                    ));
                }
                let rows: Vec<Vec<String>> = grid
                    .rows
                    .iter()
                    .map(|r| r.cells.iter().map(|c| c.text.clone()).collect())
                    .collect();
                let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
                let bytes: usize = rows.iter().flatten().map(String::len).sum();
                if rows.len() > 2_000 || cols > 200 || bytes > 500_000 {
                    issues.push(issue(
                        "table_exceeds_native_limits",
                        IssueSeverity::Warning,
                        Some(ir.ordinal),
                        format!("{} rows, {} columns, {} bytes on {}", rows.len(), cols, bytes, node.key),
                    ));
                    push_fallback(&mut issues, ir.ordinal, "oversized table");
                    continue;
                }
                if let Some((row, col, span)) = first_merge(grid) {
                    issues.push(issue(
                        "table_merged_cells_flattened",
                        IssueSeverity::Warning,
                        Some(ir.ordinal),
                        format!("merged cell flattened: row {} col {} gridSpan {}", row + 1, col + 1, span),
                    ));
                }
                if grid.rows.iter().any(|r| r.cells.iter().any(|c| c.fill.is_some())) {
                    issues.push(issue(
                        "table_style_approximated",
                        IssueSeverity::Warning,
                        Some(ir.ordinal),
                        format!("cell fills are not represented on {}", node.key),
                    ));
                }
                let mut element = make_element("table", &bbox, bbox.w, bbox.h, bbox.rotation, is_hidden);
                element.table = Some(TableData {
                    rows,
                    header: grid.header_row,
                    row_ids: Vec::new(),
                });
                element.style = Style {
                    stroke: "auto".into(),
                    fill: "auto".into(),
                    stroke_width: 1.0,
                    corner_radius: 0.0,
                    opacity: 1.0,
                    fill_style: FillStyle::Solid,
                    text_color: None,
                    ..Style::default()
                };
                element.group = group;
                element.author = Some(Author::Import);
                let idx = elements.len();
                record_source(&mut source_ids, node.origin, node.source_id, idx, &mut issues, ir.ordinal);
                elements.push(element);
            }
            Payload::Chart(spec) => {
                let Some(bbox) = bbox_of(node, origin) else {
                    issues.push(issue("invalid_geometry", IssueSeverity::Warning, Some(ir.ordinal), node.key.clone()));
                    continue;
                };
                if bbox.flipped {
                    issues.push(issue(
                        "mirror_approximated",
                        IssueSeverity::Warning,
                        Some(ir.ordinal),
                        format!("flip cannot be expressed natively on {}", node.key),
                    ));
                }
                if let Some(reason) = spec.unsupported {
                    issues.push(issue(
                        "unsupported_chart",
                        IssueSeverity::Warning,
                        Some(ir.ordinal),
                        format!("{reason} on {}", node.key),
                    ));
                    push_fallback(&mut issues, ir.ordinal, "unsupported chart");
                    continue;
                }
                let Some(kind) = spec.kind else {
                    issues.push(issue(
                        "unsupported_chart",
                        IssueSeverity::Warning,
                        Some(ir.ordinal),
                        format!("no chart type on {}", node.key),
                    ));
                    push_fallback(&mut issues, ir.ordinal, "unsupported chart");
                    continue;
                };
                for (si, series) in spec.series.iter().enumerate() {
                    for (i, value) in series.values.iter().enumerate() {
                        if value.is_none() {
                            issues.push(issue(
                                "chart_missing_point",
                                IssueSeverity::Warning,
                                Some(ir.ordinal),
                                format!("series {} point idx {} absent", si, i),
                            ));
                        }
                    }
                }
                let source_text = match native_chart_source(kind, spec) {
                    Ok(text) => text,
                    Err(detail) => {
                        issues.push(issue(
                            "chart_unrepresentable",
                            IssueSeverity::Warning,
                            Some(ir.ordinal),
                            format!("{detail} on {}", node.key),
                        ));
                        push_fallback(&mut issues, ir.ordinal, "unsupported chart data");
                        continue;
                    }
                };
                let mut element = make_element("chart", &bbox, bbox.w, bbox.h, bbox.rotation, is_hidden);
                element.chart = Some(ChartData { text: source_text, reveal: None });
                element.style = Style {
                    stroke: "transparent".into(),
                    fill: "transparent".into(),
                    stroke_width: 0.0,
                    corner_radius: 0.0,
                    opacity: 1.0,
                    fill_style: FillStyle::None,
                    ..Style::default()
                };
                element.group = group;
                element.author = Some(Author::Import);
                let idx = elements.len();
                record_source(&mut source_ids, node.origin, node.source_id, idx, &mut issues, ir.ordinal);
                elements.push(element);
            }
            Payload::Unsupported { reason } => {
                let code = if *reason == "smartart" { "smartart_not_authored" } else { "unsupported_object" };
                let severity = if *reason == "smartart" { IssueSeverity::Info } else { IssueSeverity::Warning };
                issues.push(issue(code, severity, Some(ir.ordinal), format!("{reason} on {}", node.key)));
                push_fallback(&mut issues, ir.ordinal, reason);
            }
            Payload::Group => {}
        }
    }

    // Second pass: resolve connector bindings once every target element exists.
    for link in pending {
        if link.start.is_none() && link.end.is_none() {
            continue;
        }
        let mut bindings = Bindings::default();
        let mut bound = false;
        for (is_start, spec) in [(true, link.start), (false, link.end)] {
            let Some((target_id, site)) = spec else { continue };
            let Some(&target_index) = source_ids.get(&(link.origin, target_id)) else {
                issues.push(issue(
                    "connector_target_missing",
                    IssueSeverity::Warning,
                    Some(ir.ordinal),
                    format!(
                        "{} target shape id {target_id} not found",
                        if is_start { "start" } else { "end" }
                    ),
                ));
                continue;
            };
            let anchor = match site_anchor(site) {
                Some(fraction) => Anchor::At(fraction),
                None => {
                    let connector = &elements[link.index];
                    let point = if is_start {
                        connector.points.first().copied().unwrap_or([0.0, 0.0])
                    } else {
                        connector.points.last().copied().unwrap_or([0.0, 0.0])
                    };
                    let px = connector.x + point[0];
                    let py = connector.y + point[1];
                    let target = &elements[target_index];
                    let frac = [
                        if target.w.abs() > 0.001 { ((px - target.x) / target.w).clamp(0.0, 1.0) } else { 0.5 },
                        if target.h.abs() > 0.001 { ((py - target.y) / target.h).clamp(0.0, 1.0) } else { 0.5 },
                    ];
                    issues.push(issue(
                        "connector_site_unsupported",
                        IssueSeverity::Warning,
                        Some(ir.ordinal),
                        format!("site {site} on {} for {}", if is_start { "start" } else { "end" }, link.key),
                    ));
                    Anchor::At(frac)
                }
            };
            if is_start {
                bindings.start_id = Some(elements[target_index].id.clone());
                bindings.start_anchor = Some(anchor);
            } else {
                bindings.end_id = Some(elements[target_index].id.clone());
                bindings.end_anchor = Some(anchor);
            }
            bound = true;
        }
        if bound {
            elements[link.index].bindings = Some(bindings);
        }
    }

    Ok(SlideConversion {
        ordinal: ir.ordinal,
        label: ir.label.clone(),
        hidden: ir.hidden,
        size_pt: ir.size_pt,
        world_size: size_world,
        scene,
        elements,
        assets: assets_out,
        issues,
    })
}

struct PendingConnector {
    index: usize,
    origin: Origin,
    start: Option<(u32, u32)>,
    end: Option<(u32, u32)>,
    key: String,
}

#[derive(Default)]
struct TextIssue {
    mixed: bool,
    bold: bool,
    italic: bool,
}

impl TextIssue {
    fn any(&self) -> bool {
        self.mixed || self.bold || self.italic
    }
    fn describe(&self) -> String {
        let mut parts = Vec::new();
        if self.mixed {
            parts.push("mixed run styling");
        }
        if self.bold {
            parts.push("bold");
        }
        if self.italic {
            parts.push("italic");
        }
        parts.join(", ")
    }
}

struct Bbox {
    center: [f32; 2],
    w: f32,
    h: f32,
    rotation: f32,
    flipped: bool,
    shear: f32,
}

fn bbox_of(node: &Node, origin: [f32; 2]) -> Option<Bbox> {
    let t = node.transform;
    if t.iter().any(|v| !v.is_finite()) || !node.rect.w.is_finite() || !node.rect.h.is_finite() {
        return None;
    }
    let a = t[0];
    let b = t[1];
    let c = t[2];
    let d = t[3];
    let sx = (a * a + b * b).sqrt();
    let sy = (c * c + d * d).sqrt();
    if !sx.is_finite() || !sy.is_finite() || sx <= 0.0 || sy <= 0.0 {
        return None;
    }
    let det = a * d - b * c;
    let flipped = det < 0.0;
    let (rx, ry) = if flipped { (-a, -b) } else { (a, b) };
    let rotation = ry.atan2(rx).to_degrees().rem_euclid(360.0) as f32;
    let shear = ((a * c + b * d).abs() / (sx * sy)) as f32;
    let (cx, cy) = transform::apply(t, (node.rect.w / 2.0, node.rect.h / 2.0));
    let center = [
        origin[0] + (cx * PT_TO_WORLD) as f32,
        origin[1] + (cy * PT_TO_WORLD) as f32,
    ];
    let w = (node.rect.w * sx * PT_TO_WORLD) as f32;
    let h = (node.rect.h * sy * PT_TO_WORLD) as f32;
    if ![center[0], center[1], w, h, rotation].iter().all(|v| v.is_finite()) {
        return None;
    }
    Some(Bbox { center, w: w.max(0.0), h: h.max(0.0), rotation, flipped, shear })
}

fn point_of(t: Affine, _w: f64, _h: f64, origin: [f32; 2], x: f64, y: f64) -> [f32; 2] {
    let (px, py) = transform::apply(t, (x, y));
    [
        origin[0] + (px * PT_TO_WORLD) as f32,
        origin[1] + (py * PT_TO_WORLD) as f32,
    ]
}

fn line_box(p0: [f32; 2], p1: [f32; 2]) -> (f32, f32, f32, f32, Vec<[f32; 2]>) {
    let x = p0[0].min(p1[0]);
    let y = p0[1].min(p1[1]);
    let w = (p1[0] - p0[0]).abs();
    let h = (p1[1] - p0[1]).abs();
    (x, y, w, h, vec![[p0[0] - x, p0[1] - y], [p1[0] - x, p1[1] - y]])
}

fn make_element(kind: &str, bbox: &Bbox, w: f32, h: f32, rotation: f32, hidden: bool) -> Element {
    let mut e = Element::new(kind, 0.0, 0.0);
    e.id = fresh_id("el");
    e.x = bbox.center[0] - w / 2.0;
    e.y = bbox.center[1] - h / 2.0;
    e.w = w.max(0.0);
    e.h = h.max(0.0);
    e.rotation = rotation;
    e.hidden = hidden;
    e
}

fn fresh_id(prefix: &str) -> String {
    format!("{prefix}_{}", uuid_simple())
}

fn uuid_simple() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

fn record_source(
    map: &mut HashMap<(Origin, u32), usize>,
    origin: Origin,
    source_id: Option<u32>,
    index: usize,
    issues: &mut Vec<Issue>,
    ordinal: u32,
) -> Option<usize> {
    let id = source_id?;
    if let Some(existing) = map.get(&(origin, id)).copied() {
        issues.push(issue(
            "duplicate_shape_id",
            IssueSeverity::Warning,
            Some(ordinal),
            format!("shape id {id} appears more than once; binding uses the first"),
        ));
        return Some(existing);
    }
    map.insert((origin, id), index);
    Some(index)
}

fn group_hidden_any(
    node: &Node,
    group_parent: &HashMap<String, Option<String>>,
    group_hidden: &HashMap<String, bool>,
) -> bool {
    let mut cur = node.parent_group.as_deref();
    let mut seen = HashSet::new();
    while let Some(key) = cur {
        if !seen.insert(key) {
            break;
        }
        if group_hidden.get(key).copied().unwrap_or(false) {
            return true;
        }
        cur = group_parent.get(key).and_then(Option::as_deref);
    }
    false
}

fn root_group(parent: &str, group_parent: &HashMap<String, Option<String>>) -> String {
    let mut root = parent.to_string();
    let mut seen = HashSet::new();
    while seen.insert(root.clone()) {
        match group_parent.get(&root).and_then(|up| up.clone()) {
            Some(up) => root = up,
            None => break,
        }
    }
    root
}

fn shape_style(data: &ShapeData, is_text_box: bool) -> Style {
    let mut opacity = 1.0_f32;
    let mut fill = "transparent".to_string();
    let mut fill_style = FillStyle::None;
    let mut stroke = "transparent".to_string();
    let mut stroke_width = 0.0_f32;
    if !is_text_box {
        if let Some(c) = data.fill {
            fill = rgba_hex(c);
            fill_style = FillStyle::Solid;
            opacity = opacity.min(c.alpha.clamp(0.0, 1.0) as f32);
        }
        if let Some(s) = data.stroke {
            stroke = rgba_hex(s.color);
            stroke_width = world_width_clamped(s.width_pt);
            opacity = opacity.min(s.color.alpha.clamp(0.0, 1.0) as f32);
        }
    }
    Style {
        stroke,
        fill,
        stroke_width,
        corner_radius: 0.0,
        roughness: 0.0,
        opacity,
        fill_style,
        ..Style::default()
    }
}

fn apply_text_style(
    style: &mut Style,
    first: Option<&Run>,
    paragraphs: Option<&[Paragraph]>,
    warned_fonts: &mut HashSet<String>,
    issues: &mut Vec<Issue>,
    ordinal: u32,
) {
    let size_pt = first.and_then(|r| r.size_pt).unwrap_or(18.0);
    let size_world = ((size_pt.max(1.0) * PT_TO_WORLD) as f32).clamp(1.0, 2_000.0);
    let color = first.and_then(|r| r.color).unwrap_or(Rgba { rgb: [0, 0, 0], alpha: 1.0 });
    let text_color = rgba_hex(color);
    let font = map_font(first.and_then(|r| r.family.as_deref()), warned_fonts, issues, ordinal);
    let align = paragraphs
        .and_then(|p| p.iter().find_map(|p| p.align.as_deref()))
        .map(map_align)
        .unwrap_or(Align::Left);
    style.font = Some(font);
    style.font_size = Some(size_world);
    style.align = Some(align);
    style.text_color = Some(text_color.clone());
    if color.alpha < 1.0 {
        style.opacity = style.opacity.min(color.alpha.clamp(0.0, 1.0) as f32);
    }
}

fn map_font(
    family: Option<&str>,
    warned: &mut HashSet<String>,
    issues: &mut Vec<Issue>,
    ordinal: u32,
) -> Font {
    let Some(name) = family.filter(|s| !s.trim().is_empty()) else {
        return Font::Sans;
    };
    let lower = name.to_ascii_lowercase();
    let (font, generic) = if lower.contains("courier")
        || lower.contains("consolas")
        || lower.contains("mono")
        || lower.contains("menlo")
        || lower.contains("lucida console")
    {
        (Font::Mono, "mono")
    } else if lower.contains("georgia")
        || lower.contains("times")
        || lower.contains("serif")
        || lower.contains("cambria")
        || lower.contains("garamond")
        || lower.contains("book antiqua")
    {
        (Font::Serif, "serif")
    } else if lower.contains("comic")
        || lower.contains("script")
        || lower.contains("hand")
        || lower.contains("bradley")
        || lower.contains("chalk")
    {
        (Font::Hand, "hand")
    } else {
        (Font::Sans, "sans")
    };
    if !matches!(lower.as_str(), "sans" | "serif" | "mono" | "hand") && warned.insert(name.to_string()) {
        issues.push(issue(
            "font_substituted",
            IssueSeverity::Info,
            Some(ordinal),
            format!("{name} -> {generic}"),
        ));
    }
    font
}

fn map_align(value: &str) -> Align {
    match value {
        "ctr" | "center" => Align::Center,
        "r" | "right" => Align::Right,
        _ => Align::Left,
    }
}

fn paragraphs_text(paras: &[Paragraph]) -> String {
    paras
        .iter()
        .map(|p| {
            let body: String = p.runs.iter().map(|r| r.text.as_str()).collect();
            if body.is_empty() {
                return String::new();
            }
            let mut line = String::new();
            if let Some(bullet) = &p.bullet {
                line.push_str(bullet);
            }
            line.push_str(&body);
            line
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn first_run(paras: &[Paragraph]) -> Option<&Run> {
    paras.iter().flat_map(|p| p.runs.iter()).next()
}

fn mixed_runs(paras: &[Paragraph]) -> bool {
    let runs: Vec<&Run> = paras.iter().flat_map(|p| p.runs.iter()).filter(|r| !r.text.is_empty()).collect();
    let Some(first) = runs.first() else { return false };
    runs.iter().skip(1).any(|r| {
        r.size_pt != first.size_pt
            || r.bold != first.bold
            || r.italic != first.italic
            || r.family != first.family
            || r.color.map(|c| (c.rgb, (c.alpha * 1000.0).round() as i32))
                != first.color.map(|c| (c.rgb, (c.alpha * 1000.0).round() as i32))
    })
}

fn push_text_overflow(issues: &mut Vec<Issue>, element: &Element, ordinal: u32) {
    if let Some(needed) = crate::render::text::height_needed(element) {
        issues.push(issue(
            "text_overflow",
            IssueSeverity::Warning,
            Some(ordinal),
            format!("text needs about {needed:.1} world units of height"),
        ));
    }
}

fn preset_kind(
    preset: &str,
    issues: &mut Vec<Issue>,
    ordinal: u32,
    key: &str,
) -> (&'static str, f32) {
    match preset {
        "rect" | "flowChartProcess" | "flowChartPredefinedProcess" | "flowChartInternalStorage"
        | "flowChartDocument" | "flowChartMultidocument" | "flowChartPreparation" | "flowChartManualInput"
        | "flowChartManualOperation" | "flowChartOffpageConnector" | "frame" | "can" | "cube" => ("rect", 0.0),
        "roundRect" | "flowChartAlternateProcess" | "flowChartTerminator" => ("rect", 0.0),
        "ellipse" | "circle" | "flowChartConnector" => ("ellipse", 0.0),
        "diamond" | "flowChartDecision" => ("diamond", 0.0),
        _ => {
            issues.push(issue(
                "geometry_approximated",
                IssueSeverity::Warning,
                Some(ordinal),
                format!("preset {preset} lowered as rectangle on {key}"),
            ));
            ("rect", 0.0)
        }
    }
}

fn map_route(preset: &str, issues: &mut Vec<Issue>, ordinal: u32, key: &str) -> Route {
    if preset.starts_with("bentConnector") {
        Route::Elbow
    } else if preset.starts_with("curvedConnector") {
        Route::Curved
    } else if preset == "line" || preset == "straightConnector1" || preset.starts_with("straightConnector") {
        Route::Straight
    } else {
        issues.push(issue(
            "connector_geometry_approximated",
            IssueSeverity::Warning,
            Some(ordinal),
            format!("{preset} routed straight on {key}"),
        ));
        Route::Straight
    }
}

fn map_dash(
    dash: Option<&str>,
    issues: &mut Vec<Issue>,
    ordinal: u32,
    key: &str,
) -> Dash {
    let Some(value) = dash else { return Dash::Solid };
    match value {
        "solid" => Dash::Solid,
        "dot" | "sysDot" => Dash::Dotted,
        "dash" | "lgDash" | "sysDash" | "dashDot" | "lgDashDot" | "lgDashDotDot" | "sysDashDot"
        | "sysDashDotDot" => Dash::Dashed,
        other => {
            issues.push(issue(
                "dash_approximated",
                IssueSeverity::Warning,
                Some(ordinal),
                format!("dash {other} lowered solid on {key}"),
            ));
            Dash::Solid
        }
    }
}

fn map_head(
    head: Option<&str>,
    issues: &mut Vec<Issue>,
    ordinal: u32,
    key: &str,
) -> Arrowhead {
    match head {
        None | Some("none" | "") => Arrowhead::None,
        Some("triangle") => Arrowhead::Triangle,
        Some("arrow") => Arrowhead::Arrow,
        Some("stealth") => Arrowhead::Arrow,
        Some("diamond") => Arrowhead::Diamond,
        Some("oval") => Arrowhead::Dot,
        Some(other) => {
            issues.push(issue(
                "arrowhead_approximated",
                IssueSeverity::Warning,
                Some(ordinal),
                format!("arrowhead {other} lowered as triangle on {key}"),
            ));
            Arrowhead::Triangle
        }
    }
}

fn site_anchor(site: u32) -> Option<[f32; 2]> {
    match site {
        0 => Some([0.5, 0.0]),
        1 => Some([0.0, 0.5]),
        2 => Some([0.5, 1.0]),
        3 => Some([1.0, 0.5]),
        _ => None,
    }
}

fn first_merge(grid: &super::tables::Grid) -> Option<(usize, usize, u32)> {
    for (r, row) in grid.rows.iter().enumerate() {
        for (c, cell) in row.cells.iter().enumerate() {
            if cell.continuation || cell.grid_span > 1 || cell.row_span > 1 {
                return Some((r, c, cell.grid_span));
            }
        }
    }
    None
}

fn picture_crop(crop: [f64; 4]) -> Option<[f32; 4]> {
    if crop.iter().any(|v| !v.is_finite() || *v < 0.0) {
        return None;
    }
    let [l, t, r, b] = crop;
    if l + r >= 1.0 - 1e-6 || t + b >= 1.0 - 1e-6 {
        return None;
    }
    if [l, t, r, b].iter().all(|v| v.abs() < 1e-6) {
        return None;
    }
    let w = (1.0 - l - r).clamp(0.0, 1.0) as f32;
    let h = (1.0 - t - b).clamp(0.0, 1.0) as f32;
    Some([l as f32, t as f32, w, h])
}

fn native_chart_source(
    kind: super::charts::ChartKind,
    spec: &super::charts::ChartSpec,
) -> Result<String, String> {
    let out_kind = match kind {
        super::charts::ChartKind::Bar => ChartOutKind::Bar,
        super::charts::ChartKind::Line => ChartOutKind::Line,
        super::charts::ChartKind::Pie => ChartOutKind::Pie,
        super::charts::ChartKind::Doughnut => ChartOutKind::Donut,
        super::charts::ChartKind::Area => ChartOutKind::Area,
        super::charts::ChartKind::Scatter => ChartOutKind::Scatter,
    };
    let points = spec
        .categories
        .len()
        .max(spec.series.iter().map(|s| s.values.len()).max().unwrap_or(0));
    let mut header = vec!["Category".to_string()];
    for (i, s) in spec.series.iter().enumerate() {
        let name = s
            .name
            .as_deref()
            .filter(|n| !n.trim().is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| format!("Series {}", i + 1));
        header.push(name);
    }
    let mut rows = vec![header];
    for i in 0..points {
        let category = spec.categories.get(i).cloned().unwrap_or_default();
        let mut row = vec![category];
        for s in &spec.series {
            row.push(match s.values.get(i) {
                Some(Some(v)) if v.is_finite() => v.to_string(),
                _ => String::new(),
            });
        }
        rows.push(row);
    }
    let csv = chart::csv_rows(&rows);
    let mut chart = chart::Chart::new(out_kind);
    chart.title = spec.title.clone();
    chart.first_name = "Category".into();
    chart.set_data(&csv)?;
    let source = chart.to_source();
    chart::check(&source)?;
    if source.chars().count() > chart::MAX_CHARS {
        return Err("chart source exceeds limit".into());
    }
    Ok(source)
}

fn world_width(width_pt: f64, issues: &mut Vec<Issue>, ordinal: u32, key: &str) -> f32 {
    let value = width_pt * PT_TO_WORLD;
    if !value.is_finite() || value > 100.0 {
        issues.push(issue(
            "stroke_width_clamped",
            IssueSeverity::Warning,
            Some(ordinal),
            format!("stroke width clamped on {key}"),
        ));
    }
    if value.is_finite() { (value as f32).clamp(0.0, 100.0) } else { 1.0 }
}

fn world_width_clamped(width_pt: f64) -> f32 {
    let value = width_pt * PT_TO_WORLD;
    if value.is_finite() { (value as f32).clamp(0.0, 100.0) } else { 0.0 }
}

fn rgba_hex(c: Rgba) -> String {
    rgb_hex(c.rgb)
}

fn rgb_hex(rgb: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2])
}

fn issue(code: &'static str, severity: IssueSeverity, ordinal: Option<u32>, detail: impl Into<String>) -> Issue {
    Issue { code, severity, ordinal, detail: detail.into() }
}

fn severity_for(code: &str) -> IssueSeverity {
    match code {
        "hidden_slide_excluded_by_default" | "smartart_not_authored" | "font_substituted" => IssueSeverity::Info,
        _ => IssueSeverity::Warning,
    }
}

fn push_fallback(issues: &mut Vec<Issue>, ordinal: u32, reason: &str) {
    issues.push(issue(
        Unavailable::MissingRenderer.code(),
        IssueSeverity::Warning,
        Some(ordinal),
        format!("fallback image unavailable for {reason}"),
    ));
}
