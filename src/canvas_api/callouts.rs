//! Callouts on anything: an arrow from a spot on a picture, code line, table row, shape or the canvas
//! to a note box placed beside its start, or to another element such as a screenshot. The arrow is
//! bound to what it starts on, so the callout moves with it. A note goes where it covers nothing.
use super::args::{self, Field, Object, Problems};
use super::draw::{receipt, text_width, wrap};
use super::{Draft, Host, Outcome, Profile, marks, review};
use crate::app::annotate::{
    arrow_between, callout_anchor, can_host, is_image, note_fill, pin_host,
};
use crate::geometry::{self, Index};
use crate::scene::{
    Align, Anchor, Arrowhead, Author, Bindings, Document, Element, FillStyle, Font,
};
use serde_json::{Value, json};

/// Most callouts one call may place.
const MAX_CALLOUTS: usize = 30;
/// Longest note, in characters.
const MAX_NOTE: usize = 300;
/// Colour a callout takes when its call names none.
pub const CALLOUT_COLOUR: &str = "#1971c2";
/// Text of a note: its size, the width its lines wrap at, and the height of a line as a multiple of
/// the size.
const NOTE_SIZE: f32 = 16.0;
const NOTE_WRAP: f32 = 220.0;
const LINE_HEIGHT: f32 = 1.4;
/// Space between a note's text and its edge, and the smallest note box.
const NOTE_PAD: f32 = 12.0;
/// How much wider than `text_width` estimates the renderer sets a note's Sans text.
const NOTE_FIT: f32 = 1.2;
const NOTE_MIN: [f32; 2] = [120.0, 44.0];
const NOTE_CORNER: f32 = 12.0;
/// Width of a callout's arrow and of its note's outline: the connector width the app draws lines and
/// arrows with (`Defaults::connector`), so a callout made over MCP looks like one drawn in the app.
const CONNECTOR_WIDTH: f32 = 1.5;
/// Distances from the start at which a note is tried, nearest first.
const DISTANCES: [f32; 3] = [90.0, 150.0, 220.0];
/// Gap kept between a large host's edge and a note placed just outside it.
const HOST_GAP: f32 = 40.0;
/// A host at least this big in both directions counts as large: its notes go outside it.
const LARGE: f32 = 200.0;
/// A note blocked on its edge of a large host slides along that edge in steps of this many units,
/// alternately each way, up to `SLIDES` steps, before the next side is tried.
const SLIDE_STEP: f32 = 40.0;
const SLIDES: usize = 6;
/// Largest line or row number a call may name.
const MAX_INDEX: u64 = 10_000;

/// A rectangle as [left, top, right, bottom].
type Rect4 = [f32; 4];

const FIELDS: &[Field] = &[("callouts", &[])];
const CALLOUT_FIELDS: &[Field] = &[
    ("on", &["parent", "attach_to", "host"]),
    ("at", &["position", "pos"]),
    ("point", &["world", "xy"]),
    ("line", &[]),
    ("row", &[]),
    ("mark", &["milestone"]),
    ("note", &["label", "text"]),
    ("to", &["target", "end"]),
    ("color", &["colour", "stroke"]),
];

/// Where a callout starts, as its call asked for it.
#[derive(Clone, Debug, PartialEq)]
enum Start {
    /// A fraction of the `on` element's box.
    Fraction([f32; 2]),
    Line(u32),
    Row(u32),
    /// A point on the canvas, in world units.
    Point([f32; 2]),
    /// A milestone of the `on` timeline, by its id.
    Mark(String),
}

/// What a callout's arrow ends on: a new note box with this text, or an element that already exists.
#[derive(Clone, Debug, PartialEq)]
enum Target {
    Note(String),
    Element(String),
}

/// One callout as its call asked for it, after checking.
struct Wanted {
    host: Option<String>,
    anchor: Option<Anchor>,
    start: [f32; 2],
    target: Target,
    colour: String,
}

/// The callouts tool: one arrow per callout, each with a note box or ending on an element.
pub(super) fn callouts(draft: &mut Draft, arguments: &Value, host: &mut dyn Host) -> Outcome {
    let mut problems = Problems::default();
    let call = Object::read(arguments, "", FIELDS, &mut problems);
    let items = call.list("callouts", MAX_CALLOUTS, &mut problems);
    if items.is_empty() && problems.is_empty() {
        problems.add("callouts", "give at least one callout");
    }
    let mut wanted = Vec::new();
    for (i, item) in items.iter().enumerate() {
        wanted.extend(read_callout(draft, item, i, &mut problems));
    }
    problems.check()?;

    // Only a headless drawing has a page to keep notes on; an editor view is what the person sees.
    let page = (draft.profile == Profile::Headless).then_some(draft.canvas);
    let mut next = draft.document.clone();
    let mut ids = Vec::new();
    let mut report = Vec::new();
    for callout in &wanted {
        let (arrow, note) = add_callout(draft, &mut next, callout, page);
        ids.push(arrow.clone());
        ids.extend(note.clone());
        report.push(json!({
            "arrow": arrow,
            "note": note,
            "host": callout.host,
            "anchor": callout.anchor,
        }));
    }
    draft.accept(next, None, host)?;

    let warnings = review::off_canvas(draft, &ids);
    let mut result = receipt(draft, &ids, warnings);
    result.value["callouts"] = json!(report);
    Ok(result)
}

/// One entry of the callouts list, checked. None when it has a problem (already recorded).
fn read_callout(draft: &Draft, item: &Value, i: usize, problems: &mut Problems) -> Option<Wanted> {
    let path = args::at("callouts", i);
    let object = Object::read(item, &path, CALLOUT_FIELDS, problems);
    let on = object.id("on", problems);
    let host_ok = check_on(draft, &object, on.as_deref(), problems);
    let start = read_start(draft, &object, on.as_deref(), problems);
    let target = read_target(draft, &object, on.as_deref(), problems);
    let colour = read_colour(&object, problems);
    if !host_ok {
        return None;
    }
    let (host, anchor, start) = resolve_start(&draft.document, on.as_deref(), start?);
    Some(Wanted {
        host,
        anchor,
        start,
        target: target?,
        colour,
    })
}

/// Whether `on`, when named, exists and can hold a callout's start.
fn check_on(draft: &Draft, object: &Object, on: Option<&str>, problems: &mut Problems) -> bool {
    let Some(id) = on else { return true };
    match draft.element(id) {
        None => {
            let hint = args::closest(id, draft.document.elements.iter().map(|e| e.id.as_str()))
                .map_or(String::new(), |k| format!("; did you mean `{k}`?"));
            problems.add(object.path("on"), format!("no element {id:?}{hint}"));
            false
        }
        Some(e) if !can_host(&draft.document, e) => {
            problems.add(
                object.path("on"),
                format!("{id:?} is a {}, which cannot hold a callout", e.kind),
            );
            false
        }
        Some(_) => true,
    }
}

/// Where the callout starts, from exactly one of at, line, row, point or mark. A line needs a code
/// card, a row a table and a mark a timeline; at, line, row and mark need `on`.
fn read_start(
    draft: &Draft,
    object: &Object,
    on: Option<&str>,
    problems: &mut Problems,
) -> Option<Start> {
    let at = object.pair("at", 0.0..=1.0, problems);
    let line = object.integer("line", 1..=MAX_INDEX, problems);
    let row = object.integer("row", 0..=MAX_INDEX, problems);
    let point = object.point("point", problems);
    let mark = object.id("mark", problems);
    let start = match (at, line, row, point, mark) {
        (Some(fraction), None, None, None, None) => Start::Fraction(fraction),
        (None, Some(n), None, None, None) => Start::Line(n as u32),
        (None, None, Some(n), None, None) => Start::Row(n as u32),
        (None, None, None, Some(p), None) => Start::Point(p),
        (None, None, None, None, Some(id)) => Start::Mark(id),
        (None, None, None, None, None) => {
            problems.add(
                object.path("on"),
                "say where it starts: at, line, row or mark with on, or point",
            );
            return None;
        }
        _ => {
            problems.add(
                object.path("at"),
                "give one start: at, line, row, point or mark",
            );
            return None;
        }
    };
    check_start_kind(draft, object, on, &start, problems).then_some(start)
}

/// Whether `id` names a mark of the host `on` that is shown in its box: a milestone of a timeline or
/// a data point of a chart. A problem names the marks the host has.
fn check_mark(
    draft: &Draft,
    object: &Object,
    on: Option<&str>,
    id: &str,
    problems: &mut Problems,
) -> bool {
    let Some(host) = on.and_then(|name| draft.element(name)) else {
        problems.add(object.path("mark"), "mark needs on, a timeline or a chart");
        return false;
    };
    match marks::check(host, &|name| draft.element(name), id) {
        Ok(_) => true,
        Err(message) => {
            problems.add(object.path("mark"), message);
            false
        }
    }
}

/// Whether a start fits what it is on: at, line and row need an element, a line a code card, a row
/// a table, and a mark a timeline with that milestone.
fn check_start_kind(
    draft: &Draft,
    object: &Object,
    on: Option<&str>,
    start: &Start,
    problems: &mut Problems,
) -> bool {
    let kind = on.and_then(|id| draft.element(id)).map(|e| e.kind.as_str());
    match (start, on, kind) {
        (Start::Point(_), _, _) => true,
        (Start::Mark(id), _, _) => check_mark(draft, object, on, id, problems),
        (_, None, _) => {
            problems.add(object.path("on"), "at, line and row need on");
            false
        }
        (Start::Line(_), _, Some("code")) | (Start::Row(_), _, Some("table")) => true,
        (Start::Fraction(_), _, _) => true,
        (Start::Line(_), _, _) => {
            problems.add(object.path("line"), "line needs a code card on");
            false
        }
        (Start::Row(_), _, _) => {
            problems.add(object.path("row"), "row needs a table on");
            false
        }
    }
}

/// The end of a callout: a note of text, or an element it points at. Exactly one of note and to.
fn read_target(
    draft: &Draft,
    object: &Object,
    on: Option<&str>,
    problems: &mut Problems,
) -> Option<Target> {
    let note = object
        .text("note", 4 * MAX_NOTE, problems)
        .map(|t| t.trim().to_owned());
    let to = object.id("to", problems);
    match (note, to) {
        (Some(note), None) if note.is_empty() => {
            problems.add(object.path("note"), "is empty");
            None
        }
        (Some(note), None) if note.chars().count() > MAX_NOTE => {
            problems.add(
                object.path("note"),
                format!("must be at most {MAX_NOTE} characters"),
            );
            None
        }
        (Some(note), None) => Some(Target::Note(note)),
        (None, Some(id)) => match draft.element(&id) {
            None => {
                let hint =
                    args::closest(&id, draft.document.elements.iter().map(|e| e.id.as_str()))
                        .map_or(String::new(), |k| format!("; did you mean `{k}`?"));
                problems.add(object.path("to"), format!("no element {id:?}{hint}"));
                None
            }
            Some(_) if Some(id.as_str()) == on => {
                problems.add(
                    object.path("to"),
                    "cannot be the element the callout starts on",
                );
                None
            }
            Some(_) => Some(Target::Element(id)),
        },
        (Some(_), Some(_)) => {
            problems.add(object.path("to"), "give a note or to, not both");
            None
        }
        (None, None) => {
            problems.add(object.path("note"), "give a note, or to an element");
            None
        }
    }
}

/// The colour of a callout's arrow and note outline: a #rrggbb colour, or the default.
fn read_colour(object: &Object, problems: &mut Problems) -> String {
    match object.colour("color", problems) {
        Some(colour) if colour.starts_with('#') => colour,
        Some(_) => {
            problems.add(object.path("color"), "a callout needs a #rrggbb colour");
            CALLOUT_COLOUR.to_owned()
        }
        None => CALLOUT_COLOUR.to_owned(),
    }
}

/// The host the arrow binds to, the anchor it starts at, and the point it starts from. A spot on a
/// picture becomes a spot on the whole picture, so it keeps its pixel through crops. A mark starts
/// at the milestone's place in the final picture, so the note is placed for the finished timeline.
fn resolve_start(
    document: &Document,
    on: Option<&str>,
    start: Start,
) -> (Option<String>, Option<Anchor>, [f32; 2]) {
    let host = match (&start, on) {
        (_, Some(id)) => document.elements.iter().find(|e| e.id == id),
        (Start::Point(p), None) => {
            pin_host(document, *p).and_then(|id| document.elements.iter().find(|e| e.id == id))
        }
        _ => None,
    };
    let Some(host) = host else {
        let point = match &start {
            Start::Point(p) => *p,
            _ => [0.0, 0.0],
        };
        return (None, None, point);
    };
    let anchor = match &start {
        Start::Fraction(f) if is_image(host) => {
            let rotated = geometry::rotate(
                [host.x + host.w * f[0], host.y + host.h * f[1]],
                geometry::centre(host),
                host.rotation,
            );
            callout_anchor(document, host, rotated)
        }
        Start::Fraction(f) => Some(Anchor::At(*f)),
        Start::Line(n) => Some(Anchor::Line(*n)),
        Start::Row(n) => Some(Anchor::Row(*n)),
        Start::Point(p) => callout_anchor(document, host, *p),
        Start::Mark(id) => Some(Anchor::Mark(id.clone())),
    };
    let at = match &start {
        Start::Mark(id) => marks::point(
            host,
            &|name| document.elements.iter().find(|e| e.id == name),
            id,
        )
        .unwrap_or([host.x, host.y]),
        _ => geometry::anchor_point(host, anchor.clone(), None).unwrap_or(match &start {
            Start::Point(p) => *p,
            _ => [0.0, 0.0],
        }),
    };
    (Some(host.id.clone()), anchor, at)
}

/// Add one callout to `next`: its note box (when it has one) and its arrow. Returns the ids of the
/// arrow and the note.
fn add_callout(
    draft: &mut Draft,
    next: &mut Document,
    callout: &Wanted,
    page: Option<Rect4>,
) -> (String, Option<String>) {
    let group = draft.new_group("");
    let (end_id, end_point, note_id) = match &callout.target {
        Target::Element(id) => {
            let centre = next
                .elements
                .iter()
                .find(|e| &e.id == id)
                .map(geometry::centre)
                .unwrap_or(callout.start);
            (id.clone(), centre, None)
        }
        Target::Note(text) => {
            let lines = wrap(text, NOTE_WRAP, NOTE_SIZE, Font::Sans);
            let size = note_size(&lines);
            let at = place_note(next, callout.start, size, callout.host.as_deref(), page);
            let id = draft.new_id();
            // A note on a picture takes the paper, as a note drawn in the app does.
            let note_centre = [at[0] + size[0] / 2.0, at[1] + size[1] / 2.0];
            let paper = draft.paper.as_deref().or(next.meta.paper.as_deref());
            let fill = note_fill(next, note_centre, paper);
            let boxed = note_element(&id, at, size, &lines, callout, &group, fill);
            let centre = geometry::centre(&boxed);
            next.elements.push(boxed);
            (id.clone(), centre, Some(id))
        }
    };
    let mut arrow = arrow_between(callout.start, end_point);
    arrow.id = draft.new_id();
    arrow.bindings = Some(Bindings {
        start_id: callout.host.clone(),
        start_anchor: callout.anchor.clone(),
        end_id: Some(end_id),
        end_anchor: None,
        ..crate::scene::Bindings::default()
    });
    arrow.style.stroke = callout.colour.clone();
    arrow.style.stroke_width = CONNECTOR_WIDTH;
    arrow.style.arrow_start = Some(Arrowhead::Dot);
    arrow.style.arrow_end = Some(Arrowhead::Triangle);
    arrow.parent = callout.host.clone();
    arrow.group = Some(group);
    arrow.author = Some(Author::Ai);
    let arrow_id = arrow.id.clone();
    next.elements.push(arrow);
    (arrow_id, note_id)
}

/// The size of a note box that holds its wrapped lines, with padding, and is never smaller than
/// the minimum. The renderer sets Sans text wider than `text_width` estimates, so the width allows
/// for that, or the end of a line is cut with an ellipsis.
fn note_size(lines: &[String]) -> [f32; 2] {
    let widest = lines
        .iter()
        .map(|line| text_width(line, NOTE_SIZE, Font::Sans))
        .fold(0.0_f32, f32::max)
        * NOTE_FIT;
    let tall = lines.len().max(1) as f32 * NOTE_SIZE * LINE_HEIGHT;
    [
        (widest + 2.0 * NOTE_PAD).max(NOTE_MIN[0]),
        (tall + 2.0 * NOTE_PAD).max(NOTE_MIN[1]),
    ]
}

/// A note box at `at` (its top left corner), with the wrapped text in it, outlined in the callout's
/// colour at the connector width, and in the callout's group and host. Its fill is `fill` (see
/// `annotate::note_fill`) and it has no text colour, so its text is the theme ink, as in the app.
fn note_element(
    id: &str,
    at: [f32; 2],
    size: [f32; 2],
    lines: &[String],
    callout: &Wanted,
    group: &str,
    fill: (FillStyle, String),
) -> Element {
    let mut e = Element::new("rect", 0.0, 0.0);
    e.id = id.to_owned();
    (e.x, e.y) = (at[0], at[1]);
    (e.w, e.h) = (size[0], size[1]);
    e.label = Some(lines.join("\n"));
    e.style.corner_radius = NOTE_CORNER;
    e.style.stroke = callout.colour.clone();
    e.style.stroke_width = CONNECTOR_WIDTH;
    (e.style.fill_style, e.style.fill) = fill;
    e.style.font_size = Some(NOTE_SIZE);
    e.style.align = Some(Align::Left);
    e.parent = callout.host.clone();
    e.group = Some(group.to_owned());
    e.author = Some(Author::Ai);
    e
}

/// Where a note of `size` goes beside `start`, as its top left corner. The first candidate that
/// covers nothing wins; when none is free, the one that covers least.
fn place_note(
    document: &Document,
    start: [f32; 2],
    size: [f32; 2],
    host: Option<&str>,
    page: Option<Rect4>,
) -> [f32; 2] {
    let index = Index::new(document);
    let host_box = host
        .and_then(|id| document.elements.iter().find(|e| e.id == id))
        .map(|e| geometry::bounds(&index, e));
    let covered = obstacles(document, start, host);
    let mut best: Option<([f32; 2], f32)> = None;
    for at in candidates(start, size, host_box) {
        let score = overlap_score(rect_at(at, size), &covered, page);
        if score <= 0.0 {
            return at;
        }
        if best.is_none_or(|(_, least)| score < least) {
            best = Some((at, score));
        }
    }
    best.map_or(start, |(at, _)| at)
}

/// The rectangles a new note must not cover: every visible element, the host included, except the
/// host's own parents and any frame or lane that holds the start.
fn obstacles(document: &Document, start: [f32; 2], host: Option<&str>) -> Vec<Rect4> {
    let index = Index::new(document);
    let parents = ancestors(document, host);
    document
        .elements
        .iter()
        .filter(|e| !e.hidden && !parents.contains(&e.id))
        .map(|e| (e, geometry::bounds(&index, e)))
        .filter(|(e, bounds)| {
            !(matches!(e.kind.as_str(), "frame" | "lane") && holds(*bounds, start))
        })
        .map(|(_, bounds)| bounds)
        .collect()
}

/// The ids of the host's parents, nearest first. A cycle in bad data stops the walk.
fn ancestors(document: &Document, host: Option<&str>) -> Vec<String> {
    let mut chain: Vec<String> = Vec::new();
    let mut current = host.map(str::to_owned);
    for _ in 0..document.elements.len() {
        let parent = current
            .as_ref()
            .and_then(|id| document.elements.iter().find(|e| &e.id == id))
            .and_then(|e| e.parent.clone());
        let Some(parent) = parent else { break };
        if chain.contains(&parent) {
            break;
        }
        chain.push(parent.clone());
        current = Some(parent);
    }
    chain
}

/// Whether a rectangle holds a point.
fn holds(rect: Rect4, point: [f32; 2]) -> bool {
    point[0] >= rect[0] && point[0] <= rect[2] && point[1] >= rect[1] && point[1] <= rect[3]
}

/// The top left corners to try for a note, in order. A large host gets the spots just outside its
/// edges, nearest edge first. Then the spots beside the start: right, left, above and below, at each
/// distance in turn.
fn candidates(start: [f32; 2], size: [f32; 2], host: Option<Rect4>) -> Vec<[f32; 2]> {
    let [w, h] = size;
    let [ax, ay] = start;
    let mut out = Vec::new();
    if let Some([l, t, r, b]) =
        host.filter(|rect| rect[2] - rect[0] >= LARGE && rect[3] - rect[1] >= LARGE)
    {
        // Each side is a vertical or horizontal edge. Its note slides along the edge when blocked.
        let mut sides = vec![
            (ax - l, [l - HOST_GAP - w, ay - h / 2.0], true),
            (r - ax, [r + HOST_GAP, ay - h / 2.0], true),
            (ay - t, [ax - w / 2.0, t - HOST_GAP - h], false),
            (b - ay, [ax - w / 2.0, b + HOST_GAP], false),
        ];
        sides.sort_by(|(near, _, _), (far, _, _)| near.abs().total_cmp(&far.abs()));
        for (_, at, vertical) in sides {
            out.push(at);
            for k in 1..=SLIDES {
                for sign in [1.0, -1.0] {
                    let d = sign * SLIDE_STEP * k as f32;
                    out.push(if vertical {
                        [at[0], at[1] + d]
                    } else {
                        [at[0] + d, at[1]]
                    });
                }
            }
        }
    }
    for d in DISTANCES {
        out.push([ax + d, ay - h / 2.0]);
        out.push([ax - d - w, ay - h / 2.0]);
        out.push([ax - w / 2.0, ay - d - h]);
        out.push([ax - w / 2.0, ay + d]);
    }
    out
}

/// A rectangle of `size` with its top left corner at `at`.
fn rect_at(at: [f32; 2], size: [f32; 2]) -> Rect4 {
    [at[0], at[1], at[0] + size[0], at[1] + size[1]]
}

/// How much of a note at `rect` lies over what it must not cover, and off the page. Zero is free.
fn overlap_score(rect: Rect4, covered: &[Rect4], page: Option<Rect4>) -> f32 {
    let over: f32 = covered.iter().map(|other| shared_area(rect, *other)).sum();
    let off_page = page.map_or(0.0, |p| area(rect) - shared_area(rect, p));
    over + off_page
}

/// The area two rectangles share.
fn shared_area(a: Rect4, b: Rect4) -> f32 {
    (a[2].min(b[2]) - a[0].max(b[0])).max(0.0) * (a[3].min(b[3]) - a[1].max(b[1])).max(0.0)
}

/// The area of a rectangle.
fn area(rect: Rect4) -> f32 {
    (rect[2] - rect[0]).max(0.0) * (rect[3] - rect[1]).max(0.0)
}

#[cfg(test)]
mod tests {
    use super::super::testing::{fails, run};
    use super::super::{Draft, Mode, Profile};
    use super::*;
    use crate::scene::{CodeData, ImageData, TableData};

    fn draft(document: Document) -> Draft {
        Draft::new(document, 0, Profile::Headless, Mode::Annotate)
    }

    /// An element of `kind` with its top left corner at (x, y) and size (w, h).
    fn block(id: &str, kind: &str, x: f32, y: f32, w: f32, h: f32) -> Element {
        let mut e = Element::new(kind, 0.0, 0.0);
        (e.id, e.x, e.y, e.w, e.h) = (id.into(), x, y, w, h);
        e
    }

    /// A picture `id` with its top left corner at (x, y) and size (w, h).
    fn picture(id: &str, x: f32, y: f32, w: f32, h: f32) -> Element {
        let mut e = block(id, "image", x, y, w, h);
        e.image = Some(ImageData {
            asset: format!("sha256-{}.png", "0".repeat(64)),
            natural: [w, h],
            ..ImageData::default()
        });
        e
    }

    /// The rectangle an element covers, as [left, top, right, bottom].
    fn rect_of(e: &Element) -> Rect4 {
        [e.x, e.y, e.x + e.w, e.y + e.h]
    }

    /// The note boxes a call made: Ai rectangles.
    fn notes(d: &Draft) -> Vec<&Element> {
        d.document
            .elements
            .iter()
            .filter(|e| e.kind == "rect" && matches!(e.author, Some(Author::Ai)))
            .collect()
    }

    /// The arrows in the draft.
    fn arrows(d: &Draft) -> Vec<&Element> {
        d.document
            .elements
            .iter()
            .filter(|e| e.kind == "arrow")
            .collect()
    }

    #[test]
    fn three_notes_on_a_picture_sit_apart_outside_it_and_on_the_page() {
        let mut d = draft(Document {
            elements: vec![picture("img", 300.0, 200.0, 200.0, 200.0)],
            ..Document::default()
        });
        let value = run(
            &mut d,
            "callouts",
            json!({"callouts": [
                {"on": "img", "at": [0.3, 0.3], "note": "Login fails here"},
                {"on": "img", "at": [0.7, 0.4], "note": "Retry shows a spinner"},
                {"on": "img", "at": [0.5, 0.8], "note": "Error appears"},
            ]}),
        );
        let found = notes(&d);
        assert_eq!(found.len(), 3);
        let picture = rect_of(d.document.elements.iter().find(|e| e.id == "img").unwrap());
        for (i, note) in found.iter().enumerate() {
            let at = rect_of(note);
            assert_eq!(
                shared_area(at, picture),
                0.0,
                "note {i} is outside the picture"
            );
            assert!(at[0] >= 0.0 && at[1] >= 0.0 && at[2] <= 1200.0 && at[3] <= 800.0);
            for other in &found[i + 1..] {
                assert_eq!(shared_area(at, rect_of(other)), 0.0, "notes do not overlap");
            }
        }
        assert_eq!(value["callouts"][0]["host"], "img");
        assert!(value["callouts"][0]["anchor"]["spot"].is_array());
        assert_eq!(arrows(&d).len(), 3);
        assert!(
            arrows(&d)
                .iter()
                .all(|a| a.parent.as_deref() == Some("img"))
        );
        assert_eq!(found[0].label.as_deref(), Some("Login fails here"));
    }

    #[test]
    fn a_note_never_covers_an_element_that_is_already_there() {
        let mut d = draft(Document {
            elements: vec![block("blocker", "rect", 240.0, 160.0, 200.0, 120.0)],
            ..Document::default()
        });
        run(
            &mut d,
            "callouts",
            json!({"callouts": [{"point": [200, 200], "note": "Hi"}]}),
        );
        let blocker = rect_of(
            d.document
                .elements
                .iter()
                .find(|e| e.id == "blocker")
                .unwrap(),
        );
        let note = notes(&d)[0];
        assert_eq!(shared_area(rect_of(note), blocker), 0.0);
        assert!(
            note.w >= NOTE_MIN[0] && note.h >= NOTE_MIN[1],
            "the minimum size"
        );
    }

    #[test]
    fn to_binds_the_arrow_to_an_element_and_makes_no_note() {
        let mut d = draft(Document {
            elements: vec![picture("shot", 600.0, 100.0, 200.0, 200.0)],
            ..Document::default()
        });
        run(
            &mut d,
            "callouts",
            json!({"callouts": [{"point": [200, 200], "to": "shot"}]}),
        );
        assert!(notes(&d).is_empty(), "no note box");
        let arrow = arrows(&d)[0];
        assert_eq!(
            arrow.bindings.as_ref().unwrap().end_id.as_deref(),
            Some("shot")
        );
        assert!(arrow.parent.is_none(), "the blank canvas has no host");
    }

    #[test]
    fn a_code_line_and_a_table_row_start_their_arrows_there() {
        let mut code = block("code", "code", 100.0, 100.0, 300.0, 200.0);
        code.code = Some(CodeData {
            text: "a\nb\nc\nd".into(),
            ..CodeData::default()
        });
        let mut table = block("tbl", "table", 100.0, 400.0, 300.0, 120.0);
        table.table = Some(TableData {
            rows: vec![vec!["h".into()], vec!["one".into()], vec!["two".into()]],
            header: true,
            row_ids: Vec::new(),
        });
        let mut d = draft(Document {
            elements: vec![code, table],
            ..Document::default()
        });
        let value = run(
            &mut d,
            "callouts",
            json!({"callouts": [
                {"on": "code", "line": 2, "note": "Here"},
                {"on": "tbl", "row": 1, "note": "Row"},
            ]}),
        );
        assert_eq!(value["callouts"][0]["anchor"], json!({"line": 2}));
        assert_eq!(value["callouts"][1]["anchor"], json!({"row": 1}));
        let starts: Vec<Option<Anchor>> = arrows(&d)
            .iter()
            .map(|a| a.bindings.as_ref().unwrap().start_anchor.clone())
            .collect();
        assert_eq!(starts, [Some(Anchor::Line(2)), Some(Anchor::Row(1))]);
    }

    #[test]
    fn line_and_row_are_checked_against_their_kind_and_name_their_path() {
        let mut d = draft(Document {
            elements: vec![block("box", "rect", 400.0, 400.0, 160.0, 100.0)],
            ..Document::default()
        });
        let message = fails(
            &mut d,
            "callouts",
            json!({"callouts": [{"on": "box", "line": 2, "note": "x"}]}),
        );
        assert!(message.contains("callouts[0].line"), "{message}");
        let message = fails(
            &mut d,
            "callouts",
            json!({"callouts": [{"on": "box", "row": 1, "note": "x"}]}),
        );
        assert!(message.contains("callouts[0].row"), "{message}");
        assert!(arrows(&d).is_empty(), "nothing was added");
    }

    #[test]
    fn exactly_one_of_note_and_to_and_one_start() {
        let mut d = draft(Document {
            elements: vec![block("box", "rect", 400.0, 400.0, 160.0, 100.0)],
            ..Document::default()
        });
        let both = fails(
            &mut d,
            "callouts",
            json!({"callouts": [{"point": [10, 10], "note": "x", "to": "box"}]}),
        );
        assert!(both.contains("not both"), "{both}");
        let neither = fails(
            &mut d,
            "callouts",
            json!({"callouts": [{"point": [10, 10]}]}),
        );
        assert!(
            neither.contains("give a note, or to an element"),
            "{neither}"
        );
        let two_starts = fails(
            &mut d,
            "callouts",
            json!({"callouts": [{"on": "box", "at": [0.5, 0.5], "line": 1, "note": "x"}]}),
        );
        assert!(two_starts.contains("one start"), "{two_starts}");
        let no_on = fails(
            &mut d,
            "callouts",
            json!({"callouts": [{"at": [0.5, 0.5], "note": "x"}]}),
        );
        assert!(no_on.contains("need on"), "{no_on}");
        assert!(arrows(&d).is_empty(), "nothing was added");
    }

    #[test]
    fn thirty_one_callouts_are_refused_and_an_unknown_host_is_named() {
        let mut d = draft(Document {
            elements: vec![block("box", "rect", 400.0, 400.0, 160.0, 100.0)],
            ..Document::default()
        });
        let many: Vec<Value> = (0..31)
            .map(|i| json!({"point": [i * 10, 10], "note": "x"}))
            .collect();
        let message = fails(&mut d, "callouts", json!({"callouts": many}));
        assert!(message.contains("at most 30"), "{message}");
        let message = fails(
            &mut d,
            "callouts",
            json!({"callouts": [{"on": "bxo", "at": [0.5, 0.5], "note": "x"}]}),
        );
        assert!(message.contains("callouts[0].on"), "{message}");
        assert!(message.contains("did you mean"), "{message}");
    }

    #[test]
    fn a_point_on_a_picture_starts_on_its_spot_and_one_on_nothing_starts_loose() {
        let mut d = draft(Document {
            elements: vec![picture("img", 300.0, 200.0, 200.0, 200.0)],
            ..Document::default()
        });
        let value = run(
            &mut d,
            "callouts",
            json!({"callouts": [
                {"point": [350, 300], "note": "On the picture"},
                {"point": [50, 50], "note": "On nothing"},
            ]}),
        );
        assert_eq!(value["callouts"][0]["host"], "img");
        assert!(value["callouts"][1]["host"].is_null());
        let starts: Vec<Option<String>> = arrows(&d)
            .iter()
            .map(|a| a.bindings.as_ref().unwrap().start_id.clone())
            .collect();
        assert_eq!(starts, [Some("img".into()), None]);
    }

    /// A timeline `id` at (x, y), 700 by 620, with the milestone example on it.
    fn timeline(id: &str, x: f32, y: f32) -> Element {
        let mut e = block(id, "timeline", x, y, 700.0, 620.0);
        e.timeline = Some(crate::scene::TimelineData {
            text: crate::timeline::MILESTONE_EXAMPLE.into(),
            until: None,
        });
        e
    }

    /// A chart `id` at (x, y), 640 by 420, of quarterly sales as bars.
    fn chart(id: &str, x: f32, y: f32) -> Element {
        let mut e = block(id, "chart", x, y, 640.0, 420.0);
        e.chart = Some(crate::scene::ChartData {
            text: "chart bar\ndata\nQ,A\nq1,50\nq2,80\n".into(),
            reveal: None,
        });
        e
    }

    /// Where an arrow starts, in world units.
    fn start_of(e: &Element) -> [f32; 2] {
        [e.x + e.points[0][0], e.y + e.points[0][1]]
    }

    /// Whether two points are the same to half a unit.
    fn same(a: [f32; 2], b: [f32; 2]) -> bool {
        (a[0] - b[0]).hypot(a[1] - b[1]) < 0.5
    }

    #[test]
    fn pins_after_callouts_on_a_chart_do_not_take_a_callout_group_name() {
        let mut d = Draft::new(
            Document {
                elements: vec![chart("sales", 20.0, 20.0)],
                ..Document::default()
            },
            0,
            Profile::Headless,
            Mode::Diagram,
        );
        run(
            &mut d,
            "callouts",
            json!({"callouts": [{"on": "sales", "mark": "q2", "note": "Best quarter"}]}),
        );
        // A later call counts its ids from the start again, so it meets the group the callout made.
        let mut later = Draft::new(
            d.document.clone(),
            d.revision,
            Profile::Headless,
            Mode::Diagram,
        );
        run(
            &mut later,
            "pins",
            json!({"pins": [{"on": "sales", "mark": "q2", "note": "Launch"}]}),
        );
        let groups: std::collections::HashSet<String> = later
            .document
            .elements
            .iter()
            .filter_map(|e| e.group.clone())
            .collect();
        assert!(!groups.is_empty(), "the callout made a group");
        for e in &later.document.elements {
            assert!(
                !groups.contains(&e.id),
                "{} is both an element id and a group name",
                e.id
            );
        }
    }

    #[test]
    fn a_callout_on_a_linked_chart_starts_on_the_data_point_shown() {
        let mut table = block("t3", "table", 700.0, 20.0, 200.0, 120.0);
        table.table = Some(crate::scene::TableData {
            rows: vec![
                vec!["Q".into(), "A".into()],
                vec!["q1".into(), "50".into()],
                vec!["q2".into(), "80".into()],
            ],
            header: true,
            row_ids: Vec::new(),
        });
        let mut linked = chart("sales", 20.0, 20.0);
        linked.chart = Some(crate::scene::ChartData {
            text: "chart bar\ndata_from t3\n".into(),
            reveal: None,
        });
        let mut d = draft(Document {
            elements: vec![linked, table],
            ..Document::default()
        });
        run(
            &mut d,
            "callouts",
            json!({"callouts": [{"on": "sales", "mark": "q2", "note": "Best quarter"}]}),
        );
        let found = arrows(&d);
        assert_eq!(found.len(), 1);
        let host = d
            .document
            .elements
            .iter()
            .find(|e| e.id == "sales")
            .expect("the chart");
        let find = |id: &str| d.document.elements.iter().find(|e| e.id == id);
        let shown = crate::chart::shown_mark_point(host, &find, "q2").expect("q2 is shown");
        assert!(
            same(start_of(found[0]), shown),
            "the arrow starts at {:?}, not on the shown point {shown:?}",
            start_of(found[0])
        );
    }

    #[test]
    fn a_callout_marks_a_data_point_of_a_chart_and_refuses_an_unknown_one() {
        let mut d = draft(Document {
            elements: vec![chart("sales", 20.0, 20.0)],
            ..Document::default()
        });
        let q2 =
            crate::chart::mark_point(&d.document.elements[0], "q2").expect("q2 is a data point");
        run(
            &mut d,
            "callouts",
            json!({"callouts": [{"on": "sales", "mark": "q2", "note": "Best quarter"}]}),
        );
        let found = arrows(&d);
        assert_eq!(found.len(), 1);
        let bindings = found[0].bindings.as_ref().unwrap();
        assert_eq!(bindings.start_anchor, Some(Anchor::Mark("q2".into())));
        assert!(
            same(start_of(found[0]), q2),
            "the arrow starts on the top of q2's bar"
        );
        let refused = fails(
            &mut d,
            "callouts",
            json!({"callouts": [{"on": "sales", "mark": "q9", "note": "x"}]}),
        );
        assert!(refused.contains("data point"), "{refused}");
    }

    #[test]
    fn a_mark_starts_its_arrow_on_the_milestone_and_its_note_beside_it() {
        let mut d = draft(Document {
            elements: vec![
                timeline("life", 20.0, 20.0),
                picture("shot1", 820.0, 420.0, 420.0, 300.0),
            ],
            ..Document::default()
        });
        let job = crate::timeline::final_mark_point(&d.document.elements[0], "job").expect("job");
        let lead =
            crate::timeline::final_mark_point(&d.document.elements[0], "lead").expect("lead");
        run(
            &mut d,
            "callouts",
            json!({"callouts": [
                {"on": "life", "mark": "job", "to": "shot1"},
                {"on": "life", "mark": "lead", "note": "Promoted to team lead"},
            ]}),
        );
        let found = arrows(&d);
        assert_eq!(found.len(), 2);
        for arrow in &found {
            let bindings = arrow.bindings.as_ref().unwrap();
            assert_eq!(bindings.start_id.as_deref(), Some("life"));
            assert_eq!(arrow.style.arrow_start, Some(Arrowhead::Dot), "a start dot");
        }
        let first = found[0].bindings.as_ref().unwrap();
        assert_eq!(first.start_anchor, Some(Anchor::Mark("job".into())));
        assert_eq!(first.end_id.as_deref(), Some("shot1"), "to binds the arrow");
        assert!(same(start_of(found[0]), job), "the arrow starts on job");
        let second = found[1].bindings.as_ref().unwrap();
        assert_eq!(second.start_anchor, Some(Anchor::Mark("lead".into())));
        assert!(same(start_of(found[1]), lead), "the arrow starts on lead");
        let note = notes(&d);
        assert_eq!(note.len(), 1, "only the lead callout has a note");
        assert_eq!(
            second.end_id.as_deref(),
            Some(note[0].id.as_str()),
            "the arrow ends on the note"
        );
        let boxed = rect_of(note[0]);
        assert_eq!(
            shared_area(boxed, rect_of(&d.document.elements[0])),
            0.0,
            "the note clears the timeline"
        );
        assert_eq!(
            shared_area(boxed, rect_of(&d.document.elements[1])),
            0.0,
            "the note clears the picture"
        );
        // Beside the milestone: the note's nearest edge is within 260 units of it.
        let near = [
            lead[0].clamp(boxed[0], boxed[2]),
            lead[1].clamp(boxed[1], boxed[3]),
        ];
        let gap = (near[0] - lead[0]).hypot(near[1] - lead[1]);
        assert!(
            gap <= 260.0,
            "the note sits beside its milestone: {gap} units"
        );
    }

    #[test]
    fn a_mark_must_name_a_milestone_of_a_timeline_and_one_start() {
        let mut d = draft(Document {
            elements: vec![
                timeline("life", 20.0, 20.0),
                block("box", "rect", 400.0, 400.0, 160.0, 100.0),
            ],
            ..Document::default()
        });
        let unknown = fails(
            &mut d,
            "callouts",
            json!({"callouts": [{"on": "life", "mark": "jobb", "note": "x"}]}),
        );
        for id in ["job", "lead", "covid"] {
            assert!(unknown.contains(id), "{unknown}");
        }
        let plain = fails(
            &mut d,
            "callouts",
            json!({"callouts": [{"on": "box", "mark": "job", "note": "x"}]}),
        );
        assert!(plain.contains("timeline"), "{plain}");
        let both = fails(
            &mut d,
            "callouts",
            json!({"callouts": [{"on": "life", "mark": "job", "at": [0.5, 0.5], "note": "x"}]}),
        );
        assert!(both.contains("one start"), "{both}");
        assert!(arrows(&d).is_empty(), "nothing was added");
    }

    #[test]
    fn every_callout_arrow_starts_with_a_dot() {
        let mut d = draft(Document {
            elements: vec![picture("img", 300.0, 200.0, 200.0, 200.0)],
            ..Document::default()
        });
        run(
            &mut d,
            "callouts",
            json!({"callouts": [
                {"point": [40, 40], "note": "Loose"},
                {"on": "img", "at": [0.5, 0.5], "note": "On the picture"},
            ]}),
        );
        let found = arrows(&d);
        assert_eq!(found.len(), 2);
        assert!(
            found
                .iter()
                .all(|a| a.style.arrow_start == Some(Arrowhead::Dot))
        );
    }

    #[test]
    fn an_mcp_callout_has_the_look_of_one_drawn_in_the_app() {
        use crate::app::annotate::note_box;
        let mut d = draft(Document {
            elements: vec![block("box", "rect", 400.0, 400.0, 160.0, 100.0)],
            ..Document::default()
        });
        run(
            &mut d,
            "callouts",
            json!({"callouts": [{"point": [200, 200], "note": "Hi"}]}),
        );
        let note = notes(&d)[0];
        let app = note_box(
            [300.0, 300.0],
            &Document::default(),
            CONNECTOR_WIDTH,
            "auto",
        );
        assert_eq!(note.style.fill_style, app.style.fill_style, "no fill");
        assert_eq!(note.style.fill, app.style.fill, "the remembered colour");
        assert_eq!(note.style.text_color, None, "the theme's text colour");
        assert_eq!(note.style.stroke_width, CONNECTOR_WIDTH, "the box outline");
        assert_eq!(
            arrows(&d)[0].style.stroke_width,
            CONNECTOR_WIDTH,
            "the arrow"
        );
    }

    #[test]
    fn the_callout_width_is_the_app_connector_width() {
        assert_eq!(
            CONNECTOR_WIDTH,
            crate::app::Defaults::default().connector.width
        );
    }

    #[test]
    fn a_note_that_lands_on_a_picture_gets_the_paper_fill() {
        // A picture covering the whole page leaves every spot equally covered, so the first one
        // tried wins, and it is over the picture.
        let mut d = draft(Document {
            elements: vec![
                picture("img", 0.0, 0.0, 400.0, 400.0),
                block("box", "rect", 140.0, 190.0, 20.0, 20.0),
            ],
            ..Document::default()
        });
        d.canvas = [0.0, 0.0, 400.0, 400.0];
        run(
            &mut d,
            "callouts",
            json!({"callouts": [{"point": [150, 200], "note": "On the picture"}]}),
        );
        let note = notes(&d)[0];
        let centre = [note.x + note.w / 2.0, note.y + note.h / 2.0];
        assert!(
            crate::app::annotate::picture_at(&d.document, centre).is_some(),
            "the note's centre is over the picture"
        );
        assert_eq!(note.style.fill_style, FillStyle::Solid, "a solid fill");
        assert_eq!(
            note.style.fill, "auto",
            "the paper is unset, so the theme's surface"
        );
        assert_eq!(note.style.text_color, None);

        // A drawing with its own paper gives that colour to the note on the picture.
        let mut papered = Document {
            elements: vec![
                picture("img", 0.0, 0.0, 400.0, 400.0),
                block("box", "rect", 140.0, 190.0, 20.0, 20.0),
            ],
            ..Document::default()
        };
        papered.meta.paper = Some("#fbf8f1".into());
        let mut d = draft(papered);
        d.canvas = [0.0, 0.0, 400.0, 400.0];
        run(
            &mut d,
            "callouts",
            json!({"callouts": [{"point": [150, 200], "note": "On the picture"}]}),
        );
        assert_eq!(notes(&d)[0].style.fill, "#fbf8f1", "the drawing's paper");
    }
}
