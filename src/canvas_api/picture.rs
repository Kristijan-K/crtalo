//! Picture edits from the image toolbar: crop, redact, blur, pixelate, spotlight, trace and reset.
//! They run the editor's own functions (`app::annotate`) on the picture's data, so a redaction or
//! obscured region is the same list the editor keeps, and exports and renders read it. A redaction
//! hides pixels in what is drawn and exported; blur and pixelate obscure them from a casual look but
//! are not a redaction. None of them changes the picture file, which stays in the drawing's folder,
//! and reset brings the whole picture back. So redaction protects an export, not the source: the
//! original file and the drawing's history are still there.
//!
//! Only draw mode may do this. Annotate marks up a picture and never changes it, so these are refused
//! there. A locked picture is refused, and so is one the request may not change. Every check runs
//! before the one change is committed, so a refused call leaves the drawing as it was.
use super::args::{Field, Object, Problems, number};
use super::draw::receipt;
use super::{Draft, Host, Mode, Outcome};
use crate::app::annotate::{
    DEFAULT_OBSCURE_STRENGTH, MAX_OBSCURE_REGIONS, MAX_REDACTIONS, crop_to, inside_picture,
    is_image, obscure_picture, redact_picture, reset_picture, spotlight_picture, toggle_trace,
};
use crate::scene::{Element, MAX_OBSCURE, MIN_OBSCURE, OBSCURE_PRESETS, ObscureKind};
use serde_json::{Value, json};

const FIELDS: &[Field] = &[
    ("picture", &["id", "image"]),
    ("action", &["op"]),
    ("rect", &["region", "box", "area"]),
    ("on", &[]),
    ("strength", &[]),
    ("index", &[]),
];
/// The smallest side a crop, redaction, blur, pixelate or spotlight may have, in world units.
const MIN_SIDE: f32 = 1.0;
const ACTIONS: [&str; 9] = [
    "crop",
    "redact",
    "blur",
    "pixelate",
    "spotlight",
    "trace",
    "reset",
    "remove_redact",
    "remove_obscure",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Crop,
    Redact,
    Blur,
    Pixelate,
    Spotlight,
    Trace,
    Reset,
    RemoveRedact,
    RemoveObscure,
}

impl Action {
    fn parse(name: &str) -> Option<Action> {
        Some(match name {
            "crop" => Action::Crop,
            "redact" => Action::Redact,
            "blur" => Action::Blur,
            "pixelate" => Action::Pixelate,
            "spotlight" => Action::Spotlight,
            "trace" => Action::Trace,
            "reset" => Action::Reset,
            "remove_redact" => Action::RemoveRedact,
            "remove_obscure" => Action::RemoveObscure,
            _ => return None,
        })
    }

    fn name(self) -> &'static str {
        ACTIONS[self as usize]
    }

    /// Whether the action covers a rectangle of the picture.
    fn takes_rect(self) -> bool {
        matches!(
            self,
            Action::Crop | Action::Redact | Action::Blur | Action::Pixelate | Action::Spotlight
        )
    }

    /// Whether the action removes one region by 0-based index.
    fn takes_index(self) -> bool {
        matches!(self, Action::RemoveRedact | Action::RemoveObscure)
    }

    /// Whether the action adds an obscured (blurred or pixelated) region.
    fn obscures(self) -> bool {
        matches!(self, Action::Blur | Action::Pixelate)
    }

    /// Whether the action adds a region that counts toward the picture's region limits.
    fn adds_region(self) -> bool {
        matches!(self, Action::Redact) || self.obscures()
    }
}

/// Reads `index` as a non-negative integer for per-region removal.
fn parse_index(call: &Object, problems: &mut Problems) -> Option<usize> {
    let value = call.get("index")?;
    if let Some(n) = value.as_u64()
        && let Ok(idx) = usize::try_from(n)
    {
        return Some(idx);
    }
    problems.add(
        call.path("index"),
        format!("expected a non-negative whole number, got {value}"),
    );
    None
}

/// Reads `strength` as a preset name or a number in the drawing's allowed range.
fn parse_strength(call: &Object, problems: &mut Problems) -> Option<f32> {
    let value = call.get("strength")?;
    if let Some(text) = value.as_str() {
        let wanted = text.trim().to_lowercase();
        if let Some((_, strength)) = OBSCURE_PRESETS.iter().find(|(name, _)| *name == wanted) {
            return Some(*strength);
        }
        problems.add(
            call.path("strength"),
            format!(
                "expected light, medium, strong or a number in {MIN_OBSCURE}..={MAX_OBSCURE}, got {text:?}"
            ),
        );
        return None;
    }
    let Some(n) = number(value) else {
        problems.add(
            call.path("strength"),
            format!(
                "expected light, medium, strong or a number in {MIN_OBSCURE}..={MAX_OBSCURE}, got {value}"
            ),
        );
        return None;
    };
    if !(MIN_OBSCURE..=MAX_OBSCURE).contains(&n) {
        problems.add(
            call.path("strength"),
            format!("strength {n} is outside {MIN_OBSCURE}..={MAX_OBSCURE}"),
        );
        return None;
    }
    Some(n)
}

pub(super) fn picture(draft: &mut Draft, arguments: &Value, host: &mut dyn Host) -> Outcome {
    let mut problems = Problems::default();
    let call = Object::read(arguments, "", FIELDS, &mut problems);
    call.require(
        "picture",
        "the id of a picture on this drawing",
        &mut problems,
    );
    let id = call.id("picture", &mut problems);
    let action = call.one_of("action", &ACTIONS, Action::parse, &[], &mut problems);
    call.require(
        "action",
        "one of crop, redact, blur, pixelate, spotlight, trace, reset, remove_redact, remove_obscure",
        &mut problems,
    );
    let rect = call.rect("rect", &mut problems);
    let on = call.flag("on", &mut problems);
    // Only parse a strength that belongs to an obscuring action, so a strength on any other
    // action gets the "only for blur and pixelate" refusal below rather than a range error.
    let strength = if action.is_some_and(Action::obscures) && call.has("strength") {
        parse_strength(&call, &mut problems)
    } else {
        None
    };
    let index = if action.is_some_and(Action::takes_index) && call.has("index") {
        parse_index(&call, &mut problems)
    } else {
        None
    };
    problems.check()?;
    let (Some(id), Some(action)) = (id, action) else {
        return Err(Problems::one("picture", "give a picture and an action"));
    };

    if action.takes_rect() && rect.is_none() {
        return Err(Problems::one(
            "rect",
            format!(
                "{} needs [x,y,w,h] in world units, inside the picture",
                action.name()
            ),
        ));
    }
    if !action.takes_rect() && call.has("rect") {
        return Err(Problems::one(
            "rect",
            format!("{} takes no rect", action.name()),
        ));
    }
    if action != Action::Trace && call.has("on") {
        return Err(Problems::one("on", "on is only for trace"));
    }
    if !action.obscures() && call.has("strength") {
        return Err(Problems::one(
            "strength",
            "strength is only for blur and pixelate",
        ));
    }
    if action.takes_index() && index.is_none() {
        return Err(Problems::one(
            "index",
            format!(
                "{} needs a 0-based index of the region to remove",
                action.name()
            ),
        ));
    }
    if !action.takes_index() && call.has("index") {
        return Err(Problems::one(
            "index",
            "index is only for remove_redact and remove_obscure",
        ));
    }
    if draft.mode != Mode::Draw {
        return Err(Problems::one(
            "picture",
            format!(
                "picture edits are for draw mode; {} mode may mark up a picture but not change it",
                draft.mode.name()
            ),
        ));
    }

    let Some(current) = draft.element(&id).filter(|e| is_image(e)).cloned() else {
        return Err(Problems::one(
            "picture",
            format!("{id} is not a picture on this drawing"),
        ));
    };
    if !draft.may_edit(&id) {
        return Err(Problems::one(
            "picture",
            format!("{id} is outside what this request may change"),
        ));
    }
    let traced = current
        .image
        .as_ref()
        .is_some_and(|data| data.trace.is_some());
    let want_trace = on.unwrap_or(true);
    // Only the restoring edit of a trace may touch a picture that is locked.
    let untracing = action == Action::Trace && traced && !want_trace;
    // Asking for the state a trace already has changes nothing, so a locked picture may take it.
    let no_op_trace = action == Action::Trace && want_trace == traced;
    if current.locked && !untracing && !no_op_trace {
        return Err(Problems::one("picture", format!("{id} is locked")));
    }

    let corners = rect.map(|[x, y, w, h]| [x, y, x + w, y + h]);
    if let Some(c) = corners {
        if c[2] - c[0] < MIN_SIDE || c[3] - c[1] < MIN_SIDE {
            return Err(Problems::one(
                "rect",
                format!("the rectangle is smaller than {MIN_SIDE} unit on a side"),
            ));
        }
        if !inside_picture(&current, c) {
            return Err(Problems::one(
                "rect",
                format!("the rectangle reaches outside {id}; it must lie inside the picture"),
            ));
        }
    }
    let (redactions, obscured) = current
        .image
        .as_ref()
        .map_or((0, 0), |data| (data.redact.len(), data.obscure.len()));
    if action.obscures() && obscured >= MAX_OBSCURE_REGIONS {
        return Err(Problems::one(
            "action",
            format!(
                "too many regions: a picture may hold at most {MAX_OBSCURE_REGIONS} blurred and pixelated regions"
            ),
        ));
    }
    if action.adds_region() && redactions + obscured >= MAX_REDACTIONS {
        return Err(Problems::one(
            "action",
            format!(
                "too many regions: a picture may hold at most {MAX_REDACTIONS} redactions, blurs and pixelates together"
            ),
        ));
    }
    if action == Action::RemoveRedact
        && let Some(idx) = index
        && idx >= redactions
    {
        let detail = if redactions == 0 {
            format!("{id} has no redactions to remove")
        } else {
            format!(
                "index {idx} is out of range: {id} has {redactions} redaction(s) (0..{redactions})"
            )
        };
        return Err(Problems::one("index", detail));
    }
    if action == Action::RemoveObscure
        && let Some(idx) = index
        && idx >= obscured
    {
        let detail = if obscured == 0 {
            format!("{id} has no blurred or pixelated regions to remove")
        } else {
            format!(
                "index {idx} is out of range: {id} has {obscured} obscured region(s) (0..{obscured})"
            )
        };
        return Err(Problems::one("index", detail));
    }
    let strength = strength.unwrap_or(DEFAULT_OBSCURE_STRENGTH);

    let mut next = draft.stage();
    let Some(e) = next.elements.iter_mut().find(|e| e.id == id) else {
        return Err(Problems::one(
            "picture",
            format!("{id} is not a picture on this drawing"),
        ));
    };
    match (action, corners) {
        (Action::Crop, Some(c)) => crop_to(e, c),
        (Action::Redact, Some(c)) => redact_picture(e, c),
        (Action::Blur, Some(c)) => obscure_picture(e, c, ObscureKind::Blur, strength),
        (Action::Pixelate, Some(c)) => obscure_picture(e, c, ObscureKind::Pixelate, strength),
        (Action::Spotlight, Some(c)) => spotlight_picture(e, c),
        (Action::Trace, _) if want_trace != traced => toggle_trace(e),
        (Action::Reset, _) => reset_picture(e),
        (Action::RemoveRedact, _) => {
            if let (Some(idx), Some(data)) = (index, e.image.as_mut()) {
                data.redact.remove(idx);
            }
        }
        (Action::RemoveObscure, _) => {
            if let (Some(idx), Some(data)) = (index, e.image.as_mut()) {
                data.obscure.remove(idx);
            }
        }
        _ => {}
    }
    let changed = next != *draft.document;
    draft.accept(next, None, host)?;

    let after = draft.element(&id).cloned().unwrap_or(current);
    let mut result = receipt(draft, std::slice::from_ref(&id), Vec::new());
    result.value["picture"] = report(&id, action, changed, &after);
    Ok(result)
}

/// What the call did, as the picture now stands. Crop, redactions, obscured regions and spotlight
/// are fractions of the original picture file.
fn report(id: &str, action: Action, changed: bool, e: &Element) -> Value {
    let data = e.image.as_ref();
    json!({
        "id": id,
        "action": action.name(),
        "changed": changed,
        "crop": data.and_then(|d| d.crop),
        "redactions": data.map_or(0, |d| d.redact.len()),
        "obscured": data.map_or(0, |d| d.obscure.len()),
        "spotlight": data.and_then(|d| d.spotlight),
        "traced": data.is_some_and(|d| d.trace.is_some()),
        "locked": e.locked,
        "source_file": "unchanged",
        "say": "A redaction is stored on this picture and drawn black in SVG, PDF, PNG and MP4 exports of this drawing. The picture's source file is unchanged and reset brings the area back, so a redaction is not secure deletion. Blurred and pixelated regions hide things from a casual look in SVG, PDF, PNG and MP4 exports; they are not a redaction.",
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas_api::testing::{Recorder, fails, run};
    use crate::canvas_api::{Profile, Scope, call};
    use crate::scene::{Document, ImageData, Obscure, Patch, Trace, Viewport};
    use base64::Engine;
    use base64::engine::general_purpose::STANDARD;
    use image::{Rgba, RgbaImage};
    use std::path::{Path, PathBuf};

    const RED: [u8; 3] = [255, 0, 0];
    const GREEN: [u8; 3] = [18, 200, 40];
    const ASSET: &str =
        "sha256-1111111111111111111111111111111111111111111111111111111111111111.png";
    const SVG_ASSET: &str =
        "sha256-2222222222222222222222222222222222222222222222222222222222222222.svg";
    const SECRET: &str = "SECRET-IMAGE-SOURCE";

    /// A 200 by 100 picture: a red square at x 10..40, y 10..40 and a green block at x 120..180.
    fn picture_png() -> Vec<u8> {
        let mut picture = RgbaImage::from_pixel(200, 100, Rgba([255, 255, 255, 255]));
        for y in 10..40 {
            for x in 10..40 {
                picture.put_pixel(x, y, Rgba([RED[0], RED[1], RED[2], 255]));
            }
        }
        for y in 20..80 {
            for x in 120..180 {
                picture.put_pixel(x, y, Rgba([GREEN[0], GREEN[1], GREEN[2], 255]));
            }
        }
        let mut png = std::io::Cursor::new(Vec::new());
        picture.write_to(&mut png, image::ImageFormat::Png).unwrap();
        png.into_inner()
    }

    /// The same picture as SVG text, with a marker that must never reach an export.
    fn picture_svg() -> Vec<u8> {
        format!(
            "<svg xmlns='http://www.w3.org/2000/svg' width='200' height='100' viewBox='0 0 200 100'>\
             <desc>{SECRET}</desc><rect width='200' height='100' fill='#ffffff'/>\
             <rect x='10' y='10' width='30' height='30' fill='#ff0000'/>\
             <rect x='120' y='20' width='60' height='60' fill='#12c828'/></svg>"
        )
        .into_bytes()
    }

    /// A folder with the picture file, as an export reads it, and its bytes.
    fn folder(tag: &str) -> (PathBuf, Vec<u8>) {
        folder_with(tag, ASSET, &picture_png())
    }

    /// The same for an SVG picture.
    fn svg_folder(tag: &str) -> (PathBuf, Vec<u8>) {
        folder_with(tag, SVG_ASSET, &picture_svg())
    }

    fn folder_with(tag: &str, asset: &str, bytes: &[u8]) -> (PathBuf, Vec<u8>) {
        let dir = std::env::temp_dir().join(format!(
            "crtalo-picture-{tag}-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(asset), bytes).unwrap();
        (dir, bytes.to_vec())
    }

    /// One picture at world x 40..240, y 30..130, with id "shot".
    fn document() -> Document {
        document_with(ASSET)
    }

    fn document_with(asset: &str) -> Document {
        let mut e = Element::new("image", 40.0, 30.0);
        (e.x, e.y, e.w, e.h) = (40.0, 30.0, 200.0, 100.0);
        e.id = "shot".into();
        e.image = Some(ImageData {
            asset: asset.into(),
            natural: [200.0, 100.0],
            ..ImageData::default()
        });
        let mut doc = Document::default();
        doc.elements.push(e);
        doc
    }

    fn draft(doc: Document, profile: Profile, mode: Mode) -> Draft {
        Draft::new(doc, 3, profile, mode)
    }

    fn picture_of(d: &Draft) -> Element {
        d.element("shot").unwrap().clone()
    }

    /// The export of the document as SVG: the picture as the file holds it, after the edits.
    fn export_svg(dir: &Path, doc: &Document) -> String {
        let viewport = Viewport::default();
        let folders = [dir.to_path_buf()];
        crate::export::svg(
            doc,
            &crate::export::Options {
                viewport: &viewport,
                size: [400.0, 300.0],
                dark: false,
                paper: Some("#ffffff"),
                only: None,
                assets: &folders,
                mine: None,
            },
        )
    }

    /// The PNG the SVG export embeds, as RGB.
    fn svg_picture(svg: &str) -> image::RgbImage {
        let encoded = svg
            .split("href='data:image/png;base64,")
            .nth(1)
            .and_then(|rest| rest.split('\'').next())
            .expect("an edited or raster picture is embedded as PNG");
        image::load_from_memory(&STANDARD.decode(encoded).unwrap())
            .unwrap()
            .to_rgb8()
    }

    fn find(haystack: &[u8], needle: &[u8]) -> usize {
        haystack
            .windows(needle.len())
            .position(|w| w == needle)
            .expect("found")
    }

    /// The one picture in a PDF, decoded from its stream.
    fn pdf_picture(pdf: &[u8]) -> image::RgbImage {
        let at = find(pdf, b"/Subtype /Image");
        let open = (0..at)
            .rev()
            .find(|&i| pdf[i..].starts_with(b"<<"))
            .unwrap();
        let start = at + find(&pdf[at..], b"stream\n") + "stream\n".len();
        let dict = String::from_utf8_lossy(&pdf[open..start]).into_owned();
        let number = |key: &str| -> usize {
            dict.split(key)
                .nth(1)
                .unwrap()
                .split_whitespace()
                .next()
                .unwrap()
                .parse()
                .unwrap()
        };
        let (w, h, len) = (number("/Width"), number("/Height"), number("/Length"));
        let data = &pdf[start..start + len];
        let raw = if dict.contains("/FlateDecode") {
            miniz_oxide::inflate::decompress_to_vec_zlib(data).unwrap()
        } else {
            data.to_vec()
        };
        image::RgbImage::from_raw(w as u32, h as u32, raw).unwrap()
    }

    fn close(pixel: &image::Rgb<u8>, colour: [u8; 3]) -> bool {
        pixel.0.iter().zip(colour).all(|(a, b)| a.abs_diff(b) <= 12)
    }

    /// The redaction (the red square, x 10..40 and y 10..40) hides its pixels, and the rest stays.
    fn assert_hidden(picture: &image::RgbImage, label: &str) {
        assert_eq!(
            picture.dimensions(),
            (200, 100),
            "{label}: the picture size"
        );
        for y in 10..40 {
            for x in 10..40 {
                assert_eq!(
                    picture.get_pixel(x, y).0,
                    [0, 0, 0],
                    "{label}: ({x}, {y}) is not black"
                );
            }
        }
        assert!(
            picture.pixels().all(|p| !close(p, RED)),
            "{label}: red shows"
        );
        assert!(
            close(picture.get_pixel(150, 50), GREEN),
            "{label}: the rest of the picture is lost"
        );
    }

    fn assert_shown(picture: &image::RgbImage, label: &str) {
        assert!(
            close(picture.get_pixel(25, 25), RED),
            "{label}: the red square is not there"
        );
    }

    /// The same check in fractions of the picture, for a rasterized SVG at another size.
    fn assert_hidden_fraction(picture: &image::RgbImage, label: &str) {
        let (w, h) = picture.dimensions();
        let at =
            |fx: f32, fy: f32| picture.get_pixel((fx * w as f32) as u32, (fy * h as f32) as u32);
        // The red square is at x 0.05..0.20, y 0.10..0.40 and the green block at x 0.60..0.90,
        // y 0.20..0.80 of the whole picture.
        for fy in [0.15, 0.25, 0.35] {
            for fx in [0.07, 0.12, 0.18] {
                assert_eq!(
                    at(fx, fy).0,
                    [0, 0, 0],
                    "{label}: ({fx}, {fy}) is not black"
                );
            }
        }
        assert!(
            picture.pixels().all(|p| !close(p, RED)),
            "{label}: red shows"
        );
        assert!(
            close(at(0.75, 0.5), GREEN),
            "{label}: the rest of the picture is lost"
        );
    }

    #[test]
    fn a_redaction_is_the_editors_data_and_the_picture_is_kept() {
        let (dir, original) = folder("data");
        let mut d = draft(document(), Profile::Headless, Mode::Draw);
        let reply = run(
            &mut d,
            "picture",
            json!({"picture":"shot","action":"redact","rect":[50,40,30,30],"revision":3}),
        );
        assert_eq!(reply["picture"]["changed"], true);
        assert_eq!(reply["picture"]["source_file"], "unchanged");

        // The same change the editor makes with a drag over the same rectangle.
        let editor = picture_of(&d);
        let mut expected = document().elements[0].clone();
        crate::app::annotate::redact_picture(&mut expected, [50.0, 40.0, 80.0, 70.0]);
        assert_eq!(
            editor.image, expected.image,
            "one redaction list, as the editor keeps it"
        );
        assert_eq!(editor.x, 40.0, "the box is not moved by a redaction");

        // The file on disk is not touched by the redaction.
        assert_eq!(std::fs::read(dir.join(ASSET)).unwrap(), original);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_call_is_one_revision_and_one_host_change_and_a_refusal_changes_neither() {
        let mut d = draft(document(), Profile::Headless, Mode::Draw);
        let edit = |d: &mut Draft| {
            let mut host = Recorder::default();
            let (revision, before) = (d.revision, d.document.clone());
            let result = call(
                d,
                "picture",
                &json!({"picture":"shot","action":"redact","rect":[50,40,30,30],"revision":revision}),
                &mut host,
            );
            (result, host, revision, before)
        };
        let (result, host, revision, _) = edit(&mut d);
        assert!(!result.error, "{}", result.value);
        assert_eq!(d.revision, revision + 1, "one call, one revision");
        assert_eq!(host.changes.len(), 1, "one call, one change");
        assert_eq!(host.changes[0].elements.len(), 1);
        assert_eq!(host.changes[0].elements[0].id, "shot");

        let mut d = draft(document(), Profile::Headless, Mode::Draw);
        let before = d.document.clone();
        let revision = d.revision;
        let mut host = Recorder::default();
        let result = call(
            &mut d,
            "picture",
            &json!({"picture":"shot","action":"redact","rect":[0,0,500,500]}),
            &mut host,
        );
        assert!(result.error);
        assert_eq!(d.document, before, "a refused call changes nothing");
        assert_eq!(
            d.revision, revision,
            "a refused call does not move the revision"
        );
        assert!(
            host.changes.is_empty(),
            "a refused call tells the host nothing"
        );
    }

    #[test]
    fn a_rectangle_on_the_picture_edges_is_accepted_and_a_full_crop_is_a_no_op() {
        let mut d = draft(document(), Profile::Headless, Mode::Draw);
        let reply = run(
            &mut d,
            "picture",
            json!({"picture":"shot","action":"redact","rect":[40,30,200,100]}),
        );
        assert_eq!(reply["picture"]["changed"], true);
        assert_eq!(
            picture_of(&d).image.unwrap().redact,
            vec![[0.0, 0.0, 1.0, 1.0]]
        );

        let mut d = draft(document(), Profile::Headless, Mode::Draw);
        let reply = run(
            &mut d,
            "picture",
            json!({"picture":"shot","action":"crop","rect":[40,30,200,100]}),
        );
        assert_eq!(
            reply["picture"]["changed"], false,
            "a full crop changes nothing"
        );
        assert!(picture_of(&d).image.unwrap().crop.is_none());
    }

    #[test]
    fn a_redacted_picture_exports_without_its_pixels_in_svg_and_pdf() {
        let (dir, _) = folder("export");
        let mut d = draft(document(), Profile::Headless, Mode::Draw);
        run(
            &mut d,
            "picture",
            json!({"picture":"shot","action":"redact","rect":[50,40,30,30]}),
        );
        let svg = export_svg(&dir, &d.document);
        assert_hidden(&svg_picture(&svg), "svg");
        let pdf = crate::export::pdf::from_svg(&svg).unwrap();
        assert_hidden(&pdf_picture(&pdf), "pdf");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_redacted_svg_picture_is_rastered_without_its_source_text() {
        let (dir, original) = svg_folder("svg-export");
        let mut d = draft(document_with(SVG_ASSET), Profile::Headless, Mode::Draw);
        run(
            &mut d,
            "picture",
            json!({"picture":"shot","action":"redact","rect":[50,40,30,30]}),
        );
        let svg = export_svg(&dir, &d.document);
        assert!(
            !svg.contains(SECRET),
            "the SVG source text reached the export"
        );
        assert!(
            !svg.contains("image/svg+xml"),
            "the original SVG was embedded"
        );
        assert_hidden_fraction(&svg_picture(&svg), "svg source svg");

        let pdf = crate::export::pdf::from_svg(&svg).unwrap();
        assert!(
            !pdf.windows(SECRET.len()).any(|w| w == SECRET.as_bytes()),
            "the SVG source text reached the PDF"
        );
        assert_hidden_fraction(&pdf_picture(&pdf), "svg source pdf");
        assert_eq!(std::fs::read(dir.join(SVG_ASSET)).unwrap(), original);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_redaction_after_a_crop_maps_to_the_visible_part() {
        let (dir, _) = folder("crop-redact");
        let mut d = draft(document(), Profile::Headless, Mode::Draw);
        run(
            &mut d,
            "picture",
            json!({"picture":"shot","action":"crop","rect":[140,30,100,100]}),
        );
        run(
            &mut d,
            "picture",
            json!({"picture":"shot","action":"redact","rect":[160,50,60,60]}),
        );
        let redact = picture_of(&d).image.unwrap().redact;
        assert_eq!(redact.len(), 1);
        let [x, y, w, h] = redact[0];
        for (got, want) in [(x, 0.6), (y, 0.2), (w, 0.3), (h, 0.6)] {
            assert!((got - want).abs() < 0.001, "redaction {got} is not {want}");
        }
        let picture = svg_picture(&export_svg(&dir, &d.document));
        assert_eq!(
            picture.get_pixel(50, 50).0,
            [0, 0, 0],
            "the green block is not black"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_traced_redacted_picture_still_hides_its_pixels() {
        let (dir, _) = folder("trace");
        let mut d = draft(document(), Profile::Headless, Mode::Draw);
        run(
            &mut d,
            "picture",
            json!({"picture":"shot","action":"redact","rect":[50,40,30,30]}),
        );
        run(
            &mut d,
            "picture",
            json!({"picture":"shot","action":"trace"}),
        );
        let svg = export_svg(&dir, &d.document);
        assert!(
            svg.contains("opacity='0.350'"),
            "the picture is traced in the export"
        );
        assert_hidden(&svg_picture(&svg), "traced svg");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reset_brings_the_redacted_pixels_back_and_spotlight_is_not_a_redaction() {
        let (dir, _) = folder("reset");
        let mut d = draft(document(), Profile::Headless, Mode::Draw);
        run(
            &mut d,
            "picture",
            json!({"picture":"shot","action":"redact","rect":[50,40,30,30]}),
        );
        run(
            &mut d,
            "picture",
            json!({"picture":"shot","action":"spotlight","rect":[40,30,200,100]}),
        );
        // Spotlight dims the picture; it does not lift the redaction, so the square stays black.
        let lit = svg_picture(&export_svg(&dir, &d.document));
        assert_eq!(
            lit.get_pixel(25, 25).0,
            [0, 0, 0],
            "spotlight lifts a redaction"
        );
        let reply = run(
            &mut d,
            "picture",
            json!({"picture":"shot","action":"reset"}),
        );
        assert_eq!(reply["picture"]["redactions"], 0);
        assert!(
            d.element("shot")
                .unwrap()
                .image
                .as_ref()
                .unwrap()
                .spotlight
                .is_none()
        );
        assert_shown(&svg_picture(&export_svg(&dir, &d.document)), "reset");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_pixelated_region_is_the_editors_data_and_the_picture_is_kept() {
        let (dir, original) = folder("pixelate-data");
        let mut d = draft(document(), Profile::Headless, Mode::Draw);
        let reply = run(
            &mut d,
            "picture",
            json!({"picture":"shot","action":"pixelate","rect":[50,40,30,30],"strength":"strong","revision":3}),
        );
        assert_eq!(reply["picture"]["changed"], true);
        assert_eq!(reply["picture"]["obscured"], 1);
        assert_eq!(reply["picture"]["source_file"], "unchanged");
        assert!(
            reply["picture"]["say"]
                .as_str()
                .unwrap()
                .contains("not a redaction"),
            "{}",
            reply["picture"]["say"]
        );

        // The same region the editor's drag makes over the same rectangle.
        let editor = picture_of(&d);
        let mut expected = document().elements[0].clone();
        crate::app::annotate::obscure_picture(
            &mut expected,
            [50.0, 40.0, 80.0, 70.0],
            ObscureKind::Pixelate,
            0.03,
        );
        assert_eq!(
            editor.image, expected.image,
            "one obscure list, as the editor keeps it"
        );
        assert_eq!(editor.x, 40.0, "the box is not moved by pixelating");

        // The file on disk is not touched by pixelating.
        assert_eq!(std::fs::read(dir.join(ASSET)).unwrap(), original);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn blur_defaults_to_medium_and_keeps_a_numeric_strength() {
        let mut d = draft(document(), Profile::Headless, Mode::Draw);
        let reply = run(
            &mut d,
            "picture",
            json!({"picture":"shot","action":"blur","rect":[50,40,30,30]}),
        );
        assert_eq!(reply["picture"]["obscured"], 1);
        let regions = picture_of(&d).image.unwrap().obscure;
        assert_eq!(regions.len(), 1);
        assert_eq!(regions[0].kind, ObscureKind::Blur);
        assert_eq!(regions[0].strength, 0.015, "medium is the default");
        let rect = regions[0].rect;
        for (got, want) in [
            (rect[0], 0.05),
            (rect[1], 0.1),
            (rect[2], 0.15),
            (rect[3], 0.3),
        ] {
            assert!((got - want).abs() < 1e-5, "{got} is not {want}");
        }

        let strength = 0.02;
        run(
            &mut d,
            "picture",
            json!({"picture":"shot","action":"blur","rect":[100,40,30,30],"strength":strength}),
        );
        let regions = picture_of(&d).image.unwrap().obscure;
        assert_eq!(regions.len(), 2);
        assert_eq!(regions[1].strength, strength);
    }

    #[test]
    fn a_pixelated_svg_picture_is_rastered_without_its_source_text() {
        let (dir, original) = svg_folder("svg-pixelate");
        let mut d = draft(document_with(SVG_ASSET), Profile::Headless, Mode::Draw);
        // The rectangle crosses the red square's edge (fraction 0.20) so the pixelated block
        // averages red and white instead of keeping a pure red pixel.
        run(
            &mut d,
            "picture",
            json!({"picture":"shot","action":"pixelate","rect":[79,45,6,20],"strength":"strong"}),
        );
        let svg = export_svg(&dir, &d.document);
        assert!(
            !svg.contains(SECRET),
            "the SVG source text reached the export"
        );
        assert!(
            !svg.contains("image/svg+xml"),
            "the original SVG was embedded"
        );
        let assert_no_red_in_region = |picture: &image::RgbImage, label: &str| {
            let (w, h) = picture.dimensions();
            let x0 = (0.195 * w as f32).floor() as u32;
            let x1 = (0.225 * w as f32).ceil() as u32;
            let y0 = (0.15 * h as f32).floor() as u32;
            let y1 = (0.35 * h as f32).ceil() as u32;
            assert!(x1 > x0 && y1 > y0, "{label}: empty region");
            for y in y0..y1 {
                for x in x0..x1 {
                    assert!(
                        !close(picture.get_pixel(x, y), RED),
                        "{label}: pixel ({x}, {y}) is still red"
                    );
                }
            }
        };
        assert_no_red_in_region(&svg_picture(&svg), "svg source svg");

        let pdf = crate::export::pdf::from_svg(&svg).unwrap();
        assert!(
            !pdf.windows(SECRET.len()).any(|w| w == SECRET.as_bytes()),
            "the SVG source text reached the PDF"
        );
        assert_no_red_in_region(&pdf_picture(&pdf), "svg source pdf");
        assert_eq!(std::fs::read(dir.join(SVG_ASSET)).unwrap(), original);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_strength_out_of_range_is_refused_and_changes_nothing() {
        let mut d = draft(document(), Profile::Headless, Mode::Draw);
        let before = d.document.clone();
        let revision = d.revision;
        for bad in [json!(0.005), json!(0.081), json!("huge"), json!(true)] {
            let message = fails(
                &mut d,
                "picture",
                json!({"picture":"shot","action":"blur","rect":[50,40,30,30],"strength":bad}),
            );
            assert!(
                message.contains("0.006") && message.contains("0.08"),
                "{bad}: {message}"
            );
            assert_eq!(d.document, before, "{bad}: the drawing changed");
            assert_eq!(d.revision, revision, "{bad}: the revision moved");
        }
        let message = fails(
            &mut d,
            "picture",
            json!({"picture":"shot","action":"redact","rect":[50,40,30,30],"strength":"strong"}),
        );
        assert!(message.contains("only for blur and pixelate"), "{message}");
        assert_eq!(d.document, before, "a refused strength changed the drawing");
        assert_eq!(d.revision, revision);
    }

    #[test]
    fn region_caps_refuse_more_regions_with_too_many_regions() {
        let mut full = document();
        full.elements[0].image.as_mut().unwrap().obscure = vec![
            Obscure {
                rect: [0.0, 0.0, 0.01, 0.01],
                kind: ObscureKind::Blur,
                strength: 0.015,
            };
            MAX_OBSCURE_REGIONS
        ];
        let mut d = draft(full, Profile::Headless, Mode::Draw);
        let before = d.document.clone();
        let message = fails(
            &mut d,
            "picture",
            json!({"picture":"shot","action":"blur","rect":[50,40,30,30]}),
        );
        assert!(message.contains("too many regions"), "{message}");
        assert_eq!(d.document, before);

        // Under the obscured cap, the combined 1,000-region cap still refuses.
        let mut nearly = document();
        let data = nearly.elements[0].image.as_mut().unwrap();
        data.redact = vec![[0.0, 0.0, 0.01, 0.01]; MAX_REDACTIONS - 1];
        data.obscure = vec![Obscure {
            rect: [0.0, 0.0, 0.01, 0.01],
            kind: ObscureKind::Pixelate,
            strength: 0.015,
        }];
        let mut d = draft(nearly, Profile::Headless, Mode::Draw);
        let before = d.document.clone();
        let message = fails(
            &mut d,
            "picture",
            json!({"picture":"shot","action":"pixelate","rect":[50,40,30,30]}),
        );
        assert!(message.contains("too many regions"), "{message}");
        assert_eq!(d.document, before);
        let message = fails(
            &mut d,
            "picture",
            json!({"picture":"shot","action":"redact","rect":[50,40,30,30]}),
        );
        assert!(message.contains("too many regions"), "{message}");
        assert_eq!(d.document, before);
    }

    #[test]
    fn reset_brings_obscured_pixels_back() {
        let (dir, _) = folder("reset-obscure");
        let mut d = draft(document(), Profile::Headless, Mode::Draw);
        run(
            &mut d,
            "picture",
            json!({"picture":"shot","action":"pixelate","rect":[79,45,6,20],"strength":"strong"}),
        );
        let pixelated = svg_picture(&export_svg(&dir, &d.document));
        let (w, h) = pixelated.dimensions();
        for y in ((0.15 * h as f32).floor() as u32)..((0.35 * h as f32).ceil() as u32) {
            for x in ((0.195 * w as f32).floor() as u32)..((0.225 * w as f32).ceil() as u32) {
                assert!(
                    !close(pixelated.get_pixel(x, y), RED),
                    "the pixelated block kept its red pixel at ({x}, {y})"
                );
            }
        }
        let reply = run(
            &mut d,
            "picture",
            json!({"picture":"shot","action":"reset"}),
        );
        assert_eq!(reply["picture"]["obscured"], 0);
        assert_shown(&svg_picture(&export_svg(&dir, &d.document)), "reset");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn crop_keeps_the_same_pixels_and_spotlight_uses_the_editors_rectangle() {
        let mut d = draft(document(), Profile::Headless, Mode::Draw);
        run(
            &mut d,
            "picture",
            json!({"picture":"shot","action":"crop","rect":[60,40,100,50]}),
        );
        let e = picture_of(&d);
        assert_eq!((e.x, e.y, e.w, e.h), (60.0, 40.0, 100.0, 50.0));
        let mut expected = document().elements[0].clone();
        crate::app::annotate::crop_to(&mut expected, [60.0, 40.0, 160.0, 90.0]);
        assert_eq!(e.image, expected.image);
        run(
            &mut d,
            "picture",
            json!({"picture":"shot","action":"spotlight","rect":[60,40,50,25]}),
        );
        let spot = picture_of(&d).image.unwrap().spotlight.unwrap();
        let mut lit = expected.clone();
        crate::app::annotate::spotlight_picture(&mut lit, [60.0, 40.0, 110.0, 65.0]);
        assert_eq!(Some(spot), lit.image.unwrap().spotlight);
    }

    #[test]
    fn trace_locks_and_its_restoring_edit_puts_the_picture_back() {
        let mut d = draft(document(), Profile::Headless, Mode::Draw);
        let before = picture_of(&d);
        run(
            &mut d,
            "picture",
            json!({"picture":"shot","action":"trace"}),
        );
        let traced = picture_of(&d);
        assert_eq!(traced.style.opacity, 0.35);
        assert!(traced.locked);
        let again = run(
            &mut d,
            "picture",
            json!({"picture":"shot","action":"trace","on":true}),
        );
        assert_eq!(
            again["picture"]["changed"], false,
            "tracing twice changes nothing"
        );
        run(
            &mut d,
            "picture",
            json!({"picture":"shot","action":"trace","on":false}),
        );
        let back = picture_of(&d);
        assert_eq!(
            (back.style.opacity, back.locked),
            (before.style.opacity, before.locked)
        );
        assert!(back.image.unwrap().trace.is_none());
    }

    #[test]
    fn refused_calls_change_nothing_and_say_why() {
        let (dir, _) = folder("refuse");
        let base = document();
        let cases: Vec<(&str, Document, Mode, Value, &str)> = vec![
            (
                "annotate mode",
                base.clone(),
                Mode::Annotate,
                json!({"picture":"shot","action":"redact","rect":[50,40,30,30]}),
                "draw mode",
            ),
            (
                "unknown picture",
                base.clone(),
                Mode::Draw,
                json!({"picture":"nope","action":"redact","rect":[50,40,30,30]}),
                "not a picture",
            ),
            (
                "not a picture",
                with_rect(base.clone()),
                Mode::Draw,
                json!({"picture":"box","action":"redact","rect":[50,40,30,30]}),
                "not a picture",
            ),
            (
                "outside the picture",
                base.clone(),
                Mode::Draw,
                json!({"picture":"shot","action":"redact","rect":[0,0,500,500]}),
                "reaches outside",
            ),
            (
                "not a number",
                base.clone(),
                Mode::Draw,
                json!({"picture":"shot","action":"redact","rect":["50","NaN",30,30]}),
                "expected [x,y,w,h]",
            ),
            (
                "negative size",
                base.clone(),
                Mode::Draw,
                json!({"picture":"shot","action":"redact","rect":[50,40,-3,5]}),
                "positive size",
            ),
            (
                "zero size",
                base.clone(),
                Mode::Draw,
                json!({"picture":"shot","action":"crop","rect":[50,40,0,5]}),
                "positive size",
            ),
            (
                "too small",
                base.clone(),
                Mode::Draw,
                json!({"picture":"shot","action":"redact","rect":[50,40,0.5,5]}),
                "smaller than",
            ),
            (
                "huge number",
                base.clone(),
                Mode::Draw,
                json!({"picture":"shot","action":"redact","rect":[1e12,40,30,30]}),
                "expected [x,y,w,h]",
            ),
            (
                "three numbers",
                base.clone(),
                Mode::Draw,
                json!({"picture":"shot","action":"redact","rect":[50,40,30]}),
                "expected [x,y,w,h]",
            ),
            (
                "text rect",
                base.clone(),
                Mode::Draw,
                json!({"picture":"shot","action":"redact","rect":"abc"}),
                "expected [x,y,w,h]",
            ),
            (
                "no rect",
                base.clone(),
                Mode::Draw,
                json!({"picture":"shot","action":"redact"}),
                "needs [x,y,w,h]",
            ),
            (
                "reset with a rect",
                base.clone(),
                Mode::Draw,
                json!({"picture":"shot","action":"reset","rect":[50,40,30,30]}),
                "takes no rect",
            ),
            (
                "on with crop",
                base.clone(),
                Mode::Draw,
                json!({"picture":"shot","action":"crop","rect":[50,40,30,30],"on":true}),
                "only for trace",
            ),
            (
                "unknown action",
                base.clone(),
                Mode::Draw,
                json!({"picture":"shot","action":"destroy"}),
                "not one of",
            ),
            (
                "no action",
                base.clone(),
                Mode::Draw,
                json!({"picture":"shot"}),
                "action",
            ),
            (
                "stale revision",
                base.clone(),
                Mode::Draw,
                json!({"picture":"shot","action":"redact","rect":[50,40,30,30],"revision":9}),
                "revision 3",
            ),
            (
                "locked picture",
                locked(base.clone()),
                Mode::Draw,
                json!({"picture":"shot","action":"redact","rect":[50,40,30,30]}),
                "is locked",
            ),
            (
                "locked reset",
                locked(base.clone()),
                Mode::Draw,
                json!({"picture":"shot","action":"reset"}),
                "is locked",
            ),
            (
                "locked trace",
                locked(base.clone()),
                Mode::Draw,
                json!({"picture":"shot","action":"trace"}),
                "is locked",
            ),
            (
                "picture cap",
                capped(base.clone()),
                Mode::Draw,
                json!({"picture":"shot","action":"redact","rect":[50,40,30,30]}),
                "at most",
            ),
        ];
        for (label, doc, mode, args, words) in cases {
            let mut d = draft(doc, Profile::Headless, mode);
            let before = d.document.clone();
            let revision = d.revision;
            let message = fails(&mut d, "picture", args);
            assert!(message.contains(words), "{label}: {message}");
            assert_eq!(d.document, before, "{label}: the drawing changed");
            assert_eq!(d.revision, revision, "{label}: the revision moved");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn locked(mut doc: Document) -> Document {
        doc.elements[0].locked = true;
        doc
    }

    fn with_rect(mut doc: Document) -> Document {
        let mut e = Element::new("rect", 40.0, 30.0);
        e.id = "box".into();
        (e.w, e.h) = (200.0, 100.0);
        doc.elements.push(e);
        doc
    }

    fn capped(mut doc: Document) -> Document {
        let data = doc.elements[0].image.as_mut().unwrap();
        data.redact = vec![[0.0, 0.0, 0.01, 0.01]; MAX_REDACTIONS];
        doc
    }

    #[test]
    fn an_editor_run_may_only_change_pictures_it_is_allowed_to_change() {
        // Only the run's own additions may be edited, so a picture from the person's canvas is refused.
        let mut d = draft(document(), Profile::Live, Mode::Draw);
        let message = fails(
            &mut d,
            "picture",
            json!({"picture":"shot","action":"redact","rect":[50,40,30,30]}),
        );
        assert!(
            message.contains("outside what this request may change"),
            "{message}"
        );
        assert_eq!(*d.document, document());

        // Allowed by the run's scope, a traced picture still cannot be changed until it is untraced.
        let mut d = draft(document(), Profile::Live, Mode::Draw);
        d.scope = Scope::everything();
        run(
            &mut d,
            "picture",
            json!({"picture":"shot","action":"trace"}),
        );
        let message = fails(
            &mut d,
            "picture",
            json!({"picture":"shot","action":"redact","rect":[50,40,30,30]}),
        );
        assert!(message.contains("is locked"), "{message}");
        // Untracing is the one edit a traced, locked picture allows, and it goes through the scope.
        run(
            &mut d,
            "picture",
            json!({"picture":"shot","action":"trace","on":false}),
        );
        assert!(!picture_of(&d).locked);
    }

    #[test]
    fn the_scope_lets_only_the_untrace_through_a_locked_picture() {
        let traced = {
            let mut e = document().elements[0].clone();
            e.style.opacity = 0.35;
            e.locked = true;
            e.image.as_mut().unwrap().trace = Some(Trace {
                opacity: 1.0,
                locked: false,
            });
            e
        };
        let mut other = Element::new("rect", 300.0, 30.0);
        other.id = "other".into();
        other.locked = true;
        let base = Document {
            elements: vec![traced.clone(), other.clone()],
            ..Document::default()
        };
        let patch = |upserts: Vec<Element>| Patch {
            base_revision: 0,
            operation_id: "check".into(),
            summary: String::new(),
            delete_ids: vec![],
            upsert_elements: upserts,
            components: None,
            tokens: None,
            named_styles: None,
            lineage: None,
        };
        let mut restored = traced.clone();
        restored.style.opacity = 1.0;
        restored.locked = false;
        restored.image.as_mut().unwrap().trace = None;
        assert!(
            Scope::everything()
                .check(&base, &patch(vec![restored.clone()]))
                .is_ok(),
            "the exact untrace is the one allowed edit"
        );

        // The same upsert with any other change is refused.
        let mut also_redacted = restored.clone();
        also_redacted
            .image
            .as_mut()
            .unwrap()
            .redact
            .push([0.0, 0.0, 0.5, 0.5]);
        assert!(
            Scope::everything()
                .check(&base, &patch(vec![also_redacted.clone()]))
                .is_err()
        );
        let mut unlocked_but_traced = traced.clone();
        unlocked_but_traced.locked = false;
        assert!(
            Scope::everything()
                .check(&base, &patch(vec![unlocked_but_traced]))
                .is_err()
        );
        let mut opacity_only = restored.clone();
        opacity_only.style.opacity = 0.5;
        assert!(
            Scope::everything()
                .check(&base, &patch(vec![opacity_only]))
                .is_err()
        );

        // A second upsert of the same id cannot follow an allowed one into the patch.
        assert!(
            Scope::everything()
                .check(&base, &patch(vec![restored.clone(), also_redacted]))
                .is_err(),
            "two upserts of one id are not an untrace"
        );

        // Every other edit is still checked: a locked neighbour, a deletion, the region.
        let mut moved = other.clone();
        moved.x += 10.0;
        assert!(
            Scope::everything()
                .check(&base, &patch(vec![restored.clone(), moved]))
                .is_err(),
            "an unrelated locked element was unlocked"
        );
        let deleted = Patch {
            delete_ids: vec!["shot".into()],
            ..patch(vec![restored.clone()])
        };
        assert!(Scope::everything().check(&base, &deleted).is_err());
        let confined = Scope::everything().within(Some([0.0, 0.0, 100.0, 100.0]));
        assert!(
            confined
                .check(&base, &patch(vec![restored.clone()]))
                .is_err(),
            "the region was bypassed"
        );

        // Only an image may use the exception, even if it carries image data and a trace.
        let mut boxed = Element::new("rect", 40.0, 30.0);
        boxed.id = "box".into();
        boxed.locked = true;
        boxed.image = document().elements[0].image.clone();
        boxed.image.as_mut().unwrap().trace = Some(Trace {
            opacity: 1.0,
            locked: false,
        });
        let mut boxed_restored = boxed.clone();
        boxed_restored.locked = false;
        boxed_restored.image.as_mut().unwrap().trace = None;
        let boxed_base = Document {
            elements: vec![boxed],
            ..Document::default()
        };
        assert!(
            Scope::everything()
                .check(&boxed_base, &patch(vec![boxed_restored]))
                .is_err(),
            "a non-image used the picture exception"
        );

        // The scope still refuses a picture it may not edit.
        let scoped = Scope {
            add: true,
            edit: crate::canvas_api::Edit::Only(std::collections::HashSet::new()),
            region: None,
        };
        assert!(scoped.check(&base, &patch(vec![restored])).is_err());
    }

    #[test]
    fn only_draw_mode_offers_the_picture_tool() {
        assert!(Mode::Draw.allowed().contains(&"picture"));
        for mode in [Mode::Annotate, Mode::Diagram, Mode::Tidy] {
            assert!(!mode.allowed().contains(&"picture"), "{}", mode.name());
        }
    }

    #[test]
    fn remove_redact_and_remove_obscure_preserve_other_edits_and_validate_index() {
        let mut d = draft(document(), Profile::Headless, Mode::Draw);

        run(
            &mut d,
            "picture",
            json!({"picture":"shot","action":"spotlight","rect":[50,40,80,50]}),
        );
        run(
            &mut d,
            "picture",
            json!({"picture":"shot","action":"redact","rect":[50,40,20,20]}),
        );
        run(
            &mut d,
            "picture",
            json!({"picture":"shot","action":"redact","rect":[100,40,30,20]}),
        );
        run(
            &mut d,
            "picture",
            json!({"picture":"shot","action":"blur","rect":[60,50,20,20]}),
        );
        run(
            &mut d,
            "picture",
            json!({"picture":"shot","action":"pixelate","rect":[120,50,30,20]}),
        );
        run(
            &mut d,
            "picture",
            json!({"picture":"shot","action":"crop","rect":[40,30,180,90]}),
        );

        let before = picture_of(&d).image.unwrap();
        let kept_redact = before.redact[1];
        let kept_obscure = before.obscure[1].clone();
        let kept_crop = before.crop;
        let kept_spotlight = before.spotlight;

        let reply = run(
            &mut d,
            "picture",
            json!({"picture":"shot","action":"remove_redact","index":0}),
        );
        assert_eq!(reply["picture"]["changed"], true);
        assert_eq!(reply["picture"]["redactions"], 1);
        assert_eq!(reply["picture"]["obscured"], 2);

        let reply = run(
            &mut d,
            "picture",
            json!({"picture":"shot","action":"remove_obscure","index":0}),
        );
        assert_eq!(reply["picture"]["changed"], true);
        assert_eq!(reply["picture"]["redactions"], 1);
        assert_eq!(reply["picture"]["obscured"], 1);

        let after = picture_of(&d).image.unwrap();
        assert_eq!(after.redact, vec![kept_redact]);
        assert_eq!(after.obscure, vec![kept_obscure]);
        assert_eq!(after.crop, kept_crop);
        assert_eq!(after.spotlight, kept_spotlight);

        // Validation errors leave the picture unchanged.
        let snapshot = d.document.clone();
        assert!(
            fails(
                &mut d,
                "picture",
                json!({"picture":"shot","action":"remove_redact","index":1}),
            )
            .contains("out of range")
        );
        assert!(
            fails(
                &mut d,
                "picture",
                json!({"picture":"shot","action":"remove_obscure"}),
            )
            .contains("0-based index")
        );
        assert!(
            fails(
                &mut d,
                "picture",
                json!({"picture":"shot","action":"remove_redact","index":1.5}),
            )
            .contains("whole number")
        );
        assert!(
            fails(
                &mut d,
                "picture",
                json!({"picture":"shot","action":"redact","rect":[50,40,20,20],"index":0}),
            )
            .contains("only for remove_redact")
        );
        assert_eq!(d.document, snapshot);
    }
}
