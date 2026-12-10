//! Generating or editing raster images with an OpenCode image model and placing them on the canvas.
use super::args::{self, Field, Object, Problems};
use super::draw::check_id;
use super::{Draft, GenerateImageRequest, Host, Outcome, ToolResult, look, place};
use serde_json::{Value, json};
use std::collections::HashSet;

const MAX_REFERENCES: usize = 8;

const FIELDS: &[Field] = &[
    ("prompt", &["text"]),
    ("model", &[]),
    ("images", &["image", "references"]),
    ("aspect", &["aspect_ratio"]),
    ("resolution", &[]),
    ("at", &["position", "pos"]),
    ("box", &["size", "wh"]),
    ("id", &["element_id"]),
    ("group", &[]),
    ("alt", &[]),
    ("place", &[]),
];

fn parse_resolution(value: &str) -> Option<&'static str> {
    match value.trim().to_ascii_uppercase().as_str() {
        "1K" => Some("1K"),
        "2K" => Some("2K"),
        "4K" => Some("4K"),
        _ => None,
    }
}

fn valid_aspect(value: &str) -> bool {
    let Some((w, h)) = value.trim().split_once(':') else {
        return false;
    };
    matches!(
        (w.parse::<f32>(), h.parse::<f32>()),
        (Ok(w), Ok(h)) if w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0
    )
}

pub(super) fn generate_image(draft: &mut Draft, arguments: &Value, host: &mut dyn Host) -> Outcome {
    let mut problems = Problems::default();
    let call = Object::read(arguments, "", FIELDS, &mut problems);
    call.require("prompt", "what to generate or edit", &mut problems);
    let prompt = call.text("prompt", 8_000, &mut problems);
    if prompt.as_ref().is_some_and(|p| p.trim().is_empty()) {
        problems.add("prompt", "is empty");
    }
    let model = call
        .text("model", 200, &mut problems)
        .map(|m| m.trim().to_owned())
        .filter(|m| !m.is_empty());
    let aspect = call.text("aspect", 32, &mut problems).and_then(|a| {
        if valid_aspect(&a) {
            Some(a.trim().to_owned())
        } else {
            problems.add("aspect", "expected width:height, such as \"16:9\"");
            None
        }
    });
    let resolution = call
        .one_of(
            "resolution",
            &["1K", "2K", "4K"],
            parse_resolution,
            &[],
            &mut problems,
        )
        .map(str::to_owned);
    let mut sources = Vec::new();
    if let Some(raw_images) = call.get("images") {
        match raw_images {
            Value::Array(items) => {
                if items.is_empty() {
                    problems.add("images", "give at least one image or omit images");
                } else if items.len() > MAX_REFERENCES {
                    problems.add(
                        "images",
                        format!("at most {MAX_REFERENCES} reference images"),
                    );
                } else {
                    for (i, item) in items.iter().enumerate() {
                        if let Some(src) =
                            look::source_value(draft, item, &args::at("images", i), &mut problems)
                        {
                            sources.push(src);
                        }
                    }
                }
            }
            other => {
                if let Some(src) = look::source_value(draft, other, "images", &mut problems) {
                    sources.push(src);
                }
            }
        }
    }
    let at = call.point("at", &mut problems);
    let size = call.pair("box", 4.0..=20_000.0, &mut problems);
    let group = call.id("group", &mut problems);
    let id = call.id("id", &mut problems);
    if let Some(id) = &id {
        check_id(draft, id, "id".into(), &mut HashSet::new(), &mut problems);
    }
    let alt = call.text("alt", 2_000, &mut problems);
    let place_on_canvas = call.flag("place", &mut problems).unwrap_or(true);
    problems.check()?;

    if place_on_canvas && !draft.scope.add {
        return Err(Problems::one("place", "This request may not add elements"));
    }

    let mut reference_bytes = Vec::with_capacity(sources.len());
    for (i, src) in sources.iter().enumerate() {
        let bytes = host
            .read_image(src)
            .and_then(|b| look::decode(&b).map(|_| b))
            .map_err(|e| Problems::one(args::at("images", i), e))?;
        reference_bytes.push(bytes);
    }

    let request = GenerateImageRequest {
        prompt: prompt.unwrap_or_default().trim().to_owned(),
        model,
        images: reference_bytes,
        aspect,
        resolution,
    };
    let bytes = host
        .generate_image(&request)
        .map_err(|e| Problems::one("generate_image", e))?;
    let (decoded, format) = look::decode(&bytes).map_err(|e| Problems::one("generate_image", e))?;
    let natural = [decoded.width() as f32, decoded.height() as f32];
    let asset = host
        .place_image(&bytes, look::extension(format))
        .map_err(|e| Problems::one("generate_image", e))?;

    let mut result = if place_on_canvas {
        let mut res = place::place_image_asset(
            draft,
            host,
            asset.clone(),
            natural,
            at,
            size,
            id,
            group,
            None,
            alt,
        )?;
        res.value["asset"] = json!(asset);
        res.value["natural"] = json!(natural);
        res
    } else {
        ToolResult::ok(json!({
            "asset": asset,
            "width": natural[0],
            "height": natural[1],
        }))
    };

    if draft.vision
        && let Ok(picture) = look::bounded_image(bytes, look::MAX_IMAGE_BYTES)
    {
        result.pictures.push(picture);
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::super::testing::{Recorder, fails, png, run};
    use super::super::{Draft, Mode, Profile, call};
    use crate::scene::Document;
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use serde_json::json;

    #[test]
    fn generate_image_places_inside_marked_region_and_attaches_preview() {
        let mut d = Draft::new(Document::default(), 0, Profile::Editor, Mode::Draw);
        d.scope = Mode::Draw.scope_in(&[], &[], Some([-400.0, 140.0, 140.0, 580.0]));
        let mut host = Recorder::default();
        let res = call(
            &mut d,
            "generate_image",
            &json!({"prompt": "robot digger dinosaur", "model": "google-vertex/gemini-nano-banana-3", "id": "dino"}),
            &mut host,
        );
        assert!(!res.error, "{}", res.value);
        assert_eq!(res.pictures.len(), 1);
        let e = d.element("dino").expect("generated image placed");
        assert_eq!(e.kind, "image");
        assert!(
            e.x >= -400.0 && e.x + e.w <= 140.0 && e.y >= 140.0 && e.y + e.h <= 580.0,
            "placed outside region: {:?}",
            [e.x, e.y, e.w, e.h]
        );
    }

    #[test]
    fn generate_image_supports_place_false_and_then_placing_by_asset() {
        let mut d = Draft::new(Document::default(), 0, Profile::Editor, Mode::Draw);
        let res = run(
            &mut d,
            "generate_image",
            json!({"prompt": "a star", "place": false}),
        );
        let asset = res["asset"].as_str().unwrap().to_owned();
        assert!(d.document.elements.is_empty());
        // With place: false, placing by asset name resolves through ImageSource::Asset.
        let mut host = Recorder::default();
        let err = call(
            &mut d,
            "place",
            &json!({"image": asset, "at": [10, 20]}),
            &mut host,
        );
        // Recorder::read_image intentionally rejects Asset (no filesystem store); verify it decoded as Asset rather than Path/base64.
        assert!(err.error && err.value.to_string().contains("not readable here"));
    }

    #[test]
    fn generate_image_validates_inputs_and_accepts_base64_references() {
        let mut d = Draft::new(Document::default(), 0, Profile::Editor, Mode::Draw);
        assert!(fails(&mut d, "generate_image", json!({})).contains("prompt"));
        assert!(fails(&mut d, "generate_image", json!({"prompt": "   "})).contains("empty"));
        assert!(
            fails(
                &mut d,
                "generate_image",
                json!({"prompt": "x", "aspect": "wide"})
            )
            .contains("aspect")
        );
        assert!(
            fails(
                &mut d,
                "generate_image",
                json!({"prompt": "x", "resolution": "8K"})
            )
            .contains("resolution")
        );
        let ref_img = STANDARD.encode(png(16, 16));
        let ok = run(
            &mut d,
            "generate_image",
            json!({"prompt": "edit", "images": [ref_img], "resolution": "2k", "aspect": "16:9"}),
        );
        assert_eq!(ok["placed"], "image");
    }
}
