//! The merge functions of a drawing run (docs/next/merge-drawings.md section 9): `canvas.merge.begin`,
//! `look`, `resolve`, `status`, `apply` and `abort`. The engine is src/merge. This layer reads the other
//! drawing (by the import folder's rules, or by id through the host), keeps the pending merge in the
//! drawing's lineage (`meta.lineage.pending`) so later runs continue it, and commits the result as the run's
//! one revision.
//!
//! Ours is the drawing itself until apply. A change to the drawing while a merge is pending ends it: the
//! hunks are only valid for the ours they were made against.
use std::collections::BTreeMap;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Map, Value, json};

use super::look::{self, FrameRender};
use super::look_views;
use super::script::{MAX_PICTURES, Progress};
use super::{Draft, Host, Picture};
use crate::merge::engine::{self, Choice, Disposition, Hunk, HunkKind, MergeResult, Options, Side};
use crate::merge::hash;
use crate::merge::lineage::{self, Lineage, Pending};
use crate::scene::{Document, Element};

const NO_MERGE: &str = "There is no pending merge in this drawing: begin one with canvas.merge.begin({ from: { path } })";
/// The longest side of one look at a hunk, in pixels.
const LOOK_PX: u32 = 900;
/// Pixels between the three views of a look.
const GAP: u32 = 12;

/// A drawing read for a merge: its document, and its pictures by asset name.
pub type MergeSource = (Document, Vec<(String, Vec<u8>)>);

/// Answers one merge function. `progress` is the run's (its pictures), and the call is already counted.
pub(super) fn call(
    progress: &mut Progress,
    draft: &mut Draft,
    host: &mut dyn Host,
    name: &str,
    args: &Value,
) -> Result<Value, String> {
    match name {
        "merge.begin" => begin(draft, host, args),
        "merge.look" => look_hunk(progress, draft, host, args),
        "merge.resolve" => resolve(draft, host, args),
        "merge.status" => status(draft),
        "merge.apply" => apply(draft, host, args),
        "merge.abort" => abort(draft, host),
        other => Err(format!("{other}: not a merge function")),
    }
}

fn pending_of(doc: &Document) -> Option<&Pending> {
    doc.meta.lineage.as_ref()?.pending.as_ref()
}

fn pending_or_err(doc: &Document) -> Result<Pending, String> {
    pending_of(doc).cloned().ok_or_else(|| NO_MERGE.to_owned())
}

/// Writes the drawing's new document as an accepted change: the revision moves and the run saves it, as for an
/// edit. (A lineage change is saved through the same path, as the patch carries the lineage section.)
fn replace(draft: &mut Draft, host: &mut dyn Host, next: Document) -> Result<(), String> {
    draft
        .accept(next, None, host)
        .map(|_| ())
        .map_err(|problems| problems.to_string())
}

/// Ours as a merge compares it: the drawing without its pending merge.
fn ours_of(doc: &Document) -> Document {
    let mut ours = doc.clone();
    if let Some(lineage) = ours.meta.lineage.as_mut() {
        lineage.pending = None;
    }
    ours
}

/// The merge as it stands: the engine's result with every recorded choice applied. An error when the
/// drawing changed since the merge began, because the hunks would no longer describe it.
fn live(draft: &Draft, pending: &Pending) -> Result<MergeResult, String> {
    if hash::document(&ours_of(&draft.document)) != pending.ours_hash {
        return Err("The drawing changed since this merge began, so its hunks no longer match it. Call canvas.merge.abort() and begin again.".into());
    }
    let ours = ours_of(&draft.document);
    let options = Options {
        separate: pending.mode == "separate",
    };
    let mut result = engine::merge_with(&ours, &pending.theirs, pending.base.as_deref(), options);
    for (id, value) in &pending.choices {
        engine::resolve(&mut result, id, choice_of(value)?)?;
    }
    Ok(result)
}

fn choice_of(value: &Value) -> Result<Choice, String> {
    match value {
        Value::String(word) => match word.as_str() {
            "ours" => Ok(Choice::Ours),
            "theirs" => Ok(Choice::Theirs),
            "both" => Ok(Choice::Both),
            other => Err(format!("take is ours, theirs or both, not {other}")),
        },
        Value::Object(map) => {
            let list = map.get("elements").cloned().unwrap_or(Value::Null);
            let elements: Vec<Element> = serde_json::from_value(list)
                .map_err(|e| format!("elements must be a list of elements: {e}"))?;
            Ok(Choice::Elements(elements))
        }
        _ => Err("a choice is ours, theirs, both, or {elements}".into()),
    }
}

fn hunk_key(args: &Value) -> Result<String, String> {
    match args.get("hunk") {
        Some(Value::Number(number)) => Ok(number.to_string()),
        Some(Value::String(text)) if !text.trim().is_empty() => Ok(text.trim().to_owned()),
        _ => Err("hunk is the number of a hunk, as canvas.merge.status() lists it".into()),
    }
}

fn find_hunk<'a>(result: &'a MergeResult, key: &str) -> Result<&'a Hunk, String> {
    result.hunks.iter().find(|h| h.id == key).ok_or_else(|| {
        let ids: Vec<&str> = result.hunks.iter().map(|h| h.id.as_str()).collect();
        let listed = if ids.is_empty() {
            "none".to_owned()
        } else {
            ids.join(", ")
        };
        format!("There is no hunk {key}. The hunks are: {listed}")
    })
}

fn hunk_number(hunk: &Hunk) -> Value {
    hunk.id
        .parse::<u64>()
        .map(Value::from)
        .unwrap_or_else(|_| json!(hunk.id))
}

/// One hunk for a program: its kind, reason, elements, and the three versions of each element it shows.
fn hunk_json(hunk: &Hunk) -> Value {
    let mut base = Map::new();
    let mut ours = Map::new();
    let mut theirs = Map::new();
    for (id, sides) in &hunk.members {
        if let Some(element) = &sides.base {
            base.insert(id.clone(), json!(element));
        }
        if let Some(element) = &sides.ours {
            ours.insert(id.clone(), json!(element));
        }
        if let Some(element) = &sides.theirs {
            theirs.insert(id.clone(), json!(element));
        }
    }
    let extra: Vec<Value> = hunk
        .extra
        .iter()
        .map(|x| {
            json!({
                "key": x.key,
                "ours": x.ours,
                "theirs": x.theirs,
            })
        })
        .collect();
    json!({
        "hunk": hunk_number(hunk),
        "kind": match hunk.kind {
            HunkKind::Conflict => "conflict",
            HunkKind::Overlap => "overlap",
        },
        "reason": hunk.reason,
        "ids": hunk.ids,
        "fields": hunk.fields,
        "area": hunk.area,
        "non_spatial": hunk.is_non_spatial(),
        "extra": extra,
        "resolved": hunk.choice.is_some(),
        "base": base,
        "ours": ours,
        "theirs": theirs,
    })
}

/// What a merge is, for the program: its source and kind, the changes that apply, and the hunks.
fn summary(pending: &Pending, result: &MergeResult, disp: Disposition) -> Value {
    let conflicts: Vec<Value> = result
        .hunks
        .iter()
        .filter(|h| h.kind == HunkKind::Conflict)
        .map(hunk_json)
        .collect();
    let overlaps: Vec<Value> = result
        .hunks
        .iter()
        .filter(|h| h.kind == HunkKind::Overlap)
        .map(hunk_json)
        .collect();
    let unresolved: Vec<Value> = result
        .hunks
        .iter()
        .filter(|h| h.kind == HunkKind::Conflict && h.choice.is_none())
        .map(hunk_number)
        .collect();
    let changes: Vec<Value> = result
        .applied
        .iter()
        .map(|c| {
            let sides = result.sides(&c.id);
            json!({
                "id": c.id,
                "what": c.what,
                "fields": c.fields,
                "ours": sides.and_then(|s| s.ours.as_ref()),
                "theirs": sides.and_then(|s| s.theirs.as_ref()),
            })
        })
        .collect();
    json!({
        "merge": pending.source,
        "mode": pending.mode,
        "kind": result.kind.name(),
        "disposition": disp.name(),
        "applied": result.applied.len(),
        "changes": changes,
        "conflicts": conflicts,
        "overlaps": overlaps,
        "unresolved": unresolved,
        "assets_needed": result.assets_needed,
    })
}

/// The other drawing, read by the import folder's rules (copy_import) or by id through the host.
fn read_source(host: &mut dyn Host, args: &Value) -> Result<(MergeSource, String), String> {
    let from = args
        .get("from")
        .and_then(Value::as_object)
        .ok_or("canvas.merge.begin takes { from: { path } or { drawing }, mode }")?;
    if let Some(path) = from.get("path").and_then(Value::as_str) {
        let root = host.import_root().ok_or_else(|| {
            "Merging from a file is off. Start the service with --import-root <folder> to allow one folder."
                .to_owned()
        })?;
        let source = super::copy_import::locate(&root, path)?;
        let bytes = super::copy_import::read_file(&source)?;
        let folder = crate::assets::folder_for(&source);
        let plan = super::copy_import::plan(&bytes, &folder)?;
        return Ok(((plan.document, plan.images), path.to_owned()));
    }
    if let Some(id) = from.get("drawing").and_then(Value::as_str) {
        let source = host.merge_source(id)?;
        return Ok((source, id.to_owned()));
    }
    Err("from takes { path } (an absolute .rune-canvas.json file in the import folder) or { drawing } (a drawing id)".into())
}

fn install_merge_images(
    host: &mut dyn Host,
    needed: &[String],
    images: &[(String, Vec<u8>)],
) -> (Vec<String>, Vec<String>) {
    let mut copied = Vec::new();
    let mut missing = Vec::new();
    for name in needed {
        let bytes = images
            .iter()
            .find(|(image, _)| image == name)
            .map(|(_, b)| b.as_slice());
        let stored = match bytes {
            Some(bytes) => {
                let extension = name.rsplit('.').next().unwrap_or("png");
                host.place_image(bytes, extension)
            }
            None => Err("not in the merge's images".to_owned()),
        };
        match stored {
            Ok(stored) if stored == *name => copied.push(name.clone()),
            _ => missing.push(name.clone()),
        }
    }
    (copied, missing)
}

/// `canvas.merge.begin({from, mode, auto_apply})`: reads theirs, merges it against ours, and
/// either auto-applies clean/blank/unrelated merges (when `auto_apply` is true, the default) or
/// keeps the pending merge in the drawing. The common base comes from lineage when shared.
fn begin(draft: &mut Draft, host: &mut dyn Host, args: &Value) -> Result<Value, String> {
    if let Some(open) = pending_of(&draft.document) {
        return Err(format!(
            "A merge from {} is already pending in this drawing. Resolve and apply it, or cancel it with canvas.merge.abort(), before beginning another.",
            open.source
        ));
    }
    let mode = match args.get("mode").and_then(Value::as_str).unwrap_or("auto") {
        mode @ ("auto" | "separate" | "compare") => mode.to_owned(),
        other => return Err(format!("mode is auto, separate or compare, not {other}")),
    };
    let auto_apply = args
        .get("auto_apply")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let ((mut theirs, images), source) = read_source(host, args)?;
    if let Some(lineage) = theirs.meta.lineage.as_mut() {
        lineage.pending = None;
    }
    let ours = (*draft.document).clone();
    let base = engine::find_base_doc(&ours, &theirs).map(Box::new);
    let options = Options {
        separate: mode == "separate",
    };
    let ours_hash = hash::document(&ours);
    let result = engine::merge_with(&ours, &theirs, base.as_deref(), options);
    let disp = engine::disposition(&ours, &result, mode == "compare");
    let from = theirs
        .meta
        .lineage
        .as_ref()
        .map(|l| l.drawing_id.clone())
        .unwrap_or_default();
    let pending = Pending {
        mode: mode.clone(),
        source,
        from,
        ours_hash,
        theirs: Box::new(theirs),
        base,
        images: images
            .iter()
            .map(|(name, bytes)| (name.clone(), STANDARD.encode(bytes)))
            .collect(),
        choices: BTreeMap::new(),
    };
    let mut value = summary(&pending, &result, disp);
    if auto_apply && mode != "compare" && disp != Disposition::ReviewRequired {
        let needed = result.assets_needed.clone();
        let mut doc = if disp == Disposition::AdoptBlank {
            result.doc
        } else {
            engine::finish(result, Side::Ours)
        };
        lineage::clear_pending(&mut doc);
        let (copied, missing) = install_merge_images(host, &needed, &images);
        replace(draft, host, doc)?;
        value["merged"] = json!(true);
        value["pending"] = json!(false);
        value["assets_copied"] = json!(copied);
        value["assets_missing"] = json!(missing);
        return Ok(value);
    }
    value["merged"] = json!(false);
    value["pending"] = json!(true);
    let mut next = ours;
    next.meta
        .lineage
        .get_or_insert_with(Lineage::default)
        .pending = Some(pending);
    replace(draft, host, next)?;
    Ok(value)
}

fn look_hunk(
    progress: &mut Progress,
    draft: &mut Draft,
    host: &mut dyn Host,
    args: &Value,
) -> Result<Value, String> {
    let pending = pending_or_err(&draft.document)?;
    let result = live(draft, &pending)?;
    let hunk = find_hunk(&result, &hunk_key(args)?)?;
    let area = hunk.area;
    let frame = look::frame(area, None, LOOK_PX);
    let ours = ours_of(&draft.document);
    let empty = Document::default();
    let views: [&Document; 3] = [
        pending.base.as_deref().unwrap_or(&empty),
        &ours,
        pending.theirs.as_ref(),
    ];
    let mut images = Vec::new();
    for document in views {
        let bytes = look::render_view(
            host,
            &FrameRender {
                document,
                assets: &draft.assets,
                frame,
                dark: draft.dark,
                paper: draft.paper.clone(),
                grid: false,
                only: &[],
            },
        )?;
        images.push(
            image::load_from_memory(&bytes)
                .map_err(|e| format!("look: {e}"))?
                .to_rgba8(),
        );
    }
    // Each panel is captioned: Before (or "No shared history" when nothing is shared), Ours, Theirs.
    let before = if pending.base.is_some() {
        "Before"
    } else {
        "No shared history"
    };
    let sheet = look_views::captioned_row(&images, &[before, "Ours", "Theirs"], GAP);
    let mut png = Vec::new();
    image::DynamicImage::ImageRgba8(sheet)
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .map_err(|e| format!("look: {e}"))?;
    progress.pictures.push(Picture {
        mime: "image/png",
        bytes: png,
    });
    let overflow = progress.pictures.len().saturating_sub(MAX_PICTURES);
    if overflow > 0 {
        progress.pictures.drain(..overflow);
        progress.pictures_dropped += overflow;
    }
    Ok(json!({
        "hunk": hunk_number(hunk),
        "area": area,
        "views": ["base", "ours", "theirs"],
        "pictures": 1,
    }))
}

fn inside(element: &Element, area: [f32; 4]) -> bool {
    const EPS: f32 = 0.5;
    let [x, y, w, h] = area;
    element.x >= x - EPS
        && element.y >= y - EPS
        && element.x + element.w <= x + w + EPS
        && element.y + element.h <= y + h + EPS
}

fn resolve(draft: &mut Draft, host: &mut dyn Host, args: &Value) -> Result<Value, String> {
    let pending = pending_or_err(&draft.document)?;
    let result = live(draft, &pending)?;
    let key = hunk_key(args)?;
    let hunk = find_hunk(&result, &key)?;
    let (id, stored) = match args.get("elements") {
        Some(list) if !list.is_null() => {
            let elements: Vec<Element> = serde_json::from_value(list.clone())
                .map_err(|e| format!("elements must be a list of elements: {e}"))?;
            if let Some(outside) = elements.iter().find(|e| !inside(e, hunk.area)) {
                return Err(format!(
                    "element {} is outside hunk {key}'s box [{}, {}, {}, {}]: AI and agents change only inside a conflict's box",
                    outside.id, hunk.area[0], hunk.area[1], hunk.area[2], hunk.area[3]
                ));
            }
            (hunk.id.clone(), json!({ "elements": elements }))
        }
        _ => {
            let take = args.get("take").cloned().unwrap_or(Value::Null);
            choice_of(&take).map_err(|_| {
                "take is ours, theirs or both, or give elements inside the hunk's box".to_owned()
            })?;
            (hunk.id.clone(), take)
        }
    };
    let mut next = (*draft.document).clone();
    let open = next
        .meta
        .lineage
        .as_mut()
        .and_then(|l| l.pending.as_mut())
        .ok_or_else(|| NO_MERGE.to_owned())?;
    open.choices.insert(id, stored);
    replace(draft, host, next)?;
    let updated = pending_or_err(&draft.document)?;
    let result = live(draft, &updated)?;
    let disp = engine::disposition(
        &ours_of(&draft.document),
        &result,
        updated.mode == "compare",
    );
    Ok(summary(&updated, &result, disp))
}

fn status(draft: &Draft) -> Result<Value, String> {
    let pending = pending_or_err(&draft.document)?;
    let result = live(draft, &pending)?;
    let disp = engine::disposition(
        &ours_of(&draft.document),
        &result,
        pending.mode == "compare",
    );
    Ok(summary(&pending, &result, disp))
}

fn apply(draft: &mut Draft, host: &mut dyn Host, args: &Value) -> Result<Value, String> {
    let pending = pending_or_err(&draft.document)?;
    if pending.mode == "compare" {
        return Err("A compare merge only shows the difference; it cannot be applied. Begin it with mode \"auto\" or \"separate\" to apply it.".into());
    }
    let result = live(draft, &pending)?;
    let open = result.open_conflicts();
    let side = match args.get("unresolved").and_then(Value::as_str) {
        None if open > 0 => {
            return Err(format!(
                "{open} conflict(s) are still open: resolve them with canvas.merge.resolve, or give unresolved: \"ours\" or \"theirs\" to take one side for the rest."
            ));
        }
        None | Some("ours") => Side::Ours,
        Some("theirs") => Side::Theirs,
        Some(other) => return Err(format!("unresolved is ours or theirs, not {other}")),
    };
    let disp = engine::disposition(&ours_of(&draft.document), &result, false);
    let mut value = summary(&pending, &result, disp);
    let needed = result.assets_needed.clone();
    let mut doc = engine::finish(result, side);
    lineage::clear_pending(&mut doc);
    let mut copied = Vec::new();
    let mut missing = Vec::new();
    for name in &needed {
        let bytes = pending
            .images
            .iter()
            .find(|(image, _)| image == name)
            .and_then(|(_, encoded)| STANDARD.decode(encoded).ok());
        let stored = match bytes {
            Some(bytes) => {
                let extension = name.rsplit('.').next().unwrap_or("png");
                host.place_image(&bytes, extension)
            }
            None => Err("not in the merge's images".to_owned()),
        };
        match stored {
            Ok(stored) if stored == *name => copied.push(name.clone()),
            _ => missing.push(name.clone()),
        }
    }
    replace(draft, host, doc)?;
    value["merged"] = json!(true);
    value["unresolved_side"] = json!(match side {
        Side::Ours => "ours",
        Side::Theirs => "theirs",
    });
    value["assets_copied"] = json!(copied);
    value["assets_missing"] = json!(missing);
    Ok(value)
}

fn abort(draft: &mut Draft, host: &mut dyn Host) -> Result<Value, String> {
    let pending = pending_or_err(&draft.document)?;
    let mut doc = (*draft.document).clone();
    lineage::clear_pending(&mut doc);
    replace(draft, host, doc)?;
    Ok(json!({ "aborted": true, "merge": pending.source }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas_api::{LookRequest, Mode, Profile};
    use crate::scene::Element;
    use std::path::PathBuf;

    /// A host that paints every rectangle of the document it is asked to look at, in process. The service's
    /// renderer is a separate program; this stands in for it so the look's picture can be checked here.
    struct Paint {
        root: PathBuf,
    }

    impl Host for Paint {
        fn look(&mut self, request: &LookRequest) -> Result<Vec<u8>, String> {
            let [w, h] = request.frame.px;
            let mut image = image::RgbaImage::from_pixel(w, h, image::Rgba([255, 255, 255, 255]));
            let scale = request.frame.scale;
            for e in &request.document.elements {
                let x0 = ((e.x - request.frame.world[0]) * scale).max(0.0) as u32;
                let y0 = ((e.y - request.frame.world[1]) * scale).max(0.0) as u32;
                let x1 = (((e.x + e.w) - request.frame.world[0]) * scale).min(w as f32) as u32;
                let y1 = (((e.y + e.h) - request.frame.world[1]) * scale).min(h as f32) as u32;
                for py in y0..y1 {
                    for px in x0..x1 {
                        image.put_pixel(px, py, image::Rgba([0, 0, 0, 255]));
                    }
                }
            }
            let mut png = Vec::new();
            image::DynamicImage::ImageRgba8(image)
                .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
                .map_err(|e| e.to_string())?;
            Ok(png)
        }
        fn read_image(
            &mut self,
            _source: &crate::canvas_api::ImageSource,
        ) -> Result<Vec<u8>, String> {
            Err("no images in this test".into())
        }
        fn place_image(&mut self, _bytes: &[u8], _extension: &str) -> Result<String, String> {
            Err("no images in this test".into())
        }
        fn strokes_added(&mut self, _change: &crate::canvas_api::Change) {}
        fn import_root(&self) -> Option<PathBuf> {
            Some(self.root.clone())
        }
    }

    fn rect(id: &str, x: f32) -> Element {
        Element {
            id: id.into(),
            kind: "rect".into(),
            x,
            y: 40.0,
            w: 120.0,
            h: 80.0,
            ..Default::default()
        }
    }

    fn same_drawing(mut doc: Document) -> Document {
        doc.meta.lineage = Some(Lineage {
            drawing_id: "d_aaaaaaaaaaaa".into(),
            ..Lineage::default()
        });
        doc
    }

    fn drawing(elements: Vec<Element>) -> Document {
        Document {
            elements,
            ..Default::default()
        }
    }

    #[test]
    fn merge_look_answers_a_picture_of_the_hunk_and_begin_keeps_one_pending() {
        let root = std::env::temp_dir().join(format!(
            "crtalo-merge-look-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let root = std::fs::canonicalize(&root).unwrap();
        let theirs_path: PathBuf = root.join("theirs.rune-canvas.json");
        std::fs::write(
            &theirs_path,
            serde_json::to_vec(&same_drawing(drawing(vec![rect("left", 70.0)]))).unwrap(),
        )
        .unwrap();
        let mut draft = Draft::new(
            same_drawing(drawing(vec![rect("left", 40.0)])),
            0,
            Profile::Headless,
            Mode::Draw,
        );
        let mut host = Paint { root: root.clone() };
        let mut progress = Progress::default();
        let begun = call(
            &mut progress,
            &mut draft,
            &mut host,
            "merge.begin",
            &json!({"from": {"path": theirs_path.to_string_lossy()}}),
        )
        .expect("begin");
        assert_eq!(
            begun["conflicts"].as_array().map(Vec::len),
            Some(1),
            "{begun}"
        );
        let again = call(
            &mut progress,
            &mut draft,
            &mut host,
            "merge.begin",
            &json!({"from": {"path": theirs_path.to_string_lossy()}}),
        )
        .unwrap_err();
        assert!(again.contains("already pending"), "{again}");

        let looked = call(
            &mut progress,
            &mut draft,
            &mut host,
            "merge.look",
            &json!({"hunk": 1}),
        )
        .expect("look");
        assert_eq!(looked["pictures"], 1);
        assert_eq!(progress.pictures.len(), 1);
        assert_eq!(progress.pictures[0].mime, "image/png");
        let picture =
            image::load_from_memory(&progress.pictures[0].bytes).expect("a decodable picture");
        assert!(
            picture.width() > 3 * 100,
            "three views side by side: {}",
            picture.width()
        );
    }
}
