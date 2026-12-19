//! Marks on pictures: a mark drawn over a picture belongs to it, moves, scales and deletes with
//! it, and the image toolbar's picture edits (crop, redact, spotlight, reset).
use super::command::Tool;
use super::{AppState, Modal};
use crate::geometry;
use crate::scene::{
    Align, Anchor, Arrowhead, Author, Bindings, Document, Element, FillStyle, ImageData,
    MAX_OBSCURE, MIN_OBSCURE, OBSCURE_PRESETS, Obscure, ObscureKind, Trace,
};
use rune::{ClipboardContent, ClipboardImage, TextEdit, Tx};
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::sync::OnceLock;

/// Largest picture `crtalo annotate` reads, from a file or from stdin.
pub const MAX_INPUT_BYTES: u64 = 32 * 1024 * 1024;
/// The picture `crtalo annotate` was given, read before the window opens.
pub static PENDING: OnceLock<Vec<u8>> = OnceLock::new();

/// The image tool in use: what the next drag or click over the selected picture does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Mode {
    #[default]
    Off,
    Crop,
    Redact,
    Blur,
    Pixelate,
    Spotlight,
}

/// Default strength of a new blur or pixelate region: the medium preset.
pub const DEFAULT_OBSCURE_STRENGTH: f32 = OBSCURE_PRESETS[1].1;

#[derive(Clone, Debug, Default)]
pub struct ImageTool {
    pub mode: Mode,
    /// A crop waiting for Enter: the picture and the world rectangle it keeps.
    pub draft: Option<(String, [f32; 4])>,
}

/// Opacity of a traced picture: faint enough to draw over.
const TRACE_OPACITY: f32 = 0.35;
/// Diameter of a pin marker, in world units.
const PIN_SIZE: f32 = 32.0;
/// Size and width of a pin's note text, the height of one line as a multiple of the size, and where
/// the note's top left corner sits from its pin's centre. The canvas API and the UI both use these.
pub const NOTE_SIZE: f32 = 16.0;
pub const NOTE_WIDTH: f32 = 240.0;
pub const LINE_HEIGHT: f32 = 1.4;
pub const NOTE_OFFSET: [f32; 2] = [22.0, -12.0];
/// Size of the text box a callout's note goes into, in world units.
const CALLOUT_SIZE: [f32; 2] = [180.0, 56.0];
/// A drag shorter than this (world units) is a click.
const MIN_DRAG: f32 = 4.0;
/// How near (world units) a callout's start must be to a milestone of a timeline to start on it.
const MARK_SNAP: f32 = 24.0;

/// Whether `e` is a picture element.
pub fn is_image(e: &Element) -> bool {
    e.kind == "image" && e.image.is_some()
}

/// The picture a new element was drawn on: the topmost picture (hidden ones excluded, locked
/// ones included) that more than half of the element's area lies over. Elements with no area
/// (a straight horizontal or vertical stroke) belong to a picture that contains their centre.
pub fn host_image(document: &Document, e: &Element) -> Option<String> {
    let (l, t, r, b) = (
        e.x.min(e.x + e.w),
        e.y.min(e.y + e.h),
        e.x.max(e.x + e.w),
        e.y.max(e.y + e.h),
    );
    let area = (r - l) * (b - t);
    document
        .elements
        .iter()
        .rev()
        .filter(|image| is_image(image) && !image.hidden && image.id != e.id)
        .find(|image| {
            let (il, it) = (image.x, image.y);
            let (ir, ib) = (image.x + image.w, image.y + image.h);
            if area <= f32::EPSILON {
                let (cx, cy) = ((l + r) / 2.0, (t + b) / 2.0);
                return cx >= il && cx <= ir && cy >= it && cy <= ib;
            }
            let overlap = (r.min(ir) - l.max(il)).max(0.0) * (b.min(ib) - t.max(it)).max(0.0);
            overlap * 2.0 > area
        })
        .map(|image| image.id.clone())
}

/// Make each of the new elements a mark of the picture it was drawn over. Pictures themselves
/// and elements already parented are left alone.
pub fn adopt(document: &mut Document, new_ids: &[String]) {
    let adopted: Vec<(String, String)> = new_ids
        .iter()
        .filter_map(|id| {
            let e = document.elements.iter().find(|e| &e.id == id)?;
            if is_image(e) || e.parent.is_some() {
                return None;
            }
            Some((id.clone(), host_image(document, e)?))
        })
        .collect();
    for (id, host) in adopted {
        if let Some(e) = document.elements.iter_mut().find(|e| e.id == id) {
            e.parent = Some(host);
        }
    }
}

/// The ids given, plus every mark (recursively) of a picture among them. Frames and code cards
/// are not expanded here: only pictures carry their marks through a resize or a delete.
pub fn with_marks(document: &Document, ids: &[String]) -> Vec<String> {
    let mut all: Vec<String> = ids.to_vec();
    loop {
        let before = all.len();
        for e in &document.elements {
            let Some(parent) = &e.parent else { continue };
            let host_is_image = document
                .elements
                .iter()
                .any(|p| &p.id == parent && is_image(p));
            if host_is_image && all.contains(parent) && !all.contains(&e.id) {
                all.push(e.id.clone());
            }
        }
        if all.len() == before {
            return all;
        }
    }
}

/// The ids given, plus every pin and callout whose host is among them (recursively), and the note of each pin
/// that goes with it: the text in the pin's group on the same host. A host's pins go with it when
/// it is deleted, and a pin's note goes with the pin.
pub fn with_pins(document: &Document, ids: &[String]) -> Vec<String> {
    let mut all: Vec<String> = ids.to_vec();
    loop {
        let before = all.len();
        let found: Vec<String> = document
            .elements
            .iter()
            .filter(|e| !all.contains(&e.id))
            .filter(|e| {
                let host_gone = e
                    .parent
                    .as_deref()
                    .is_some_and(|p| all.iter().any(|id| id == p));
                let pin_of_gone_host = e.pin && host_gone;
                let note_of_pin = e.kind == "text"
                    && e.group.is_some()
                    && document.elements.iter().any(|p| {
                        p.pin && all.contains(&p.id) && p.group == e.group && p.parent == e.parent
                    });
                let callout_of_gone_host = starts_on_gone_host(e, &all);
                let note_of_callout = e.group.is_some()
                    && document.elements.iter().any(|a| {
                        all.contains(&a.id)
                            && a.kind == "arrow"
                            && a.group == e.group
                            && a.parent == e.parent
                            && a.bindings.as_ref().and_then(|b| b.end_id.as_ref()) == Some(&e.id)
                    });
                pin_of_gone_host || note_of_pin || callout_of_gone_host || note_of_callout
            })
            .map(|e| e.id.clone())
            .collect();
        all.extend(found);
        if all.len() == before {
            return all;
        }
    }
}

/// The picture element under a world point, topmost first, hidden ones skipped.
pub fn picture_at(document: &Document, point: [f32; 2]) -> Option<String> {
    document
        .elements
        .iter()
        .rev()
        .find(|e| {
            is_image(e)
                && !e.hidden
                && point[0] >= e.x
                && point[0] <= e.x + e.w
                && point[1] >= e.y
                && point[1] <= e.y + e.h
        })
        .map(|e| e.id.clone())
}

/// The part of a picture a world rectangle covers, as fractions of the original picture.
pub fn to_original(e: &Element, world: [f32; 4]) -> [f32; 4] {
    let [cx, cy, cw, ch] = e
        .image
        .as_ref()
        .and_then(|data| data.crop)
        .unwrap_or([0.0, 0.0, 1.0, 1.0]);
    let fx = |x: f32| ((x - e.x) / e.w.max(f32::EPSILON)).clamp(0.0, 1.0);
    let fy = |y: f32| ((y - e.y) / e.h.max(f32::EPSILON)).clamp(0.0, 1.0);
    let (x0, y0, x1, y1) = (fx(world[0]), fy(world[1]), fx(world[2]), fy(world[3]));
    [cx + x0 * cw, cy + y0 * ch, (x1 - x0) * cw, (y1 - y0) * ch]
}

/// Keep only the world rectangle of a picture. The box becomes that rectangle and the crop
/// records what it kept, so the pixels keep their scale on screen.
pub fn crop_to(e: &mut Element, world: [f32; 4]) {
    let kept = to_original(e, world);
    let left = world[0].clamp(e.x, e.x + e.w);
    let top = world[1].clamp(e.y, e.y + e.h);
    let right = world[2].clamp(left, e.x + e.w);
    let bottom = world[3].clamp(top, e.y + e.h);
    (e.x, e.y, e.w, e.h) = (left, top, right - left, bottom - top);
    if let Some(data) = e.image.as_mut() {
        let whole = kept
            .iter()
            .zip([0.0, 0.0, 1.0, 1.0])
            .all(|(a, b)| (a - b).abs() < 1e-4);
        data.crop = (!whole).then_some(kept);
    }
}

/// Back to the whole picture at its scale, keeping where the visible part was.
pub fn uncrop(e: &mut Element) {
    let Some([cx, cy, cw, ch]) = e.image.as_ref().and_then(|data| data.crop) else {
        return;
    };
    let (w, h) = (e.w / cw.max(0.001), e.h / ch.max(0.001));
    e.x -= cx * w;
    e.y -= cy * h;
    (e.w, e.h) = (w, h);
    if let Some(data) = e.image.as_mut() {
        data.crop = None;
    }
}

/// Most redactions one picture may hold: the drawing format's limit.
pub const MAX_REDACTIONS: usize = 1_000;

/// Most blurred and pixelated regions one picture may hold: the drawing format's limit.
pub const MAX_OBSCURE_REGIONS: usize = 200;

/// Whether a picture's visible part contains the world rectangle `[x0, y0, x1, y1]`, with a
/// hair of slack for rounding.
pub fn inside_picture(e: &Element, corners: [f32; 4]) -> bool {
    const SLACK: f32 = 0.01;
    corners[0] >= e.x - SLACK
        && corners[1] >= e.y - SLACK
        && corners[2] <= e.x + e.w + SLACK
        && corners[3] <= e.y + e.h + SLACK
}

/// Redact the part of a picture that a world rectangle covers. The redaction is kept in the
/// picture's own list, which exports and renders read. The picture file itself is not changed.
pub fn redact_picture(e: &mut Element, corners: [f32; 4]) {
    let fraction = to_original(e, corners);
    if let Some(data) = e.image.as_mut() {
        data.redact.push(fraction);
    }
}

/// Blur or pixelate the part of a picture that a world rectangle covers. The region is kept in the
/// picture's own list, applied before redactions and crop in every output; the file is untouched.
pub fn obscure_picture(e: &mut Element, corners: [f32; 4], kind: ObscureKind, strength: f32) {
    let fraction = to_original(e, corners);
    if let Some(data) = e.image.as_mut() {
        if data.obscure.len() >= MAX_OBSCURE_REGIONS
            || data.redact.len() + data.obscure.len() >= MAX_REDACTIONS
        {
            return;
        }
        data.obscure.push(Obscure {
            rect: fraction,
            kind,
            strength: strength.clamp(MIN_OBSCURE, MAX_OBSCURE),
        });
    }
}

/// Whether a fraction rectangle contains the point `(x, y)`.
fn region_contains(rect: [f32; 4], x: f32, y: f32) -> bool {
    x >= rect[0] && x <= rect[0] + rect[2] && y >= rect[1] && y <= rect[1] + rect[3]
}

/// Remove the topmost redaction, blur or pixelate region of `mode` under a world point, if there
/// is one. Returns whether a region was removed.
pub fn remove_region_at(e: &mut Element, world: [f32; 2], mode: Mode) -> bool {
    let [x, y, _, _] = to_original(e, [world[0], world[1], world[0], world[1]]);
    let Some(data) = e.image.as_mut() else {
        return false;
    };
    match mode {
        Mode::Redact => {
            let Some(i) = data
                .redact
                .iter()
                .rposition(|rect| region_contains(*rect, x, y))
            else {
                return false;
            };
            data.redact.remove(i);
            true
        }
        Mode::Blur | Mode::Pixelate => {
            let kind = if mode == Mode::Blur {
                ObscureKind::Blur
            } else {
                ObscureKind::Pixelate
            };
            let Some(i) = data
                .obscure
                .iter()
                .rposition(|o| o.kind == kind && region_contains(o.rect, x, y))
            else {
                return false;
            };
            data.obscure.remove(i);
            true
        }
        _ => false,
    }
}

/// Spotlight the part of a picture that a world rectangle covers, replacing any spotlight.
pub fn spotlight_picture(e: &mut Element, corners: [f32; 4]) {
    let fraction = to_original(e, corners);
    if let Some(data) = e.image.as_mut() {
        data.spotlight = Some(fraction);
    }
}

/// The whole picture again: no crop, no redactions, no blur or pixelate regions, no spotlight.
/// The trace is left as it is.
pub fn reset_picture(e: &mut Element) {
    uncrop(e);
    if let Some(data) = e.image.as_mut() {
        data.redact.clear();
        data.obscure.clear();
        data.spotlight = None;
    }
}

/// The pictures in a document, by id. Pins on a picture are pins even without the pin flag.
fn picture_ids(document: &Document) -> HashSet<&str> {
    document
        .elements
        .iter()
        .filter(|e| is_image(e))
        .map(|e| e.id.as_str())
        .collect()
}

/// The pin the selection is, when exactly one pin is selected.
pub fn selected_pin<'a>(document: &'a Document, selected: &[String]) -> Option<&'a Element> {
    let [id] = selected else { return None };
    let pictures = picture_ids(document);
    document
        .elements
        .iter()
        .find(|e| &e.id == id && is_pin(&pictures, e))
}

/// The note of a pin: the text in the pin's group on the same host, as `with_pins` reads it.
pub fn note_of<'a>(document: &'a Document, pin: &Element) -> Option<&'a Element> {
    let group = pin.group.as_ref()?;
    document.elements.iter().find(|e| {
        e.kind == "text"
            && e.id != pin.id
            && e.group.as_ref() == Some(group)
            && e.parent == pin.parent
    })
}

/// The number a pin reads as, given the ids of the pictures in its document. An ellipse is a pin
/// when it has the pin flag, or when it sits on a picture (a step from before pins had a flag).
fn number_in(pictures: &HashSet<&str>, e: &Element) -> Option<u32> {
    let on_picture = e.parent.as_deref().is_some_and(|p| pictures.contains(p));
    (e.kind == "ellipse" && (e.pin || on_picture))
        .then(|| e.label.as_deref()?.trim().parse::<u32>().ok())
        .flatten()
}

/// The number of a pin, if `e` is one (see `number_in`).
#[cfg(test)]
pub fn pin_number(document: &Document, e: &Element) -> Option<u32> {
    number_in(&picture_ids(document), e)
}

/// Whether `e` is a pin, numbered or not.
fn is_pin(pictures: &HashSet<&str>, e: &Element) -> bool {
    e.pin || number_in(pictures, e).is_some()
}

/// The series a pin counts in: the picture it sits on, or `None` for the drawing series that every
/// other pin shares.
fn series_of<'a>(pictures: &HashSet<&str>, e: &'a Element) -> Option<&'a str> {
    e.parent.as_deref().filter(|p| pictures.contains(p))
}

/// The series a pin attached to `host` counts in: the picture when the host is a picture, else the
/// drawing series (`None`). `None` as the host is the blank canvas.
pub fn series_for_host(document: &Document, host: Option<&str>) -> Option<String> {
    let host = host?;
    document
        .elements
        .iter()
        .any(|e| e.id == host && is_image(e))
        .then(|| host.to_owned())
}

/// The number the next pin in `series` gets: one more than the highest existing pin there.
pub fn next_pin(document: &Document, series: Option<&str>) -> u32 {
    let pictures = picture_ids(document);
    document
        .elements
        .iter()
        .filter(|e| series_of(&pictures, e) == series)
        .filter_map(|e| number_in(&pictures, e))
        .max()
        .unwrap_or(0)
        + 1
}

/// Number the pins in `series` 1, 2, 3... in document order.
pub fn renumber_pins(document: &mut Document, series: Option<&str>) {
    let pictures = picture_ids(document);
    let numbered: Vec<usize> = document
        .elements
        .iter()
        .enumerate()
        .filter(|(_, e)| series_of(&pictures, e) == series && number_in(&pictures, e).is_some())
        .map(|(i, _)| i)
        .collect();
    for (n, i) in numbered.into_iter().enumerate() {
        document.elements[i].label = Some((n + 1).to_string());
    }
}

/// Give the pins among `new_ids` (just pasted or duplicated) numbers that continue each series, in
/// document order. Pins already in the drawing keep their numbers.
pub fn continue_pins(document: &mut Document, new_ids: &[String]) {
    let numbers: Vec<(usize, u32)> = {
        let pictures = picture_ids(document);
        let mut top: HashMap<Option<String>, u32> = HashMap::new();
        for e in document
            .elements
            .iter()
            .filter(|e| !new_ids.contains(&e.id))
        {
            if let Some(n) = number_in(&pictures, e) {
                let best = top
                    .entry(series_of(&pictures, e).map(str::to_owned))
                    .or_insert(0);
                *best = (*best).max(n);
            }
        }
        document
            .elements
            .iter()
            .enumerate()
            .filter(|(_, e)| new_ids.contains(&e.id) && is_pin(&pictures, e))
            .map(|(i, e)| {
                let next = top
                    .entry(series_of(&pictures, e).map(str::to_owned))
                    .or_insert(0);
                *next += 1;
                (i, *next)
            })
            .collect()
    };
    for (i, n) in numbers {
        document.elements[i].label = Some(n.to_string());
    }
}

/// The series a renumber command renumbers: those of the selected pins and the selected pictures,
/// or every series with a pin when neither is selected. `None` is the drawing series.
pub fn series_to_renumber(document: &Document, selected: &[String]) -> Vec<Option<String>> {
    let pictures = picture_ids(document);
    let pins: Vec<&Element> = document
        .elements
        .iter()
        .filter(|e| is_pin(&pictures, e))
        .collect();
    let mut series: Vec<Option<String>> = Vec::new();
    let mut add = |s: Option<String>| {
        if !series.contains(&s) {
            series.push(s);
        }
    };
    let mut chosen = false;
    for e in pins.iter().filter(|e| selected.contains(&e.id)) {
        add(series_of(&pictures, e).map(str::to_owned));
        chosen = true;
    }
    for id in selected.iter().filter(|id| pictures.contains(id.as_str())) {
        add(Some(id.clone()));
        chosen = true;
    }
    if !chosen {
        for e in pins {
            add(series_of(&pictures, e).map(str::to_owned));
        }
    }
    series
}

/// Whether Renumber pins has something to do for the selection: a pin is selected, or a selected
/// picture has pins on it. The right-click menu offers the command only then.
pub fn renumber_applies(document: &Document, selected: &[String]) -> bool {
    let pictures = picture_ids(document);
    document
        .elements
        .iter()
        .filter(|e| selected.contains(&e.id))
        .any(|e| {
            is_pin(&pictures, e)
                || (pictures.contains(e.id.as_str())
                    && document.elements.iter().any(|p| {
                        is_pin(&pictures, p) && series_of(&pictures, p) == Some(e.id.as_str())
                    }))
        })
}

/// The element a pin dropped at `point` belongs to: the topmost visible element under it that can
/// hold a pin. Lines, arrows, strokes, text and other pins are passed over, so a pin placed on
/// another pin belongs to that pin's host. `None` is the blank canvas.
pub fn pin_host(document: &Document, point: [f32; 2]) -> Option<String> {
    let pictures = picture_ids(document);
    geometry::hit_where(document, point[0], point[1], |e| {
        can_hold_kind(e) && !is_pin(&pictures, e)
    })
}

/// Whether a pin may sit on `e`: any element but a line, arrow, stroke, text or pin.
pub fn can_host(document: &Document, e: &Element) -> bool {
    can_hold_kind(e) && !is_pin(&picture_ids(document), e)
}

/// The kinds a pin may sit on, ignoring pins (see `can_host`).
fn can_hold_kind(e: &Element) -> bool {
    !matches!(e.kind.as_str(), "line" | "arrow" | "freehand" | "text")
}

/// A numbered pin centred on `at`, in `colour`. Its parent is set by the caller.
pub fn make_pin(at: [f32; 2], number: u32, colour: &str) -> Element {
    let mut e = Element::new("ellipse", at[0], at[1]);
    e.w = PIN_SIZE;
    e.h = PIN_SIZE;
    (e.x, e.y) = (at[0] - PIN_SIZE / 2.0, at[1] - PIN_SIZE / 2.0);
    e.label = Some(number.to_string());
    // Pins keep a red body when the stroke is theme-adaptive or see-through, so their white
    // numbers stay readable on light and dark paper alike.
    let ink = match colour {
        "auto" | "transparent" => "#e03131",
        colour => colour,
    };
    e.style.fill = ink.into();
    e.style.stroke = ink.into();
    e.style.text_color = Some("#ffffff".into());
    e.pin = true;
    author(&mut e);
    e
}

/// Where a callout that starts on `host` at `world` attaches: the picture's spot, the code line or
/// table row under the point, or a fraction of the box. This is the one place callout starts are
/// decided, for the editor and the MCP tool alike.
pub fn callout_anchor(document: &Document, host: &Element, world: [f32; 2]) -> Option<Anchor> {
    let local = geometry::rotate(world, geometry::centre(host), -host.rotation);
    if is_image(host) {
        let [x, y, _, _] = to_original(host, [local[0], local[1], local[0], local[1]]);
        return Some(Anchor::Spot([x, y]));
    }
    if let Some(kind) = crate::source_element::of(host) {
        let find = |id: &str| document.elements.iter().find(|e| e.id == id);
        let ctx = crate::source_element::Ctx::with_find(&find);
        return Some(
            kind.nearest_mark(host, &ctx, world, MARK_SNAP)
                .map_or_else(|| fraction_of(host, local), Anchor::Mark),
        );
    }
    match host.kind.as_str() {
        "code" => code_line_at(host, local).map(Anchor::Line),
        "table" => table_row_at(host, local).map(Anchor::Row),
        _ => Some(fraction_of(host, local)),
    }
}

/// The milestone or data point a pin placed on `host` near `world` snaps to, with where that mark
/// is now: the id and point for a timeline or chart within `MARK_SNAP`, so the pin follows it like
/// a callout's arrow does. A host that is not a timeline or chart, or too far from any mark, gets
/// none, and the pin simply sits where it was clicked.
pub fn pin_anchor(
    document: &Document,
    host: &Element,
    world: [f32; 2],
) -> Option<(String, [f32; 2])> {
    let kind = crate::source_element::of(host)?;
    let find = |id: &str| document.elements.iter().find(|e| e.id == id);
    let ctx = crate::source_element::Ctx::with_find(&find);
    let id = kind.nearest_mark(host, &ctx, world, MARK_SNAP)?;
    let point = kind.mark_point(host, &ctx, &id)?;
    Some((id, point))
}

/// The code line under a point in the element's own (unturned) frame, counted from 1 and kept
/// within the card's text.
fn code_line_at(host: &Element, local: [f32; 2]) -> Option<u32> {
    let layout = geometry::code_layout(host)?;
    let total = host
        .code
        .as_ref()
        .map_or(1, |code| code.text.split('\n').count().max(1));
    let index = ((local[1] - layout.top) / layout.line_height.max(f32::EPSILON)).floor();
    let line = (index.max(0.0) as usize).min(total - 1);
    Some(line as u32 + 1)
}

/// The table row under a point in the element's own frame, counted from 0 (the header included).
fn table_row_at(host: &Element, local: [f32; 2]) -> Option<u32> {
    let rows = &geometry::table_layout(host)?.rows;
    let count = rows.len().checked_sub(1).filter(|n| *n > 0)?;
    let row = rows
        .windows(2)
        .position(|edge| local[1] < edge[1])
        .unwrap_or(count - 1);
    Some(row as u32)
}

/// A point as fractions of the element's box, clamped to the box.
fn fraction_of(e: &Element, local: [f32; 2]) -> Anchor {
    let fraction = |v: f32, lo: f32, size: f32| ((v - lo) / size.max(f32::EPSILON)).clamp(0.0, 1.0);
    Anchor::At([fraction(local[0], e.x, e.w), fraction(local[1], e.y, e.h)])
}

/// Where a callout's arrow starts: bound to `host` at the anchor `callout_anchor` picks, or loose on
/// the blank canvas (no host, no binding).
pub fn callout_start(
    document: &Document,
    host: Option<&str>,
    at: [f32; 2],
) -> (Option<String>, Option<Anchor>) {
    let found = host.and_then(|id| document.elements.iter().find(|e| e.id == id));
    match found {
        Some(h) => (Some(h.id.clone()), callout_anchor(document, h, at)),
        None => (None, None),
    }
}

/// The element a callout's arrow ends on when its release lands on something that can hold a mark
/// other than the host. None when the release lands on nothing that can.
pub fn callout_target(document: &Document, point: [f32; 2], host: Option<&str>) -> Option<String> {
    let pictures = picture_ids(document);
    geometry::hit_where(document, point[0], point[1], |e| {
        can_hold_kind(e) && !is_pin(&pictures, e) && Some(e.id.as_str()) != host
    })
}

/// Whether `e` is the arrow of a callout that starts on one of `ids`: an arrow parented to that
/// host and bound at its start to it. A plain arrow drawn from a shape has no parent and stays.
fn starts_on_gone_host(e: &Element, ids: &[String]) -> bool {
    e.kind == "arrow"
        && e.parent.as_ref().is_some_and(|p| ids.contains(p))
        && e.bindings.as_ref().and_then(|b| b.start_id.as_ref()) == e.parent.as_ref()
}

/// An arrow from `from` to `to`, its points held in its own box. It has no bindings yet.
pub fn arrow_between(from: [f32; 2], to: [f32; 2]) -> Element {
    // `Element::new` centres on its point, so the box is placed by hand.
    let mut arrow = Element::new("arrow", 0.0, 0.0);
    (arrow.x, arrow.y) = (from[0].min(to[0]), from[1].min(to[1]));
    arrow.w = (from[0] - to[0]).abs();
    arrow.h = (from[1] - to[1]).abs();
    arrow.points = vec![
        [from[0] - arrow.x, from[1] - arrow.y],
        [to[0] - arrow.x, to[1] - arrow.y],
    ];
    arrow
}

/// An empty rounded note box of `CALLOUT_SIZE`, centred on `at`, outlined in `stroke` (the arrow's
/// colour, theme ink by default) at `width` (the connector width). It has no fill and no text colour, so its text is the theme ink: white on
/// dark paper and dark on light, the colour the inline editor types in. A box that lands on a
/// picture takes a solid fill instead (see `note_fill`).
pub fn note_box(at: [f32; 2], document: &Document, width: f32, stroke: &str) -> Element {
    let [bw, bh] = CALLOUT_SIZE;
    let mut boxed = Element::new("rect", 0.0, 0.0);
    (boxed.x, boxed.y) = (at[0] - bw / 2.0, at[1] - bh / 2.0);
    (boxed.w, boxed.h) = (bw, bh);
    boxed.style.corner_radius = 12.0;
    boxed.style.stroke = stroke.into();
    boxed.style.stroke_width = width;
    (boxed.style.fill_style, boxed.style.fill) =
        note_fill(document, at, document.meta.paper.as_deref());
    author(&mut boxed);
    boxed
}

/// The fill of a note box centred on `centre`, as its fill style and colour. On the canvas a note has
/// no fill, and its colour is kept as white so that turning fill on later shows white. On a picture
/// it takes a solid fill in the drawing's paper, so its text reads over the image. A paper that is not
/// a set colour (`auto`, `transparent` or unset) gives the theme's surface colour instead: one hex
/// cannot be right in both themes, and the surface is readable in both.
pub fn note_fill(
    document: &Document,
    centre: [f32; 2],
    paper: Option<&str>,
) -> (FillStyle, String) {
    if picture_at(document, centre).is_none() {
        return (FillStyle::None, "#ffffff".into());
    }
    let fill = match paper {
        Some(colour) if colour != "auto" && colour != "transparent" => colour.to_owned(),
        _ => "auto".to_owned(),
    };
    (FillStyle::Solid, fill)
}

/// Read the picture for `crtalo annotate FILE` (or `-` for stdin), at most 32 MB.
pub fn read_input(source: Option<&str>) -> Result<Vec<u8>, String> {
    let source = source.ok_or(
        "Usage: crtalo annotate FILE.png, or crtalo annotate - to read a picture from stdin",
    )?;
    let mut bytes = Vec::new();
    if source == "-" {
        std::io::stdin()
            .take(MAX_INPUT_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| format!("Cannot read stdin: {e}"))?;
    } else {
        let meta = std::fs::metadata(source).map_err(|e| format!("Cannot read {source}: {e}"))?;
        if meta.len() > MAX_INPUT_BYTES {
            return Err("The picture is larger than 32 MB".into());
        }
        bytes = std::fs::read(source).map_err(|e| format!("Cannot read {source}: {e}"))?;
    }
    if bytes.len() as u64 > MAX_INPUT_BYTES {
        return Err("The picture is larger than 32 MB".into());
    }
    Ok(bytes)
}

/// Open the picture given on the command line in the new drawing: at 100%, or fitted when it is
/// larger than the window, selected, with the image toolbar showing.
pub fn start(s: &mut AppState) {
    let Some(bytes) = PENDING.get() else {
        return;
    };
    let added = match s.assets.add_bytes(bytes) {
        Ok(added) => added,
        Err(e) => {
            s.error = Some(format!("Cannot open that picture: {e}"));
            return;
        }
    };
    let [natural_w, natural_h] = added.natural;
    let [view_w, view_h] = s.canvas_size;
    let fit = (view_w * 0.9 / natural_w)
        .min(view_h * 0.9 / natural_h)
        .min(1.0);
    let mut e = Element::new("image", 0.0, 0.0);
    (e.x, e.y) = (0.0, 0.0);
    e.w = natural_w * fit;
    e.h = natural_h * fit;
    e.image = Some(ImageData {
        asset: added.name,
        natural: added.natural,
        ..ImageData::default()
    });
    e.style.fill = "transparent".into();
    e.author = Some(Author::Import);
    let id = e.id.clone();
    let mut next = s.store.document.clone();
    next.elements.push(e);
    if next.validate().is_err() {
        s.error = Some("That picture cannot be placed".into());
        return;
    }
    s.commit(next);
    // 100% (or fitted), centred in the window.
    let centre = [natural_w * fit / 2.0, natural_h * fit / 2.0];
    let viewport = &mut s.store.document.viewport;
    viewport.zoom = 1.0;
    viewport.pan_x = view_w / 2.0 - centre[0];
    viewport.pan_y = view_h / 2.0 - centre[1];
    s.camera.snap_tile_zoom(&s.store.document.viewport);
    s.selected = vec![id];
    s.tool = Tool::Select;
    s.status = "Annotate: pick a tool above the picture · Ctrl+Shift+C copies it as PNG".into();
}

/// Ctrl+Shift+C: the selection (its marks included), or the whole drawing when nothing is
/// selected, copied to the clipboard as a PNG.
pub fn copy_as_png(s: &mut AppState, tx: &mut Tx) {
    s.settle_text();
    if s.gesture.is_some() || s.modal != Modal::None {
        return;
    }
    let only: Option<HashSet<String>> = (!s.selected.is_empty()).then(|| {
        with_marks(&s.store.document, &s.selected)
            .into_iter()
            .collect()
    });
    let result = super::document::render_png(
        &s.store.document,
        s.assets.folder(),
        s.dark.get(),
        only.as_ref(),
    );
    match result {
        Ok(bytes) => match ClipboardImage::from_png(bytes) {
            Some(image) => {
                tx.copy_rich(ClipboardContent::default().with_image(image));
                s.status = "Copied as PNG".into();
            }
            None => s.error = Some("The picture could not be copied".into()),
        },
        Err(e) => s.error = Some(e),
    }
}

fn author(e: &mut Element) {
    e.author = Some(Author::User);
}

impl AppState {
    /// Whether the selection has an unlocked icon whose look can be switched.
    pub fn can_change_icon_look(&self) -> bool {
        self.gesture.is_none()
            && self.modal == Modal::None
            && self
                .selected_icons()
                .is_some_and(|icons| !icons.is_empty() && icons.iter().all(|e| !e.locked))
    }

    /// The selected icon elements, ignoring any grouped label text. `None` when there is none
    /// or when a selected icon is locked.
    fn selected_icons(&self) -> Option<Vec<&Element>> {
        let doc = &self.store.document;
        let mut icons = Vec::new();
        for id in &self.selected {
            if let Some(e) = doc.elements.iter().find(|e| &e.id == id)
                && crate::icons::is_icon(e)
            {
                icons.push(e);
            }
        }
        (!icons.is_empty()).then_some(icons)
    }

    /// Change look on the selected icon(s): faithful Picture to hand-drawn Ink or back, as one
    /// undo step. Size, label, ports, bindings and group are kept.
    pub fn change_icon_look_selected(&mut self) {
        if !self.can_change_icon_look() || self.modal != Modal::None || self.gesture.is_some() {
            return;
        }
        let ids: Vec<String> = self
            .selected_icons()
            .map(|icons| icons.into_iter().map(|e| e.id.clone()).collect())
            .unwrap_or_default();
        if ids.is_empty() {
            return;
        }
        let style = crate::icons::IconStyle {
            stroke: self.defaults.stroke.clone(),
            stroke_width: self.defaults.shape.width,
            hand: (self.defaults.shape.hand != crate::scene::Hand::Clean)
                .then_some(self.defaults.shape.hand),
            opacity: self.defaults.opacity,
            font: Some(self.defaults.font),
            font_size: Some(self.defaults.font_size),
            text_color: None,
            align: Some(self.defaults.align),
        };
        let mut next = self.store.document.clone();
        let needs_picture = ids.iter().any(|id| {
            next.elements
                .iter()
                .find(|e| &e.id == id)
                .and_then(crate::icons::look_of)
                == Some(crate::ai::IconLook::Ink)
        });
        let registry = needs_picture.then(crate::packs::Registry::load);
        for id in &ids {
            let Some(icon) = next.elements.iter().find(|e| &e.id == id).cloned() else {
                continue;
            };
            let Some(current) = crate::icons::look_of(&icon) else {
                continue;
            };
            let target = match current {
                crate::ai::IconLook::Picture => crate::ai::IconLook::Ink,
                crate::ai::IconLook::Ink => crate::ai::IconLook::Picture,
            };
            let source_svg = if target == crate::ai::IconLook::Picture {
                icon.stencil.as_ref().and_then(|stencil| {
                    registry.as_ref().and_then(|registry| {
                        registry
                            .packs()
                            .iter()
                            .find(|pack| pack.meta.id == stencil.pack)
                            .and_then(|pack| {
                                pack.shapes.iter().find(|shape| {
                                    shape.id == stencil.id
                                        && shape.kind == crate::packs::format::ShapeType::Icon
                                })
                            })
                            .and_then(|shape| shape.svg.clone())
                    })
                })
            } else {
                None
            };
            if let Err(message) = crate::icons::convert_look(
                &self.assets,
                &mut next,
                id,
                target,
                source_svg.as_deref(),
                &style,
            ) {
                self.error = Some(format!("Cannot change icon look: {message}"));
                return;
            }
        }
        if self.commit(next) {
            let live: std::collections::HashSet<String> = self
                .store
                .document
                .elements
                .iter()
                .map(|e| e.id.clone())
                .collect();
            self.selected.retain(|id| live.contains(id));
            self.status = "Changed icon look".into();
        }
    }

    /// The picture the selection is exactly one of, if any.
    pub fn selected_picture(&self) -> Option<&Element> {
        let [id] = self.selected.as_slice() else {
            return None;
        };
        self.store
            .document
            .elements
            .iter()
            .find(|e| &e.id == id && is_image(e) && !e.hidden)
    }

    /// The image tool's mode, for the toolbar and the canvas.
    pub fn image_mode(&self) -> Mode {
        self.image_tool.mode
    }

    /// The crop waiting for Enter, as a world rectangle.
    pub fn crop_draft(&self) -> Option<[f32; 4]> {
        self.image_tool.draft.as_ref().map(|(_, rect)| *rect)
    }

    /// Strength of the next blur or pixelate region, as a fraction of the picture's longer side.
    pub fn obscure_strength(&self) -> f32 {
        self.obscure_strength
    }

    /// Choose the strength of new blur and pixelate regions, clamped to the valid range.
    pub fn set_obscure_strength(&mut self, strength: f32) {
        self.obscure_strength = strength.clamp(MIN_OBSCURE, MAX_OBSCURE);
    }

    /// The world rectangle a crop, redaction or spotlight drag covers right now.
    pub fn image_drag_rect(&self) -> Option<[f32; 4]> {
        match &self.gesture {
            Some(super::gesture::Gesture::Image { start, current, .. }) => {
                Some(rect_of(*start, *current))
            }
            _ => None,
        }
    }

    /// Switch the image tool to `mode`, or back to the pointer when it is already on.
    pub fn set_image_mode(&mut self, mode: Mode) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        let next = if self.image_tool.mode == mode {
            Mode::Off
        } else {
            mode
        };
        self.image_tool = ImageTool {
            mode: next,
            draft: None,
        };
    }

    /// Escape: leave the image tool and drop an unapplied crop. Returns whether there was one.
    pub fn clear_image_tool(&mut self) -> bool {
        let live = self.image_tool.mode != Mode::Off || self.image_tool.draft.is_some();
        self.image_tool = ImageTool::default();
        live
    }

    /// Apply the crop waiting for Enter, if one is waiting.
    pub fn apply_crop_draft(&mut self) -> bool {
        let Some((image, rect)) = self.image_tool.draft.take() else {
            return false;
        };
        self.image_tool.mode = Mode::Off;
        self.change_image(&image, |e| crop_to(e, rect))
    }

    /// Apply a crop waiting for Enter, a click elsewhere, or a press that does not hit the
    /// picture. Returns whether the press was used up by it.
    pub(super) fn image_tool_down(&mut self, point: [f32; 2], alt: bool) -> bool {
        if let Some((_, rect)) = self.image_tool.draft.clone() {
            if point[0] >= rect[0]
                && point[0] <= rect[2]
                && point[1] >= rect[1]
                && point[1] <= rect[3]
            {
                return true;
            }
            self.apply_crop_draft();
            return true;
        }
        if self.image_tool.mode == Mode::Off {
            return false;
        }
        let Some(picture) = self.selected_picture().map(|e| e.id.clone()) else {
            return false;
        };
        if picture_at(&self.store.document, point).as_deref() != Some(picture.as_str()) {
            return false;
        }
        let mode = self.image_tool.mode;
        if alt && matches!(mode, Mode::Redact | Mode::Blur | Mode::Pixelate) {
            let mut next = self.store.document.clone();
            let removed = next
                .elements
                .iter_mut()
                .find(|e| e.id == picture)
                .is_some_and(|e| remove_region_at(e, point, mode));
            if removed {
                self.commit(next);
            }
            return true;
        }
        self.gesture = Some(super::gesture::Gesture::Image {
            mode: self.image_tool.mode,
            image: picture,
            start: point,
            current: point,
        });
        true
    }

    /// The release of an image-tool drag: crop, redact, blur, pixelate or spotlight.
    pub(super) fn finish_image_gesture(
        &mut self,
        mode: Mode,
        image: String,
        start: [f32; 2],
        end: [f32; 2],
    ) {
        let rect = rect_of(start, end);
        let moved = (rect[2] - rect[0]).max(rect[3] - rect[1]);
        let zoom = self.store.document.viewport.zoom.max(0.0001);
        let drag = moved * zoom >= MIN_DRAG;
        let strength = self.obscure_strength;
        match mode {
            Mode::Off => {}
            Mode::Crop if drag => {
                self.image_tool.draft = Some((image, rect));
            }
            Mode::Redact if drag => {
                self.change_image(&image, |e| redact_picture(e, rect));
            }
            Mode::Blur if drag => {
                self.change_image(&image, |e| {
                    obscure_picture(e, rect, ObscureKind::Blur, strength)
                });
            }
            Mode::Pixelate if drag => {
                self.change_image(&image, |e| {
                    obscure_picture(e, rect, ObscureKind::Pixelate, strength)
                });
            }
            Mode::Spotlight if drag => {
                self.change_image(&image, |e| spotlight_picture(e, rect));
            }
            _ => {}
        }
    }

    /// Renumber the pins in the series the selection points at (every series when no pin is
    /// selected), as one undo step.
    pub fn renumber_pins_selected(&mut self) {
        let mut next = self.store.document.clone();
        for series in series_to_renumber(&self.store.document, &self.selected) {
            renumber_pins(&mut next, series.as_deref());
        }
        if next != self.store.document {
            self.commit(next);
        }
    }

    /// Whether the selected picture is traced (faint and locked by the MCP `picture` tool), so the
    /// right-click menu offers Stop tracing.
    pub fn selected_picture_traced(&self) -> bool {
        self.selected_picture()
            .and_then(|e| e.image.as_ref())
            .is_some_and(|data| data.trace.is_some())
    }

    /// Stop tracing the selected picture: its opacity and lock go back to what they were before it
    /// was traced. One undo step.
    pub fn stop_tracing_selected(&mut self) {
        if self.gesture.is_some() || self.modal != Modal::None || !self.selected_picture_traced() {
            return;
        }
        if let Some(id) = self.selected_picture().map(|e| e.id.clone()) {
            self.change_image(&id, toggle_trace);
        }
    }

    /// Reset the selected picture: no crop, redactions or spotlight. One undo step.
    pub fn reset_selected_picture(&mut self) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        if let Some(id) = self.selected_picture().map(|e| e.id.clone()) {
            self.change_image(&id, reset_picture);
            self.image_tool = ImageTool::default();
        }
    }

    /// The colours the selected SVG picture's file uses, most used first. Empty for any other
    /// selection. The file is read once per asset, not on every frame.
    pub fn svg_source_colours(&self) -> Vec<String> {
        let Some(data) = self.selected_picture().and_then(|e| e.image.as_ref()) else {
            return Vec::new();
        };
        if !data.asset.ends_with(".svg") {
            return Vec::new();
        }
        if let Some((asset, colours)) = self.svg_source.borrow().as_ref()
            && *asset == data.asset
        {
            return colours.clone();
        }
        let colours = self
            .assets
            .load(&data.asset)
            .ok()
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .map(|text| crate::svg_colors::colors(&text))
            .unwrap_or_default();
        *self.svg_source.borrow_mut() = Some((data.asset.clone(), colours.clone()));
        colours
    }

    /// Makes the swatch of an SVG colour the one being changed, and shows its colour in the hex
    /// field.
    pub fn select_svg_colour(&mut self, from: &str) {
        let from = from.to_ascii_lowercase();
        let to = self
            .selected_picture()
            .and_then(|e| e.image.as_ref())
            .and_then(|data| {
                data.colors
                    .iter()
                    .find(|c| c.from.eq_ignore_ascii_case(&from))
                    .map(|c| c.to.clone())
            })
            .unwrap_or_else(|| from.clone());
        self.svg_colour = Some(from);
        self.sync_svg_hex(&to);
    }

    /// Keeps the SVG colour's hex field on `colour`, unless the person is typing in it.
    fn sync_svg_hex(&self, colour: &str) {
        if !self.svg_hex.borrow().focused {
            *self.svg_hex.borrow_mut() = rune::TextEdit::new(colour.trim_start_matches('#'));
        }
    }

    /// Draws the selected SVG picture's `from` colour as `to`, as one undo step. Back at the
    /// file's own colour the swap is dropped, so the file is drawn as it is. A swap named by a stamp
    /// palette keeps its name, so the colour stays one of the stamp's entries.
    pub fn set_svg_colour(&mut self, from: &str, to: &str) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        let Some(picture) = self.selected_picture() else {
            return;
        };
        let (id, from, to) = (
            picture.id.clone(),
            from.to_ascii_lowercase(),
            to.to_ascii_lowercase(),
        );
        let existing = picture.image.as_ref().and_then(|data| {
            data.colors
                .iter()
                .find(|c| c.from.eq_ignore_ascii_case(&from))
        });
        let current = existing.map_or_else(|| from.clone(), |c| c.to.to_ascii_lowercase());
        if current == to {
            self.sync_svg_hex(&to);
            return;
        }
        let name = existing.and_then(|c| c.name.clone());
        self.change_image(&id, |e| {
            if let Some(data) = e.image.as_mut() {
                data.colors.retain(|c| !c.from.eq_ignore_ascii_case(&from));
                if to != from || name.is_some() {
                    data.colors.push(crate::scene::ColorSwap {
                        from: from.clone(),
                        to: to.clone(),
                        name,
                    });
                }
            }
        });
        self.sync_svg_hex(&to);
    }

    /// Applies the hex typed for the chosen SVG colour.
    pub fn apply_svg_hex(&mut self) {
        let Some(from) = self.svg_colour.clone() else {
            return;
        };
        let text = self.svg_hex.borrow().text.clone();
        // `auto` means nothing in a file, so only a real colour or transparent is applied.
        if let Some(value) = super::style::hex_value(&text).filter(|v| v != "auto") {
            self.set_svg_colour(&from, &value);
        }
    }

    /// Clears the colour swaps of the selected SVG picture, as one undo step. A swap named by a
    /// stamp palette is kept, drawn in its file's colour, so the picture keeps its palette entries.
    pub fn reset_svg_colours(&mut self) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        let Some(picture) = self.selected_picture() else {
            return;
        };
        if picture.image.as_ref().is_none_or(|d| d.colors.is_empty()) {
            return;
        }
        let id = picture.id.clone();
        self.change_image(&id, |e| {
            if let Some(data) = e.image.as_mut() {
                data.colors.retain(|c| c.name.is_some());
                for swap in &mut data.colors {
                    swap.to = swap.from.clone();
                }
            }
        });
        self.svg_colour = None;
    }

    /// Replaces the selected SVG picture with its shapes: the file, with its colour swaps, is
    /// imported and scaled into the picture's box, grouped, and put where the picture was, as one
    /// undo step. Refused for a locked picture, a picture with marks drawn on it, and a file that
    /// does not import.
    pub fn convert_selected_svg(&mut self) -> bool {
        if self.gesture.is_some() || self.modal != Modal::None {
            return false;
        }
        let Some(picture) = self.selected_picture().cloned() else {
            return false;
        };
        let Some(data) = picture.image.clone() else {
            return false;
        };
        if !data.asset.ends_with(".svg") || picture.locked {
            return false;
        }
        if self
            .store
            .document
            .elements
            .iter()
            .any(|e| e.parent.as_deref() == Some(picture.id.as_str()))
        {
            return false;
        }
        let Ok(raw) = self.assets.load(&data.asset) else {
            return false;
        };
        let Ok(text) = String::from_utf8(crate::svg_colors::picture_bytes(&data, raw)) else {
            return false;
        };
        let options = crate::import::Options {
            hand: crate::scene::Hand::Clean,
            ..Default::default()
        };
        let imported = match crate::import::import(crate::import::Format::Svg, &text, &options) {
            Ok(imported) => imported,
            Err(e) => {
                self.error = Some(format!("This picture cannot become shapes: {e}"));
                return false;
            }
        };
        let source = imported.elements;
        if source.is_empty() {
            self.error = Some("This picture has no shapes to make".into());
            return false;
        }
        // The file's own box, scaled to the picture's box. Strokes and type scale by the mean.
        let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
        for e in &source {
            lo = [lo[0].min(e.x), lo[1].min(e.y)];
            hi = [hi[0].max(e.x + e.w), hi[1].max(e.y + e.h)];
        }
        let fit = |target: f32, size: f32| if size > 1e-6 { target / size } else { 1.0 };
        let (sx, sy) = (fit(picture.w, hi[0] - lo[0]), fit(picture.h, hi[1] - lo[1]));
        let mean = (sx.abs() + sy.abs()) / 2.0;
        let group = format!("svg-{}", uuid::Uuid::new_v4().simple());
        let shapes: Vec<Element> = source
            .iter()
            .map(|original| {
                let mut e = original.clone();
                let x = picture.x + (original.x - lo[0]) * sx;
                let y = picture.y + (original.y - lo[1]) * sy;
                crate::app::selection::place_scaled(
                    &mut e,
                    original,
                    x,
                    y,
                    original.w * sx,
                    original.h * sy,
                );
                e.style.stroke_width = (e.style.stroke_width * mean).clamp(0.0, 100.0);
                e.style.font_size = e.style.font_size.map(|f| (f * mean).clamp(1.0, 2_000.0));
                e.group = Some(group.clone());
                e
            })
            .collect();
        let mut next = self.store.document.clone();
        let Some(at) = next.elements.iter().position(|e| e.id == picture.id) else {
            return false;
        };
        next.elements.remove(at);
        let ids: Vec<String> = shapes.iter().map(|e| e.id.clone()).collect();
        for (offset, shape) in shapes.into_iter().enumerate() {
            next.elements.insert(at + offset, shape);
        }
        if self.commit(next) {
            self.selected = ids;
            true
        } else {
            false
        }
    }

    /// Change one element of the document, as one undo step. Returns whether it was found.
    fn change_image(&mut self, id: &str, change: impl FnOnce(&mut Element)) -> bool {
        let mut next = self.store.document.clone();
        let Some(e) = next.elements.iter_mut().find(|e| e.id == id) else {
            return false;
        };
        change(e);
        self.commit(next);
        true
    }

    /// A pin at a point, on `host` (`None` is the blank canvas), numbered in its series, as one undo
    /// step. A point near a milestone or data point of `host` snaps to it and binds the pin there, so
    /// it moves with that mark from then on.
    pub(super) fn add_pin(&mut self, host: Option<&str>, at: [f32; 2]) {
        let series = series_for_host(&self.store.document, host);
        let number = next_pin(&self.store.document, series.as_deref());
        let anchor = host
            .and_then(|id| self.store.document.elements.iter().find(|e| e.id == id))
            .and_then(|h| pin_anchor(&self.store.document, h, at));
        let at = anchor.as_ref().map_or(at, |(_, point)| *point);
        let mut e = make_pin(at, number, &self.defaults.stroke);
        e.parent = host.map(str::to_owned);
        if let (Some(host_id), Some((mark, _))) = (host, &anchor) {
            e.bindings = Some(Bindings {
                start_id: Some(host_id.to_owned()),
                start_anchor: Some(Anchor::Mark(mark.clone())),
                end_id: None,
                end_anchor: None,
                ..Bindings::default()
            });
        }
        let mut next = self.store.document.clone();
        next.elements.push(e);
        self.commit(next);
    }

    /// The release of a Pin click: a pin on whatever is under the point. A longer drag places
    /// nothing.
    pub(super) fn finish_pin(&mut self, start: [f32; 2], end: [f32; 2]) {
        let moved = (end[0] - start[0]).abs().max((end[1] - start[1]).abs());
        let zoom = self.store.document.viewport.zoom.max(0.0001);
        if moved * zoom >= MIN_DRAG {
            return;
        }
        let host = pin_host(&self.store.document, start);
        self.add_pin(host.as_deref(), start);
    }

    /// The release of a Callout drag: an arrow from the press, bound to whatever it is on, to the
    /// release. A release on another element that can hold a mark points at that element and opens
    /// no box; otherwise a note box opens at the release and is typed into at once. The tool stays
    /// Callout. A click without a drag does nothing.
    pub(super) fn finish_callout(&mut self, start: [f32; 2], end: [f32; 2]) {
        let moved = (end[0] - start[0]).abs().max((end[1] - start[1]).abs());
        let zoom = self.store.document.viewport.zoom.max(0.0001);
        if moved * zoom < MIN_DRAG {
            return;
        }
        let document = &self.store.document;
        let host = pin_host(document, start);
        let (start_id, start_anchor) = callout_start(document, host.as_deref(), start);
        let target = callout_target(document, end, host.as_deref());
        // The arrow and its note take the connector width, not the pen's.
        let width = self.defaults.width_for(Tool::Arrow);
        let note = target
            .is_none()
            .then(|| note_box(end, document, width, &self.defaults.stroke));
        let end_id = match (&target, &note) {
            (Some(id), _) => Some(id.clone()),
            (None, Some(boxed)) => Some(boxed.id.clone()),
            (None, None) => None,
        };
        let mut arrow = arrow_between(start, end);
        arrow.bindings = Some(Bindings {
            start_id,
            start_anchor,
            end_id,
            end_anchor: None,
            ..Bindings::default()
        });
        arrow.style.stroke = self.defaults.stroke.clone();
        arrow.style.stroke_width = width;
        arrow.style.arrow_start = Some(Arrowhead::Dot);
        arrow.style.arrow_end = self.defaults.arrow_end;
        arrow.parent = host.clone();
        author(&mut arrow);
        // The arrow and its note share a group, so the note goes with the arrow and the pair
        // moves, selects and deletes as one.
        let group = format!("grp_{}", arrow.id);
        arrow.group = Some(group.clone());
        let arrow_id = arrow.id.clone();
        let box_id = note.as_ref().map(|boxed| boxed.id.clone());
        let mut next = self.store.document.clone();
        next.elements.push(arrow);
        if let Some(mut boxed) = note {
            boxed.parent = host;
            boxed.group = Some(group);
            next.elements.push(boxed);
        }
        self.commit(next);
        match box_id {
            Some(id) => self.edit_note(id),
            None => self.selected = vec![arrow_id],
        }
    }

    /// Select a note box and open the inline editor in it, so the note is typed straight away.
    fn edit_note(&mut self, box_id: String) {
        self.open_note_editor(box_id, "");
    }

    /// Select the note text `id` and open the inline editor in it, showing `text`.
    fn open_note_editor(&mut self, id: String, text: &str) {
        self.selected = vec![id.clone()];
        self.edit_id = Some(id);
        self.draft_text = None;
        self.edit = TextEdit::new(text.to_owned());
        self.edit.focused = true;
        self.modal = Modal::Text;
    }

    /// Edit the note of the selected pin, typing into it at once. A pin without a note gets one,
    /// beside it in the pin's colour, in the same group as the pin, the way the canvas API places a
    /// pin's note. The pin keeps its number and host; its note, when it has one, is edited in place.
    pub(super) fn edit_pin_note(&mut self) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        let Some(pin) = selected_pin(&self.store.document, &self.selected).cloned() else {
            return;
        };
        if let Some(note) = note_of(&self.store.document, &pin) {
            let (id, text) = (note.id.clone(), note.label.clone().unwrap_or_default());
            self.open_note_editor(id, &text);
            return;
        }
        let group = format!("grp_{}", pin.id);
        let centre = [pin.x + pin.w / 2.0, pin.y + pin.h / 2.0];
        let mut note = Element::new(
            "text",
            centre[0] + NOTE_OFFSET[0],
            centre[1] + NOTE_OFFSET[1],
        );
        note.w = NOTE_WIDTH;
        note.h = NOTE_SIZE * LINE_HEIGHT;
        note.style.font_size = Some(NOTE_SIZE);
        note.style.align = Some(Align::Left);
        note.style.text_color = Some(pin.style.stroke.clone());
        note.parent = pin.parent.clone();
        note.group = Some(group.clone());
        note.author = Some(Author::User);
        let id = note.id.clone();
        let mut next = self.store.document.clone();
        if let Some(e) = next.elements.iter_mut().find(|e| e.id == pin.id) {
            e.group = Some(group);
        }
        next.elements.push(note);
        self.commit(next);
        self.open_note_editor(id, "");
    }
}

impl AppState {
    /// Commits a note that is still being typed, so that what is saved, exported or copied is what
    /// is on screen. Does nothing when no note is open.
    pub fn settle_text(&mut self) {
        if self.modal == Modal::Text {
            self.finish_text(false);
        }
    }
}

fn rect_of(a: [f32; 2], b: [f32; 2]) -> [f32; 4] {
    [
        a[0].min(b[0]),
        a[1].min(b[1]),
        a[0].max(b[0]),
        a[1].max(b[1]),
    ]
}

/// Trace a picture (faint and locked, to draw over) or restore what it was before.
pub fn toggle_trace(e: &mut Element) {
    let saved = e.image.as_ref().and_then(|data| data.trace.clone());
    match saved {
        Some(Trace { opacity, locked }) => {
            e.style.opacity = opacity;
            e.locked = locked;
            if let Some(data) = e.image.as_mut() {
                data.trace = None;
            }
        }
        None => {
            let before = Trace {
                opacity: e.style.opacity,
                locked: e.locked,
            };
            e.style.opacity = TRACE_OPACITY;
            e.locked = true;
            if let Some(data) = e.image.as_mut() {
                data.trace = Some(before);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Modal;
    use crate::app::command::Command;
    use crate::app::tests::{rt_for, state};
    use crate::scene::ImageData;
    use rune::{Key, KeyEvent, Mods};

    /// Whether an element with `key` is on screen.
    fn on_screen(rt: &rune::Runtime<crate::app::AppState>, key: &str) -> bool {
        rt.elements().iter().any(|e| e.key.as_deref() == Some(key))
    }

    /// A press and a release on the centre of the element with `key`, as a click.
    fn press_element(rt: &mut rune::Runtime<crate::app::AppState>, key: &str) {
        let [x, y, w, h] = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("{key} is not on screen"))
            .rect;
        let (x, y) = (x + w / 2.0, y + h / 2.0);
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.016);
    }

    fn picture(id: &str, x: f32, y: f32, w: f32, h: f32) -> Element {
        let mut e = Element::new("image", x, y);
        (e.x, e.y) = (x, y);
        e.id = id.into();
        e.w = w;
        e.h = h;
        e.image = Some(ImageData {
            asset: "sha256-0000000000000000000000000000000000000000000000000000000000000000.png"
                .into(),
            natural: [w, h],
            ..ImageData::default()
        });
        e
    }

    fn mark(id: &str, x: f32, y: f32) -> Element {
        let mut e = Element::new("rect", x, y);
        (e.x, e.y) = (x, y);
        e.id = id.into();
        e.w = 40.0;
        e.h = 30.0;
        e
    }

    /// A picture at 100,100 of 200x200 with a circle-sized mark and a rectangle inside it.
    fn picture_with_marks() -> crate::app::AppState {
        let mut s = state();
        let mut doc = s.store.document.clone();
        doc.elements
            .push(picture("img", 100.0, 100.0, 200.0, 200.0));
        doc.elements.push(mark("m1", 120.0, 120.0));
        doc.elements.push(mark("m2", 200.0, 220.0));
        doc.elements.push(mark("outside", 500.0, 500.0));
        adopt(&mut doc, &["m1".into(), "m2".into(), "outside".into()]);
        s.store.document = doc;
        s
    }

    /// A press, a move and a release, with the frames Rune needs to deliver each one.
    fn drag(rt: &mut rune::Runtime<crate::app::AppState>, from: [f32; 2], to: [f32; 2]) {
        rt.pointer_down(from[0], from[1]);
        rt.frame(0.01);
        rt.pointer_move(to[0], to[1]);
        rt.frame(0.02);
        rt.pointer_up(to[0], to[1]);
        rt.frame(0.03);
    }

    #[test]
    fn a_mark_drawn_over_most_of_a_picture_belongs_to_it() {
        let mut doc = Document::default();
        doc.elements
            .push(picture("img", 100.0, 100.0, 200.0, 200.0));
        doc.elements.push(mark("inside", 120.0, 120.0));
        doc.elements.push(mark("half", 280.0, 120.0));
        doc.elements.push(mark("away", 500.0, 500.0));
        adopt(&mut doc, &["inside".into(), "half".into(), "away".into()]);
        let parent = |id: &str| {
            doc.elements
                .iter()
                .find(|e| e.id == id)
                .and_then(|e| e.parent.clone())
        };
        assert_eq!(parent("inside").as_deref(), Some("img"));
        assert_eq!(parent("half"), None, "only a quarter lies over the picture");
        assert_eq!(parent("away"), None);
        assert_eq!(parent("img"), None, "a picture never belongs to another");
    }

    #[test]
    fn moving_an_image_moves_its_marks_in_one_step() {
        let mut s = picture_with_marks();
        s.selected = vec!["img".into()];
        let revision = s.store.revision;
        let mut rt = rt_for(s);
        drag(&mut rt, [200.0, 200.0], [260.0, 230.0]);
        let doc = &rt.state.store.document;
        let at = |id: &str| {
            let e = doc.elements.iter().find(|e| e.id == id).unwrap();
            [e.x, e.y]
        };
        assert_eq!(at("img"), [160.0, 130.0]);
        assert_eq!(at("m1"), [180.0, 150.0]);
        assert_eq!(at("m2"), [260.0, 250.0]);
        assert_eq!(at("outside"), [500.0, 500.0]);
        assert_eq!(
            rt.state.store.revision,
            revision + 1,
            "one undo step for the move"
        );
    }

    #[test]
    fn resizing_an_image_scales_its_marks_with_it() {
        let mut s = picture_with_marks();
        s.selected = vec!["img".into()];
        let mut rt = rt_for(s);
        // The south-east handle sits at 300,300 in the window at this zoom.
        drag(&mut rt, [300.0, 300.0], [500.0, 400.0]);
        let doc = &rt.state.store.document;
        let get = |id: &str| doc.elements.iter().find(|e| e.id == id).unwrap().clone();
        let img = get("img");
        assert_eq!((img.w, img.h), (400.0, 300.0));
        let m1 = get("m1");
        assert_eq!((m1.x, m1.y), (100.0 + 20.0 * 2.0, 100.0 + 20.0 * 1.5));
        assert_eq!((m1.w, m1.h), (80.0, 45.0));
        assert_eq!((get("outside").x, get("outside").w), (500.0, 40.0));
    }

    #[test]
    fn deleting_an_image_deletes_its_marks_and_nothing_else() {
        let mut s = picture_with_marks();
        s.selected = vec!["img".into()];
        s.delete_selected();
        let ids: Vec<&str> = s
            .store
            .document
            .elements
            .iter()
            .map(|e| e.id.as_str())
            .collect();
        assert_eq!(ids, ["outside"]);
        s.store.undo();
        assert_eq!(
            s.store.document.elements.len(),
            4,
            "one undo brings them all back"
        );
    }

    /// A picture at 100,100 of 200x200 showing a 200x200 original, with one mark on it.
    fn picture_state() -> crate::app::AppState {
        let mut s = state();
        let mut doc = s.store.document.clone();
        doc.elements
            .push(picture("img", 100.0, 100.0, 200.0, 200.0));
        s.store.document = doc;
        s.selected = vec!["img".into()];
        s
    }

    fn element<'a>(s: &'a crate::app::AppState, id: &str) -> &'a Element {
        s.store
            .document
            .elements
            .iter()
            .find(|e| e.id == id)
            .unwrap()
    }

    fn data(s: &crate::app::AppState, id: &str) -> ImageData {
        element(s, id).image.clone().unwrap()
    }

    #[test]
    fn crop_keeps_the_pixels_at_their_scale_and_place() {
        // A picture 50 points in from the corner, shown at half its natural size.
        let mut e = picture("img", 50.0, 40.0, 200.0, 100.0);
        e.image.as_mut().unwrap().natural = [400.0, 200.0];
        let before_scale = e.w / 1.0;
        crop_to(&mut e, [100.0, 40.0, 150.0, 90.0]);
        assert_eq!((e.x, e.y, e.w, e.h), (100.0, 40.0, 50.0, 50.0));
        let crop = e.image.as_ref().unwrap().crop.unwrap();
        assert_eq!(
            crop,
            [0.25, 0.0, 0.25, 0.5],
            "a quarter of the width, from its left edge"
        );
        assert!(
            (e.w / crop[2] - before_scale).abs() < 1e-3,
            "the same points per original pixel"
        );
        // The point at the crop's top-left is the same original pixel as before the crop.
        assert_eq!(
            to_original(&e, [100.0, 40.0, 100.0, 40.0]),
            [0.25, 0.0, 0.0, 0.0]
        );

        // Cropping again nests inside the visible part.
        crop_to(&mut e, [125.0, 40.0, 150.0, 65.0]);
        let nested = e.image.as_ref().unwrap().crop.unwrap();
        assert_eq!(nested, [0.375, 0.0, 0.125, 0.25]);
        assert!((e.w / nested[2] - before_scale).abs() < 1e-3);

        uncrop(&mut e);
        assert_eq!(
            (e.x, e.y, e.w, e.h),
            (50.0, 40.0, 200.0, 100.0),
            "reset puts it back"
        );
        assert!(e.image.as_ref().unwrap().crop.is_none());
    }

    #[test]
    fn cropping_from_the_canvas_applies_on_enter_and_escape_cancels() {
        let s = picture_state();
        let mut rt = rt_for(s);
        rt.state.set_image_mode(Mode::Crop);
        drag(&mut rt, [150.0, 150.0], [250.0, 250.0]);
        assert_eq!(rt.state.crop_draft(), Some([150.0, 150.0, 250.0, 250.0]));
        assert_eq!(rt.state.store.revision, 0, "nothing changes until Enter");
        rt.key(KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        });
        rt.frame(0.05);
        assert!(rt.state.crop_draft().is_none());
        assert!(
            element(&rt.state, "img")
                .image
                .as_ref()
                .unwrap()
                .crop
                .is_none()
        );

        rt.state.set_image_mode(Mode::Crop);
        drag(&mut rt, [150.0, 150.0], [250.0, 250.0]);
        rt.key(KeyEvent {
            key: Key::Enter,
            mods: Mods::default(),
        });
        rt.frame(0.1);
        let img = element(&rt.state, "img");
        assert_eq!((img.x, img.y, img.w, img.h), (150.0, 150.0, 100.0, 100.0));
        assert_eq!(
            img.image.as_ref().unwrap().crop,
            Some([0.25, 0.25, 0.5, 0.5])
        );
        assert_eq!(rt.state.store.revision, 1, "one undo step");
    }

    #[test]
    fn each_redaction_is_a_fraction_rectangle_in_one_step() {
        let s = picture_state();
        let mut rt = rt_for(s);
        rt.state.set_image_mode(Mode::Redact);
        drag(&mut rt, [150.0, 150.0], [200.0, 200.0]);
        rt.frame(1.0);
        // Second drag on the picture's lower right, clear of the side panels.
        drag(&mut rt, [250.0, 250.0], [280.0, 270.0]);
        let redact = data(&rt.state, "img").redact;
        assert_eq!(redact.len(), 2);
        assert_eq!(redact[0], [0.25, 0.25, 0.25, 0.25]);
        assert!(
            redact[1]
                .iter()
                .zip([0.75, 0.75, 0.15, 0.1])
                .all(|(a, b)| (a - b).abs() < 1e-4),
            "{:?}",
            redact[1]
        );
        assert_eq!(rt.state.store.revision, 2, "one undo step each");
    }

    #[test]
    fn spotlight_keeps_one_lit_area_and_reset_clears_it() {
        let s = picture_state();
        let mut rt = rt_for(s);
        rt.state.set_image_mode(Mode::Spotlight);
        drag(&mut rt, [110.0, 110.0], [190.0, 190.0]);
        let lit = data(&rt.state, "img").spotlight.unwrap();
        assert!(
            lit.iter()
                .zip([0.05, 0.05, 0.4, 0.4])
                .all(|(a, b)| (a - b).abs() < 1e-4),
            "{lit:?}"
        );
        rt.state.reset_selected_picture();
        assert!(
            data(&rt.state, "img").spotlight.is_none(),
            "reset clears the spotlight"
        );
    }

    #[test]
    fn each_blur_is_a_fraction_rectangle_in_one_step() {
        let s = picture_state();
        let mut rt = rt_for(s);
        rt.state.set_image_mode(Mode::Blur);
        drag(&mut rt, [150.0, 150.0], [200.0, 200.0]);
        rt.frame(1.0);
        drag(&mut rt, [250.0, 250.0], [280.0, 270.0]);
        let obsc = data(&rt.state, "img").obscure;
        assert_eq!(obsc.len(), 2);
        assert!(obsc.iter().all(|o| o.kind == ObscureKind::Blur));
        assert_eq!(obsc[0].rect, [0.25, 0.25, 0.25, 0.25]);
        assert_eq!(obsc[0].strength, DEFAULT_OBSCURE_STRENGTH);
        assert!(
            obsc[1]
                .rect
                .iter()
                .zip([0.75, 0.75, 0.15, 0.1])
                .all(|(a, b)| (a - b).abs() < 1e-4),
            "{:?}",
            obsc[1].rect
        );
        assert_eq!(rt.state.store.revision, 2, "one undo step each");
    }

    #[test]
    fn pixelate_uses_the_chosen_strength() {
        let s = picture_state();
        let mut rt = rt_for(s);
        rt.state.set_image_mode(Mode::Pixelate);
        rt.state.set_obscure_strength(OBSCURE_PRESETS[2].1);
        drag(&mut rt, [150.0, 150.0], [200.0, 200.0]);
        let obsc = data(&rt.state, "img").obscure;
        assert_eq!(obsc.len(), 1);
        assert_eq!(obsc[0].kind, ObscureKind::Pixelate);
        assert_eq!(obsc[0].strength, OBSCURE_PRESETS[2].1);
        assert_eq!(rt.state.store.revision, 1, "one undo step");
    }

    #[test]
    fn alt_click_removes_the_topmost_region_of_the_mode() {
        let s = picture_state();
        let mut rt = rt_for(s);
        rt.state.set_image_mode(Mode::Blur);
        drag(&mut rt, [120.0, 120.0], [220.0, 220.0]);
        rt.frame(0.5);
        drag(&mut rt, [140.0, 140.0], [180.0, 180.0]);
        rt.frame(0.5);
        rt.state.set_image_mode(Mode::Pixelate);
        drag(&mut rt, [130.0, 130.0], [170.0, 170.0]);
        rt.frame(0.5);
        rt.state.set_image_mode(Mode::Redact);
        drag(&mut rt, [130.0, 130.0], [170.0, 170.0]);
        assert_eq!(data(&rt.state, "img").obscure.len(), 3);
        assert_eq!(data(&rt.state, "img").redact.len(), 1);
        let revision = rt.state.store.revision;

        rt.state.set_image_mode(Mode::Blur);
        rt.physical_input(rune::PhysicalInput::Modifiers(Mods {
            alt: true,
            ..Mods::default()
        }));
        click(&mut rt, [150.0, 150.0]);
        rt.physical_input(rune::PhysicalInput::Modifiers(Mods::default()));
        let img = data(&rt.state, "img");
        assert_eq!(img.obscure.len(), 2, "the topmost blur was removed");
        let blurs: Vec<_> = img
            .obscure
            .iter()
            .filter(|o| o.kind == ObscureKind::Blur)
            .collect();
        assert_eq!(blurs.len(), 1);
        assert_eq!(blurs[0].rect, [0.1, 0.1, 0.5, 0.5]);
        assert_eq!(
            img.obscure
                .iter()
                .filter(|o| o.kind == ObscureKind::Pixelate)
                .count(),
            1,
            "a pixelate region is not removed in Blur mode"
        );
        assert_eq!(
            img.redact.len(),
            1,
            "a redaction is not removed in Blur mode"
        );
        assert_eq!(
            rt.state.store.revision,
            revision + 1,
            "removing one region is one undo step"
        );
    }

    #[test]
    fn reset_clears_obscured_regions() {
        let s = picture_state();
        let mut rt = rt_for(s);
        rt.state.set_image_mode(Mode::Blur);
        drag(&mut rt, [150.0, 150.0], [200.0, 200.0]);
        rt.frame(0.5);
        rt.state.set_image_mode(Mode::Pixelate);
        drag(&mut rt, [210.0, 210.0], [260.0, 260.0]);
        rt.frame(0.5);
        assert_eq!(data(&rt.state, "img").obscure.len(), 2);
        let revision = rt.state.store.revision;
        rt.state.reset_selected_picture();
        assert!(data(&rt.state, "img").obscure.is_empty());
        assert_eq!(
            rt.state.store.revision,
            revision + 1,
            "reset is one undo step"
        );
    }

    fn icon_shape() -> crate::packs::format::PackShape {
        crate::packs::format::PackShape {
            id: "service".into(),
            name: "Service".into(),
            category: None,
            keywords: vec!["icon".into()],
            kind: crate::packs::format::ShapeType::Icon,
            size: [64.0, 64.0],
            keep_aspect: true,
            parts: vec![],
            svg: Some(
                r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64" width="64" height="64"><rect x="4" y="4" width="56" height="56" rx="8" fill="#2563eb"/><path d="M20 32h24M32 20v24" fill="none" stroke="#ffffff" stroke-width="4"/></svg>"##
                    .into(),
            ),
            label: crate::packs::format::PackLabel {
                at: crate::packs::format::LabelAt::Below,
                label_box: None,
            },
            ports: crate::packs::format::PackPorts::Preset(crate::packs::format::PortsPreset::Box),
            style: None,
            default_relation: None,
        }
    }

    fn icon_state() -> (crate::app::AppState, String, String) {
        let mut s = state();
        let shape = icon_shape();
        let elements = crate::icons::place(
            &s.assets,
            "demo",
            "1.0.0",
            &shape,
            [100.0, 100.0],
            None,
            Some("Service"),
            crate::ai::IconLook::Picture,
            &crate::icons::IconStyle::default(),
        )
        .unwrap();
        let image_id = elements[0].id.clone();
        let label_id = elements[1].id.clone();
        let mut arrow = Element::new("arrow", 0.0, 0.0);
        arrow.id = "arrow".into();
        arrow.x = 132.0;
        arrow.y = 100.0;
        arrow.w = 100.0;
        arrow.h = 0.0;
        arrow.points = vec![[0.0, 0.0], [100.0, 0.0]];
        arrow.bindings = Some(Bindings {
            start_id: Some(image_id.clone()),
            start_port: Some("e".into()),
            start_anchor: Some(Anchor::At([1.0, 0.5])),
            ..Default::default()
        });
        let mut doc = s.store.document.clone();
        doc.elements.extend(elements);
        doc.elements.push(arrow);
        s.store = crate::scene::Store::new(doc).unwrap();
        s.selected = vec![image_id.clone(), label_id.clone()];
        (s, image_id, label_id)
    }

    #[test]
    fn change_look_switches_picture_to_ink_and_back_keeping_size_label_ports_and_bindings() {
        let (mut s, image_id, label_id) = icon_state();
        s.defaults.stroke = "#111827".into();
        s.defaults.shape.width = 2.5;
        s.defaults.shape.hand = crate::scene::Hand::Sketch;
        assert!(s.can(&Command::ChangeIconLook));
        s.run(Command::ChangeIconLook, &mut rune::Tx::default());

        assert_eq!(s.store.revision, 1, "one undo step");
        let ink = element(&s, &image_id);
        assert_eq!(ink.kind, "shape");
        assert!(s.store.document.elements.iter().all(|e| e.id != label_id));
        assert_eq!((ink.x, ink.y, ink.w, ink.h), (68.0, 68.0, 64.0, 64.0));
        assert_eq!(ink.label.as_deref(), Some("Service"));
        assert_eq!(ink.style.fill_style, FillStyle::Marker);
        assert_eq!(ink.style.fill, "#2563eb80");
        assert_eq!(ink.style.stroke, "#111827");
        assert_eq!(ink.style.stroke_width, 2.5);
        assert_eq!(ink.hand, Some(crate::scene::Hand::Sketch));
        assert_eq!(ink.ports.len(), 4);
        let arrow = element(&s, "arrow");
        let binding = arrow.bindings.as_ref().unwrap();
        assert_eq!(binding.start_id.as_deref(), Some(image_id.as_str()));
        assert_eq!(binding.start_port.as_deref(), Some("e"));
        assert_eq!(binding.start_anchor, Some(Anchor::At([1.0, 0.5])));
        s.store.document.validate().unwrap();

        s.run(Command::ChangeIconLook, &mut rune::Tx::default());
        assert_eq!(s.store.revision, 2, "another single step");
        let picture = element(&s, &image_id);
        assert_eq!(picture.kind, "image");
        assert_eq!(
            (picture.x, picture.y, picture.w, picture.h),
            (68.0, 68.0, 64.0, 64.0)
        );
        assert_eq!(picture.ports.len(), 4);
        assert!(picture.group.as_deref().unwrap().starts_with("icon-"));
        let label = s
            .store
            .document
            .elements
            .iter()
            .find(|e| e.kind == "text" && e.group == picture.group)
            .expect("the label is restored as a grouped text element");
        assert_eq!(label.label.as_deref(), Some("Service"));
        let arrow = element(&s, "arrow");
        assert_eq!(
            arrow.bindings.as_ref().unwrap().start_id.as_deref(),
            Some(image_id.as_str())
        );
        s.store.document.validate().unwrap();

        // Undo returns to Ink, then to Picture, one step each.
        s.run(Command::Undo, &mut rune::Tx::default());
        assert_eq!(element(&s, &image_id).kind, "shape");
        s.run(Command::Undo, &mut rune::Tx::default());
        assert_eq!(element(&s, &image_id).kind, "image");
    }

    #[test]
    fn change_look_is_unavailable_for_a_locked_icon_or_a_plain_rectangle() {
        let (mut s, image_id, _label_id) = icon_state();
        s.selected = vec![image_id.clone()];
        s.store.document.elements[0].locked = true;
        assert!(!s.can(&Command::ChangeIconLook));
        s.store.document.elements[0].locked = false;
        let mut box_ = Element::new("rect", 0.0, 0.0);
        box_.id = "plain".into();
        s.store.document.elements.push(box_);
        s.selected = vec!["plain".into()];
        assert!(!s.can(&Command::ChangeIconLook));
    }

    #[test]
    fn right_click_change_look_is_offered_on_an_icon() {
        let (mut s, image_id, _label_id) = icon_state();
        s.selected.clear();
        let mut rt = rt_for(s);
        rt.state.open_context_menu([100.0, 100.0], [100.0, 100.0]);
        rt.frame(0.02);
        press_element(&mut rt, "context-Change look");
        assert_eq!(element(&rt.state, &image_id).kind, "shape");
    }

    #[test]
    fn stop_tracing_restores_the_opacity_and_lock_the_picture_had_before_it_was_traced() {
        let mut s = picture_state();
        s.store.document.elements[0].style.opacity = 0.8;
        // Traced the way the MCP `picture` tool traces it.
        toggle_trace(&mut s.store.document.elements[0]);
        let traced = element(&s, "img");
        assert_eq!(traced.style.opacity, TRACE_OPACITY);
        assert!(traced.locked);
        assert!(s.can(&Command::StopTracing));

        s.stop_tracing_selected();
        let back = element(&s, "img");
        assert_eq!(back.style.opacity, 0.8, "the opacity it had");
        assert!(!back.locked, "the lock it had");
        assert!(back.image.as_ref().unwrap().trace.is_none());
        assert!(!s.can(&Command::StopTracing), "nothing left to stop");
        assert_eq!(s.store.revision, 1, "stopping is one undo step");
    }

    #[test]
    fn right_click_stop_tracing_is_offered_on_a_traced_picture_and_restores_it() {
        let mut s = picture_state();
        s.store.document.elements[0].style.opacity = 0.8;
        toggle_trace(&mut s.store.document.elements[0]);
        let mut rt = rt_for(s);
        rt.state.open_context_menu([150.0, 150.0], [150.0, 150.0]);
        rt.frame(0.02);
        press_element(&mut rt, "context-Stop tracing");
        let back = element(&rt.state, "img");
        assert_eq!(back.style.opacity, 0.8);
        assert!(!back.locked);
        assert!(rt.state.context_menu.is_none(), "the menu closes");
    }

    #[test]
    fn right_click_renumber_pins_is_offered_for_a_picture_with_pins_and_renumbers_its_series() {
        let mut s = picture_state();
        let mut doc = s.store.document.clone();
        for (id, label, parent, at) in [
            ("a", "4", Some("img"), [260.0, 260.0]),
            ("b", "8", Some("img"), [290.0, 260.0]),
            ("c", "7", None, [600.0, 600.0]),
        ] {
            let mut pin = make_pin(at, 1, "#e03131");
            pin.id = id.into();
            pin.label = Some(label.into());
            pin.parent = parent.map(str::to_owned);
            doc.elements.push(pin);
        }
        doc.elements
            .push(block("box", "rect", 400.0, 400.0, 160.0, 100.0));
        s.store.document = doc;
        let mut rt = rt_for(s);
        rt.state.open_context_menu([120.0, 120.0], [120.0, 120.0]);
        rt.frame(0.02);
        press_element(&mut rt, "context-Renumber pins");
        assert_eq!(
            pin_labels(&rt.state.store.document, Some("img")),
            ["1", "2"]
        );
        assert_eq!(
            pin_labels(&rt.state.store.document, None),
            ["7"],
            "the drawing series is left alone"
        );

        // A picture with no pins, or a box, does not offer it.
        rt.state.selected = vec!["box".into()];
        rt.state.open_context_menu([450.0, 450.0], [450.0, 450.0]);
        rt.frame(0.03);
        assert!(!on_screen(&rt, "context-Renumber pins"));
    }

    #[test]
    fn a_picture_with_no_pins_is_not_offered_renumber_pins() {
        let s = picture_state();
        assert!(!s.can(&Command::RenumberPins));
    }
    #[test]
    fn pins_on_a_picture_count_on_their_own_and_renumber_from_the_menu() {
        let mut rt = rt_for(picture_state());
        rt.state.set_tool(Tool::Pin);
        for at in [[150.0, 150.0], [180.0, 150.0]] {
            click(&mut rt, at);
        }
        assert_eq!(
            pin_labels(&rt.state.store.document, Some("img")),
            ["1", "2"]
        );
        let first = rt
            .state
            .store
            .document
            .elements
            .iter()
            .find(|e| e.pin)
            .unwrap()
            .clone();
        assert_eq!(
            first.parent.as_deref(),
            Some("img"),
            "a pin on the picture belongs to it"
        );

        // Deleting pin 1 does not renumber; the next pin continues from the highest.
        rt.state.selected = vec![first.id.clone()];
        rt.state.delete_selected();
        assert_eq!(pin_labels(&rt.state.store.document, Some("img")), ["2"]);
        assert_eq!(next_pin(&rt.state.store.document, Some("img")), 3);

        rt.state.selected = vec!["img".into()];
        assert!(rt.state.can(&Command::RenumberPins));
        rt.state.renumber_pins_selected();
        assert_eq!(pin_labels(&rt.state.store.document, Some("img")), ["1"]);
    }
    #[test]
    fn a_callout_on_a_picture_is_an_arrow_bound_to_a_box_that_takes_the_note() {
        let s = picture_state();
        let mut rt = rt_for(s);
        rt.state.set_tool(Tool::Callout);
        drag(&mut rt, [150.0, 150.0], [400.0, 300.0]);
        let doc = rt.state.store.document.clone();
        let arrow = doc.elements.iter().find(|e| e.kind == "arrow").unwrap();
        let boxed = doc.elements.iter().find(|e| e.kind == "rect").unwrap();
        let bindings = arrow.bindings.clone().unwrap();
        assert_eq!(arrow.style.arrow_start, Some(Arrowhead::Dot), "a start dot");
        assert_eq!(bindings.end_id.as_deref(), Some(boxed.id.as_str()));
        assert_eq!(
            bindings.start_id.as_deref(),
            Some("img"),
            "it starts on the picture"
        );
        assert_eq!(bindings.start_anchor, Some(Anchor::Spot([0.25, 0.25])));
        assert_eq!(arrow.parent.as_deref(), Some("img"));
        assert_eq!(boxed.parent.as_deref(), Some("img"));
        assert!(arrow.group.is_some() && arrow.group == boxed.group);
        assert_eq!(boxed.style.corner_radius, 12.0);
        assert_eq!(rt.state.edit_id.as_deref(), Some(boxed.id.as_str()));
        assert!(
            rt.state.modal == Modal::Text,
            "inline editing has started in the box"
        );
        assert_eq!(
            rt.state.tool,
            Tool::Callout,
            "the tool stays for the next callout"
        );
    }

    #[test]
    fn a_callout_on_a_picture_still_points_at_its_spot_after_a_crop() {
        let mut s = picture_state();
        s.finish_callout([150.0, 150.0], [400.0, 300.0]);
        s.modal = Modal::None;
        let arrow = |s: &crate::app::AppState| {
            let doc = &s.store.document;
            let arrow = doc.elements.iter().find(|e| e.kind == "arrow").unwrap();
            geometry::arrow_points(doc, arrow)[0]
        };
        let before = arrow(&s);
        assert!((before[0] - 150.0).abs() < 0.01 && (before[1] - 150.0).abs() < 0.01);
        // Crop to world 120..300, which keeps the spot at 150,150 inside the picture.
        let mut doc = s.store.document.clone();
        let img = doc.elements.iter_mut().find(|e| e.id == "img").unwrap();
        crop_to(img, [120.0, 120.0, 300.0, 300.0]);
        s.store.document = doc;
        let after = arrow(&s);
        assert!(
            (after[0] - before[0]).abs() < 0.01 && (after[1] - before[1]).abs() < 0.01,
            "{after:?} is not where {before:?} was"
        );
    }
    #[test]
    fn a_note_still_being_typed_is_in_the_export_once_settled() {
        let mut rt = rt_for(picture_state());
        rt.state.set_tool(Tool::Callout);
        drag(&mut rt, [150.0, 150.0], [400.0, 300.0]);
        // Typed, but not yet committed by a press outside the box.
        rt.state.edit.text = "Pays here".into();
        assert!(
            rt.state
                .store
                .document
                .elements
                .iter()
                .all(|e| e.label.as_deref() != Some("Pays here")),
            "the note lives in the editor until it is committed"
        );
        // Save, export and Copy as PNG all settle the note first.
        rt.state.settle_text();
        assert!(rt.state.modal == Modal::None, "the editor is closed");
        let doc = rt.state.store.document.clone();
        assert!(
            doc.elements
                .iter()
                .any(|e| e.label.as_deref() == Some("Pays here")),
            "the note is in the document"
        );
        let svg = crate::export::svg(
            &doc,
            &crate::export::Options {
                viewport: &doc.viewport,
                size: [800.0, 600.0],
                dark: false,
                paper: None,
                only: None,
                assets: &[],
                mine: None,
            },
        );
        assert!(svg.contains("Pays here"), "the note is in the export");
    }
    /// A plain element of `kind` with its top left corner at (x, y) and size (w, h).
    fn block(id: &str, kind: &str, x: f32, y: f32, w: f32, h: f32) -> Element {
        let mut e = Element::new(kind, 0.0, 0.0);
        (e.id, e.x, e.y, e.w, e.h) = (id.into(), x, y, w, h);
        e
    }

    /// A press and a release on one point: a click.
    fn click(rt: &mut rune::Runtime<crate::app::AppState>, at: [f32; 2]) {
        rt.pointer_down(at[0], at[1]);
        rt.frame(0.01);
        rt.pointer_up(at[0], at[1]);
        rt.frame(0.02);
    }

    /// The labels of the pins in `series` (a picture id, or None for the drawing series), in
    /// document order.
    fn pin_labels(doc: &Document, series: Option<&str>) -> Vec<String> {
        let pictures = picture_ids(doc);
        doc.elements
            .iter()
            .filter(|e| e.pin && series_of(&pictures, e) == series)
            .filter_map(|e| e.label.clone())
            .collect()
    }

    #[test]
    fn pins_on_the_blank_canvas_have_no_parent_and_number_from_one() {
        let mut rt = rt_for(picture_state());
        rt.state.set_tool(Tool::Pin);
        for at in [[450.0, 520.0], [500.0, 520.0], [550.0, 520.0]] {
            click(&mut rt, at);
        }
        let doc = rt.state.store.document.clone();
        assert_eq!(pin_labels(&doc, None), ["1", "2", "3"]);
        assert!(
            doc.elements
                .iter()
                .filter(|e| e.pin)
                .all(|e| e.parent.is_none())
        );
        assert_eq!(rt.state.store.revision, 3, "one undo step per pin");
        assert_eq!(rt.state.tool, Tool::Pin, "the tool stays for the next pin");

        // A pin pressed on the picture belongs to it.
        click(&mut rt, [150.0, 150.0]);
        assert_eq!(
            pin_labels(&rt.state.store.document, Some("img")),
            ["1"],
            "the picture is a host"
        );
    }

    #[test]
    fn pins_on_shapes_and_cards_belong_to_them_and_share_the_drawing_series() {
        let mut s = state();
        let mut doc = s.store.document.clone();
        doc.elements
            .push(block("box", "rect", 400.0, 400.0, 160.0, 100.0));
        doc.elements
            .push(block("code", "code", 100.0, 400.0, 200.0, 100.0));
        doc.elements
            .push(block("table", "table", 600.0, 100.0, 160.0, 100.0));
        doc.elements
            .push(block("lane", "lane", 400.0, 600.0, 300.0, 120.0));
        s.store.document = doc;
        for at in [
            [480.0, 450.0],
            [200.0, 450.0],
            [480.0, 430.0],
            [680.0, 150.0],
            [550.0, 660.0],
            [50.0, 700.0],
        ] {
            s.finish_pin(at, at);
        }
        let doc = &s.store.document;
        let placed: Vec<(String, Option<String>)> = doc
            .elements
            .iter()
            .filter(|e| e.pin)
            .map(|e| (e.label.clone().unwrap_or_default(), e.parent.clone()))
            .collect();
        assert_eq!(
            placed,
            [
                ("1".into(), Some("box".into())),
                ("2".into(), Some("code".into())),
                ("3".into(), Some("box".into())),
                ("4".into(), Some("table".into())),
                ("5".into(), Some("lane".into())),
                ("6".into(), None),
            ]
        );
        assert_eq!(pin_labels(doc, None), ["1", "2", "3", "4", "5", "6"]);
        assert_eq!(next_pin(doc, None), 7);
    }

    /// A bar chart with two data points, at (x, y).
    fn chart(id: &str, x: f32, y: f32) -> Element {
        let mut e = Element::new("chart", x, y);
        e.id = id.into();
        (e.w, e.h) = (640.0, 420.0);
        e.chart = Some(crate::scene::ChartData {
            text: "chart bar
data
Q,A
q1,50
q2,80
"
            .into(),
            reveal: None,
        });
        e
    }

    #[test]
    fn a_pin_placed_on_a_data_point_snaps_to_it_and_keeps_a_binding() {
        let mut s = state();
        let mut doc = s.store.document.clone();
        doc.elements.push(chart("sales", 100.0, 100.0));
        s.store.document = doc;
        let spot =
            crate::chart::mark_point(&s.store.document.elements[0], "q2").expect("q2 is shown");
        s.finish_pin(spot, spot);
        let pin = s
            .store
            .document
            .elements
            .iter()
            .find(|e| e.pin)
            .expect("a pin");
        assert_eq!(pin.parent.as_deref(), Some("sales"));
        let centre = [pin.x + pin.w / 2.0, pin.y + pin.h / 2.0];
        assert!(
            (centre[0] - spot[0]).hypot(centre[1] - spot[1]) < 0.01,
            "{centre:?} is not on {spot:?}"
        );
        let binding = pin.bindings.as_ref().expect("a binding to the mark");
        assert_eq!(binding.start_id.as_deref(), Some("sales"));
        assert_eq!(
            binding.start_anchor,
            Some(crate::scene::Anchor::Mark("q2".into()))
        );
    }

    #[test]
    fn a_pin_placed_away_from_any_data_point_has_no_binding() {
        let mut s = state();
        let mut doc = s.store.document.clone();
        doc.elements.push(chart("sales", 100.0, 100.0));
        s.store.document = doc;
        // The middle of the chart's box, far from either bar.
        s.finish_pin([420.0, 120.0], [420.0, 120.0]);
        let pin = s
            .store
            .document
            .elements
            .iter()
            .find(|e| e.pin)
            .expect("a pin");
        assert_eq!(pin.parent.as_deref(), Some("sales"));
        assert!(pin.bindings.is_none());
    }

    #[test]
    fn dragging_a_bound_pin_frees_it_from_its_mark_and_moves_it() {
        let mut s = state();
        let mut doc = s.store.document.clone();
        // Centred well inside the test window, clear of the toolbars.
        doc.elements.push(chart("sales", 600.0, 450.0));
        s.store.document = doc;
        let spot =
            crate::chart::mark_point(&s.store.document.elements[0], "q2").expect("q2 is shown");
        s.finish_pin(spot, spot);
        let pin_id = s
            .store
            .document
            .elements
            .iter()
            .find(|e| e.pin)
            .unwrap()
            .id
            .clone();
        s.selected = vec![pin_id.clone()];
        let mut rt = rt_for(s);
        let to = [spot[0] + 40.0, spot[1] + 25.0];
        drag(&mut rt, spot, to);
        let doc = rt.state.store.document.clone();
        let pin = doc.elements.iter().find(|e| e.id == pin_id).unwrap();
        assert!(
            pin.bindings.is_none(),
            "dragging the pin itself frees it from the mark"
        );
        let centre = [pin.x + pin.w / 2.0, pin.y + pin.h / 2.0];
        assert!(
            (centre[0] - to[0]).hypot(centre[1] - to[1]) < 0.5,
            "{centre:?} is not at {to:?}"
        );
    }

    #[test]
    fn dragging_the_chart_keeps_a_bound_pin_on_its_mark() {
        let mut s = state();
        let mut doc = s.store.document.clone();
        doc.elements.push(chart("sales", 600.0, 450.0));
        s.store.document = doc;
        let spot =
            crate::chart::mark_point(&s.store.document.elements[0], "q2").expect("q2 is shown");
        s.finish_pin(spot, spot);
        s.selected = vec!["sales".into()];
        let mut rt = rt_for(s);
        // A click well inside the chart's box but clear of any bar or the pin.
        drag(&mut rt, [900.0, 620.0], [940.0, 650.0]);
        let doc = rt.state.store.document.clone();
        let pin = doc.elements.iter().find(|e| e.pin).unwrap();
        assert!(
            pin.bindings.is_some(),
            "moving the chart is not moving the pin itself"
        );
        let chart = doc.elements.iter().find(|e| e.id == "sales").unwrap();
        let moved_spot = crate::chart::mark_point(chart, "q2").expect("q2 is shown");
        let centre = [pin.x + pin.w / 2.0, pin.y + pin.h / 2.0];
        assert!(
            (centre[0] - moved_spot[0]).hypot(centre[1] - moved_spot[1]) < 0.01,
            "{centre:?} is not on {moved_spot:?}"
        );
    }

    #[test]
    fn pins_on_two_pictures_count_separately_from_the_drawing() {
        let mut s = state();
        let mut doc = s.store.document.clone();
        doc.elements
            .push(picture("img1", 100.0, 100.0, 200.0, 200.0));
        doc.elements
            .push(picture("img2", 500.0, 100.0, 200.0, 200.0));
        doc.elements
            .push(block("box", "rect", 400.0, 400.0, 160.0, 100.0));
        s.store.document = doc;
        for at in [
            [150.0, 150.0],
            [550.0, 150.0],
            [480.0, 450.0],
            [160.0, 160.0],
            [50.0, 700.0],
        ] {
            s.finish_pin(at, at);
        }
        let doc = &s.store.document;
        assert_eq!(pin_labels(doc, Some("img1")), ["1", "2"]);
        assert_eq!(pin_labels(doc, Some("img2")), ["1"]);
        assert_eq!(
            pin_labels(doc, None),
            ["1", "2"],
            "the box and the canvas share one series"
        );
    }

    #[test]
    fn pin_host_passes_over_arrows_text_and_pins() {
        let mut doc = Document::default();
        doc.elements
            .push(block("box", "rect", 400.0, 400.0, 160.0, 100.0));
        let mut arrow = block("arrow", "arrow", 400.0, 450.0, 160.0, 0.0);
        arrow.points = vec![[0.0, 0.0], [160.0, 0.0]];
        doc.elements.push(arrow);
        let mut note = block("note", "text", 400.0, 440.0, 160.0, 20.0);
        note.label = Some("Hi".into());
        doc.elements.push(note);
        let mut pin = make_pin([480.0, 450.0], 1, "#e03131");
        pin.parent = Some("box".into());
        doc.elements.push(pin);
        assert_eq!(pin_host(&doc, [480.0, 450.0]).as_deref(), Some("box"));
        assert_eq!(pin_host(&doc, [50.0, 50.0]), None, "the blank canvas");

        let mut loose = Document::default();
        loose
            .elements
            .push(block("note", "text", 400.0, 440.0, 160.0, 20.0));
        assert_eq!(
            pin_host(&loose, [480.0, 450.0]),
            None,
            "text alone hosts nothing"
        );
    }

    #[test]
    fn moving_a_host_moves_its_pins_and_one_undo_restores_both() {
        let mut s = state();
        let mut doc = s.store.document.clone();
        doc.elements
            .push(block("box", "rect", 400.0, 400.0, 160.0, 100.0));
        s.store.document = doc;
        s.finish_pin([420.0, 420.0], [420.0, 420.0]);
        s.finish_pin([540.0, 480.0], [540.0, 480.0]);
        s.selected = vec!["box".into()];
        let revision = s.store.revision;
        let mut rt = rt_for(s);
        drag(&mut rt, [470.0, 460.0], [530.0, 490.0]);
        let doc = rt.state.store.document.clone();
        let at = |id: &str| {
            let e = doc.elements.iter().find(|e| e.id == id).unwrap();
            [e.x, e.y]
        };
        assert_eq!(at("box"), [460.0, 430.0]);
        let moved: Vec<[f32; 2]> = doc
            .elements
            .iter()
            .filter(|e| e.pin)
            .map(|e| [e.x, e.y])
            .collect();
        assert_eq!(
            moved,
            [[464.0, 434.0], [584.0, 494.0]],
            "the pins moved with it"
        );
        assert_eq!(
            rt.state.store.revision,
            revision + 1,
            "one undo step for the move"
        );
    }

    #[test]
    fn deleting_a_host_deletes_its_pins_and_their_notes_and_nothing_else() {
        let mut doc = Document::default();
        doc.elements
            .push(block("box", "rect", 400.0, 400.0, 160.0, 100.0));
        doc.elements
            .push(block("other", "rect", 100.0, 400.0, 160.0, 100.0));
        let mut pin = make_pin([420.0, 420.0], 1, "#e03131");
        pin.id = "pin".into();
        pin.parent = Some("box".into());
        pin.group = Some("grp_note".into());
        doc.elements.push(pin);
        let mut note = block("note", "text", 442.0, 408.0, 240.0, 20.0);
        note.label = Some("Login fails".into());
        note.group = Some("grp_note".into());
        note.parent = Some("box".into());
        doc.elements.push(note);
        let mut other_pin = make_pin([120.0, 420.0], 1, "#e03131");
        other_pin.id = "other_pin".into();
        other_pin.parent = Some("other".into());
        doc.elements.push(other_pin);
        let mut s = state();
        s.store.document = doc;
        s.selected = vec!["box".into()];
        s.delete_selected();
        let ids: Vec<&str> = s
            .store
            .document
            .elements
            .iter()
            .map(|e| e.id.as_str())
            .collect();
        assert_eq!(ids, ["other", "other_pin"]);
        s.store.undo();
        assert_eq!(
            s.store.document.elements.len(),
            5,
            "one undo brings them all back"
        );
    }

    #[test]
    fn a_legacy_step_counts_as_a_pin_and_an_unflagged_ellipse_does_not() {
        let mut doc = Document::default();
        doc.elements
            .push(picture("img", 100.0, 100.0, 200.0, 200.0));
        let mut step = block("step", "ellipse", 100.0, 100.0, 32.0, 32.0);
        step.label = Some("2".into());
        step.parent = Some("img".into());
        doc.elements.push(step);
        let mut stray = block("stray", "ellipse", 400.0, 400.0, 32.0, 32.0);
        stray.label = Some("3".into());
        stray.parent = Some("box".into());
        doc.elements.push(stray);
        assert_eq!(next_pin(&doc, Some("img")), 3, "the legacy step is a pin");
        assert_eq!(next_pin(&doc, None), 1, "an unflagged ellipse is not");
        assert_eq!(pin_number(&doc, &doc.elements[1]), Some(2));
        assert_eq!(pin_number(&doc, &doc.elements[2]), None);
    }

    #[test]
    fn renumber_pins_acts_on_the_series_of_selected_pins_or_on_all_of_them() {
        let mut doc = Document::default();
        doc.elements
            .push(picture("img", 100.0, 100.0, 200.0, 200.0));
        doc.elements
            .push(block("box", "rect", 400.0, 400.0, 160.0, 100.0));
        for (id, label, parent) in [
            ("a", "5", Some("box")),
            ("b", "9", Some("box")),
            ("c", "7", None),
            ("d", "4", Some("img")),
            ("e", "8", Some("img")),
        ] {
            let mut pin = make_pin([420.0, 420.0], 1, "#e03131");
            pin.label = Some(label.into());
            pin.parent = parent.map(str::to_owned);
            pin.id = id.into();
            doc.elements.push(pin);
        }
        let mut s = state();
        s.store.document = doc;
        // The selected pin is in the drawing series: the drawing series is renumbered, in order.
        s.selected = vec!["c".into()];
        s.renumber_pins_selected();
        assert_eq!(pin_labels(&s.store.document, None), ["1", "2", "3"]);
        assert_eq!(
            pin_labels(&s.store.document, Some("img")),
            ["4", "8"],
            "the picture's series is left alone"
        );
        assert_eq!(s.store.revision, 1, "one undo step");

        // Nothing selected: every series is renumbered.
        s.selected.clear();
        s.renumber_pins_selected();
        assert_eq!(pin_labels(&s.store.document, Some("img")), ["1", "2"]);
        assert_eq!(s.store.revision, 2);
    }

    #[test]
    fn the_pin_key_selects_the_tool_and_escape_returns_to_the_pointer() {
        let mut rt = rt_for(picture_state());
        rt.key(KeyEvent {
            key: Key::Text("n".into()),
            mods: Mods::default(),
        });
        rt.frame(0.03);
        assert_eq!(rt.state.tool, Tool::Pin);
        rt.key(KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        });
        rt.frame(0.04);
        assert_eq!(rt.state.tool, Tool::Select);
    }

    #[test]
    fn duplicating_a_host_with_its_pins_continues_the_series_on_the_copy() {
        let mut s = state();
        let mut doc = s.store.document.clone();
        doc.elements
            .push(block("box", "rect", 400.0, 400.0, 160.0, 100.0));
        s.store.document = doc;
        s.finish_pin([420.0, 420.0], [420.0, 420.0]);
        s.finish_pin([480.0, 450.0], [480.0, 450.0]);
        let originals: Vec<String> = s
            .store
            .document
            .elements
            .iter()
            .map(|e| e.id.clone())
            .collect();
        s.selected = originals.clone();
        s.duplicate_selected();
        let doc = &s.store.document;
        let copy = doc
            .elements
            .iter()
            .find(|e| e.kind == "rect" && !originals.contains(&e.id))
            .unwrap();
        let on_copy: Vec<String> = doc
            .elements
            .iter()
            .filter(|e| e.pin && e.parent.as_deref() == Some(copy.id.as_str()))
            .filter_map(|e| e.label.clone())
            .collect();
        assert_eq!(
            on_copy,
            ["3", "4"],
            "the copy's pins continue the drawing series"
        );
        assert_eq!(pin_labels(doc, None), ["1", "2", "3", "4"]);
    }

    #[test]
    fn a_redacted_picture_exports_without_the_pixels_under_the_redaction() {
        let dir =
            std::env::temp_dir().join(format!("crtalo-redact-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        let name = format!("sha256-{}.png", "a".repeat(64));
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            100,
            100,
            image::Rgba([200, 30, 30, 255]),
        ))
        .write_to(&mut bytes, image::ImageFormat::Png)
        .unwrap();
        std::fs::write(dir.join(&name), bytes.into_inner()).unwrap();

        let mut e = Element::new("image", 0.0, 0.0);
        (e.x, e.y, e.w, e.h) = (0.0, 0.0, 100.0, 100.0);
        e.image = Some(ImageData {
            asset: name,
            natural: [100.0, 100.0],
            redact: vec![[0.0, 0.0, 0.5, 1.0]],
            ..ImageData::default()
        });
        let mut doc = Document::default();
        doc.elements.push(e);
        let viewport = crate::scene::Viewport::default();
        let text = crate::export::svg(
            &doc,
            &crate::export::Options {
                viewport: &viewport,
                size: [100.0, 100.0],
                dark: false,
                paper: None,
                only: None,
                assets: std::slice::from_ref(&dir),
                mine: None,
            },
        );
        let _ = std::fs::remove_dir_all(&dir);
        let encoded = text
            .split("data:image/png;base64,")
            .nth(1)
            .and_then(|rest| rest.split('\'').next())
            .expect("the picture is embedded");
        let exported = image::load_from_memory(
            &base64::Engine::decode(&base64::engine::general_purpose::STANDARD, encoded).unwrap(),
        )
        .unwrap()
        .to_rgba8();
        assert_eq!(
            exported.get_pixel(10, 50).0,
            [0, 0, 0, 255],
            "the redacted half is gone"
        );
        assert_eq!(
            exported.get_pixel(90, 50).0,
            [200, 30, 30, 255],
            "the rest is kept"
        );
    }

    /// A callout drag from `from` to `to` with the Callout tool.
    fn callout_drag(rt: &mut rune::Runtime<crate::app::AppState>, from: [f32; 2], to: [f32; 2]) {
        rt.state.set_tool(Tool::Callout);
        drag(rt, from, to);
        rt.state.modal = Modal::None;
    }

    /// The rectangle `box` at 400,400 of 160x100, and a picture `shot` at 500,100 of 200x200.
    fn box_and_shot() -> crate::app::AppState {
        let mut s = state();
        let mut doc = s.store.document.clone();
        doc.elements
            .push(block("box", "rect", 400.0, 400.0, 160.0, 100.0));
        doc.elements
            .push(picture("shot", 500.0, 100.0, 200.0, 200.0));
        s.store.document = doc;
        s
    }

    #[test]
    fn a_callout_from_a_shape_binds_its_start_and_makes_a_note_beside_it_in_one_step() {
        let mut s = state();
        let mut doc = s.store.document.clone();
        doc.elements
            .push(block("box", "rect", 400.0, 400.0, 160.0, 100.0));
        s.store.document = doc;
        let revision = s.store.revision;
        let mut rt = rt_for(s);
        callout_drag(&mut rt, [420.0, 420.0], [720.0, 300.0]);
        let doc = rt.state.store.document.clone();
        let arrow = doc.elements.iter().find(|e| e.kind == "arrow").unwrap();
        let note = doc
            .elements
            .iter()
            .find(|e| e.kind == "rect" && e.id != "box")
            .unwrap();
        let bindings = arrow.bindings.clone().unwrap();
        assert_eq!(bindings.start_id.as_deref(), Some("box"));
        assert_eq!(arrow.style.arrow_start, Some(Arrowhead::Dot), "a start dot");
        assert_eq!(bindings.start_anchor, Some(Anchor::At([0.125, 0.2])));
        assert_eq!(bindings.end_id.as_deref(), Some(note.id.as_str()));
        assert_eq!(arrow.parent.as_deref(), Some("box"));
        assert_eq!(note.parent.as_deref(), Some("box"));
        assert!(arrow.group.is_some() && arrow.group == note.group);
        assert_eq!(rt.state.store.revision, revision + 1, "one undo step");
        assert_eq!(
            rt.state.tool,
            Tool::Callout,
            "the tool stays for the next callout"
        );
    }

    #[test]
    fn a_callout_released_on_another_picture_binds_to_it_and_opens_no_note() {
        let mut s = state();
        let mut doc = s.store.document.clone();
        doc.elements
            .push(picture("img", 100.0, 100.0, 200.0, 200.0));
        doc.elements
            .push(picture("shot", 400.0, 100.0, 200.0, 200.0));
        s.store.document = doc;
        let before = s.store.document.elements.len();
        let mut rt = rt_for(s);
        callout_drag(&mut rt, [150.0, 150.0], [450.0, 200.0]);
        let doc = rt.state.store.document.clone();
        assert_eq!(doc.elements.len(), before + 1, "only the arrow is new");
        let arrow = doc.elements.iter().find(|e| e.kind == "arrow").unwrap();
        let bindings = arrow.bindings.clone().unwrap();
        assert_eq!(bindings.end_id.as_deref(), Some("shot"));
        assert_eq!(bindings.start_id.as_deref(), Some("img"));
        assert_eq!(bindings.start_anchor, Some(Anchor::Spot([0.25, 0.25])));
        assert!(rt.state.modal != Modal::Text, "no note is typed");
    }

    #[test]
    fn a_callout_from_the_blank_canvas_starts_loose_and_has_no_parent() {
        let mut rt = rt_for(state());
        // Start on empty canvas, below the File and image controls.
        callout_drag(&mut rt, [50.0, 150.0], [300.0, 250.0]);
        let doc = rt.state.store.document.clone();
        let arrow = doc.elements.iter().find(|e| e.kind == "arrow").unwrap();
        let bindings = arrow.bindings.clone().unwrap();
        assert!(bindings.start_id.is_none() && bindings.start_anchor.is_none());
        assert!(arrow.parent.is_none());
        let note = doc.elements.iter().find(|e| e.kind == "rect").unwrap();
        assert!(note.parent.is_none());
        assert_eq!(bindings.end_id.as_deref(), Some(note.id.as_str()));
    }

    /// The note box the last callout drew: the rectangle that is not `box`.
    fn callout_note(s: &crate::app::AppState) -> Element {
        s.store
            .document
            .elements
            .iter()
            .find(|e| e.kind == "rect" && e.id != "box")
            .unwrap()
            .clone()
    }

    /// The arrow the last callout drew.
    fn callout_arrow(s: &crate::app::AppState) -> Element {
        s.store
            .document
            .elements
            .iter()
            .find(|e| e.kind == "arrow")
            .unwrap()
            .clone()
    }

    #[test]
    fn a_callout_note_on_the_canvas_has_no_fill_and_no_text_colour() {
        let mut s = box_and_shot();
        s.finish_callout([420.0, 420.0], [720.0, 300.0]);
        let note = callout_note(&s);
        assert_eq!(note.style.fill_style, FillStyle::None, "no fill");
        assert_eq!(
            note.style.fill, "#ffffff",
            "the colour kept for when fill is on"
        );
        assert_eq!(note.style.text_color, None, "the theme's text colour");
        assert_eq!(note.style.stroke, "auto", "the theme's outline");
    }

    #[test]
    fn a_callout_note_is_outlined_in_the_same_colour_as_its_arrow() {
        let mut s = box_and_shot();
        s.defaults.stroke = "#e03131".into();
        s.finish_callout([420.0, 420.0], [720.0, 300.0]);
        let note = callout_note(&s);
        let arrow = s
            .store
            .document
            .elements
            .iter()
            .find(|e| e.kind == "arrow")
            .expect("the callout's arrow");
        assert_eq!(note.style.stroke, "#e03131");
        assert_eq!(note.style.stroke, arrow.style.stroke, "box and arrow match");
        assert_eq!(note.style.text_color, None, "the text stays the theme's");
    }

    #[test]
    fn a_callout_label_is_white_on_dark_paper_and_dark_on_light_paper() {
        use crate::render::Theme;
        let mut s = box_and_shot();
        s.finish_callout([420.0, 420.0], [720.0, 300.0]);
        let note = callout_note(&s);
        let on_dark = Theme::on_paper(Some("#18161f"), true).label(&note);
        let on_light = Theme::on_paper(Some("#f9f8fd"), false).label(&note);
        assert!(on_dark.luminance() > 0.5, "white text on dark paper");
        assert!(on_light.luminance() < 0.5, "dark text on light paper");
        assert_eq!(
            Theme::on_paper(None, true).label(&note),
            on_dark,
            "auto paper, dark"
        );
        assert_eq!(
            Theme::on_paper(None, false).label(&note),
            on_light,
            "auto paper, light"
        );
    }

    #[test]
    fn a_callout_note_on_a_picture_gets_the_paper_fill_so_its_text_reads_over_it() {
        let mut s = state();
        let mut doc = s.store.document.clone();
        doc.elements
            .push(picture("img", 100.0, 100.0, 200.0, 200.0));
        s.store.document = doc;
        // The release lands on the picture the callout starts on, so no element is its target and
        // the note box opens over the picture.
        s.finish_callout([150.0, 150.0], [250.0, 250.0]);
        let note = callout_note(&s);
        assert_eq!(note.style.fill_style, FillStyle::Solid, "a solid fill");
        assert_eq!(
            note.style.fill, "auto",
            "the paper is unset, so the theme's surface"
        );
        assert_eq!(note.style.text_color, None);

        let mut s = state();
        let mut doc = s.store.document.clone();
        doc.meta.paper = Some("#fbf8f1".into());
        doc.elements
            .push(picture("img", 100.0, 100.0, 200.0, 200.0));
        s.store.document = doc;
        s.finish_callout([150.0, 150.0], [250.0, 250.0]);
        let note = callout_note(&s);
        assert_eq!(note.style.fill, "#fbf8f1", "the drawing's paper");
    }

    #[test]
    fn after_the_pen_width_changes_a_callout_keeps_the_connector_width() {
        let mut s = box_and_shot();
        s.defaults.width = 16.0;
        s.finish_callout([420.0, 420.0], [720.0, 300.0]);
        assert_eq!(callout_arrow(&s).style.stroke_width, 1.5, "the arrow");
        assert_eq!(callout_note(&s).style.stroke_width, 1.5, "the box outline");
    }

    /// The top left corner of the first note box (a rectangle that is not `box`).
    fn s_note_at(s: &crate::app::AppState) -> [f32; 2] {
        let note = s
            .store
            .document
            .elements
            .iter()
            .find(|e| e.kind == "rect" && e.id != "box")
            .unwrap();
        [note.x, note.y]
    }

    #[test]
    fn moving_the_host_moves_its_callout_start_and_note_with_it() {
        let mut s = state();
        let mut doc = s.store.document.clone();
        doc.elements
            .push(block("box", "rect", 400.0, 400.0, 160.0, 100.0));
        s.store.document = doc;
        s.finish_callout([420.0, 420.0], [720.0, 300.0]);
        s.modal = Modal::None;
        s.selected = vec!["box".into()];
        assert_eq!(s_note_at(&s), [630.0, 272.0], "the note before the move");
        let mut rt = rt_for(s);
        drag(&mut rt, [470.0, 460.0], [530.0, 490.0]);
        let doc = rt.state.store.document.clone();
        let host = doc.elements.iter().find(|e| e.id == "box").unwrap();
        assert_eq!([host.x, host.y], [460.0, 430.0], "the box moved");
        let note = doc
            .elements
            .iter()
            .find(|e| e.kind == "rect" && e.id != "box")
            .unwrap();
        assert_eq!(
            [note.x, note.y],
            [690.0, 302.0],
            "the note moved with the box"
        );
        let arrow = doc.elements.iter().find(|e| e.kind == "arrow").unwrap();
        let start = geometry::arrow_points(&doc, arrow)[0];
        assert!(
            (start[0] - 480.0).abs() < 0.01 && (start[1] - 450.0).abs() < 0.01,
            "the arrow starts where it did on the box"
        );
    }

    #[test]
    fn deleting_a_host_deletes_its_callouts_and_notes_but_not_what_they_point_at() {
        let mut s = box_and_shot();
        s.finish_callout([420.0, 420.0], [720.0, 300.0]);
        s.finish_callout([420.0, 420.0], [600.0, 200.0]);
        s.modal = Modal::None;
        assert_eq!(
            s.store.document.elements.len(),
            5,
            "box, shot, two arrows, one note"
        );
        s.selected = vec!["box".into()];
        s.delete_selected();
        let ids: Vec<&str> = s
            .store
            .document
            .elements
            .iter()
            .map(|e| e.id.as_str())
            .collect();
        assert_eq!(
            ids,
            ["shot"],
            "the picture the second callout pointed at stays"
        );
    }

    #[test]
    fn callout_anchor_picks_a_spot_line_row_or_fraction_for_each_kind_of_host() {
        use crate::scene::{CodeData, TableData};
        let doc = Document::default();
        let img = picture("img", 100.0, 100.0, 200.0, 200.0);
        assert_eq!(
            callout_anchor(&doc, &img, [200.0, 300.0]),
            Some(Anchor::Spot([0.5, 1.0]))
        );
        let mut code = block("code", "code", 100.0, 100.0, 300.0, 200.0);
        code.code = Some(CodeData {
            text: "a\nb\nc\nd".into(),
            ..CodeData::default()
        });
        let layout = geometry::code_layout(&code).unwrap();
        let on_line_two = [150.0, layout.top + 1.5 * layout.line_height];
        assert_eq!(
            callout_anchor(&doc, &code, on_line_two),
            Some(Anchor::Line(2))
        );
        let mut table = block("table", "table", 100.0, 400.0, 300.0, 120.0);
        table.table = Some(TableData {
            rows: vec![vec!["h".into()], vec!["one".into()], vec!["two".into()]],
            header: true,
            row_ids: Vec::new(),
        });
        let rows = geometry::table_layout(&table).unwrap().rows;
        let in_row_two = [150.0, (rows[2] + rows[3]) / 2.0];
        assert_eq!(
            callout_anchor(&doc, &table, in_row_two),
            Some(Anchor::Row(2))
        );
        let rect = block("box", "rect", 400.0, 400.0, 160.0, 100.0);
        assert_eq!(
            callout_anchor(&doc, &rect, [480.0, 450.0]),
            Some(Anchor::At([0.5, 0.5]))
        );
        let timeline = block("tl", "timeline", 100.0, 100.0, 400.0, 200.0);
        assert_eq!(
            callout_anchor(&doc, &timeline, [300.0, 200.0]),
            Some(Anchor::At([0.5, 0.5]))
        );
    }

    #[test]
    fn a_callout_released_near_a_milestone_starts_on_it_and_elsewhere_on_the_box() {
        use crate::scene::TimelineData;
        let mut life = block("life", "timeline", 100.0, 100.0, 700.0, 620.0);
        life.timeline = Some(TimelineData {
            text: crate::timeline::MILESTONE_EXAMPLE.into(),
            until: None,
        });
        let doc = Document::default();
        let job = crate::timeline::final_mark_point(&life, "job").expect("the job milestone");
        assert_eq!(
            callout_anchor(&doc, &life, [job[0] + 5.0, job[1] - 3.0]),
            Some(Anchor::Mark("job".into()))
        );
        let far = [400.0, 400.0];
        assert!(crate::timeline::nearest_mark(&life, far, 24.0).is_none());
        assert!(matches!(
            callout_anchor(&doc, &life, far),
            Some(Anchor::At(_))
        ));
    }
}

#[cfg(test)]
mod pin_note_tests {
    use super::*;
    use crate::app::AppState;
    use crate::app::Modal;
    use crate::app::command::Command;
    use crate::app::tests::state;
    use rune::TextEdit;

    /// A box with a numbered pin (2) on it, the pin selected and no note yet.
    fn with_pin() -> AppState {
        let mut s = state();
        let mut doc = s.store.document.clone();
        let mut box_ = Element::new("rect", 400.0, 400.0);
        (box_.id, box_.w, box_.h) = ("box".into(), 160.0, 100.0);
        doc.elements.push(box_);
        let mut pin = make_pin([420.0, 420.0], 2, "#e03131");
        pin.id = "pin".into();
        pin.parent = Some("box".into());
        doc.elements.push(pin);
        s.store.document = doc;
        s.selected = vec!["pin".into()];
        s
    }

    fn notes(s: &AppState) -> Vec<Element> {
        s.store
            .document
            .elements
            .iter()
            .filter(|e| e.kind == "text")
            .cloned()
            .collect()
    }

    #[test]
    fn editing_a_pin_without_a_note_adds_one_in_its_group_and_keeps_the_pin() {
        let mut s = with_pin();
        let start = s.store.revision;
        s.edit_pin_note();
        assert!(matches!(s.modal, Modal::Text));
        let all = notes(&s);
        assert_eq!(all.len(), 1);
        let note = &all[0];
        assert_eq!(note.group.as_deref(), Some("grp_pin"));
        assert_eq!(note.parent.as_deref(), Some("box"), "same host as the pin");
        assert_eq!(s.edit_id.as_deref(), Some(note.id.as_str()));
        let pin = s
            .store
            .document
            .elements
            .iter()
            .find(|e| e.id == "pin")
            .unwrap();
        assert_eq!(pin.label.as_deref(), Some("2"), "number kept");
        assert_eq!(pin.parent.as_deref(), Some("box"), "host kept");
        assert_eq!(pin.group.as_deref(), Some("grp_pin"));
        assert_eq!(s.store.revision, start + 1, "one undo step");
    }

    #[test]
    fn typed_note_is_saved_and_editing_again_reopens_it_without_a_second_note() {
        let mut s = with_pin();
        s.edit_pin_note();
        s.edit = TextEdit::new("Login fails");
        s.finish_text(false);
        assert!(matches!(s.modal, Modal::None));
        assert_eq!(notes(&s)[0].label.as_deref(), Some("Login fails"));
        s.selected = vec!["pin".into()];
        s.edit_pin_note();
        assert_eq!(notes(&s).len(), 1, "no second note");
        assert!(matches!(s.modal, Modal::Text));
        assert_eq!(s.edit.text, "Login fails");
    }

    #[test]
    fn one_undo_removes_a_note_that_was_just_added() {
        let mut s = with_pin();
        s.edit_pin_note();
        s.finish_text(true);
        assert_eq!(notes(&s).len(), 1, "the note exists, still empty");
        s.undo(false);
        assert!(notes(&s).is_empty());
        let pin = s
            .store
            .document
            .elements
            .iter()
            .find(|e| e.id == "pin")
            .unwrap();
        assert_eq!(pin.group, None);
    }

    #[test]
    fn the_note_command_needs_exactly_one_pin_selected() {
        let mut s = with_pin();
        assert!(s.can(&Command::EditPinNote));
        s.selected = vec!["box".into()];
        assert!(!s.can(&Command::EditPinNote));
        let before = s.store.document.clone();
        s.edit_pin_note();
        assert_eq!(s.store.document, before);
        assert!(matches!(s.modal, Modal::None));
    }
}
