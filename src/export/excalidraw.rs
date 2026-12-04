//! Excalidraw's JSON, so a drawing opens and keeps editing there: shapes, bound arrows, free
//! strokes and text. Shapes keep their colours, dashes and roughness; a hand's look becomes
//! Excalidraw's own roughness.
use crate::geometry;
use crate::render::{self, Theme, text};
use crate::scene::{Arrowhead, Dash, Document, Element, FillStyle, Hand};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

fn hex(c: rune::Color) -> String {
    c.hex()[..7].to_owned()
}

fn roughness(hand: Option<Hand>) -> u8 {
    match hand {
        None | Some(Hand::Clean) => 0,
        Some(Hand::Careful) => 0,
        Some(Hand::Sketch) | Some(Hand::Mine) => 1,
        Some(Hand::Loose) => 2,
    }
}

fn arrowhead(head: Option<Arrowhead>, default: bool) -> Value {
    match head {
        None if default => json!("arrow"),
        None => Value::Null,
        Some(Arrowhead::None) => Value::Null,
        Some(Arrowhead::Arrow | Arrowhead::Many | Arrowhead::ZeroOrMany | Arrowhead::OneOrMany) => {
            json!("arrow")
        }
        Some(Arrowhead::Triangle) => json!("triangle"),
        Some(Arrowhead::Dot) => json!("circle"),
        Some(Arrowhead::Bar | Arrowhead::One | Arrowhead::ZeroOrOne | Arrowhead::ExactlyOne) => {
            json!("bar")
        }
        Some(Arrowhead::Diamond) => json!("diamond"),
    }
}

/// The fields every Excalidraw element has.
fn common(
    id: &str,
    kind: &str,
    e: &Element,
    index: usize,
    theme: &Theme,
    bound: Vec<Value>,
) -> Value {
    let stroke = theme.color(&e.style.stroke);
    let fill = theme.fill(e);
    let (background, fill_style) = match e.style.fill_style {
        FillStyle::None => ("transparent".to_owned(), "solid"),
        FillStyle::Hatch => (hex(fill), "hachure"),
        FillStyle::Marker => (hex(fill), "solid"),
        FillStyle::Solid if fill.a <= 0.0 => ("transparent".to_owned(), "solid"),
        FillStyle::Solid => (hex(fill), "solid"),
    };
    let dash = match e.style.dash {
        Dash::Solid => "solid",
        Dash::Dashed => "dashed",
        Dash::Dotted => "dotted",
    };
    json!({
        "id": id,
        "type": kind,
        "x": e.x,
        "y": e.y,
        "width": e.w,
        "height": e.h,
        "angle": e.rotation.to_radians(),
        "strokeColor": if stroke.a <= 0.0 { "transparent".to_owned() } else { hex(stroke) },
        "backgroundColor": background,
        "fillStyle": fill_style,
        "strokeWidth": e.style.stroke_width.max(0.0),
        "strokeStyle": dash,
        "roughness": roughness(e.hand),
        "opacity": (e.style.opacity * 100.0).round().clamp(0.0, 100.0),
        "groupIds": [],
        "frameId": null,
        "roundness": if e.style.corner_radius > 0.0 { json!({"type": 3}) } else { Value::Null },
        "seed": index as u64 * 7919 + 1,
        "version": 1,
        "versionNonce": index as u64 * 104729 + 3,
        "isDeleted": false,
        "boundElements": bound,
        "updated": 1,
        "link": null,
        "locked": false
    })
}

/// One label as a bound-less text element, placed as the renderer places it.
fn label(e: &Element, index: usize, theme: &Theme, id: String) -> Option<Value> {
    let placed = text::place(e)?;
    let size = placed.look.size;
    let family = match crate::geometry::font(e) {
        crate::scene::Font::Mono => 3,
        _ => 2,
    };
    let align = match placed.align {
        crate::scene::Align::Left => "left",
        crate::scene::Align::Center => "center",
        crate::scene::Align::Right => "right",
    };
    let content = placed.lines.join("\n");
    let height = placed.lines.len() as f32 * size * text::LINE;
    let mut value = common(&id, "text", e, index, theme, Vec::new());
    let object = value.as_object_mut()?;
    object.insert("x".into(), json!(e.x + placed.at[0]));
    object.insert("y".into(), json!(e.y + placed.at[1]));
    object.insert("width".into(), json!(placed.width));
    object.insert("height".into(), json!(height));
    object.insert("angle".into(), json!(0));
    object.insert("strokeColor".into(), json!(hex(theme.label(e))));
    object.insert("backgroundColor".into(), json!("transparent"));
    object.insert("roundness".into(), Value::Null);
    object.insert("text".into(), json!(content.clone()));
    object.insert("originalText".into(), json!(content));
    object.insert("fontSize".into(), json!(size));
    object.insert("fontFamily".into(), json!(family));
    object.insert("textAlign".into(), json!(align));
    object.insert("verticalAlign".into(), json!("top"));
    // Excalidraw keeps the first line's baseline with the text.
    object.insert("baseline".into(), json!((size * 0.8).round()));
    object.insert("containerId".into(), Value::Null);
    object.insert("lineHeight".into(), json!(text::LINE));
    object.insert("autoResize".into(), json!(true));
    Some(value)
}

/// A stroke's points in document space: its own points, or the path it was drawn as.
fn freehand_points(e: &Element, index: &geometry::Index) -> Vec<geometry::Point> {
    if !e.points.is_empty() {
        return e.points.iter().map(|p| [e.x + p[0], e.y + p[1]]).collect();
    }
    geometry::paths(index, e)
        .into_iter()
        .next()
        .unwrap_or_default()
}

/// The text of a table or code card, as a text element's label (cells joined by tabs).
fn contents(e: &Element) -> Option<Element> {
    let mut text = e.clone();
    text.kind = "text".into();
    text.label = match e.kind.as_str() {
        "markdown" => Some(e.markdown.as_ref()?.text.clone()),
        "table" => {
            let table = e.table.as_ref()?;
            Some(
                table
                    .rows
                    .iter()
                    .map(|row| row.join("  "))
                    .collect::<Vec<_>>()
                    .join("\n"),
            )
        }
        _ => {
            let code = e.code.as_ref()?;
            Some(code.text.clone())
        }
    };
    if e.kind == "code" {
        text.style.font = Some(crate::scene::Font::Mono);
        text.style.font_size = Some(12.0);
    }
    text.style.align = Some(crate::scene::Align::Left);
    text.style.text_color = None;
    text.rotation = 0.0;
    Some(text)
}

/// The drawing as an Excalidraw scene. `only` keeps just those element IDs (and the arrows
/// between them).
pub fn scene(
    document: &Document,
    paper: Option<&str>,
    dark: bool,
    only: Option<&HashSet<String>>,
    assets: &[PathBuf],
) -> Value {
    let theme = Theme::on_paper(paper.or(document.meta.paper.as_deref()), dark);
    let keep = |e: &Element| !e.hidden && only.is_none_or(|set| set.contains(&e.id));
    let ids: HashSet<&str> = document
        .elements
        .iter()
        .filter(|e| keep(e))
        .map(|e| e.id.as_str())
        .collect();
    let order = render::paint_order(document);
    // Arrow IDs by element, and which shapes each arrow is bound to, so the shapes can list it.
    let arrow_ids: HashMap<usize, String> = order
        .iter()
        .filter(|&&i| matches!(document.elements[i].kind.as_str(), "line" | "arrow"))
        .map(|&i| (i, format!("arrow-{}", document.elements[i].id)))
        .collect();
    let mut bound: HashMap<&str, Vec<Value>> = HashMap::new();
    for &i in &order {
        let e = &document.elements[i];
        let Some(id) = arrow_ids.get(&i) else {
            continue;
        };
        let Some(b) = &e.bindings else { continue };
        for target in [&b.start_id, &b.end_id].into_iter().flatten() {
            if ids.contains(target.as_str()) {
                bound
                    .entry(target.as_str())
                    .or_default()
                    .push(json!({"id": id, "type": "arrow"}));
            }
        }
    }
    let geo = geometry::Index::new(document);
    // A timeline is written as the ordinary elements it expands to. Those have no document index,
    // so they are never arrows; they are kept or dropped with their timeline.
    let mut items: Vec<(usize, Element)> = Vec::new();
    for &i in &order {
        let e = &document.elements[i];
        if !keep(e) {
            continue;
        }
        if e.kind == "timeline" {
            items.extend(
                crate::timeline::expand(e, None)
                    .into_iter()
                    .map(|child| (usize::MAX, child)),
            );
        } else {
            items.push((i, e.clone()));
        }
    }
    let mut elements = Vec::new();
    let mut files = serde_json::Map::new();
    for (index, (i, e)) in items.iter().enumerate() {
        let i = *i;
        let id = arrow_ids
            .get(&i)
            .cloned()
            .unwrap_or_else(|| format!("el-{}", e.id));
        let shared = bound.get(e.id.as_str()).cloned().unwrap_or_default();
        match e.kind.as_str() {
            "line" | "arrow" => {
                let points = geometry::arrow_points(document, e);
                if points.len() < 2 {
                    continue;
                }
                let origin = points[0];
                let relative: Vec<Value> = points
                    .iter()
                    .map(|p| json!([p[0] - origin[0], p[1] - origin[1]]))
                    .collect();
                let binding = |target: &Option<String>| match target {
                    Some(t) if ids.contains(t.as_str()) => {
                        json!({"elementId": format!("el-{t}"), "focus": 0, "gap": 1})
                    }
                    _ => Value::Null,
                };
                let (start, end) = e
                    .bindings
                    .as_ref()
                    .map(|b| (binding(&b.start_id), binding(&b.end_id)))
                    .unwrap_or((Value::Null, Value::Null));
                let mut value = common(&id, "arrow", e, index, &theme, Vec::new());
                let object = value.as_object_mut().expect("object");
                object.insert("x".into(), json!(origin[0]));
                object.insert("y".into(), json!(origin[1]));
                object.insert("angle".into(), json!(0));
                object.insert(
                    "width".into(),
                    json!((points.last().unwrap()[0] - origin[0]).abs()),
                );
                object.insert(
                    "height".into(),
                    json!((points.last().unwrap()[1] - origin[1]).abs()),
                );
                object.insert("points".into(), json!(relative));
                object.insert("lastCommittedPoint".into(), Value::Null);
                object.insert(
                    "startArrowhead".into(),
                    arrowhead(e.style.arrow_start, false),
                );
                object.insert("endArrowhead".into(), arrowhead(e.style.arrow_end, true));
                object.insert("startBinding".into(), start);
                object.insert("endBinding".into(), end);
                object.insert("elbowed".into(), json!(false));
                object.insert("roundness".into(), json!({"type": 2}));
                elements.push(value);
            }
            "freehand" => {
                // Points as the strokes are drawn, in document space; a stroke with no points is skipped.
                let world = freehand_points(e, &geo);
                let Some(&origin) = world.first() else {
                    continue;
                };
                // Linear points are relative to the first one, which sits at the element's origin.
                let points: Vec<Value> = world
                    .iter()
                    .map(|p| json!([p[0] - origin[0], p[1] - origin[1]]))
                    .collect();
                if e.closed && world.len() >= 3 {
                    // A closed stroke is a filled polygon: Excalidraw's free strokes cannot be filled.
                    let mut points = points;
                    points.push(json!([0, 0]));
                    let mut value =
                        common(&format!("el-{}", e.id), "line", e, index, &theme, shared);
                    let object = value.as_object_mut().expect("object");
                    object.insert("x".into(), json!(origin[0]));
                    object.insert("y".into(), json!(origin[1]));
                    object.insert("points".into(), json!(points));
                    object.insert("lastCommittedPoint".into(), Value::Null);
                    object.insert("polygon".into(), json!(true));
                    // Linear elements carry their ends too; a polygon has none bound and no heads.
                    object.insert("startBinding".into(), Value::Null);
                    object.insert("endBinding".into(), Value::Null);
                    object.insert("startArrowhead".into(), Value::Null);
                    object.insert("endArrowhead".into(), Value::Null);
                    object.insert("elbowed".into(), json!(false));
                    object.insert("roundness".into(), Value::Null);
                    elements.push(value);
                    if let Some(text) = label(e, index, &theme, format!("lbl-{}", e.id)) {
                        elements.push(text);
                    }
                } else {
                    let mut value = common(
                        &format!("el-{}", e.id),
                        "freedraw",
                        e,
                        index,
                        &theme,
                        shared,
                    );
                    let object = value.as_object_mut().expect("object");
                    object.insert("x".into(), json!(origin[0]));
                    object.insert("y".into(), json!(origin[1]));
                    object.insert("points".into(), json!(points));
                    object.insert("pressures".into(), json!(e.pressure));
                    object.insert("simulatePressure".into(), json!(e.pressure.is_empty()));
                    object.insert("lastCommittedPoint".into(), Value::Null);
                    object.insert("roundness".into(), Value::Null);
                    elements.push(value);
                    if let Some(text) = label(e, index, &theme, format!("lbl-{}", e.id)) {
                        elements.push(text);
                    }
                }
            }
            "text" => {
                if let Some(text) = label(e, index, &theme, format!("el-{}", e.id)) {
                    elements.push(text);
                }
            }
            "image" => match super::picture_file(e, assets) {
                Some((mime, bytes)) => {
                    let file = format!("file-{}", e.id);
                    let mut value =
                        common(&format!("el-{}", e.id), "image", e, index, &theme, shared);
                    let object = value.as_object_mut().expect("object");
                    object.insert("fileId".into(), json!(file));
                    object.insert("status".into(), json!("saved"));
                    object.insert("scale".into(), json!([1, 1]));
                    object.insert("crop".into(), Value::Null);
                    object.insert("roundness".into(), Value::Null);
                    files.insert(
                        file.clone(),
                        json!({
                            "mimeType": mime,
                            "id": file,
                            "dataURL": format!("data:{mime};base64,{}", STANDARD.encode(bytes)),
                            "created": 1,
                            "lastRetrieved": 1
                        }),
                    );
                    elements.push(value);
                }
                // A picture whose file is not there keeps its alt text, as on screen.
                None => {
                    let mut stand_in = e.clone();
                    stand_in.kind = "rect".into();
                    stand_in.label = Some(format!(
                        "{}\nThe image file is missing",
                        e.image
                            .as_ref()
                            .and_then(|i| i.alt.clone())
                            .unwrap_or_else(|| "Image".into())
                    ));
                    elements.push(common(
                        &format!("el-{}", e.id),
                        "rectangle",
                        &stand_in,
                        index,
                        &theme,
                        shared,
                    ));
                    if let Some(text) = label(&stand_in, index, &theme, format!("lbl-{}", e.id)) {
                        elements.push(text);
                    }
                }
            },
            // Excalidraw has no tables, code or Markdown cards: a box, with the cells, code or Markdown
            // source as text in it.
            "table" | "code" | "markdown" => {
                let mut boxed = e.clone();
                boxed.kind = "rect".into();
                boxed.label = None;
                elements.push(common(
                    &format!("el-{}", e.id),
                    "rectangle",
                    &boxed,
                    index,
                    &theme,
                    shared,
                ));
                if let Some(mut content) = contents(e) {
                    content.id = format!("txt-{}", e.id);
                    content.x = e.x + 12.0;
                    content.w = (e.w - 24.0).max(1.0);
                    content.y = e.y + if e.kind == "code" { 40.0 } else { 6.0 };
                    content.h = (e.h - (content.y - e.y) - 6.0).max(1.0);
                    if let Some(text) = label(&content, index, &theme, format!("txt-{}", e.id)) {
                        elements.push(text);
                    }
                }
            }
            kind => {
                let excalidraw = match kind {
                    "ellipse" => "ellipse",
                    "diamond" => "diamond",
                    _ => "rectangle",
                };
                elements.push(common(
                    &format!("el-{}", e.id),
                    excalidraw,
                    e,
                    index,
                    &theme,
                    shared,
                ));
                if let Some(text) = label(e, index, &theme, format!("lbl-{}", e.id)) {
                    elements.push(text);
                }
            }
        }
    }
    json!({
        "type": "excalidraw",
        "version": 2,
        "source": "OpenDraw",
        "elements": elements,
        "appState": {"viewBackgroundColor": paper_hex(&theme), "gridSize": null},
        "files": files
    })
}

fn paper_hex(theme: &Theme) -> String {
    if theme.paper.a <= 0.0 {
        "#ffffff".into()
    } else {
        hex(theme.paper)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{Bindings, Element};

    fn shape(id: &str, x: f32) -> Element {
        let mut e = Element::new("rect", x, 0.0);
        e.id = id.into();
        (e.w, e.h) = (100.0, 60.0);
        e
    }

    #[test]
    fn bound_arrows_name_their_shapes_on_both_ends() {
        let mut d = Document::default();
        d.elements.push(shape("a", 0.0));
        d.elements.push(shape("b", 300.0));
        let mut arrow = Element::new("arrow", 0.0, 0.0);
        arrow.id = "ab".into();
        arrow.points = vec![[0.0, 0.0], [300.0, 0.0]];
        arrow.bindings = Some(Bindings {
            start_id: Some("a".into()),
            end_id: Some("b".into()),
            ..Bindings::default()
        });
        d.elements.push(arrow);
        let scene = scene(&d, None, false, None, &[]);
        let items = scene["elements"].as_array().unwrap();
        let line = items.iter().find(|e| e["type"] == "arrow").unwrap();
        assert_eq!(line["startBinding"]["elementId"], "el-a");
        assert_eq!(line["endBinding"]["elementId"], "el-b");
        let target = items.iter().find(|e| e["id"] == "el-a").unwrap();
        assert_eq!(target["boundElements"][0]["id"], "arrow-ab");
        assert_eq!(line["endArrowhead"], "arrow");
    }

    #[test]
    fn closed_strokes_keep_their_fill_as_polygons() {
        let mut d = Document::default();
        let mut e = Element::new("freehand", 0.0, 0.0);
        e.id = "wash".into();
        e.closed = true;
        e.points = vec![[0.0, 0.0], [50.0, 0.0], [50.0, 50.0]];
        e.brush = Some(crate::scene::Brush::Marker);
        e.style.fill = "#e9772c".into();
        e.style.fill_style = FillStyle::Marker;
        d.elements.push(e);
        let scene = scene(&d, None, false, None, &[]);
        let line = &scene["elements"][0];
        assert_eq!(line["type"], "line");
        assert_eq!(line["polygon"], true);
        assert_eq!(line["backgroundColor"], "#e9772c");
        assert_eq!(line["points"].as_array().unwrap().len(), 4);
    }
}

/// The fields every Excalidraw element has.
#[cfg(test)]
const COMMON_FIELDS: &[&str] = &[
    "id",
    "type",
    "x",
    "y",
    "width",
    "height",
    "angle",
    "strokeColor",
    "backgroundColor",
    "fillStyle",
    "strokeWidth",
    "strokeStyle",
    "roughness",
    "opacity",
    "groupIds",
    "frameId",
    "roundness",
    "seed",
    "version",
    "versionNonce",
    "isDeleted",
    "boundElements",
    "updated",
    "link",
    "locked",
];

/// The fields Excalidraw's own loader reads for each element type, beyond `COMMON_FIELDS`.
#[cfg(test)]
fn required_fields(kind: &str) -> &'static [&'static str] {
    match kind {
        "text" => &[
            "text",
            "fontSize",
            "fontFamily",
            "textAlign",
            "verticalAlign",
            "baseline",
            "containerId",
            "originalText",
            "lineHeight",
            "autoResize",
        ],
        "arrow" | "line" => &[
            "points",
            "lastCommittedPoint",
            "startBinding",
            "endBinding",
            "startArrowhead",
            "endArrowhead",
        ],
        "freedraw" => &[
            "points",
            "pressures",
            "simulatePressure",
            "lastCommittedPoint",
        ],
        "image" => &["fileId", "status", "scale", "crop"],
        _ => &[],
    }
}

#[cfg(test)]
mod export_checks {
    use super::*;
    use crate::import::{Format, Options as ImportOptions, import};
    use serde_json::Value;

    fn showcase() -> (Document, Vec<PathBuf>) {
        let root = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/");
        let (document, _) =
            crate::persistence::load(std::path::Path::new(&format!("{root}showcase.json")))
                .unwrap();
        (
            document,
            vec![PathBuf::from(format!("{root}showcase.assets"))],
        )
    }

    #[test]
    fn every_element_has_what_excalidraw_requires() {
        let (document, assets) = showcase();
        let scene = scene(&document, None, false, None, &assets);
        let elements = scene["elements"].as_array().unwrap();
        assert!(elements.len() > 40, "{}", elements.len());
        for e in elements {
            let kind = e["type"].as_str().unwrap();
            for key in COMMON_FIELDS.iter().chain(required_fields(kind)) {
                assert!(e.get(*key).is_some(), "{kind} {} lacks {key}", e["id"]);
            }
            assert!(e["version"].is_u64() && e["seed"].is_u64() && e["versionNonce"].is_u64());
            assert!(
                e["strokeColor"]
                    .as_str()
                    .is_some_and(|c| c.starts_with('#') || c == "transparent")
            );
            assert!(
                e["opacity"]
                    .as_f64()
                    .is_some_and(|o| (0.0..=100.0).contains(&o))
            );
            if kind == "text" {
                assert!(e["text"].is_string() && e["originalText"] == e["text"]);
                assert!(e["fontSize"].as_f64().is_some_and(|f| f > 0.0));
            }
            if matches!(kind, "arrow" | "line" | "freedraw") {
                let points = e["points"].as_array().unwrap();
                assert!(
                    points.len() >= 2,
                    "{kind} {} has {} points",
                    e["id"],
                    points.len()
                );
                let origin = [&points[0][0], &points[0][1]].map(|v| v.as_f64());
                assert!(
                    origin == [Some(0.0), Some(0.0)],
                    "{kind} {} starts at {origin:?}",
                    e["id"]
                );
            }
        }
    }

    #[test]
    fn every_image_has_its_file_and_the_pictures_are_embedded() {
        let (document, assets) = showcase();
        let scene = scene(&document, None, false, None, &assets);
        let files = scene["files"].as_object().unwrap();
        let images: Vec<&Value> = scene["elements"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["type"] == "image")
            .collect();
        assert!(!images.is_empty());
        for image in images {
            let file = &files[image["fileId"].as_str().unwrap()];
            assert!(file["dataURL"].as_str().unwrap().starts_with("data:image/"));
            assert!(file["mimeType"].is_string());
        }
    }

    #[test]
    fn a_missing_picture_becomes_a_box_with_its_alt_text() {
        let (document, _) = showcase();
        let scene = scene(&document, None, false, None, &[]);
        assert!(scene["files"].as_object().unwrap().is_empty());
        let texts: Vec<&str> = scene["elements"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|e| e["text"].as_str())
            .collect();
        assert!(
            texts
                .iter()
                .any(|t| t.contains("The image file is missing"))
        );
    }

    #[test]
    fn the_export_imports_back_with_the_same_shapes() {
        let (document, assets) = showcase();
        let scene = scene(&document, None, false, None, &assets);
        let text = serde_json::to_string(&scene).unwrap();
        let imported = import(Format::Excalidraw, &text, &ImportOptions::default()).unwrap();
        let mut counts = std::collections::BTreeMap::new();
        for e in &imported.elements {
            *counts.entry(e.kind.clone()).or_insert(0usize) += 1;
        }
        let mut exported = std::collections::BTreeMap::new();
        for e in scene["elements"].as_array().unwrap() {
            let kind = match e["type"].as_str().unwrap() {
                "rectangle" => "rect",
                "freedraw" => "freehand",
                "image" => continue,
                other => other,
            };
            *exported.entry(kind.to_owned()).or_insert(0usize) += 1;
        }
        for (kind, n) in &exported {
            let got = counts.get(kind).copied().unwrap_or(0);
            // Freehand polygons come back as one stroke each, as they went out.
            assert_eq!(
                got, *n,
                "{kind}: exported {n}, imported {got} ({:?})",
                counts
            );
        }
    }

    #[test]
    fn a_markdown_card_is_a_box_with_its_source_as_text() {
        let mut d = Document::default();
        let mut e = Element::new("markdown", 0.0, 0.0);
        e.id = "note".into();
        e.markdown = Some(crate::scene::MarkdownData {
            text: "# Title\n\nWrite **markdown**.".into(),
            plain: false,
        });
        d.elements.push(e);
        let scene = scene(&d, None, false, None, &[]);
        let elements = scene["elements"].as_array().unwrap();
        assert!(elements.iter().any(|e| e["type"] == "rectangle"));
        let text = elements
            .iter()
            .find(|e| e["type"] == "text")
            .expect("the source is text");
        assert_eq!(text["text"], "# Title\n\nWrite **markdown**.");
    }
}
