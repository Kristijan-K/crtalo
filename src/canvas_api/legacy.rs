//! Whole elements as JSON: the plan format of create_drawing and the old canvas patch.
use super::args::{self, Field, Object, Problems, at, join};
use super::geometry;
use crate::scene::{Element, KINDS};
use serde_json::{Map, Value, json};

const ELEMENT: &[Field] = &[
    ("id", &[]),
    ("kind", &["type"]),
    ("x", &[]),
    ("y", &[]),
    ("w", &["width"]),
    ("h", &["height"]),
    ("label", &["text"]),
    ("style", &[]),
    ("points", &[]),
    ("bindings", &["binding"]),
    ("rotation", &[]),
    ("group", &[]),
    ("parent", &[]),
    ("locked", &[]),
    ("hidden", &[]),
    ("author", &[]),
    ("stage", &[]),
    ("brush", &[]),
    ("hand", &[]),
    ("closed", &[]),
    ("d", &[]),
    ("pressure", &[]),
    ("tilt", &[]),
    ("time_ms", &[]),
    ("image", &[]),
    ("code", &[]),
    ("table", &[]),
    ("source", &[]),
];

const STYLE: &[Field] = &[
    (
        "stroke",
        &[
            "color",
            "colour",
            "stroke_color",
            "strokeColor",
            "stroke_colour",
        ],
    ),
    ("fill", &["fill_color", "fillColor", "background"]),
    (
        "stroke_width",
        &["width", "size", "strokeWidth", "thickness"],
    ),
    ("corner_radius", &["radius", "cornerRadius"]),
    ("roughness", &[]),
    ("opacity", &["alpha"]),
    ("fill_style", &["fillStyle"]),
    ("fill_angle", &["fillAngle"]),
    ("dash", &[]),
    ("route", &[]),
    ("arrow_start", &[]),
    ("arrow_end", &[]),
    ("font", &[]),
    ("font_size", &["fontSize"]),
    ("align", &[]),
    ("text_color", &["textColor"]),
];

const BINDINGS: &[Field] = &[
    ("start_id", &["from", "start"]),
    ("end_id", &["to", "end"]),
    ("start_anchor", &[]),
    ("end_anchor", &[]),
];

const NUMBERS: &[&str] = &[
    "x",
    "y",
    "w",
    "h",
    "rotation",
    "stroke_width",
    "corner_radius",
    "roughness",
    "opacity",
    "fill_angle",
    "font_size",
];

/// Moves known spellings to their documented name. Unknown ones are problems, or dropped when lenient.
fn rename(
    value: &Value,
    path: &str,
    known: &[Field],
    strict: bool,
    problems: &mut Problems,
) -> Option<Map<String, Value>> {
    let Value::Object(map) = value else {
        problems.add(path, "expected an object");
        return None;
    };
    let mut out = Map::new();
    for (key, v) in map {
        match known
            .iter()
            .find(|(name, aliases)| name == key || aliases.contains(&key.as_str()))
        {
            Some((name, _)) => {
                out.insert((*name).to_owned(), v.clone());
            }
            None if strict => {
                // Object::read words the problem, including the suggestion.
                let single = json!({key.as_str(): v});
                Object::read(&single, path, known, problems);
            }
            None => {}
        }
    }
    Some(out)
}

/// One element. With an existing one, fields that are not given keep their value and null clears.
pub fn element(
    value: &Value,
    path: &str,
    existing: Option<&Element>,
    strict: bool,
    problems: &mut Problems,
) -> Option<Element> {
    let before = problems.len();
    let mut fields = rename(value, path, ELEMENT, strict, problems)?;
    for (name, known, colours) in [
        ("style", STYLE, &["stroke", "fill", "text_color"] as &[&str]),
        ("bindings", BINDINGS, &[]),
    ] {
        let Some(nested) = fields.get(name).filter(|v| !v.is_null()).cloned() else {
            continue;
        };
        let inner = join(path, name);
        let Some(mut nested) = rename(&nested, &inner, known, strict, problems) else {
            continue;
        };
        for key in colours {
            if let Some(Value::String(text)) = nested.get(*key) {
                match super::colour::parse(text) {
                    Some(c) => {
                        nested.insert((*key).to_owned(), json!(c));
                    }
                    None => problems.add(
                        join(&inner, key),
                        format!("{text:?} is not a colour; use #rrggbb, transparent or auto"),
                    ),
                }
            }
        }
        check_numbers(&mut nested, &inner, problems);
        fields.insert(name.to_owned(), Value::Object(nested));
    }
    check_numbers(&mut fields, path, problems);
    if let Some(points) = fields.get("points").filter(|v| !v.is_null()) {
        let list = if points.as_array().is_some_and(Vec::is_empty) {
            Vec::new()
        } else {
            args::points(points, &join(path, "points"), problems)
        };
        fields.insert("points".into(), json!(list));
    }
    if let Some(Value::String(d)) = fields.get("d")
        && let Err(e) = geometry::parse_path(d)
    {
        problems.add(join(path, "d"), e);
    }
    let mut merged = match existing {
        None => Map::new(),
        Some(e) => match serde_json::to_value(e) {
            Ok(Value::Object(map)) => map,
            _ => Map::new(),
        },
    };
    for (key, v) in fields {
        if matches!(key.as_str(), "style" | "bindings")
            && let (Some(Value::Object(old)), Value::Object(changes)) = (merged.get_mut(&key), &v)
        {
            old.extend(changes.clone());
            continue;
        }
        if v.is_null() && existing.is_none() {
            continue;
        }
        merged.insert(key, v);
    }
    if merged.get("style").is_some_and(Value::is_null) {
        merged.remove("style");
    }
    if let Some(Value::Object(binding)) = merged.get_mut("bindings") {
        binding.retain(|_, v| !v.is_null());
    }
    for name in ["id", "kind"] {
        match merged.get(name) {
            Some(Value::String(s)) if !s.is_empty() => {}
            Some(Value::Number(n)) if name == "id" => {
                let text = n.to_string();
                merged.insert(name.into(), json!(text));
            }
            _ => problems.add(join(path, name), "required"),
        }
    }
    if let Some(Value::String(kind)) = merged.get("kind")
        && !KINDS.contains(&kind.as_str())
    {
        let hint = args::closest(kind, KINDS.iter().copied())
            .map_or(String::new(), |k| format!("; did you mean `{k}`?"));
        problems.add(
            join(path, "kind"),
            format!("{kind:?} is not one of {}{hint}", KINDS.join(", ")),
        );
    }
    let line = matches!(
        merged.get("kind").and_then(Value::as_str),
        Some("freehand" | "line" | "arrow")
    );
    let drawn = merged
        .get("points")
        .and_then(Value::as_array)
        .is_some_and(|p| p.len() >= 2)
        || merged.get("d").is_some_and(Value::is_string);
    for name in ["x", "y", "w", "h"] {
        if merged.get(name).is_none_or(Value::is_null) {
            if line && drawn && matches!(name, "w" | "h") {
                merged.insert(name.into(), json!(0.0));
            } else {
                problems.add(join(path, name), "required");
            }
        }
    }
    for name in ["w", "h"] {
        if merged
            .get(name)
            .and_then(Value::as_f64)
            .is_some_and(|n| n < 0.0)
        {
            problems.add(join(path, name), "must not be negative");
        }
    }
    if problems.len() > before {
        return None;
    }
    let mut e: Element = match serde_json::from_value(Value::Object(merged)) {
        Ok(e) => e,
        Err(e) => {
            problems.add(path, e.to_string());
            return None;
        }
    };
    measure(&mut e);
    Some(e)
}

fn check_numbers(map: &mut Map<String, Value>, path: &str, problems: &mut Problems) {
    for (key, v) in map.iter_mut() {
        if !NUMBERS.contains(&key.as_str()) || v.is_null() {
            continue;
        }
        match args::number(v) {
            Some(n) => {
                // Keep the model's own digits unless they arrived as text.
                if v.is_string() {
                    *v = json!(n);
                }
            }
            None => problems.add(join(path, key), format!("expected a number, got {v}")),
        }
    }
}

/// Boxes of strokes always come from their points, whatever was declared.
pub fn measure(e: &mut Element) {
    if !matches!(e.kind.as_str(), "freehand" | "line" | "arrow") {
        return;
    }
    if let Some(d) = e.d.clone() {
        if let Ok(path) = geometry::parse_path(&d) {
            let b = geometry::path_bounds(&path);
            e.d = Some(geometry::local_path(&path, b[0], b[1]));
            (e.x, e.y, e.w, e.h) = (e.x + b[0], e.y + b[1], b[2], b[3]);
        }
        return;
    }
    if e.points.len() < 2 {
        return;
    }
    if let Some(b) = geometry::bounds(&e.points) {
        if b[0] != 0.0 || b[1] != 0.0 {
            for p in &mut e.points {
                *p = [geometry::round(p[0] - b[0]), geometry::round(p[1] - b[1])];
            }
        }
        (e.x, e.y, e.w, e.h) = (e.x + b[0], e.y + b[1], b[2], b[3]);
    }
}

/// Every element of a plan, reporting all problems of all of them.
pub fn plan(value: &Value, path: &str, strict: bool, problems: &mut Problems) -> Vec<Element> {
    let Value::Array(list) = value else {
        problems.add(path, "expected a list of elements");
        return Vec::new();
    };
    if list.is_empty() || list.len() > 500 {
        problems.add(path, "needs 1–500 elements");
        return Vec::new();
    }
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for (i, item) in list.iter().enumerate() {
        let path = at(path, i);
        if let Some(Value::String(id)) = item.get("id")
            && !seen.insert(id.clone())
        {
            problems.add(join(&path, "id"), format!("{id:?} is used twice"));
        }
        let before = problems.len();
        if let Some(e) = element(item, &path, None, strict, problems) {
            if matches!(e.kind.as_str(), "freehand" | "line" | "arrow")
                && e.points.len() < 2
                && e.d.is_none()
            {
                problems.add(
                    join(&path, "points"),
                    "every freehand, line and arrow element needs at least two local [x,y] points",
                );
            }
            if matches!(e.kind.as_str(), "image" | "code" | "table") && problems.len() == before {
                let mut one = crate::scene::Document::default();
                one.elements.push(e.clone());
                if let Err(message) = one.validate() {
                    problems.add(&path, message);
                }
            }
            out.push(e);
        }
    }
    out
}

/// Freehand strokes of a plan that gave no style at all.
pub fn unstyled(value: &Value) -> usize {
    value.as_array().map_or(0, |list| {
        list.iter()
            .filter(|e| {
                e.get("kind").and_then(Value::as_str) == Some("freehand")
                    && e.get("style").is_none_or(Value::is_null)
            })
            .count()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_updates_preserve_existing_content_and_style() {
        let mut e = Element::new("arrow", 100.0, 100.0);
        e.label = Some("Keep me".into());
        e.points = vec![[0.0, 0.0], [100.0, 30.0]];
        e.style.stroke = "#123456".into();
        let mut problems = Problems::default();
        let merged = element(
            &json!({"id":e.id,"x":200,"style":{"fill":"#abcdef"}}),
            "p",
            Some(&e),
            true,
            &mut problems,
        )
        .unwrap();
        assert_eq!(
            (merged.x, merged.label.as_deref()),
            (200.0, Some("Keep me"))
        );
        assert_eq!(merged.points, e.points);
        assert_eq!(
            (merged.style.stroke.as_str(), merged.style.fill.as_str()),
            ("#123456", "#abcdef")
        );
        let cleared = element(
            &json!({"id":e.id,"label":null,"points":[]}),
            "p",
            Some(&e),
            true,
            &mut problems,
        )
        .unwrap();
        assert!(cleared.label.is_none() && cleared.points.is_empty());
    }

    #[test]
    fn every_bad_element_is_reported_at_once() {
        let mut problems = Problems::default();
        plan(
            &json!([
                {"id":"a","kind":"rect","x":0,"y":0,"style":{"colour":"red","opactiy":1}},
                {"id":"a","kind":"rectt","x":0,"y":"b","w":1,"h":-1},
                {"kind":"freehand","x":0,"y":0},
                {"id":"d","kind":"freehand","x":0,"y":0,"w":9,"h":9,"stroke_colour":"red","points":[[0,0],[1]]}
            ]),
            "plan.elements",
            true,
            &mut problems,
        );
        let text = problems.to_string();
        for expected in [
            "elements[0].w",
            "elements[0].h",
            "did you mean `opacity`",
            "used twice",
            "did you mean `rect`",
            "elements[1].y",
            "elements[1].h",
            "elements[2].id",
            "elements[3].stroke_colour",
            "elements[3].points[1]",
        ] {
            assert!(text.contains(expected), "missing {expected}: {text}");
        }
    }

    #[test]
    fn aliases_are_kept_and_unknown_fields_dropped_when_lenient() {
        let mut problems = Problems::default();
        let e = element(&json!({"id":"a","kind":"rect","x":"1","y":0,"w":5,"h":5,"extra":1,"style":{"color":"red","stroke_color":"red","wat":2}}), "e", None, false, &mut problems).unwrap();
        assert!(problems.is_empty(), "{problems}");
        assert_eq!((e.style.stroke.as_str(), e.x), ("#e03131", 1.0));
    }

    #[test]
    fn declared_boxes_never_override_the_points() {
        let mut problems = Problems::default();
        let e = element(&json!({"id":"a","kind":"freehand","x":100,"y":100,"w":400,"h":300,"points":[[10,20],[259,225]]}), "e", None, true, &mut problems).unwrap();
        assert_eq!([e.x, e.y, e.w, e.h], [110.0, 120.0, 249.0, 205.0]);
        assert_eq!(e.points, [[0.0, 0.0], [249.0, 205.0]]);
        let e = element(
            &json!({"id":"a","kind":"freehand","x":50,"y":0,"d":"M10 10 L20 30"}),
            "e",
            None,
            true,
            &mut problems,
        )
        .unwrap();
        assert_eq!([e.x, e.y, e.w, e.h], [60.0, 10.0, 10.0, 20.0]);
    }
}
