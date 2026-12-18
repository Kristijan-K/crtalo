//! X46: Excalidraw files. Parses the actual `.excalidraw` JSON schema, keeps the existing
//! native conversions for shapes, text, strokes, arrows and bindings, preserves simple groups
//! and frame parents, and decodes bounded embedded PNG/JPEG/WebP files from data URIs.

use super::build::{self, Out};
use super::json;
use super::{MAX_ASSET_BYTES, MAX_ELEMENTS_PER_UNIT, Options, ReadError, ReadUnit, UnitKind};
use crate::scene::{Align, Arrowhead, Bindings, Brush, Dash, Element, Font, ImageData, Route};
use base64::Engine;
use serde_json::Value;
use std::collections::{HashMap, HashSet};

/// Bound on one encoded data URI before decoding. Base64 expands bytes by 4/3.
const MAX_DATA_URI: usize = MAX_ASSET_BYTES * 2;

pub fn read(text: &str, _options: &Options) -> Result<Vec<ReadUnit>, ReadError> {
    let value = json::parse(text)?;
    let (items, files) = match &value {
        Value::Object(obj) => {
            if let Some(ty) = obj.get("type").and_then(Value::as_str)
                && !matches!(ty, "excalidraw" | "excalidraw/clipboard")
            {
                return Err(ReadError::new(
                    "not_excalidraw",
                    "the JSON document declares another type",
                ));
            }
            let items = obj
                .get("elements")
                .and_then(Value::as_array)
                .ok_or_else(|| {
                    ReadError::new("not_excalidraw", "the file has no elements array")
                })?;
            (items, obj.get("files").and_then(Value::as_object))
        }
        Value::Array(items) => (items, None),
        _ => {
            return Err(ReadError::new(
                "not_excalidraw",
                "Excalidraw data must be an object or an elements array",
            ));
        }
    };
    if items.len() > MAX_ELEMENTS_PER_UNIT {
        return Err(ReadError::new(
            "too_many_elements",
            format!("the file holds more than {MAX_ELEMENTS_PER_UNIT} elements"),
        ));
    }

    let mut out = Out::new("x46", "drawing");
    let mut old_ids: HashSet<String> = HashSet::new();
    let mut id_map: HashMap<String, String> = HashMap::new();
    let mut parents: Vec<(usize, String)> = Vec::new();
    let mut bindings: Vec<(usize, Option<String>, Option<String>)> = Vec::new();

    for item in items {
        if item.get("isDeleted").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        let Some(kind_raw) = item.get("type").and_then(Value::as_str) else {
            out.warn("missing_type", "an element has no type");
            continue;
        };
        let Some(old_id) = item
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty() && s.len() <= 128)
        else {
            out.warn("missing_id", "an element has no usable id");
            continue;
        };
        if !old_ids.insert(old_id.to_owned()) {
            out.warn("duplicate_id", format!("element id {old_id} repeats"));
            continue;
        }
        let kind = match kind_raw {
            "rectangle" => "rect",
            "ellipse" => "ellipse",
            "diamond" => "diamond",
            "arrow" => "arrow",
            "line" => "line",
            "freedraw" => "freehand",
            "text" => "text",
            "image" => "image",
            "frame" | "magicframe" => "frame",
            other => {
                out.warn(
                    "unsupported_element",
                    format!("{other} elements are not native"),
                );
                continue;
            }
        };
        let x = build::finite(num(item, "x", 0.0));
        let y = build::finite(num(item, "y", 0.0));
        let w = num(item, "width", 0.0).abs().min(1_000_000.0);
        let h = num(item, "height", 0.0).abs().min(1_000_000.0);
        let rotation = num(item, "angle", 0.0)
            .to_degrees()
            .rem_euclid(360.0)
            .clamp(0.0, 360.0);
        let locked = item.get("locked").and_then(Value::as_bool).unwrap_or(false);

        let idx = if kind == "image" {
            let Some(mut e) = image_element(&mut out, item, files, [x, y, w, h])? else {
                continue;
            };
            e.id = out.fresh_id();
            e.rotation = rotation;
            e.locked = locked;
            out.elements.push(e);
            out.elements.len() - 1
        } else if matches!(kind, "arrow" | "line" | "freehand") {
            let points = read_points(item, x, y);
            if points.len() < 2 {
                out.warn(
                    "empty_line",
                    format!("{kind_raw} {old_id} has no two points"),
                );
                continue;
            }
            let idx = push_path(&mut out, kind, &points)?;
            apply_common_style(&mut out.elements[idx], item, kind_raw);
            {
                let e = &mut out.elements[idx];
                e.rotation = rotation;
                e.locked = locked;
                if kind == "line" && item.get("polygon").and_then(Value::as_bool) == Some(true) {
                    e.closed = true;
                }
                if kind == "freehand" {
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
            if kind == "arrow" {
                let start = binding_id(item, "startBinding");
                let end = binding_id(item, "endBinding");
                bindings.push((idx, start, end));
                let e = &mut out.elements[idx];
                e.bindings = Some(Bindings::default());
                e.style.arrow_start = Some(head(
                    item.get("startArrowhead").and_then(Value::as_str),
                    Arrowhead::None,
                ));
                e.style.arrow_end = Some(head(
                    item.get("endArrowhead").and_then(Value::as_str),
                    Arrowhead::None,
                ));
                if item.get("roundness").is_some_and(|v| !v.is_null()) {
                    e.style.route = Route::Curved;
                }
            }
            idx
        } else {
            let mut rect = [x, y, w, h];
            if kind == "text" && rect[2] <= 0.0 {
                rect[2] = 160.0;
            }
            if kind == "text" && rect[3] <= 0.0 {
                rect[3] = 36.0;
            }
            let idx = {
                out.push(kind, rect)?;
                out.elements.len() - 1
            };
            {
                let e = &mut out.elements[idx];
                if kind == "text" || kind == "frame" {
                    e.label = item
                        .get(if kind == "frame" { "name" } else { "text" })
                        .and_then(Value::as_str)
                        .map(|s| build::clean(s, super::MAX_LABEL_BYTES));
                    e.style.font_size = Some(num(item, "fontSize", 20.0).clamp(1.0, 2_000.0));
                    e.style.font = match item.get("fontFamily").and_then(Value::as_i64) {
                        Some(3) => Some(Font::Mono),
                        _ => Some(Font::Sans),
                    };
                    e.style.align = match item.get("textAlign").and_then(Value::as_str) {
                        Some("right") => Some(Align::Right),
                        Some("center") => Some(Align::Center),
                        _ => Some(Align::Left),
                    };
                }
            }
            apply_common_style(&mut out.elements[idx], item, kind_raw);
            let e = &mut out.elements[idx];
            e.rotation = rotation;
            e.locked = locked;
            if kind == "text" || kind == "frame" {
                e.style.text_color = if e.style.stroke == "auto" {
                    None
                } else {
                    Some(e.style.stroke.clone())
                };
            }
            idx
        };
        id_map.insert(old_id.to_owned(), out.elements[idx].id.clone());

        if let Some(parent) = item
            .get("frameId")
            .or_else(|| item.get("containerId"))
            .and_then(Value::as_str)
        {
            parents.push((idx, parent.to_owned()));
        }
        if let Some(group_ids) = item.get("groupIds").and_then(Value::as_array) {
            let names: Vec<&str> = group_ids
                .iter()
                .filter_map(Value::as_str)
                .filter(|s| !s.is_empty())
                .collect();
            if names.len() > 1 {
                out.warn(
                    "nested_groups_flattened",
                    "nested Excalidraw groups share the innermost group",
                );
            }
            if let Some(id) = names.last() {
                out.elements[idx].group = Some(format!("x46-grp-{}", build::sanitize_key(id)));
            }
        }
    }

    for (index, old) in parents {
        match id_map.get(&old) {
            Some(new) if new != &out.elements[index].id => {
                out.elements[index].parent = Some(new.clone());
            }
            _ => out.warn(
                "missing_frame",
                "an element refers to a frame that is not present",
            ),
        }
    }
    for (index, start, end) in bindings {
        let self_id = out.elements[index].id.clone();
        let resolve = |old: Option<String>| {
            old.and_then(|id| {
                let new = id_map.get(&id)?;
                (new != &self_id).then(|| new.clone())
            })
        };
        let start_new = resolve(start);
        let end_new = resolve(end);
        if start_new.is_some() || end_new.is_some() {
            out.elements[index].bindings = Some(Bindings {
                start_id: start_new,
                end_id: end_new,
                ..Bindings::default()
            });
        } else {
            out.elements[index].bindings = None;
            out.warn(
                "unbound_connector",
                "an arrow's bound shapes are not present",
            );
        }
    }

    let mut hi = [0.0_f32, 0.0_f32];
    for e in &out.elements {
        hi[0] = hi[0].max(e.x + e.w);
        hi[1] = hi[1].max(e.y + e.h);
    }
    let size = (hi[0] > 0.0 && hi[1] > 0.0).then_some(hi);
    Ok(vec![out.unit(
        "excalidraw",
        1,
        "Excalidraw drawing",
        UnitKind::Scene,
        size,
    )])
}

fn num(v: &Value, key: &str, default: f32) -> f32 {
    v.get(key)
        .and_then(Value::as_f64)
        .filter(|n| n.is_finite() && n.abs() <= 1_000_000.0)
        .map(|n| n as f32)
        .unwrap_or(default)
}

fn string<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key)?.as_str()
}

fn head(name: Option<&str>, default: Arrowhead) -> Arrowhead {
    match name {
        Some("arrow") => Arrowhead::Arrow,
        Some("triangle") => Arrowhead::Triangle,
        Some("dot") => Arrowhead::Dot,
        Some("bar") => Arrowhead::Bar,
        Some("diamond") => Arrowhead::Diamond,
        Some("crowfoot_one") => Arrowhead::One,
        Some("crowfoot_many") => Arrowhead::Many,
        Some("none") => Arrowhead::None,
        _ => default,
    }
}

fn read_points(item: &Value, x: f32, y: f32) -> Vec<[f32; 2]> {
    item.get("points")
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
                        || px.abs() > 1_000_000.0
                        || py.abs() > 1_000_000.0
                    {
                        return None;
                    }
                    Some([build::finite(x + px as f32), build::finite(y + py as f32)])
                })
                .collect()
        })
        .unwrap_or_default()
}

fn binding_id(item: &Value, key: &str) -> Option<String> {
    item.get(key)
        .and_then(|b| b.get("elementId"))
        .and_then(Value::as_str)
        .map(str::to_owned)
}

fn is_default_ink(c: &str) -> bool {
    c.eq_ignore_ascii_case("#1e1e1e") || c.eq_ignore_ascii_case("#000000")
}

fn apply_common_style(e: &mut Element, item: &Value, kind: &str) {
    e.style.fill = if kind == "arrow" || kind == "line" || kind == "freehand" {
        "transparent".into()
    } else {
        string(item, "backgroundColor")
            .and_then(build::colour)
            .unwrap_or_else(|| "transparent".into())
    };
    let raw_stroke = string(item, "strokeColor")
        .and_then(build::colour)
        .unwrap_or_else(|| "auto".into());
    e.style.stroke = if e.style.fill == "transparent" && is_default_ink(&raw_stroke) {
        "auto".into()
    } else {
        raw_stroke
    };
    e.style.stroke_width = num(item, "strokeWidth", 1.0).clamp(0.0, 100.0);
    e.style.roughness = num(item, "roughness", 0.0).clamp(0.0, 10.0);
    e.style.opacity = (num(item, "opacity", 100.0) / 100.0).clamp(0.0, 1.0);
    e.style.dash = match string(item, "strokeStyle") {
        Some("dashed") => Dash::Dashed,
        Some("dotted") => Dash::Dotted,
        _ => Dash::Solid,
    };
    if let Some(radius) = item
        .get("roundness")
        .and_then(|r| r.get("value"))
        .and_then(Value::as_f64)
    {
        e.style.corner_radius = (radius as f32).clamp(0.0, 1_000.0);
    }
}

fn push_path(out: &mut Out, kind: &str, points: &[[f32; 2]]) -> Result<usize, ReadError> {
    let mut lo = [f32::MAX, f32::MAX];
    let mut hi = [f32::MIN, f32::MIN];
    for p in points {
        lo = [lo[0].min(p[0]), lo[1].min(p[1])];
        hi = [hi[0].max(p[0]), hi[1].max(p[1])];
    }
    out.push(kind, [lo[0], lo[1], hi[0] - lo[0], hi[1] - lo[1]])?;
    let idx = out.elements.len() - 1;
    let local: Vec<[f32; 2]> = points
        .iter()
        .map(|p| [build::finite(p[0] - lo[0]), build::finite(p[1] - lo[1])])
        .collect();
    let e = &mut out.elements[idx];
    e.points = local;
    e.style.fill = "transparent".into();
    Ok(idx)
}

fn decode_data_uri(uri: &str) -> Result<(String, Vec<u8>), &'static str> {
    if uri.len() > MAX_DATA_URI {
        return Err("too_large");
    }
    let rest = uri.strip_prefix("data:").ok_or("not_data_uri")?;
    let (meta, data) = rest.split_once(',').ok_or("not_data_uri")?;
    let mime = meta
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if !meta
        .split(';')
        .skip(1)
        .any(|part| part.trim().eq_ignore_ascii_case("base64"))
    {
        return Err("not_base64");
    }
    let encoded: String = data.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(encoded.as_bytes())
        .map_err(|_| "bad_base64")?;
    if decoded.len() > MAX_ASSET_BYTES {
        return Err("too_large");
    }
    Ok((mime, decoded))
}

fn image_element(
    out: &mut Out,
    item: &Value,
    files: Option<&serde_json::Map<String, Value>>,
    mut rect: [f32; 4],
) -> Result<Option<Element>, ReadError> {
    let Some(file_id) = item.get("fileId").and_then(Value::as_str) else {
        out.warn("embedded_file_missing", "an image element has no fileId");
        return Ok(None);
    };
    let Some(file) = files
        .and_then(|f| f.get(file_id))
        .and_then(Value::as_object)
    else {
        out.warn(
            "unsupported_embedded_file",
            format!("image file {file_id} is not embedded in the file"),
        );
        return Ok(None);
    };
    let Some(data) = file.get("data").and_then(Value::as_str) else {
        let code = if file.contains_key("url") {
            "external_file_skipped"
        } else {
            "unsupported_embedded_file"
        };
        out.warn(
            code,
            "an embedded file has no local data URI and was not loaded",
        );
        return Ok(None);
    };
    let (mime, bytes) = match decode_data_uri(data) {
        Ok((mime, bytes)) => (mime, bytes),
        Err("too_large") => {
            out.warn(
                "asset_too_large",
                "an embedded image exceeds the asset limit",
            );
            return Ok(None);
        }
        Err(_) => {
            out.warn(
                "unsupported_embedded_file",
                "an embedded file is not a base64 data URI",
            );
            return Ok(None);
        }
    };
    if !matches!(
        mime.as_str(),
        "image/png" | "image/jpeg" | "image/jpg" | "image/webp"
    ) {
        out.warn(
            "unsupported_embedded_file",
            format!("embedded file type {mime} is not supported"),
        );
        return Ok(None);
    }
    let Some((asset, natural)) = out.asset(&bytes) else {
        return Ok(None);
    };
    if rect[2] <= 0.0 || rect[3] <= 0.0 {
        rect[2] = natural[0];
        rect[3] = natural[1];
    }
    out.push("image", rect)?;
    let idx = out.elements.len() - 1;
    let e = &mut out.elements[idx];
    e.style.stroke = "transparent".into();
    e.style.fill = "transparent".into();
    e.style.corner_radius = 0.0;
    e.image = Some(ImageData {
        asset,
        natural,
        ..ImageData::default()
    });
    Ok(Some(e.clone()))
}
