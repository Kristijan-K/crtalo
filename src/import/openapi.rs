//! An editable catalog of HTTP operations grouped by their first OpenAPI tag.
use super::{
    build::Canvas,
    colour::{self, Swatch},
    text,
};
use crate::scene::{Align, Hand};
use serde_yaml_ng::Value;
use std::collections::BTreeMap;

fn get<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    v.as_mapping()?.get(Value::String(key.into()))
}
fn strval<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    get(v, key)?.as_str()
}
#[derive(Clone)]
struct Operation {
    method: String,
    path: String,
    summary: String,
}
fn swatch(method: &str) -> Swatch {
    match method {
        "GET" => colour::BLUE,
        "POST" => colour::GREEN,
        "PUT" => colour::ORANGE,
        "PATCH" => colour::PURPLE,
        "DELETE" => colour::RED,
        _ => colour::GREY,
    }
}
pub fn import(s: &str, hand: Hand) -> Result<Canvas, String> {
    super::preflight::yaml(s)?;
    let v: Value =
        serde_yaml_ng::from_str(s).map_err(|e| format!("Invalid OpenAPI document: {e}"))?;
    if get(&v, "openapi").is_none() && get(&v, "swagger").is_none() {
        return Err("Missing OpenAPI or Swagger version".into());
    }
    let paths = get(&v, "paths")
        .and_then(Value::as_mapping)
        .ok_or("OpenAPI document has no paths")?;
    let mut groups = BTreeMap::<String, Vec<Operation>>::new();
    let mut omitted = 0;
    for (path, methods) in paths {
        let Some(path) = path.as_str() else {
            continue;
        };
        let Some(methods) = methods.as_mapping() else {
            continue;
        };
        for (method, op) in methods {
            let Some(method) = method.as_str() else {
                continue;
            };
            if ![
                "get", "post", "put", "patch", "delete", "head", "options", "trace",
            ]
            .contains(&method.to_ascii_lowercase().as_str())
            {
                continue;
            }
            let tag = get(op, "tags")
                .and_then(Value::as_sequence)
                .and_then(|a| a.first())
                .and_then(Value::as_str)
                .unwrap_or("Other");
            if groups.len() >= 24 && !groups.contains_key(tag) {
                omitted += 1;
                continue;
            }
            let group = groups.entry(text::clip(tag, 150)).or_default();
            if group.len() >= 30 {
                omitted += 1;
                continue;
            }
            group.push(Operation {
                method: method.to_ascii_uppercase(),
                path: text::clip(path, 300),
                summary: text::clip(
                    strval(op, "summary")
                        .or_else(|| strval(op, "operationId"))
                        .unwrap_or(""),
                    300,
                ),
            });
        }
    }
    if groups.is_empty() {
        let mut canvas = Canvas::new(hand);
        let title = get(&v, "info")
            .and_then(|i| strval(i, "title"))
            .map(|t| text::clip(t, 300))
            .unwrap_or_else(|| "OpenAPI".into());
        let note = "No operations are defined in this document yet.";
        let w = 340.0;
        let h = 92.0;
        let frame = canvas.shape("rect", [0.0, 0.0, w, h], colour::CLUSTER, "");
        frame.style.stroke_width = 1.0;
        frame.style.corner_radius = 12.0;
        let parent = frame.id.clone();
        let heading = canvas.text_in([14.0, 11.0, w - 28.0, 25.0], &title, 15.0, "auto");
        heading.parent = Some(parent.clone());
        let body = canvas.text_in([14.0, 44.0, w - 28.0, h - 50.0], note, 13.0, "auto");
        body.parent = Some(parent);
        canvas
            .warnings
            .push("OpenAPI document has no operations to draw yet".into());
        return Ok(canvas);
    }
    let mut canvas = Canvas::new(hand);
    if omitted > 0 {
        canvas.warnings.push(format!(
            "{omitted} OpenAPI operations were omitted due to size limits"
        ));
    }
    let columns = if groups.len() >= 3 { 3 } else { groups.len() };
    let mut heights = vec![0.0_f32; columns];
    let card_width = 410.0;
    for (tag, operations) in groups {
        let col = heights
            .iter()
            .enumerate()
            .min_by(|a, b| a.1.total_cmp(b.1))
            .map(|(i, _)| i)
            .unwrap_or(0);
        let x = col as f32 * (card_width + 28.0);
        let y = heights[col];
        let h = 47.0 + operations.len() as f32 * 39.0 + 10.0;
        let frame = canvas.shape("rect", [x, y, card_width, h], colour::CLUSTER, "");
        frame.style.stroke_width = 1.0;
        frame.style.corner_radius = 12.0;
        let parent = frame.id.clone();
        let heading = canvas.text_in(
            [x + 14.0, y + 11.0, card_width - 28.0, 25.0],
            &tag,
            15.0,
            "auto",
        );
        heading.parent = Some(parent.clone());
        for (i, op) in operations.iter().enumerate() {
            let row_y = y + 44.0 + 39.0 * i as f32;
            let pill = canvas.shape(
                "rect",
                [x + 12.0, row_y, 76.0, 28.0],
                swatch(&op.method),
                &op.method,
            );
            pill.parent = Some(parent.clone());
            pill.style.font_size = Some(11.0);
            pill.style.corner_radius = 6.0;
            let label = if op.summary.is_empty() {
                op.path.clone()
            } else {
                format!("{}  ·  {}", op.path, op.summary)
            };
            let label = text::clip(&label, 130);
            let e = canvas.text_in(
                [x + 98.0, row_y + 3.0, card_width - 114.0, 24.0],
                &label,
                13.0,
                "auto",
            );
            e.parent = Some(parent.clone());
            e.style.align = Some(Align::Left);
        }
        heights[col] += h + 26.0;
    }
    if let Some(title) = get(&v, "info").and_then(|i| strval(i, "title")) {
        super::build::add_title(&mut canvas, &text::clip(title, 300));
    }
    Ok(canvas)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn yaml_and_json_group_endpoints() {
        let yaml = "openapi: 3.0.0\ninfo:\n  title: Store API\npaths:\n  /pets:\n    get:\n      tags: [Pets]\n      summary: List pets\n    post:\n      tags: [Pets]\n      summary: Add pet\n  /health:\n    get: {}";
        let c = import(yaml, Hand::Clean).unwrap();
        assert_eq!(
            c.elements
                .iter()
                .filter(|e| matches!(e.label.as_deref(), Some("GET" | "POST")))
                .count(),
            3
        );
        assert!(
            c.elements
                .iter()
                .any(|e| e.label.as_deref() == Some("Pets"))
        );
        crate::scene::Document {
            elements: c.elements,
            ..Default::default()
        }
        .validate()
        .unwrap();
        assert!(
            import(
                r#"{"swagger":"2.0","paths":{"/ping":{"get":{}}}}"#,
                Hand::Clean
            )
            .is_ok()
        );
    }
    #[test]
    fn empty_document_is_a_titled_note_not_an_error() {
        let c = import(
            "swagger: '2.0'\ninfo: {title: A, version: '1'}\npaths: {}",
            Hand::Clean,
        )
        .unwrap();
        assert!(!c.elements.is_empty());
        assert!(c.elements.iter().any(|e| e.label.as_deref() == Some("A")));
        assert!(!c.warnings.is_empty());
        crate::scene::Document {
            elements: c.elements,
            ..Default::default()
        }
        .validate()
        .unwrap();
    }
}
