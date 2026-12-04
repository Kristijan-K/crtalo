//! Excalidraw's JSON, so a drawing opens and keeps editing there: shapes, bound arrows, free
//! strokes and text. Shapes keep their colours, dashes and roughness; a hand's look becomes
//! Excalidraw's own roughness.
use crate::geometry;
use crate::render::{self, Theme, text};
use crate::scene::{Arrowhead, Dash, Document, Element, FillStyle, Hand};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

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
        Some(Arrowhead::Arrow) | Some(Arrowhead::Many) => json!("arrow"),
        Some(Arrowhead::Triangle) => json!("triangle"),
        Some(Arrowhead::Dot) => json!("circle"),
        Some(Arrowhead::Bar) | Some(Arrowhead::One) => json!("bar"),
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
    object.insert("containerId".into(), Value::Null);
    object.insert("lineHeight".into(), json!(text::LINE));
    object.insert("autoResize".into(), json!(true));
    Some(value)
}

/// The drawing as an Excalidraw scene. `only` keeps just those element IDs (and the arrows
/// between them).
pub fn scene(
    document: &Document,
    paper: Option<&str>,
    dark: bool,
    only: Option<&HashSet<String>>,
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
    let mut elements = Vec::new();
    for (index, &i) in order.iter().enumerate() {
        let e = &document.elements[i];
        if !keep(e) {
            continue;
        }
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
            "freehand" if e.closed && e.points.len() >= 3 => {
                // A closed stroke is a filled polygon: Excalidraw's free strokes cannot be filled.
                let mut points: Vec<Value> = e.points.iter().map(|p| json!([p[0], p[1]])).collect();
                points.push(json!([e.points[0][0], e.points[0][1]]));
                let mut value = common(&format!("el-{}", e.id), "line", e, index, &theme, shared);
                let object = value.as_object_mut().expect("object");
                object.insert("points".into(), json!(points));
                object.insert("lastCommittedPoint".into(), Value::Null);
                object.insert("polygon".into(), json!(true));
                object.insert("roundness".into(), Value::Null);
                elements.push(value);
                if let Some(text) = label(e, index, &theme, format!("lbl-{}", e.id)) {
                    elements.push(text);
                }
            }
            "freehand" => {
                let points: Vec<Value> = e.points.iter().map(|p| json!([p[0], p[1]])).collect();
                let mut value = common(
                    &format!("el-{}", e.id),
                    "freedraw",
                    e,
                    index,
                    &theme,
                    shared,
                );
                let object = value.as_object_mut().expect("object");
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
            "text" => {
                if let Some(text) = label(e, index, &theme, format!("el-{}", e.id)) {
                    elements.push(text);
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
        "files": {}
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
        let scene = scene(&d, None, false, None);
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
        let scene = scene(&d, None, false, None);
        let line = &scene["elements"][0];
        assert_eq!(line["type"], "line");
        assert_eq!(line["polygon"], true);
        assert_eq!(line["backgroundColor"], "#e9772c");
        assert_eq!(line["points"].as_array().unwrap().len(), 4);
    }
}
