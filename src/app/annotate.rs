//! Marks on pictures: a mark drawn over a picture belongs to it, moves, scales and deletes with
//! it, and the image toolbar's tools (crop, redact, trace, steps, callouts, spotlight).
use super::command::Tool;
use super::{AppState, Modal};
use crate::geometry;
use crate::scene::{Author, Bindings, Document, Element, ImageData, Trace};
use rune::{ClipboardContent, ClipboardImage, TextEdit, Tx};
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::sync::OnceLock;

/// Largest picture `opendraw annotate` reads, from a file or from stdin.
pub const MAX_INPUT_BYTES: u64 = 32 * 1024 * 1024;
/// The picture `opendraw annotate` was given, read before the window opens.
pub static PENDING: OnceLock<Vec<u8>> = OnceLock::new();

/// The image tool in use: what the next drag or click over the selected picture does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Mode {
    #[default]
    Off,
    Crop,
    Redact,
    Spotlight,
    Steps,
    Callout,
}

/// The toolbar's one-shot actions: each is one undo step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Trace,
    Lock,
    Reset,
    Renumber,
}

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
/// Size of the text box a callout's note goes into, in world units.
const CALLOUT_SIZE: [f32; 2] = [180.0, 56.0];
/// A drag shorter than this (world units) is a click.
const MIN_DRAG: f32 = 4.0;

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

/// The ids given, plus every pin whose host is among them (recursively), and the note of each pin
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
                pin_of_gone_host || note_of_pin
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

/// The pictures in a document, by id. Pins on a picture are pins even without the pin flag.
fn picture_ids(document: &Document) -> HashSet<&str> {
    document
        .elements
        .iter()
        .filter(|e| is_image(e))
        .map(|e| e.id.as_str())
        .collect()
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

/// The series a renumber command renumbers: those of the selected pins, or every series with a pin
/// when no pin is selected. `None` is the drawing series.
pub fn series_to_renumber(document: &Document, selected: &[String]) -> Vec<Option<String>> {
    let pictures = picture_ids(document);
    let pins: Vec<&Element> = document
        .elements
        .iter()
        .filter(|e| is_pin(&pictures, e))
        .collect();
    let chosen: Vec<&Element> = pins
        .iter()
        .copied()
        .filter(|e| selected.contains(&e.id))
        .collect();
    let source = if chosen.is_empty() { pins } else { chosen };
    let mut series: Vec<Option<String>> = Vec::new();
    for e in source {
        let s = series_of(&pictures, e).map(str::to_owned);
        if !series.contains(&s) {
            series.push(s);
        }
    }
    series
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
    e.style.fill = colour.into();
    e.style.stroke = colour.into();
    e.style.text_color = Some("#ffffff".into());
    e.pin = true;
    author(&mut e);
    e
}

/// Read the picture for `opendraw annotate FILE` (or `-` for stdin), at most 32 MB.
pub fn read_input(source: Option<&str>) -> Result<Vec<u8>, String> {
    let source = source.ok_or(
        "Usage: opendraw annotate FILE.png, or opendraw annotate - to read a picture from stdin",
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
    pub(super) fn image_tool_down(&mut self, point: [f32; 2]) -> bool {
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
        self.gesture = Some(super::gesture::Gesture::Image {
            mode: self.image_tool.mode,
            image: picture,
            start: point,
            current: point,
        });
        true
    }

    /// The release of an image-tool drag: crop, redact, spotlight, step or callout.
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
        match mode {
            Mode::Off => {}
            Mode::Steps => {
                if !drag {
                    self.add_pin(Some(&image), start);
                }
            }
            Mode::Crop if drag => {
                self.image_tool.draft = Some((image, rect));
            }
            Mode::Redact if drag => {
                self.change_image(&image, |e| {
                    let fraction = to_original(e, rect);
                    if let Some(data) = e.image.as_mut() {
                        data.redact.push(fraction);
                    }
                });
            }
            Mode::Spotlight if drag => {
                self.change_image(&image, |e| {
                    let fraction = to_original(e, rect);
                    if let Some(data) = e.image.as_mut() {
                        data.spotlight = Some(fraction);
                    }
                });
            }
            Mode::Callout if drag => self.add_callout(&image, start, end),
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

    /// One image-toolbar action, as one undo step.
    pub fn image_action(&mut self, action: Action) {
        if self.gesture.is_some() || self.modal != Modal::None {
            return;
        }
        let Some(id) = self.selected_picture().map(|e| e.id.clone()) else {
            return;
        };
        match action {
            Action::Trace => {
                self.change_image(&id, toggle_trace);
            }
            Action::Lock => {
                self.change_image(&id, |e| e.locked = !e.locked);
            }
            Action::Reset => {
                self.change_image(&id, |e| {
                    uncrop(e);
                    if let Some(data) = e.image.as_mut() {
                        data.redact.clear();
                        data.spotlight = None;
                    }
                });
                self.image_tool = ImageTool::default();
            }
            Action::Renumber => {
                let mut next = self.store.document.clone();
                renumber_pins(&mut next, Some(&id));
                self.commit(next);
            }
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

    /// A pin at a point, on `host` (`None` is the blank canvas), numbered in its series, as one undo step.
    pub(super) fn add_pin(&mut self, host: Option<&str>, at: [f32; 2]) {
        let series = series_for_host(&self.store.document, host);
        let number = next_pin(&self.store.document, series.as_deref());
        let mut e = make_pin(at, number, &self.defaults.stroke);
        e.parent = host.map(str::to_owned);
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

    /// An arrow from a point on the picture to a rounded box, and inline editing in the box.
    fn add_callout(&mut self, image: &str, from: [f32; 2], to: [f32; 2]) {
        let [bw, bh] = CALLOUT_SIZE;
        let mut boxed = Element::new("rect", to[0] - bw / 2.0, to[1] - bh / 2.0);
        boxed.w = bw;
        boxed.h = bh;
        boxed.style.corner_radius = 12.0;
        boxed.style.stroke = self.defaults.stroke.clone();
        boxed.style.fill = "#ffffff".into();
        boxed.parent = Some(image.to_owned());
        author(&mut boxed);
        let centre = [to[0], to[1]];
        let mut arrow = Element::new("arrow", from[0].min(centre[0]), from[1].min(centre[1]));
        arrow.w = (from[0] - centre[0]).abs();
        arrow.h = (from[1] - centre[1]).abs();
        arrow.points = vec![
            [from[0] - arrow.x, from[1] - arrow.y],
            [centre[0] - arrow.x, centre[1] - arrow.y],
        ];
        arrow.bindings = Some(Bindings {
            end_id: Some(boxed.id.clone()),
            ..Bindings::default()
        });
        arrow.style.stroke = self.defaults.stroke.clone();
        arrow.style.stroke_width = self.defaults.width;
        arrow.style.arrow_end = self.defaults.arrow_end;
        arrow.parent = Some(image.to_owned());
        author(&mut arrow);
        let box_id = boxed.id.clone();
        let mut next = self.store.document.clone();
        next.elements.push(arrow);
        next.elements.push(boxed);
        self.commit(next);
        // The note is typed straight into its box.
        self.image_tool = ImageTool::default();
        self.selected = vec![box_id.clone()];
        self.edit_id = Some(box_id);
        self.draft_text = None;
        self.edit = TextEdit::new("");
        self.edit.focused = true;
        self.modal = Modal::Text;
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

fn toggle_trace(e: &mut Element) {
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
    use crate::app::tests::{rt_for, state};
    use crate::scene::ImageData;
    use rune::{Key, KeyEvent, Mods};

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
    fn spotlight_keeps_one_lit_area_and_trace_restores_the_picture() {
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

        rt.state.store.document.elements[0].style.opacity = 0.8;
        rt.state.image_action(Action::Trace);
        let traced = element(&rt.state, "img");
        assert_eq!(traced.style.opacity, TRACE_OPACITY);
        assert!(traced.locked);
        rt.state.image_action(Action::Trace);
        let back = element(&rt.state, "img");
        assert_eq!(back.style.opacity, 0.8, "the opacity it had");
        assert!(!back.locked);
        assert!(back.image.as_ref().unwrap().trace.is_none());

        rt.state.image_action(Action::Lock);
        assert!(element(&rt.state, "img").locked);
        rt.state.image_action(Action::Reset);
        assert!(
            data(&rt.state, "img").spotlight.is_none(),
            "reset clears the spotlight"
        );
    }

    #[test]
    fn clicks_drop_numbered_steps_that_continue_and_renumber_on_request() {
        let s = picture_state();
        let mut rt = rt_for(s);
        rt.state.set_image_mode(Mode::Steps);
        for at in [[150.0, 150.0], [180.0, 150.0]] {
            rt.pointer_down(at[0], at[1]);
            rt.frame(0.01);
            rt.pointer_up(at[0], at[1]);
            rt.frame(0.02);
        }
        let labels = |s: &crate::app::AppState| -> Vec<String> {
            s.store
                .document
                .elements
                .iter()
                .filter(|e| e.kind == "ellipse")
                .map(|e| e.label.clone().unwrap_or_default())
                .collect()
        };
        assert_eq!(labels(&rt.state), ["1", "2"]);
        let step = rt
            .state
            .store
            .document
            .elements
            .iter()
            .find(|e| e.kind == "ellipse")
            .unwrap();
        assert_eq!(
            step.parent.as_deref(),
            Some("img"),
            "a step belongs to the picture"
        );

        // Deleting step 1 does not renumber; the next step continues from the highest.
        rt.state.selected = vec![step.id.clone()];
        rt.state.delete_selected();
        assert_eq!(labels(&rt.state), ["2"]);
        assert_eq!(next_pin(&rt.state.store.document, Some("img")), 3);
        rt.state.selected = vec!["img".into()];
        rt.state.image_action(Action::Renumber);
        assert_eq!(labels(&rt.state), ["1"]);
    }

    #[test]
    fn a_callout_is_an_arrow_bound_to_a_box_that_takes_the_note() {
        let s = picture_state();
        let mut rt = rt_for(s);
        rt.state.set_image_mode(Mode::Callout);
        drag(&mut rt, [150.0, 150.0], [400.0, 300.0]);
        let arrow = rt
            .state
            .store
            .document
            .elements
            .iter()
            .find(|e| e.kind == "arrow")
            .unwrap()
            .clone();
        let boxed = rt
            .state
            .store
            .document
            .elements
            .iter()
            .find(|e| e.kind == "rect")
            .unwrap()
            .clone();
        let bindings = arrow.bindings.clone().unwrap();
        assert_eq!(bindings.end_id.as_deref(), Some(boxed.id.as_str()));
        assert!(bindings.start_id.is_none(), "the start stays on the point");
        assert_eq!(boxed.style.corner_radius, 12.0);
        assert_eq!(rt.state.edit_id.as_deref(), Some(boxed.id.as_str()));
        assert!(
            rt.state.modal == Modal::Text,
            "inline editing has started in the box"
        );
        assert_eq!(rt.state.image_mode(), Mode::Off);
    }

    #[test]
    fn a_note_still_being_typed_is_in_the_export_once_settled() {
        let mut rt = rt_for(picture_state());
        rt.state.set_image_mode(Mode::Callout);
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
            std::env::temp_dir().join(format!("opendraw-redact-{}", uuid::Uuid::new_v4().simple()));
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
}
