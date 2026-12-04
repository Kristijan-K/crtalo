//! The stamps tool for models: list the saved stamps, and place one by name (see `place`).
use super::{Draft, Host, Outcome, ToolResult, geometry};
use crate::assets::{Assets, referenced};
use crate::scene::{Author, Element};
use crate::stamps::{self, Stamp};
use serde_json::{Value, json};
use std::collections::HashMap;
use uuid::Uuid;

/// Every saved stamp's name and size.
pub(super) fn list(_draft: &mut Draft, _arguments: &Value, host: &mut dyn Host) -> Outcome {
    let stamps: Vec<Value> = saved(host)
        .iter()
        .map(|s| {
            json!({
                "name": s.name,
                "size": [s.size[0].round(), s.size[1].round()],
            })
        })
        .collect();
    Ok(ToolResult::ok(json!({"stamps": stamps})))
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

/// The elements of a stamp, ready to insert: images copied into this drawing, fresh ids, scaled
/// to `size` when given (one number for the width, or a box to fit in), and placed with their
/// top-left at `at`, or centred on the canvas.
pub(super) fn elements(
    draft: &mut Draft,
    host: &mut dyn Host,
    name: &str,
    size: Option<[f32; 2]>,
    at: Option<[f32; 2]>,
) -> Result<Vec<Element>, String> {
    let stamp = find(host, name)?;
    let folder = host.stamp_folder().ok_or("No folder for stamps")?;
    let source = Assets::at(stamps::assets_folder(&folder, &stamp.slug));
    let mut images = HashMap::new();
    for asset in referenced(&stamp.document) {
        let bytes = source.load(asset)?;
        let extension = asset.rsplit('.').next().unwrap_or("png");
        images.insert(asset.to_owned(), host.place_image(&bytes, extension)?);
    }

    let mut elements = stamp.document.elements.clone();
    let [w, h] = stamp.size;
    let scale = match size {
        Some([a, b]) if (a - b).abs() < 0.01 && w > 0.0 => a / w,
        Some([a, b]) if w > 0.0 && h > 0.0 => (a / w).min(b / h),
        _ => 1.0,
    };
    let ids: HashMap<String, String> = elements
        .iter()
        .map(|e| (e.id.clone(), draft.new_id()))
        .collect();
    let mut groups: HashMap<String, String> = HashMap::new();
    for e in &mut elements {
        e.x *= scale;
        e.y *= scale;
        e.w *= scale;
        e.h *= scale;
        for p in &mut e.points {
            p[0] *= scale;
            p[1] *= scale;
        }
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

    // The bounds of what is drawn, moved so its top-left is where asked.
    let painted: Vec<[f32; 4]> = elements
        .iter()
        .map(|e| [e.x, e.y, e.x + e.w, e.y + e.h])
        .collect();
    let Some(bounds) = geometry::union_all(
        painted
            .iter()
            .map(|b| [b[0], b[1], b[2] - b[0], b[3] - b[1]]),
    ) else {
        return Err("The stamp is empty".into());
    };
    let top_left = match at {
        Some(at) => at,
        None => {
            let centre = [
                draft.canvas[0] + draft.canvas[2] / 2.0,
                draft.canvas[1] + draft.canvas[3] / 2.0,
            ];
            [centre[0] - bounds[2] / 2.0, centre[1] - bounds[3] / 2.0]
        }
    };
    let shift = [top_left[0] - bounds[0], top_left[1] - bounds[1]];
    for e in &mut elements {
        e.x += shift[0];
        e.y += shift[1];
    }
    Ok(elements)
}

#[cfg(test)]
mod tests {
    use super::super::testing::{Recorder, fails, png};
    use super::super::{Draft, Mode, Profile, call};
    use super::*;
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
}
