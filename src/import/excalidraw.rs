//! Excalidraw clipboard and file data, translated without loading external assets.
use super::{build::Canvas, colour, text};
use crate::scene::{Align, Arrowhead, Bindings, Brush, Dash, Font, Hand};
use serde_json::Value;
use std::collections::HashSet;

fn num(v: &Value, k: &str, default: f32) -> f32 {
    v.get(k)
        .and_then(Value::as_f64)
        .filter(|n| n.is_finite() && n.abs() <= 500_000.0)
        .map(|n| n as f32)
        .unwrap_or(default)
}
fn string<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v.get(k)?.as_str()
}
fn head(s: Option<&str>, default: Arrowhead) -> Arrowhead {
    match s {
        Some("arrow") => Arrowhead::Arrow,
        Some("triangle") => Arrowhead::Triangle,
        Some("dot") => Arrowhead::Dot,
        Some("bar") => Arrowhead::Bar,
        Some("diamond") => Arrowhead::Diamond,
        Some("crowfoot_one") => Arrowhead::One,
        Some("crowfoot_many") => Arrowhead::Many,
        _ => default,
    }
}
pub fn import(s: &str, hand: Hand) -> Result<Canvas, String> {
    super::preflight::json(s)?;
    let v: Value = serde_json::from_str(s).map_err(|e| format!("Invalid Excalidraw JSON: {e}"))?;
    let list = if let Some(a) = v.as_array() {
        a
    } else {
        v.get("elements")
            .and_then(Value::as_array)
            .ok_or("Excalidraw data has no elements array")?
    };
    let mut canvas = Canvas::new(hand);
    let mut images = false;
    let mut groups = false;
    let mut unsupported = false;
    let mut old_ids = HashSet::new();
    for item in list.iter().take(5_000) {
        if item.get("isDeleted").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        let kind = string(item, "type").unwrap_or("");
        if kind == "image" {
            images = true;
            continue;
        }
        let shape = match kind {
            "rectangle" => "rect",
            "ellipse" => "ellipse",
            "diamond" => "diamond",
            "arrow" => "arrow",
            "line" => "line",
            "freedraw" => "freehand",
            "text" => "text",
            "frame" | "magicframe" => "frame",
            _ => {
                unsupported = true;
                continue;
            }
        };
        let Some(old_id) = string(item, "id").filter(|s| !s.is_empty() && s.len() <= 128) else {
            continue;
        };
        if !old_ids.insert(old_id.to_owned()) {
            continue;
        }
        groups |= item
            .get("groupIds")
            .and_then(Value::as_array)
            .is_some_and(|g| !g.is_empty());
        let x = num(item, "x", 0.0);
        let y = num(item, "y", 0.0);
        let mut w = num(item, "width", 0.0).abs();
        let mut h = num(item, "height", 0.0).abs();
        if w > 500_000.0 {
            w = 500_000.0;
        }
        if h > 500_000.0 {
            h = 500_000.0;
        }
        let points: Vec<[f32; 2]> = item
            .get("points")
            .and_then(Value::as_array)
            .map(|pts| {
                pts.iter()
                    .take(50_000)
                    .filter_map(|p| {
                        let a = p.as_array()?;
                        let px = a.first()?.as_f64()?;
                        let py = a.get(1)?.as_f64()?;
                        if !px.is_finite()
                            || !py.is_finite()
                            || px.abs() > 500_000.0
                            || py.abs() > 500_000.0
                        {
                            return None;
                        }
                        Some([x + px as f32, y + py as f32])
                    })
                    .collect()
            })
            .unwrap_or_default();
        let e = if matches!(shape, "arrow" | "line" | "freehand") && points.len() >= 2 {
            canvas.path(shape, &points, false)
        } else {
            canvas.add(shape, [x, y, w, h])
        };
        e.id = old_id.to_owned();
        e.locked = item.get("locked").and_then(Value::as_bool).unwrap_or(false);
        e.rotation = num(item, "angle", 0.0).to_degrees() % 360.0;
        e.parent = string(item, "frameId")
            .or_else(|| string(item, "containerId"))
            .map(str::to_owned);
        e.style.stroke = string(item, "strokeColor")
            .and_then(colour::css)
            .unwrap_or_else(|| "auto".into());
        e.style.fill = string(item, "backgroundColor")
            .and_then(colour::css)
            .unwrap_or_else(|| "transparent".into());
        let has_opaque_fill = e.style.fill != "transparent"
            && e.style.fill != "auto"
            && colour::rgba(&e.style.fill).is_some_and(|[_, _, _, a]| a == 255);
        if matches!(e.style.stroke.as_str(), "#1e1e1e" | "#000000")
            && (shape == "text" || !has_opaque_fill)
        {
            e.style.stroke = "auto".into();
        }
        e.style.stroke_width = num(item, "strokeWidth", 1.0).clamp(0.0, 100.0);
        e.style.roughness = num(item, "roughness", 0.0).clamp(0.0, 10.0);
        e.style.opacity = (num(item, "opacity", 100.0) / 100.0).clamp(0.0, 1.0);
        e.style.dash = match string(item, "strokeStyle") {
            Some("dashed") => Dash::Dashed,
            Some("dotted") => Dash::Dotted,
            _ => Dash::Solid,
        };
        if matches!(shape, "text" | "frame") {
            e.label = string(item, if shape == "frame" { "name" } else { "text" })
                .map(|s| text::clip(s, 49_000));
            e.style.font_size = Some(num(item, "fontSize", 20.0).clamp(1.0, 2_000.0));
            e.style.font = match item.get("fontFamily").and_then(Value::as_u64) {
                Some(3) => Some(Font::Mono),
                _ => Some(Font::Sans),
            };
            e.style.align = match string(item, "textAlign") {
                Some("right") => Some(Align::Right),
                Some("center") => Some(Align::Center),
                _ => Some(Align::Left),
            };
            e.style.text_color = if e.style.stroke == "auto" {
                None
            } else {
                Some(e.style.stroke.clone())
            };
        }
        if shape == "arrow" {
            let binding = |name| {
                item.get(name)
                    .and_then(|b| string(b, "elementId"))
                    .map(str::to_owned)
            };
            e.bindings = Some(Bindings {
                start_id: binding("startBinding"),
                end_id: binding("endBinding"),
                ..Bindings::default()
            });
            e.style.arrow_start = Some(head(string(item, "startArrowhead"), Arrowhead::None));
            e.style.arrow_end = Some(head(string(item, "endArrowhead"), Arrowhead::None));
        }
        if shape == "freehand" {
            e.brush = Some(Brush::Ink);
            if let Some(pressures) = item.get("pressures").and_then(Value::as_array)
                && pressures.len() == e.points.len()
            {
                e.pressure = pressures
                    .iter()
                    .map(|p| p.as_f64().unwrap_or(0.5).clamp(0.0, 1.0) as f32)
                    .collect();
            }
        }
    }
    // A clipboard selection often omits the original binding target or frame.
    let available: HashSet<String> = canvas.elements.iter().map(|e| e.id.clone()).collect();
    for e in &mut canvas.elements {
        if e.parent.as_ref().is_some_and(|p| !available.contains(p)) {
            e.parent = None;
        }
        if let Some(b) = &mut e.bindings {
            if b.start_id
                .as_ref()
                .is_some_and(|p| !available.contains(p) || p == &e.id)
            {
                b.start_id = None;
            }
            if b.end_id
                .as_ref()
                .is_some_and(|p| !available.contains(p) || p == &e.id)
            {
                b.end_id = None;
            }
        }
    }
    if list.len() > 5_000 {
        canvas
            .warnings
            .push("Only the first 5000 Excalidraw elements were imported".into());
    }
    if images {
        canvas
            .warnings
            .push("Excalidraw images and embedded files were not imported".into());
    }
    if groups {
        canvas
            .warnings
            .push("Excalidraw groups were combined into the import group".into());
    }
    if unsupported {
        canvas
            .warnings
            .push("Some unsupported Excalidraw elements were skipped".into());
    }
    Ok(canvas)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn converts_routes_bindings_pressure_and_images() {
        let s = r##"{"type":"excalidraw","elements":[
          {"id":"a","type":"rectangle","x":0,"y":0,"width":100,"height":80,"strokeColor":"#123456","locked":true},
          {"id":"b","type":"ellipse","x":200,"y":0,"width":80,"height":80},
          {"id":"c","type":"arrow","x":100,"y":40,"points":[[0,0],[50,10],[100,0]],"startBinding":{"elementId":"a"},"endBinding":{"elementId":"b"},"endArrowhead":"triangle"},
          {"id":"d","type":"freedraw","x":1,"y":2,"points":[[0,0],[3,4]],"pressures":[0.2,0.8]},
          {"id":"i","type":"image","fileId":"file"}],"files":{}}"##;
        let c = import(s, Hand::Clean).unwrap();
        assert_eq!(c.elements.len(), 4);
        assert!(c.elements[0].locked);
        assert_eq!(
            c.elements[2].bindings.as_ref().unwrap().end_id.as_deref(),
            Some("b")
        );
        assert_eq!(c.elements[3].pressure, vec![0.2, 0.8]);
        assert!(!c.warnings.is_empty());
        crate::scene::Document {
            elements: c.elements,
            ..Default::default()
        }
        .validate()
        .unwrap();
    }
}
