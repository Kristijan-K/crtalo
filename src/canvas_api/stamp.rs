//! The stamps tool for models: list the saved stamps, and place one by name (see `place`). An
//! import shares `fit` and `position`, so a diagram is sized and placed the way a stamp is.
use super::{Draft, Host, Outcome, ToolResult, geometry};
use crate::assets::referenced;
use crate::scene::{Author, Document, Element};
use crate::stamps::{self, Stamp};
use kurbo::Affine;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::PathBuf;
use uuid::Uuid;

/// Every saved stamp's name and size.
pub(super) fn list(_draft: &mut Draft, _arguments: &Value, host: &mut dyn Host) -> Outcome {
    Ok(ToolResult::ok(listing(host.stamp_folder())))
}

/// The stamps tool's answer for the stamps in `folder`. A server with no drawing lists its library
/// with this, since stamps belong to the computer and not to one drawing.
pub fn stamp_listing(folder: Option<PathBuf>) -> ToolResult {
    ToolResult::ok(listing(folder))
}

fn listing(folder: Option<PathBuf>) -> Value {
    let stamps: Vec<Value> = folder
        .map(|folder| stamps::list(&folder))
        .unwrap_or_default()
        .iter()
        .map(|s| {
            json!({
                "name": s.name,
                "size": [s.size[0].round(), s.size[1].round()],
            })
        })
        .collect();
    json!({"stamps": stamps})
}

fn saved(host: &dyn Host) -> Vec<Stamp> {
    host.stamp_folder()
        .map(|folder| stamps::list(&folder))
        .unwrap_or_default()
}

/// The stamp called `name`, by its name or its file name, ignoring case.
fn find(host: &dyn Host, name: &str) -> Result<Stamp, String> {
    let saved = saved(host);
    let wanted = name.trim().to_lowercase();
    let file = stamps::slug_of(name.trim());
    if let Some(stamp) = saved
        .iter()
        .find(|s| s.name.to_lowercase() == wanted || s.slug == file)
    {
        return Ok(stamp.clone());
    }
    if saved.is_empty() {
        return Err("There are no saved stamps. Make one in OpenDraw first.".into());
    }
    let names: Vec<&str> = saved.iter().map(|s| s.name.as_str()).collect();
    Err(format!(
        "No stamp called {name}. The saved stamps are: {}",
        names.join(", ")
    ))
}

/// The elements of a stamp, ready to insert: images copied into this drawing and fresh ids. Size
/// and position are `fit` and `position`, as for an import.
pub(super) fn elements(
    draft: &mut Draft,
    host: &mut dyn Host,
    name: &str,
    size: Option<[f32; 2]>,
    width_only: bool,
    at: Option<[f32; 2]>,
) -> Result<Vec<Element>, String> {
    let stamp = find(host, name)?;
    let (mut elements, bounds) = fit(&stamp.document, size, width_only, painted)?;
    let mut images = HashMap::new();
    for asset in referenced(&stamp.document) {
        let bytes = stamp.assets.load(asset)?;
        let extension = asset.rsplit('.').next().unwrap_or("png");
        images.insert(asset.to_owned(), host.place_image(&bytes, extension)?);
    }
    let ids: HashMap<String, String> = elements
        .iter()
        .map(|e| (e.id.clone(), draft.new_id()))
        .collect();
    let mut groups: HashMap<String, String> = HashMap::new();
    for e in &mut elements {
        e.id = ids[&e.id].clone();
        e.parent = e.parent.as_ref().and_then(|p| ids.get(p).cloned());
        if let Some(bindings) = &mut e.bindings {
            bindings.start_id = bindings
                .start_id
                .as_ref()
                .and_then(|id| ids.get(id).cloned());
            bindings.end_id = bindings.end_id.as_ref().and_then(|id| ids.get(id).cloned());
        }
        e.group = e.group.as_ref().map(|g| {
            groups
                .entry(g.clone())
                .or_insert_with(|| format!("grp_{}", Uuid::new_v4().simple()))
                .clone()
        });
        if let Some(image) = &mut e.image
            && let Some(asset) = images.get(&image.asset)
        {
            image.asset = asset.clone();
        }
        e.author = Some(Author::Ai);
    }
    let centre = [
        draft.canvas[0] + draft.canvas[2] / 2.0,
        draft.canvas[1] + draft.canvas[3] / 2.0,
    ];
    position(&mut elements, bounds, at, centre);
    Ok(elements)
}

/// The painted bounds of a document, as `[left, top, right, bottom]`: what a stamp is sized and
/// placed by, so that outlines, arrowheads and labels stay inside.
fn painted(document: &Document) -> Option<[f32; 4]> {
    crate::geometry::content_bounds(document, |_| true)
}

/// The union of the elements' own boxes, as `[left, top, right, bottom]`: what an import is sized
/// and placed by, the same box that a placement reports as its `bounds`.
pub(super) fn boxes(document: &Document) -> Option<[f32; 4]> {
    document
        .elements
        .iter()
        .map(|e| [e.x, e.y, e.x + e.w, e.y + e.h])
        .reduce(|a, b| {
            [
                a[0].min(b[0]),
                a[1].min(b[1]),
                a[2].max(b[2]),
                a[3].max(b[3]),
            ]
        })
}

/// The elements of `document` scaled to `size`: one number is the width, `[w, h]` is a box they
/// must fit in, and none keeps their size. Returns them with their bounds under `measure`. Scaling
/// keeps the origin. A measure may not scale exactly (arrowheads keep their size), so the scale is
/// measured again: a width is reached by correcting it, and a box shrinks until it fits.
pub(super) fn fit(
    document: &Document,
    size: Option<[f32; 2]>,
    width_only: bool,
    measure: fn(&Document) -> Option<[f32; 4]>,
) -> Result<(Vec<Element>, [f32; 4]), String> {
    let natural = measure(document).ok_or("There is nothing to place")?;
    let [w, h] = [natural[2] - natural[0], natural[3] - natural[1]];
    let mut scale = match size {
        Some([a, _]) if width_only && w > 0.0 => a / w,
        Some([a, b]) if w > 0.0 && h > 0.0 => (a / w).min(b / h),
        _ => 1.0,
    };
    if !scale.is_finite() || scale <= 0.0 {
        return Err("The requested size is not usable".into());
    }
    let mut scaled = document.clone();
    let mut attempts = 0;
    let bounds = loop {
        scaled.elements.clone_from(&document.elements);
        for element in &mut scaled.elements {
            scale_element(element, scale)?;
        }
        let b = measure(&scaled).ok_or("There is nothing to place")?;
        let [actual_w, actual_h] = [b[2] - b[0], b[3] - b[1]];
        attempts += 1;
        match size {
            // A width is measured again, since a measure need not scale exactly.
            Some([wanted, _])
                if width_only
                    && attempts < 8
                    && actual_w > 0.0
                    && (wanted / actual_w - 1.0).abs() > 0.002 =>
            {
                scale *= wanted / actual_w;
            }
            Some([max_w, max_h])
                if !width_only && (actual_w > max_w + 0.001 || actual_h > max_h + 0.001) =>
            {
                let factor = (max_w / actual_w).min(max_h / actual_h).min(1.0);
                let next = scale * factor * 0.9999;
                if attempts >= 24 || next < 0.000_001 || (scale - next).abs() < 0.000_001 {
                    return Err("The box is too small for this content".into());
                }
                scale = next;
            }
            _ => break b,
        }
    };
    Ok((scaled.elements, bounds))
}

/// Moves elements so that the box `bounds` starts at `at`, or is centred on `centre` when there is
/// no `at`.
pub(super) fn position(
    elements: &mut [Element],
    bounds: [f32; 4],
    at: Option<[f32; 2]>,
    centre: [f32; 2],
) {
    let top_left = at.unwrap_or([
        centre[0] - (bounds[2] - bounds[0]) / 2.0,
        centre[1] - (bounds[3] - bounds[1]) / 2.0,
    ]);
    let shift = [top_left[0] - bounds[0], top_left[1] - bounds[1]];
    for e in elements {
        e.x += shift[0];
        e.y += shift[1];
    }
}

fn scale_element(e: &mut Element, scale: f32) -> Result<(), String> {
    if (scale - 1.0).abs() > f32::EPSILON {
        // Paths are local to the element; preserve curves and distinct subpaths.
        if let Some(path) = &e.d {
            e.d = Some(
                geometry::transform_path(path, Affine::scale(f64::from(scale)))
                    .ok_or("A path in this stamp cannot be scaled")?,
            );
        }
        let font = e.style.font_size.or_else(|| match e.kind.as_str() {
            "line" | "arrow" if e.label.is_some() => Some(13.0),
            "table" => Some(13.0),
            "code" => crate::geometry::code_layout(e).map(|layout| layout.font_size),
            _ if e.label.is_some() => Some(crate::geometry::font_size(e)),
            _ => None,
        });
        if crate::geometry::is_connector(e) {
            let size = e
                .style
                .arrow_size
                .unwrap_or_else(|| 10.0_f32.max(e.style.stroke_width * 3.2));
            e.style.arrow_size = Some((size * scale).min(1_000_000.0));
        }
        e.style.font_size = font.map(|font| (font * scale).clamp(1.0, 2_000.0));
        e.style.stroke_width = (e.style.stroke_width * scale).min(100.0);
        e.style.corner_radius *= scale;
    }
    e.x *= scale;
    e.y *= scale;
    e.w *= scale;
    e.h *= scale;
    for p in &mut e.points {
        p[0] *= scale;
        p[1] *= scale;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::testing::{Recorder, fails, png};
    use super::super::{Draft, Mode, Profile, call};
    use super::*;
    use crate::assets::Assets;
    use crate::scene::{Document, ImageData};

    fn folder(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!(
            "opendraw-stamp-tool-{name}-{}",
            Uuid::new_v4().simple()
        ))
    }

    /// A stamp named `name` in `dir`, made of one box (and an image when `image` is given).
    fn save_stamp(dir: &std::path::Path, name: &str, image: bool) {
        let source = crate::assets::Assets::at(folder("source"));
        let mut e = Element::new("rect", 0.0, 0.0);
        e.id = "orig".into();
        (e.x, e.y, e.w, e.h) = (300.0, 200.0, 60.0, 40.0);
        if image {
            let added = source.add_bytes(&png(4, 4)).expect("image stored");
            e.kind = "image".into();
            e.image = Some(ImageData {
                asset: added.name,
                natural: added.natural,
                ..Default::default()
            });
        }
        crate::stamps::save(dir, name, vec![e], &source).expect("saves");
    }

    fn host_for(dir: &std::path::Path) -> Recorder {
        Recorder {
            stamps: Some(dir.to_path_buf()),
            ..Recorder::default()
        }
    }

    #[test]
    fn the_stamps_tool_names_each_stamp_and_its_size() {
        let dir = folder("list");
        save_stamp(&dir, "Box", false);
        let mut d = Draft::new(Document::default(), 0, Profile::Editor, Mode::Draw);
        let reply = call(&mut d, "stamps", &json!({}), &mut host_for(&dir));
        assert!(!reply.error, "{}", reply.value);
        let listed = reply.value["stamps"].as_array().expect("a list");
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0]["name"], "Box");
        assert!(listed[0]["size"][0].as_f64().unwrap() > 50.0);

        let none = call(&mut d, "stamps", &json!({}), &mut Recorder::default());
        assert_eq!(none.value["stamps"], json!([]), "no folder, no stamps");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn place_takes_a_stamp_by_name_scaled_to_its_box_with_fresh_ids() {
        let dir = folder("place");
        save_stamp(&dir, "Crate box", false);
        let mut d = Draft::new(Document::default(), 0, Profile::Editor, Mode::Draw);
        let mut host = host_for(&dir);
        // Names match in any case, and so do the file names they come from.
        let reply = call(
            &mut d,
            "place",
            &json!({"stamp":"CRATE BOX","box":120,"at":[40,50]}),
            &mut host,
        );
        assert!(!reply.error, "{}", reply.value);
        assert_eq!(reply.value["placed"], "stamp");
        let placed = d.document.elements.last().expect("placed").clone();
        assert_ne!(placed.id, "orig", "fresh id");
        assert!(
            placed.w > 100.0 && placed.w < 125.0,
            "scaled to the box width: {}",
            placed.w
        );
        assert!(
            (placed.x - 40.0).abs() < 1.5 && (placed.y - 50.0).abs() < 1.5,
            "at the top-left"
        );
        assert_eq!(placed.author, Some(crate::scene::Author::Ai));

        // A plain number is the width and keeps the shape; without a box the stamp keeps its size.
        let again = call(&mut d, "place", &json!({"stamp":"crate-box"}), &mut host);
        assert!(!again.error, "{}", again.value);
        let natural = d.document.elements.last().expect("placed").clone();
        assert!(
            (natural.w - 60.0).abs() < 1.0,
            "no box, natural width: {}",
            natural.w
        );
        assert_ne!(natural.id, placed.id);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_unknown_stamp_says_what_there_is() {
        let dir = folder("unknown");
        save_stamp(&dir, "Box", false);
        let mut d = Draft::new(Document::default(), 0, Profile::Editor, Mode::Draw);
        let reply = call(
            &mut d,
            "place",
            &json!({"stamp":"Owl"}),
            &mut host_for(&dir),
        );
        assert!(reply.error);
        let message = reply.value.to_string();
        assert!(
            message.contains("No stamp called Owl") && message.contains("Box"),
            "{message}"
        );
        let _ = std::fs::remove_dir_all(&dir);

        let mut empty = Draft::new(Document::default(), 0, Profile::Editor, Mode::Draw);
        let message = fails(&mut empty, "place", json!({"stamp":"Owl"}));
        assert!(message.contains("no saved stamps"), "{message}");
    }

    #[test]
    fn a_stamp_is_one_kind_of_content_and_its_images_come_along() {
        let dir = folder("images");
        save_stamp(&dir, "Photo", true);
        let mut d = Draft::new(Document::default(), 0, Profile::Editor, Mode::Draw);
        assert!(
            fails(&mut d, "place", json!({"stamp":"Photo","code":"x"}))
                .contains("give only one of")
        );

        let mut host = host_for(&dir);
        let reply = call(&mut d, "place", &json!({"stamp":"Photo"}), &mut host);
        assert!(!reply.error, "{}", reply.value);
        assert_eq!(host.images.len(), 1, "the image is stored in this drawing");
        let image = d
            .document
            .elements
            .last()
            .and_then(|e| e.image.as_ref())
            .expect("an image");
        assert!(
            image.asset.starts_with("sha256-"),
            "asset named by the host: {}",
            image.asset
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn placing_a_mixed_stamp_scales_paths_points_widths_and_text_to_fit() {
        use crate::scene::{Bindings, Brush};
        use kurbo::{BezPath, PathEl};

        let dir = folder("mixed");
        let source = Assets::at(dir.join("source"));
        let added = source.add_bytes(&png(4, 4)).unwrap();
        let mut picture = Element::new("image", 0.0, 0.0);
        (picture.x, picture.y, picture.w, picture.h) = (100.0, 150.0, 100.0, 70.0);
        picture.image = Some(ImageData {
            asset: added.name,
            natural: added.natural,
            ..Default::default()
        });
        picture.group = Some("group".into());

        let mut points = Element::new("freehand", 0.0, 0.0);
        (points.x, points.y, points.w, points.h) = (110.0, 160.0, 40.0, 20.0);
        points.points = vec![[0.0, 0.0], [20.0, 20.0], [40.0, 10.0]];
        points.pressure = vec![0.4, 0.8, 0.6];
        points.tilt = vec![[0.1, 0.2], [-0.3, 0.0], [0.5, -0.5]];
        points.time_ms = vec![0, 50, 100];
        points.brush = Some(Brush::Ink);
        points.style.stroke_width = 4.0;
        points.parent = Some(picture.id.clone());
        points.group = picture.group.clone();

        let mut path = Element::new("freehand", 0.0, 0.0);
        (path.x, path.y, path.w, path.h) = (115.0, 165.0, 60.0, 30.0);
        path.d = Some("M0 0 C10 30 30 30 40 0 M45 5 Q50 20 60 10 Z".into());
        path.style.stroke_width = 3.0;

        let mut arrow = Element::new("arrow", 0.0, 0.0);
        (arrow.x, arrow.y, arrow.w, arrow.h) = (115.0, 205.0, 60.0, 10.0);
        arrow.points = vec![[0.0, 0.0], [60.0, 10.0]];
        arrow.style.stroke_width = 2.0;
        let mut bound = Element::new("arrow", 0.0, 0.0);
        (bound.x, bound.y, bound.w, bound.h) = (160.0, 190.0, 80.0, 30.0);
        bound.points = vec![[0.0, 0.0], [80.0, 30.0]];
        bound.bindings = Some(Bindings {
            start_id: Some(picture.id.clone()),
            ..Default::default()
        });
        bound.style.arrow_size = Some(18.0);

        let mut text = Element::new("text", 0.0, 0.0);
        (text.x, text.y, text.w, text.h) = (120.0, 225.0, 100.0, 30.0);
        text.label = Some("Hello".into());
        text.style.font_size = Some(16.0);
        let mut default_text = text.clone();
        default_text.id = Uuid::new_v4().to_string();
        default_text.y += 35.0;
        default_text.style.font_size = None;

        crate::stamps::save(
            &dir,
            "Mixed",
            vec![picture, points, path, arrow, bound, text, default_text],
            &source,
        )
        .unwrap();
        let original = crate::stamps::load(&dir, "mixed").unwrap();
        for requested_scale in [0.4_f32, 2.0] {
            let mut d = Draft::new(Document::default(), 0, Profile::Editor, Mode::Draw);
            let mut host = host_for(&dir);
            // A wide, non-square target limits on height, preserving the stamp's aspect ratio.
            let target = [
                original.size[0] * requested_scale * 3.0,
                original.size[1] * requested_scale,
            ];
            let reply = call(
                &mut d,
                "place",
                &json!({"stamp":"Mixed", "box":target, "at":[40,50]}),
                &mut host,
            );
            assert!(!reply.error, "{}", reply.value);
            let placed = &d.document.elements;
            assert_eq!(placed.len(), original.document.elements.len());
            assert_eq!(host.images.len(), 1);
            let actual_scale = placed[0].w / original.document.elements[0].w;
            assert!(
                actual_scale <= requested_scale + 0.001 && actual_scale > requested_scale * 0.7
            );
            let bounds = crate::geometry::content_bounds(&d.document, |_| true).unwrap();
            assert!((bounds[0] - 40.0).abs() < 0.02 && (bounds[1] - 50.0).abs() < 0.02);
            assert!(
                bounds[2] - bounds[0] <= target[0] + 0.02
                    && bounds[3] - bounds[1] <= target[1] + 0.02
            );
            let near = |a: f32, b: f32| assert!((a - b).abs() < 0.025, "{a} != {b}");
            for (e, src) in placed.iter().zip(&original.document.elements) {
                near(e.w, src.w * actual_scale);
                near(e.h, src.h * actual_scale);
                near(e.style.stroke_width, src.style.stroke_width * actual_scale);
                for (p, original) in e.points.iter().zip(&src.points) {
                    near(p[0], original[0] * actual_scale);
                    near(p[1], original[1] * actual_scale);
                }
                assert_ne!(e.id, src.id);
            }
            near(
                placed[1].x - placed[0].x,
                (original.document.elements[1].x - original.document.elements[0].x) * actual_scale,
            );
            assert_eq!(placed[1].pressure, original.document.elements[1].pressure);
            assert_eq!(placed[1].tilt, original.document.elements[1].tilt);
            assert_eq!(placed[1].time_ms, original.document.elements[1].time_ms);
            assert_eq!(placed[1].parent.as_deref(), Some(placed[0].id.as_str()));
            assert_eq!(placed[1].group, placed[0].group);
            assert_ne!(placed[1].group, original.document.elements[1].group);
            assert_eq!(
                placed[4].bindings.as_ref().unwrap().start_id.as_deref(),
                Some(placed[0].id.as_str())
            );
            let round_trip: Document =
                serde_json::from_slice(&serde_json::to_vec(&d.document).unwrap()).unwrap();
            assert_eq!(
                round_trip.elements[3].style.arrow_size,
                placed[3].style.arrow_size
            );
            round_trip.validate().unwrap();
            let mut invalid = round_trip.clone();
            invalid.elements[3].style.arrow_size = Some(-1.0);
            assert!(invalid.validate().is_err());
            let arrow_style = serde_json::to_value(&placed[3].style).unwrap();
            near(
                arrow_style["arrow_size"]
                    .as_f64()
                    .expect("arrowhead scales too") as f32,
                10.0 * actual_scale,
            );
            near(placed[4].style.arrow_size.unwrap(), 18.0 * actual_scale);
            let before = crate::geometry::element_head(
                &original.document.elements[3],
                crate::scene::Arrowhead::Arrow,
                &[[0.0, 0.0], [100.0, 0.0]],
            );
            let after = crate::geometry::element_head(
                &placed[3],
                crate::scene::Arrowhead::Arrow,
                &[[0.0, 0.0], [100.0 * actual_scale, 0.0]],
            );
            near(
                after.strokes[0][2][0] - after.strokes[0][0][0],
                (before.strokes[0][2][0] - before.strokes[0][0][0]) * actual_scale,
            );
            near(
                after.strokes[0][2][1] - after.strokes[0][0][1],
                (before.strokes[0][2][1] - before.strokes[0][0][1]) * actual_scale,
            );
            near(placed[5].style.font_size.unwrap(), 16.0 * actual_scale);
            near(placed[6].style.font_size.unwrap(), 14.0 * actual_scale);
            let path =
                BezPath::from_svg(placed[2].d.as_deref().expect("editable path retained")).unwrap();
            let source_path =
                BezPath::from_svg(original.document.elements[2].d.as_deref().unwrap()).unwrap();
            assert_eq!(path.elements().len(), source_path.elements().len());
            for (el, source) in path.elements().iter().zip(source_path.elements()) {
                let point = |p: &kurbo::Point, q: &kurbo::Point| {
                    near(p.x as f32, q.x as f32 * actual_scale);
                    near(p.y as f32, q.y as f32 * actual_scale);
                };
                match (el, source) {
                    (PathEl::MoveTo(p), PathEl::MoveTo(q))
                    | (PathEl::LineTo(p), PathEl::LineTo(q)) => point(p, q),
                    (PathEl::QuadTo(a, b), PathEl::QuadTo(c, d)) => {
                        point(a, c);
                        point(b, d);
                    }
                    (PathEl::CurveTo(a, b, c), PathEl::CurveTo(d, e, f)) => {
                        point(a, d);
                        point(b, e);
                        point(c, f);
                    }
                    (PathEl::ClosePath, PathEl::ClosePath) => {}
                    _ => panic!("path commands changed"),
                }
            }
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_square_box_fits_a_tall_stamp_and_at_is_its_painted_corner() {
        let dir = folder("square");
        let source = Assets::at(dir.join("source"));
        let mut tall = Element::new("rect", 0.0, 0.0);
        (tall.x, tall.y, tall.w, tall.h) = (100.0, 100.0, 30.0, 90.0);
        crate::stamps::save(&dir, "Tall", vec![tall], &source).unwrap();
        let mut d = Draft::new(Document::default(), 0, Profile::Editor, Mode::Draw);
        let reply = call(
            &mut d,
            "place",
            &json!({"stamp":"Tall", "box":[80,80], "at":[40,50]}),
            &mut host_for(&dir),
        );
        assert!(!reply.error, "{}", reply.value);
        let bounds = crate::geometry::content_bounds(&d.document, |_| true).unwrap();
        assert!(
            (bounds[0] - 40.0).abs() < 0.01 && (bounds[1] - 50.0).abs() < 0.01,
            "painted top-left: {bounds:?}"
        );
        assert!(
            bounds[2] - bounds[0] <= 80.1 && bounds[3] - bounds[1] <= 80.1,
            "fits square: {bounds:?}"
        );
        // A single width remains a width, even though its parsed pair is [80,80].
        let mut wide = Draft::new(Document::default(), 0, Profile::Editor, Mode::Draw);
        let reply = call(
            &mut wide,
            "place",
            &json!({"stamp":"Tall", "box":80}),
            &mut host_for(&dir),
        );
        assert!(!reply.error, "{}", reply.value);
        let bounds = crate::geometry::content_bounds(&wide.document, |_| true).unwrap();
        assert!(
            bounds[3] - bounds[1] > 80.0,
            "scalar means width, not a square: {bounds:?}"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_impossibly_small_box_fails_without_placing_the_stamp_or_its_image() {
        let dir = folder("too-small");
        let source = Assets::at(dir.join("source"));
        let added = source.add_bytes(&png(4, 4)).unwrap();
        let mut picture = Element::new("image", 0.0, 0.0);
        picture.image = Some(ImageData {
            asset: added.name,
            natural: added.natural,
            ..Default::default()
        });
        let mut arrow = Element::new("arrow", 0.0, 0.0);
        arrow.points = vec![[0.0, 0.0], [100.0, 0.0]];
        arrow.label = Some("A connector label".into());
        crate::stamps::save(&dir, "Large label", vec![picture, arrow], &source).unwrap();
        let mut draft = Draft::new(Document::default(), 0, Profile::Editor, Mode::Draw);
        let mut host = host_for(&dir);
        let result = call(
            &mut draft,
            "place",
            &json!({"stamp":"Large label", "box":[4,4]}),
            &mut host,
        );
        assert!(result.error && result.value.to_string().contains("too small"));
        assert!(draft.document.elements.is_empty());
        assert!(host.images.is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
