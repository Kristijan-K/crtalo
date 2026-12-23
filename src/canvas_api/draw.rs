//! Pen strokes, colouring and lettering.
use super::args::{self, Field, Object, Problems, at};
use super::geometry::{self, Point};
use super::revise::is_fill;
use super::{Draft, Host, Mode, Outcome, Profile, ToolResult, review};
use crate::ink;
use crate::scene::{
    Align, Brush, Dash, Document, Element, FillStyle, Font, Hand, SourceData, Stage,
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet};

const MAX_STROKES: usize = 200;

pub(super) const LOOK: &[Field] = &[
    ("brush", &["tool", "pen"]),
    (
        "color",
        &[
            "stroke",
            "colour",
            "stroke_color",
            "strokeColor",
            "stroke_colour",
            "ink",
        ],
    ),
    (
        "size",
        &[
            "width",
            "stroke_width",
            "strokeWidth",
            "thickness",
            "line_width",
        ],
    ),
    ("hand", &[]),
    ("fill", &["fill_color", "fillColor", "fill_colour"]),
    ("fill_style", &["fillStyle"]),
    ("fill_angle", &["fillAngle", "angle"]),
    ("opacity", &["alpha"]),
    ("dash", &["line_style"]),
    ("stage", &[]),
    ("group", &["layer", "object"]),
    ("closed", &["close"]),
];

/// The look fields plus a tool's own.
pub(super) fn fields(own: &[Field]) -> Vec<Field> {
    own.iter().chain(LOOK).copied().collect()
}

/// Everything a call can say about how something looks. Absent fields keep their default.
#[derive(Default, Clone)]
pub(super) struct Look {
    pub brush: Option<Brush>,
    pub color: Option<String>,
    pub size: Option<f32>,
    pub hand: Option<Hand>,
    pub fill: Option<String>,
    pub fill_style: Option<FillStyle>,
    pub fill_angle: Option<f32>,
    pub opacity: Option<f32>,
    pub dash: Option<Dash>,
    pub stage: Option<Stage>,
    pub group: Option<String>,
    pub closed: Option<bool>,
}

impl Look {
    pub fn read(object: &Object, problems: &mut Problems) -> Self {
        Self {
            brush: object.brush(problems),
            color: object.colour("color", problems),
            size: object.number("size", 0.1..=100.0, problems),
            hand: object.hand(problems),
            fill: object.colour("fill", problems),
            fill_style: object.fill_style("fill_style", problems),
            fill_angle: object.number("fill_angle", -360.0..=360.0, problems),
            opacity: object.number("opacity", 0.0..=1.0, problems),
            dash: object.one_of("dash", Dash::NAMES, Dash::parse, &[], problems),
            stage: object.stage(problems),
            group: object.id("group", problems),
            closed: object.flag("closed", problems),
        }
    }

    pub fn or(self, base: &Look) -> Look {
        Look {
            brush: self.brush.or(base.brush),
            color: self.color.or_else(|| base.color.clone()),
            size: self.size.or(base.size),
            hand: self.hand.or(base.hand),
            fill: self.fill.or_else(|| base.fill.clone()),
            fill_style: self.fill_style.or(base.fill_style),
            fill_angle: self.fill_angle.or(base.fill_angle),
            opacity: self.opacity.or(base.opacity),
            dash: self.dash.or(base.dash),
            stage: self.stage.or(base.stage),
            group: self.group.or_else(|| base.group.clone()),
            closed: self.closed.or(base.closed),
        }
    }

    /// Writes only the fields that were given.
    pub fn apply(&self, e: &mut Element, draft: &Draft) {
        if let Some(v) = self.brush {
            e.brush = Some(v);
        }
        if let Some(v) = &self.color {
            if e.kind == "text" {
                e.style.text_color = Some(v.clone());
            }
            e.style.stroke = v.clone();
        }
        if let Some(v) = self.size {
            if e.kind == "text" {
                e.style.font_size = Some(v.max(1.0));
            } else {
                e.style.stroke_width = v;
            }
        }
        if let Some(v) = self.hand {
            e.hand = Some(v);
        }
        if let Some(v) = &self.fill {
            e.style.fill = v.clone();
            if e.style.fill_style == FillStyle::None {
                e.style.fill_style = default_fill(e.hand);
            }
        }
        if let Some(v) = self.fill_style {
            e.style.fill_style = v;
        }
        if let Some(v) = self.fill_angle {
            e.style.fill_angle = Some(v);
        }
        if let Some(v) = self.opacity {
            e.style.opacity = v;
        }
        if let Some(v) = self.dash {
            e.style.dash = v;
        }
        if let Some(v) = self.stage {
            e.stage = Some(v);
        }
        if let Some(v) = &self.group {
            e.group = Some(draft.group(v));
        }
        if let Some(v) = self.closed {
            e.closed = v;
        }
    }
}

/// The look a colour takes when the call does not name one: a felt marker in a hand drawing, and
/// a flat colour in a clean diagram or for an element with no hand at all.
pub(super) fn default_fill(hand: Option<Hand>) -> FillStyle {
    match hand {
        Some(Hand::Clean) | None => FillStyle::Solid,
        Some(_) => FillStyle::Marker,
    }
}

pub(super) fn default_size(brush: Brush) -> f32 {
    match brush {
        Brush::Ink | Brush::Brush => 3.0,
        Brush::Pencil => 2.2,
        Brush::Marker => 14.0,
        Brush::Highlighter => 18.0,
    }
}

/// The line of a stroke as given by a model, in world coordinates.
pub(super) enum Line {
    Points(Vec<Point>, Vec<f32>),
    Path(Box<kurbo::BezPath>),
}

pub(super) fn read_line(object: &Object, problems: &mut Problems) -> Option<Line> {
    match (object.has("points"), object.has("d")) {
        (true, true) => {
            problems.add(object.path("d"), "give points or d, not both");
            None
        }
        (false, false) => {
            problems.add(
                &object.path,
                "needs points [[x,y],…] or an SVG path d, in world coordinates",
            );
            None
        }
        (false, true) => {
            let d = object.text("d", geometry::MAX_PATH_BYTES, problems)?;
            match geometry::parse_path(&d) {
                Ok(path) => Some(Line::Path(Box::new(path))),
                Err(e) => {
                    problems.add(object.path("d"), e);
                    None
                }
            }
        }
        (true, false) => {
            let path = object.path("points");
            // A path in the points field is unambiguous, so take it.
            if let Some(Value::String(text)) = object.get("points")
                && text.trim_start().starts_with(['M', 'm'])
            {
                return match geometry::parse_path(text) {
                    Ok(path) => Some(Line::Path(Box::new(path))),
                    Err(e) => {
                        problems.add(path, e);
                        None
                    }
                };
            }
            let before = problems.len();
            let points = args::points(object.get("points")?, &path, problems);
            if problems.len() > before {
                return None;
            }
            if points.is_empty() {
                problems.add(path, "needs at least two points");
                return None;
            }
            if points.len() > geometry::MAX_STROKE_POINTS {
                problems.add(
                    path,
                    format!(
                        "has {} points; use at most {} per stroke",
                        points.len(),
                        geometry::MAX_STROKE_POINTS
                    ),
                );
                return None;
            }
            let mut pressure: Vec<f32> = Vec::new();
            if object.has("pressure") {
                for (i, v) in object
                    .list("pressure", geometry::MAX_STROKE_POINTS, problems)
                    .iter()
                    .enumerate()
                {
                    match args::number(v).filter(|n| (0.0..=1.0).contains(n)) {
                        Some(n) => pressure.push(n),
                        None => problems.add(at(&object.path("pressure"), i), "expected 0–1"),
                    }
                }
                if pressure.len() != points.len() && problems.len() == before {
                    problems.add(
                        object.path("pressure"),
                        format!("has {} values for {} points", pressure.len(), points.len()),
                    );
                }
            }
            if problems.len() > before {
                return None;
            }
            Some(Line::Points(points, pressure))
        }
    }
}

/// Writes a line into an element. Bounds always come from the line itself.
pub(super) fn set_line(e: &mut Element, line: &Line) {
    match line {
        Line::Path(path) => {
            let b = geometry::path_bounds(path).map(geometry::round);
            [e.x, e.y, e.w, e.h] = b;
            e.d = Some(geometry::local_path(path, e.x, e.y));
            e.points.clear();
            e.pressure.clear();
        }
        Line::Points(points, pressure) => {
            let mut kept: Vec<Point> = Vec::with_capacity(points.len());
            let mut weights = Vec::new();
            for (i, p) in points.iter().enumerate() {
                if kept.last() != Some(p) {
                    kept.push(*p);
                    weights.extend(pressure.get(i));
                }
            }
            if kept.len() == 1 {
                // A dot, such as an eye.
                kept.push([kept[0][0] + 0.5, kept[0][1] + 0.5]);
                weights.extend(weights.first().copied());
            }
            let b = geometry::bounds(&kept)
                .unwrap_or_default()
                .map(geometry::round);
            [e.x, e.y, e.w, e.h] = b;
            e.points = kept
                .iter()
                .map(|p| [geometry::round(p[0] - e.x), geometry::round(p[1] - e.y)])
                .collect();
            e.pressure = weights;
            e.d = None;
        }
    }
    e.time_ms.clear();
    e.tilt.clear();
}

pub(super) fn is_closed_path(line: &Line) -> bool {
    match line {
        Line::Path(path) => geometry::ends_closed(path),
        Line::Points(points, _) => points.len() > 3 && points.first() == points.last(),
    }
}

pub(super) fn check_id(
    draft: &Draft,
    id: &str,
    path: String,
    fresh: &mut HashSet<String>,
    problems: &mut Problems,
) {
    if id.starts_with('-') || id.contains([',', '"', '\\']) {
        problems.add(path, "ids may not start with - or contain , \" or \\");
    } else if draft.taken(id) {
        problems.add(
            path,
            format!("{id:?} is already used; leave id out, or change that element with revise"),
        );
    } else if !fresh.insert(id.to_owned()) {
        problems.add(path, format!("{id:?} is used twice in this call"));
    }
}

/// The element new marks belong to, so they move with it.
pub(super) fn parent(draft: &Draft, object: &Object, problems: &mut Problems) -> Option<String> {
    let id = object.id("on", problems)?;
    if draft.element(&id).is_none() {
        let hint = args::closest(&id, draft.document.elements.iter().map(|e| e.id.as_str()))
            .map_or(String::new(), |k| format!("; did you mean `{k}`?"));
        problems.add(object.path("on"), format!("no element {id:?}{hint}"));
        return None;
    }
    Some(id)
}

/// Marks made while annotating attach to the image, code or table under them.
fn anchor(draft: &Draft, e: &Element) -> Option<String> {
    if draft.mode != Mode::Annotate {
        return None;
    }
    let centre = [e.x + e.w / 2.0, e.y + e.h / 2.0];
    draft
        .document
        .elements
        .iter()
        .rev()
        .find(|t| {
            matches!(t.kind.as_str(), "image" | "code" | "table" | "frame")
                && geometry::contains([t.x, t.y, t.w, t.h], centre)
        })
        .map(|t| t.id.clone())
}

/// The first element, in drawing order, of a "behind" reference.
fn behind(draft: &Draft, object: &Object, problems: &mut Problems) -> Option<String> {
    let name = object.id("behind", problems)?;
    let ids = draft.resolve(&[name], &object.path("behind"), problems);
    draft
        .document
        .elements
        .iter()
        .find(|e| ids.contains(&e.id))
        .map(|e| e.id.clone())
}

pub(super) fn draw(draft: &mut Draft, arguments: &Value, host: &mut dyn Host) -> Outcome {
    let mut problems = Problems::default();
    let call = Object::read(
        arguments,
        "",
        &fields(&[
            ("strokes", &["stroke_list", "paths", "lines", "elements"]),
            ("behind", &["under", "below"]),
            ("on", &["parent", "attach_to"]),
        ]),
        &mut problems,
    );
    let defaults = Look::read(&call, &mut problems);
    call.require("strokes", "a list of strokes", &mut problems);
    let strokes = call.list("strokes", MAX_STROKES, &mut problems);
    let on = parent(draft, &call, &mut problems);
    let before = behind(draft, &call, &mut problems);
    let own = fields(&[
        ("id", &[]),
        ("points", &["pts", "coords", "coordinates"]),
        ("d", &["path", "svg", "svg_path"]),
        ("pressure", &["pressures"]),
        ("style", &[]),
        ("effect", &[]),
        ("kind", &["type"]),
        ("label", &["name", "comment"]),
        ("x", &[]),
        ("y", &[]),
        ("w", &[]),
        ("h", &[]),
    ]);
    let mut made: Vec<Element> = Vec::new();
    let mut ignored_boxes = 0;
    let mut coloured = 0;
    let mut fresh = HashSet::new();
    for (i, value) in strokes.iter().enumerate() {
        let path = at("strokes", i);
        // A bare list of points is a stroke with the call's defaults.
        let wrapped;
        let value = match value {
            Value::Array(_) => {
                wrapped = json!({"points": value});
                &wrapped
            }
            Value::String(_) => {
                wrapped = json!({"d": value});
                &wrapped
            }
            other => other,
        };
        let mut object = Object::read(value, &path, &own, &mut problems);
        object.flatten("style", LOOK, &mut problems);
        if let Some(kind) = object.text("kind", 64, &mut problems)
            && !matches!(
                kind.as_str(),
                "freehand" | "stroke" | "path" | "line" | "pen"
            )
        {
            problems.add(
                object.path("kind"),
                format!("draw makes pen strokes; use shapes for a {kind}, or draw its outline"),
            );
        }
        if ["x", "y", "w", "h"].iter().any(|f| object.has(f)) {
            ignored_boxes += 1;
        }
        let look = Look::read(&object, &mut problems).or(&defaults);
        let effect = super::shapes::read_effect(&object, &mut problems);
        let line = read_line(&object, &mut problems);
        let id = object.id("id", &mut problems);
        if let Some(id) = &id {
            check_id(draft, id, object.path("id"), &mut fresh, &mut problems);
        }
        let Some(line) = line else { continue };
        if look.color.is_some() {
            coloured += 1;
        }
        // Lifting the pen inside one path starts another stroke, unless the parts are one filled region.
        let lines = match line {
            Line::Path(path) if look.fill.is_none() => geometry::subpaths(&path)
                .into_iter()
                .map(|p| Line::Path(Box::new(p)))
                .collect(),
            other => vec![other],
        };
        let several = lines.len() > 1;
        for (part, line) in lines.into_iter().enumerate() {
            let id = match &id {
                Some(id) if several => format!("{id}.{}", part + 1),
                Some(id) => id.clone(),
                None => draft.new_id(),
            };
            let mut e = stroke(id, &line, &look, draft);
            if let Some(effect) = &effect {
                e.style.effect = effect.clone();
            }
            e.parent = on.clone().or_else(|| anchor(draft, &e));
            made.push(e);
        }
    }
    if strokes.is_empty() && call.has("strokes") && problems.is_empty() {
        problems.add("strokes", "is empty");
    }
    problems.check()?;
    let mut next = draft.stage();
    let ids: Vec<String> = made.iter().map(|e| e.id.clone()).collect();
    let stage = made.iter().rev().find_map(|e| e.stage).or(defaults.stage);
    let in_order = draft.insert(&mut next, made, before.as_deref());
    draft.accept(next, stage, host)?;
    let mut warnings = review::strokes(draft, &ids);
    if ignored_boxes > 0 {
        warnings.push(json!({"code":"box_ignored","say":"x, y, w and h are ignored: points and d are world coordinates and bounds are measured."}));
    }
    if !in_order {
        warnings.push(json!({"code":"on_top","say":"These could not go behind elements that were already on the canvas, so they are on top."}));
    }
    if coloured == 0 {
        warnings.extend(review::colour_missing(draft));
    }
    warnings.extend(review::marker_budget(draft, &ids));
    Ok(receipt(draft, &ids, warnings))
}

fn stroke(id: String, line: &Line, look: &Look, draft: &Draft) -> Element {
    let brush = look.brush.unwrap_or(Brush::Ink);
    let mut e = Element::new("freehand", 0.0, 0.0);
    e.id = id;
    set_line(&mut e, line);
    e.author = Some(crate::scene::Author::Ai);
    e.stage = Some(look.stage.or(draft.stage).unwrap_or(Stage::Contour));
    e.brush = Some(brush);
    e.hand = Some(look.hand.unwrap_or(draft.mode.hand()));
    e.style.stroke = "auto".into();
    e.style.fill = "transparent".into();
    e.style.fill_style = FillStyle::None;
    e.style.stroke_width = default_size(brush);
    // Every brush sets its own see-through look, so the element itself is never faded.
    e.style.opacity = 1.0;
    look.apply(&mut e, draft);
    if look.fill.is_some() && look.fill_style.is_none() {
        e.style.fill_style = default_fill(e.hand);
    }
    if look.closed.is_none() {
        let all = geometry::lines(&draft.document, &e);
        let near = all.first().is_some_and(|l| {
            let m = geometry::measure(l);
            l.len() > 3 && geometry::distance(l[0], l[l.len() - 1]) <= (m.length * 0.03).max(4.0)
        });
        e.closed = is_closed_path(line) || (look.fill.is_some() && near);
    }
    e
}

/// What every drawing call reports back.
pub(super) fn receipt(draft: &Draft, ids: &[String], warnings: Vec<Value>) -> ToolResult {
    // One shared index resolves every new arrow's bounds, instead of one index of the
    // whole document per arrow.
    let wanted: std::collections::HashSet<&str> = ids.iter().map(String::as_str).collect();
    let index = crate::geometry::Index::new(&draft.document);
    let mut per_element = serde_json::Map::new();
    let mut groups = serde_json::Map::new();
    let mut rects = Vec::new();
    for e in draft
        .document
        .elements
        .iter()
        .filter(|e| wanted.contains(e.id.as_str()))
    {
        let b = draft.bounds_with(&index, e);
        rects.push(b);
        if per_element.len() < 60 {
            per_element.insert(e.id.clone(), json!(geometry::report(b)));
            if let Some(group) = &e.group {
                groups.insert(e.id.clone(), json!(draft.group_name(group)));
            }
        }
    }
    let mut value = json!({
        "revision": draft.revision,
        "elements": per_element,
        "counts": draft.counts(),
        "total": draft.added().count(),
    });
    if let Some(b) = geometry::union_all(rects) {
        value["bounds"] = json!(geometry::report(b));
    }
    if !groups.is_empty() {
        value["groups"] = groups.into();
    }
    if let Some(coverage) = draft.coverage() {
        value["coverage"] = json!((coverage * 100.0).round() / 100.0);
    }
    if ids.len() > 60 {
        value["not_listed"] = json!(ids.len() - 60);
        // The rest by id only, so a program can still find every mark it made.
        let rest: Vec<&String> = ids.iter().skip(60).take(2_000).collect();
        value["more_ids"] = json!(rest);
    }
    if !warnings.is_empty() {
        value["warnings"] = json!(warnings);
    }
    ToolResult::ok(value)
}

enum Region {
    Elements(Vec<String>),
    Outline(Vec<Point>),
    Path(Box<kurbo::BezPath>),
}

const FILL: &[Field] = &[
    ("region", &["ids", "strokes", "of", "area"]),
    ("d", &["path"]),
    ("points", &["polygon"]),
    ("style", &["fill_style", "fillStyle"]),
    ("color", &["colour", "fill", "stroke"]),
    ("angle", &["fill_angle"]),
    ("size", &["width"]),
    ("opacity", &["alpha"]),
    ("group", &["layer"]),
    ("stage", &[]),
    ("hand", &[]),
    // The new colour area's id. `element_id` is the same name in the profiles where the
    // top-level `id` is already taken (headless: the drawing; inside a script: stripped
    // by the run), as in letter and place. Each item of a `fills` list keeps its own
    // `id` either way; both spellings are accepted there too, and naming both with
    // different values is a conflict.
    ("id", &["element_id"]),
];

fn read_region(draft: &Draft, object: &Object, problems: &mut Problems) -> Option<Region> {
    if object.has("d") || object.has("points") {
        return match read_line(object, problems)? {
            Line::Path(p) => Some(Region::Path(p)),
            Line::Points(p, _) => Some(Region::Outline(p)),
        };
    }
    if !object.require(
        "region",
        "stroke ids, a group name, or an SVG path",
        problems,
    ) {
        return None;
    }
    let path = object.path("region");
    match object.get("region")? {
        Value::String(text)
            if text.trim_start().starts_with(['M', 'm']) && text.trim().contains([' ', ',']) =>
        {
            match geometry::parse_path(text) {
                Ok(p) => Some(Region::Path(Box::new(p))),
                Err(e) => {
                    problems.add(path, e);
                    None
                }
            }
        }
        Value::Array(list) if list.first().is_some_and(|v| !v.is_string()) => {
            let points = args::points(object.get("region")?, &path, problems);
            Some(Region::Outline(points))
        }
        _ => {
            let names = object.strings("region", 200, problems);
            let ids = draft.resolve(&names, &path, problems);
            (!ids.is_empty()).then_some(Region::Elements(ids))
        }
    }
}

/// A gap between open strokes that is too wide to close: the strokes it lies between and its size.
struct Gap {
    value: f32,
    from: String,
    to: String,
}

/// Open strokes that do not meet by more than this are not filled: closing them would paint
/// outside the shape.
const MAX_GAP: f32 = 40.0;

/// The outlines to colour: closed strokes each on their own, open ones joined end to end. The gap
/// is reported when the open strokes had to be joined.
fn outlines(draft: &Draft, ids: &[String]) -> (Vec<Vec<Point>>, Option<Gap>, Vec<String>) {
    let all: Vec<&Element> = draft
        .document
        .elements
        .iter()
        .filter(|e| ids.contains(&e.id) && e.style.stroke != "transparent")
        .collect();
    let contour: Vec<&Element> = all
        .iter()
        .copied()
        .filter(|e| e.stage == Some(Stage::Contour) || e.stage.is_none())
        .collect();
    let chosen = if contour.is_empty() || all.len() == ids.len().min(1) {
        all
    } else {
        contour
    };
    let closed: Vec<&Element> = chosen
        .iter()
        .copied()
        .filter(|e| e.closed || !matches!(e.kind.as_str(), "freehand" | "line" | "arrow"))
        .collect();
    let used = if closed.is_empty() { &chosen } else { &closed };
    let names = used.iter().map(|e| e.id.clone()).collect();
    let mut lines: Vec<Vec<Point>> = Vec::new();
    let mut owners: Vec<String> = Vec::new();
    for e in used.iter() {
        for line in geometry::lines(&draft.document, e) {
            lines.push(line);
            owners.push(e.id.clone());
        }
    }
    if !closed.is_empty() {
        return (lines, None, names);
    }
    let Some(joined) = geometry::join(&lines) else {
        return (Vec::new(), None, names);
    };
    let gap = Gap {
        value: joined.gap,
        from: owners[joined.between.0].clone(),
        to: owners[joined.between.1].clone(),
    };
    (vec![joined.outline], Some(gap), names)
}

/// Where a new colour area goes in the document, as an index into its elements.
///
/// Colour areas stack by size: a larger area lies under a smaller one. So a window filled inside a
/// building lies on top of it, whatever order they were drawn in, and a sky filled last lies under
/// the building and windows it contains. Concretely, the area goes directly under the first colour
/// area smaller than itself. With none smaller, it goes directly over the last colour area. With no
/// colour area yet, it goes at the outline it was made from (`before`), or on top. It then moves
/// down past any pen wash just beneath it (colour strokes, highlighter), so a fill never covers a
/// stroke drawn before it. The renderer paints every colour area under all ink, so where a fill
/// sits next to ink changes nothing on the page. It stays beside its own outline, which is how the
/// crossing-outlines review reads which thing is nearer.
fn fill_slot(next: &Document, fill: &Element, before: Option<&str>) -> usize {
    let area = colour_area(next, fill);
    let mut index = match next
        .elements
        .iter()
        .position(|e| is_fill(e) && colour_area(next, e) < area)
    {
        Some(smaller) => smaller,
        None => match next.elements.iter().rposition(is_fill) {
            Some(last) => last + 1,
            None => before
                .and_then(|id| next.elements.iter().position(|e| e.id == id))
                .unwrap_or(next.elements.len()),
        },
    };
    while index > 0 && is_pen_wash(&next.elements[index - 1]) {
        index -= 1;
    }
    index
}

/// The area of a colour area's outline, summed over its loops.
fn colour_area(document: &Document, e: &Element) -> f32 {
    geometry::lines(document, e)
        .iter()
        .map(|o| geometry::polygon_area(o))
        .sum()
}

/// A pen stroke painted as colour (colour stage, highlighter): a stroke, not a colour area, that
/// lies under the colour of a fill when the fill comes after it.
fn is_pen_wash(e: &Element) -> bool {
    !is_fill(e)
        && matches!(e.kind.as_str(), "freehand" | "line" | "arrow")
        && crate::render::is_wash(e)
}

/// More colour areas or pen washes than this, hidden by one fill, gets a `covers_ink` warning.
const COVERS_INK_LIMIT: usize = 3;

/// The `covers_ink` warning for a new fill that hides what was drawn before it. Only an opaque solid
/// colour hides: a marker or hatch lets what lies under it show. It hides the colour areas and pen
/// strokes that lie under it in paint order inside its region. Ink lines are painted over all
/// colour, so they are never hidden. The warning fires when more than `COVERS_INK_LIMIT` are hidden,
/// or when any are hidden by a colour that covers half the canvas.
fn covers_ink(document: &Document, id: &str, canvas: [f32; 4]) -> Option<Value> {
    let index = document.elements.iter().position(|e| e.id == id)?;
    let fill = &document.elements[index];
    if fill.style.fill_style != FillStyle::Solid || fill.style.opacity < 0.6 {
        return None;
    }
    let order = crate::render::paint_order(document);
    let rank = order.iter().position(|&i| i == index)?;
    let region = geometry::element_bounds(document, fill);
    let hidden: Vec<&str> = order[..rank]
        .iter()
        .map(|&i| &document.elements[i])
        .filter(|e| !e.hidden && matches!(e.kind.as_str(), "freehand" | "line" | "arrow"))
        .filter(|e| geometry::inside(geometry::element_bounds(document, e), region, 1.0))
        .map(|e| e.id.as_str())
        .collect();
    let across = (region[0] + region[2]).min(canvas[0] + canvas[2]) - region[0].max(canvas[0]);
    let down = (region[1] + region[3]).min(canvas[1] + canvas[3]) - region[1].max(canvas[1]);
    let page = canvas[2] * canvas[3];
    let covers_page = page > 0.0 && across.max(0.0) * down.max(0.0) >= 0.5 * page;
    if hidden.is_empty() || (hidden.len() <= COVERS_INK_LIMIT && !covers_page) {
        return None;
    }
    let count = hidden.len();
    let names: Vec<&str> = hidden.iter().copied().take(10).collect();
    Some(json!({
        "code": "covers_ink",
        "ids": [id],
        "hidden": names,
        "count": count,
        "say": format!(
            "The solid colour {id} is opaque and covers {count} colour area{} or pen stroke{} drawn before it, which will not show. To keep them visible, give the fill `style` `marker` or an `opacity` below 0.6. To put a background behind them, fill it before them.",
            if count == 1 { "" } else { "s" },
            if count == 1 { "" } else { "s" },
        ),
    }))
}

pub(super) fn fill(draft: &mut Draft, arguments: &Value, host: &mut dyn Host) -> Outcome {
    let mut problems = Problems::default();
    let several = arguments.get("fills").is_some();
    // With fills, a look given once beside the list is every item's default.
    const SHARED: &[Field] = &[
        ("style", &["fill_style", "fillStyle"]),
        ("color", &["colour", "fill", "stroke"]),
        ("angle", &["fill_angle"]),
        ("size", &["width"]),
        ("opacity", &["alpha"]),
        ("hand", &[]),
    ];
    let outer: Vec<Field> = if several {
        let mut fields = vec![("fills", &[] as &[&str]), ("stage", &[]), ("group", &[])];
        fields.extend_from_slice(SHARED);
        fields
    } else {
        FILL.to_vec()
    };
    let call = Object::read(arguments, "", &outer, &mut problems);
    let items: Vec<Value> = if several {
        let mut items = call.list("fills", 100, &mut problems);
        for item in &mut items {
            let Some(map) = item.as_object_mut() else {
                continue;
            };
            for (name, aliases) in SHARED {
                let given = |key: &str| map.contains_key(key);
                if given(name) || aliases.iter().any(|a| given(a)) {
                    continue;
                }
                let shared = std::iter::once(*name)
                    .chain(aliases.iter().copied())
                    .find_map(|key| arguments.get(key));
                if let Some(value) = shared {
                    map.insert((*name).to_owned(), value.clone());
                }
            }
        }
        items
    } else {
        vec![arguments.clone()]
    };
    let stage = call.stage(&mut problems).unwrap_or(Stage::Colour);
    let group = call.id("group", &mut problems);
    let mut next = draft.stage();
    let mut ids = Vec::new();
    let mut warnings = Vec::new();
    let mut fresh = HashSet::new();
    for (i, item) in items.iter().enumerate() {
        let path = if several {
            at("fills", i)
        } else {
            String::new()
        };
        let object = Object::read(item, &path, FILL, &mut problems);
        object.require("color", "#rrggbb", &mut problems);
        let color = object.colour("color", &mut problems);
        if color.as_deref() == Some("transparent") {
            problems.add(
                object.path("color"),
                "transparent draws nothing; give a colour such as #cc3300",
            );
        }
        let hand = object.hand(&mut problems);
        let style = object
            .fill_style("style", &mut problems)
            .unwrap_or_else(|| default_fill(Some(hand.unwrap_or(draft.mode.hand()))));
        let angle = object.number("angle", -360.0..=360.0, &mut problems);
        let opacity = object.number("opacity", 0.0..=1.0, &mut problems);
        let size = object.number("size", 0.1..=100.0, &mut problems);
        let id = object.id("id", &mut problems);
        if let Some(id) = &id {
            check_id(draft, id, object.path("id"), &mut fresh, &mut problems);
        }
        let item_stage = if several {
            object.stage(&mut problems).unwrap_or(stage)
        } else {
            stage
        };
        let item_group = if several {
            object.id("group", &mut problems)
        } else {
            None
        }
        .or_else(|| group.clone());
        let region = read_region(draft, &object, &mut problems);
        if !problems.is_empty() {
            continue;
        }
        let (Some(color), Some(region)) = (color, region) else {
            continue;
        };
        let mut parts: Vec<Line> = Vec::new();
        let mut before: Option<String> = None;
        let mut inherited = None;
        // A region drawn as a path or as points takes the group of the strokes it lies inside.
        let drawn = matches!(region, Region::Path(_) | Region::Outline(_));
        match region {
            Region::Path(p) => parts.push(Line::Path(p)),
            Region::Outline(p) => parts.push(Line::Points(p, Vec::new())),
            Region::Elements(names) => {
                // Shapes carry their own fill.
                let mut strokes = Vec::new();
                for name in names {
                    let Some(e) = next.elements.iter_mut().find(|e| e.id == name) else {
                        continue;
                    };
                    if matches!(e.kind.as_str(), "freehand" | "line" | "arrow") {
                        strokes.push(name);
                    } else {
                        e.style.fill = color.clone();
                        e.style.fill_style = style;
                        e.style.fill_angle = angle.or(e.style.fill_angle);
                        if let Some(hand) = hand {
                            e.hand = Some(hand);
                        }
                        ids.push(name);
                    }
                }
                if !strokes.is_empty() {
                    let (found, gap, used) = outlines(draft, &strokes);
                    if let Some(gap) = gap.as_ref().filter(|g| g.value > MAX_GAP) {
                        warnings.push(json!({"code":"open_region","ids":[gap.from, gap.to],"gap":gap.value.round(),"say":format!("The strokes {} and {} do not meet: their ends are {} units apart, more than {} allowed, so nothing was filled. Extend one of them until they meet, or pass a closed path or an SVG path that traces the region.", gap.from, gap.to, gap.value.round(), MAX_GAP)}));
                        continue;
                    }
                    let largest = found
                        .iter()
                        .filter_map(|o| geometry::bounds(o))
                        .map(geometry::diagonal)
                        .fold(0.0, f32::max);
                    if let Some(gap) = gap.as_ref().filter(|g| g.value > (largest * 0.08).max(6.0))
                    {
                        warnings.push(json!({"code":"open_region","ids":[gap.from, gap.to],"gap":gap.value.round(),"say":format!("The strokes {} and {} are {} units apart; they were joined with a straight line. Join them exactly, or pass a closed path.", gap.from, gap.to, gap.value.round())}));
                    }
                    before = draft
                        .document
                        .elements
                        .iter()
                        .find(|e| used.contains(&e.id))
                        .map(|e| e.id.clone());
                    inherited = before
                        .as_ref()
                        .and_then(|id| draft.element(id))
                        .and_then(|e| e.group.clone());
                    parts.extend(
                        found
                            .into_iter()
                            .filter(|o| o.len() > 2)
                            .map(|o| Line::Points(thin(o), Vec::new())),
                    );
                    if parts.is_empty() {
                        problems.add(
                            join_region(&object),
                            "these strokes enclose nothing; pass a closed path",
                        );
                    }
                }
            }
        }
        let count = parts.len();
        for (part, line) in parts.iter().enumerate() {
            let mut e = Element::new("freehand", 0.0, 0.0);
            e.id = match &id {
                Some(id) if count > 1 => format!("{id}.{}", part + 1),
                Some(id) => id.clone(),
                None => draft.new_id(),
            };
            set_line(&mut e, line);
            let outline = geometry::lines(&draft.document, &e);
            if outline
                .iter()
                .map(|o| geometry::polygon_area(o))
                .fold(0.0, f32::max)
                < 4.0
            {
                problems.add(join_region(&object), "encloses no area");
            }
            e.author = Some(crate::scene::Author::Ai);
            e.stage = Some(item_stage);
            e.group = match &item_group {
                Some(name) => Some(draft.group(name)),
                None if drawn => Some(
                    outline_group(&next, &geometry::lines(&next, &e))
                        .unwrap_or_else(|| fresh_group(draft, &next)),
                ),
                None => inherited.clone(),
            };
            e.closed = true;
            e.hand = Some(hand.unwrap_or(draft.mode.hand()));
            e.brush = (style == FillStyle::Marker).then_some(Brush::Marker);
            e.style.stroke = "transparent".into();
            e.style.stroke_width = size.unwrap_or(match style {
                FillStyle::Marker => 12.0,
                FillStyle::Hatch => 2.0,
                _ => 1.0,
            });
            e.style.fill = color.clone();
            e.style.fill_style = style;
            e.style.fill_angle = angle;
            // A marker fill's passes are already translucent (`ink::MARKER_FILL`), so a marker area
            // is laid in full strength by default, as the prototype lays its passes.
            e.style.opacity = opacity.unwrap_or(1.0);
            e.parent = anchor(draft, &e);
            let slot = fill_slot(&next, &e, before.as_deref());
            let id = e.id.clone();
            ids.push(id.clone());
            if !draft.insert_at(&mut next, vec![e], slot) {
                warnings.push(json!({"code":"over_lines","say":"The outline was already on the canvas, so this colour lies over it. Use opacity below 0.6 or a highlighter look so the lines stay visible."}));
            }
            warnings.extend(covers_ink(&next, &id, draft.canvas));
        }
    }
    if several && items.is_empty() {
        problems.add("fills", "is empty");
    }
    problems.check()?;
    draft.accept(next, Some(stage), host)?;
    warnings.extend(review::general(draft));
    warnings.extend(review::marker_budget(draft, &ids));
    Ok(receipt(draft, &ids, warnings))
}

/// The group of the strokes that a region drawn as a path lies inside or matches: of the groups
/// whose outlines cover at least half of the region, the one that overlaps it most. None when no
/// group covers half of it.
fn outline_group(document: &Document, region: &[Vec<Point>]) -> Option<String> {
    let mut outlines: BTreeMap<&str, Vec<Vec<Point>>> = BTreeMap::new();
    for e in document.elements.iter().filter(|e| !e.hidden) {
        if let Some(group) = &e.group {
            outlines
                .entry(group)
                .or_default()
                .extend(geometry::lines(document, e));
        }
    }
    let mut best: Option<(f32, &str)> = None;
    for (group, loops) in &outlines {
        let (coverage, overlap) = geometry::overlap(region, loops)?;
        if coverage >= 0.5 && best.is_none_or(|(share, _)| overlap > share) {
            best = Some((overlap, group));
        }
    }
    best.map(|(_, group)| group.to_owned())
}

/// A group name that no element of the document uses as a group or as an ID, stored the way this
/// draft stores groups. A name that is also an ID would select that element instead of the group.
fn fresh_group(draft: &Draft, document: &Document) -> String {
    (1..)
        .map(|n| format!("region-{n}"))
        .find(|name| {
            let stored = draft.group(name);
            !document
                .elements
                .iter()
                .any(|e| e.id == *name || e.group.as_deref() == Some(stored.as_str()))
        })
        .map(|name| draft.group(&name))
        .expect("the names counted up from 1 are unbounded")
}

fn join_region(object: &Object) -> String {
    object.path("region")
}

/// Outlines traced from curves carry more points than a fill needs.
fn thin(points: Vec<Point>) -> Vec<Point> {
    if points.len() <= geometry::MAX_STROKE_POINTS {
        return points;
    }
    let step = points.len().div_ceil(geometry::MAX_STROKE_POINTS);
    points.into_iter().step_by(step).collect()
}

/// Width of handwritten text, good enough to place it before it is drawn.
pub(super) fn text_width(text: &str, size: f32, font: Font) -> f32 {
    let per = match font {
        Font::Mono => 0.6,
        Font::Hand => 0.56,
        _ => 0.54,
    };
    text.chars()
        .map(|c| match c {
            'i' | 'l' | 'j' | 't' | 'f' | '.' | ',' | '\'' | '!' | '|' | ' '
                if font != Font::Mono =>
            {
                per * 0.55
            }
            'm' | 'w' | 'M' | 'W' if font != Font::Mono => per * 1.45,
            c if c.is_uppercase() && font != Font::Mono => per * 1.2,
            _ => per,
        })
        .sum::<f32>()
        * size
}

pub(super) fn wrap(text: &str, width: f32, size: f32, font: Font) -> Vec<String> {
    let mut out = Vec::new();
    for paragraph in text.split('\n') {
        let mut line = String::new();
        for word in paragraph.split(' ') {
            let tried = if line.is_empty() {
                word.to_owned()
            } else {
                format!("{line} {word}")
            };
            if !line.is_empty() && text_width(&tried, size, font) > width {
                out.push(std::mem::replace(&mut line, word.to_owned()));
            } else {
                line = tried;
            }
        }
        out.push(line);
    }
    out
}

pub(super) fn letter(draft: &mut Draft, arguments: &Value, host: &mut dyn Host) -> Outcome {
    let mut problems = Problems::default();
    let call = Object::read(
        arguments,
        "",
        &[
            ("text", &["label", "content"]),
            ("at", &["position", "pos", "xy"]),
            ("size", &["font_size", "fontSize"]),
            ("color", &["stroke", "colour", "text_color"]),
            ("hand", &[]),
            ("font", &[]),
            ("align", &[]),
            ("width", &["max_width", "w"]),
            ("stage", &[]),
            ("group", &["layer"]),
            ("on", &["parent", "attach_to"]),
            ("id", &["element_id"]),
        ],
        &mut problems,
    );
    call.require("text", "what to write", &mut problems);
    call.require("at", "[x,y] of the top left corner", &mut problems);
    let text = call.text("text", 20_000, &mut problems);
    let position = call.point("at", &mut problems);
    let size = call
        .number("size", 4.0..=400.0, &mut problems)
        .unwrap_or(24.0);
    let width = call.number("width", 10.0..=20_000.0, &mut problems);
    let font = call
        .one_of(
            "font",
            Font::NAMES,
            Font::parse,
            &[("handwritten", "hand")],
            &mut problems,
        )
        .unwrap_or(Font::Hand);
    // Only the hand is written here as pen strokes. A typeset font would need a text element,
    // which fits and cuts its own text, so it is made with shapes instead of refused quietly.
    if font != Font::Hand {
        problems.add(
            "font",
            "letter writes handwriting only. For typeset text, make a shapes item with kind \"text\", then revise with style {ids, font}",
        );
    }
    let align = call.align(&mut problems);
    let hand = call.hand(&mut problems);
    let color = call.colour("color", &mut problems);
    let stage = call.stage(&mut problems).unwrap_or(Stage::Detail);
    let group = call.id("group", &mut problems);
    let on = parent(draft, &call, &mut problems);
    let id = call.id("id", &mut problems);
    if let Some(id) = &id {
        check_id(draft, id, "id".into(), &mut HashSet::new(), &mut problems);
    }
    if text.as_ref().is_some_and(|t| t.trim().is_empty()) {
        problems.add("text", "is empty");
    }
    problems.check()?;
    let (Some(text), Some([x, y])) = (text, position) else {
        return Ok(ToolResult::error("text and at are required"));
    };
    let wrapped = match width {
        Some(width) => wrap(&text, width, size, font).join("\n"),
        None => text.clone(),
    };
    let hand = hand.unwrap_or(draft.mode.hand());
    let hand_profile = match hand {
        Hand::Mine => crate::app::hand::saved().unwrap_or_else(|| ink::profile(hand)),
        _ => ink::profile(hand),
    };
    let align = align.unwrap_or(Align::Left);
    let lettering = ink::letter_slanted(&wrapped, size, hand_profile.slant);
    let mut e = Element::new("freehand", 0.0, 0.0);
    e.id = match id {
        Some(id) => id,
        None => draft.new_id(),
    };
    e.y = y;
    e.w = geometry::round(lettering.width.max(1.0));
    e.h = geometry::round(lettering.height.max(1.0));
    // `at` is the top left corner, the top centre for center, or the top right for right.
    e.x = match align {
        Align::Left => x,
        Align::Center => x - e.w / 2.0,
        Align::Right => x - e.w,
    };
    e.d = Some(ink::letter::svg_path(&lettering, align));
    e.closed = false;
    e.author = Some(crate::scene::Author::Ai);
    e.stage = Some(stage);
    e.brush = Some(Brush::Ink);
    e.hand = Some(hand);
    e.group = group.map(|g| draft.group(&g));
    e.style.font = Some(font);
    e.style.font_size = Some(size);
    e.style.align = Some(align);
    let color = color.unwrap_or_else(|| "auto".into());
    e.style.stroke = color;
    e.style.stroke_width = lettering.pen.max(0.6);
    e.style.fill = "transparent".into();
    e.style.fill_style = FillStyle::None;
    e.source = Some(SourceData {
        format: "text".into(),
        text: text.clone(),
    });
    e.parent = on.or_else(|| anchor(draft, &e));
    let ids = vec![e.id.clone()];
    let mut next = draft.stage();
    draft.insert(&mut next, vec![e], None);
    draft.accept(next, Some(stage), host)?;
    let mut warnings = review::off_canvas(draft, &ids);
    if !lettering.missing.is_empty() {
        let shown: String = lettering.missing.iter().take(20).collect();
        warnings.push(json!({"code":"missing_glyphs","say":format!("The hand has no letterforms for: {shown}. They are drawn as a small box.")}));
    }
    // The words are asked for when they appear in the brief, whatever else it says.
    let asked = draft
        .brief
        .to_lowercase()
        .contains(&text.trim().to_lowercase());
    if draft.mode == Mode::Draw
        && draft.profile != Profile::Live
        && !wants_words(&draft.brief)
        && !asked
    {
        warnings.push(json!({"code":"unasked_label","say":"The request did not ask for words. Remove this unless the drawing needs it. If the request did ask for these words, give the request as brief when opening the canvas."}));
    }
    Ok(receipt(draft, &ids, warnings))
}

fn wants_words(brief: &str) -> bool {
    let lower = brief.to_lowercase();
    brief.is_empty()
        || brief.contains(['"', '“', '\''])
        || [
            "label", "text", "word", "write", "letter", "title", "caption", "sign", "name", "say",
            "note", "number", "logo", "poster", "comic", "speech", "diagram", "map",
        ]
        .iter()
        .any(|w| lower.contains(w))
}

#[cfg(test)]
mod tests {
    use super::super::testing::{fails, run};
    use super::super::{Mode, Profile};
    use super::*;
    use crate::scene::{Author, Document};

    #[test]
    fn colour_in_a_hand_drawing_is_a_marker_unless_a_flat_colour_is_asked_for() {
        let mut d = draft();
        run(
            &mut d,
            "draw",
            json!({"group":"box","stage":"contour","strokes":[
                {"id":"left","points":[[100,300],[100,100]]},
                {"id":"right","points":[[300,300],[300,100]]},
                {"id":"top","points":[[100,100],[300,100]]},
                {"id":"bottom","points":[[300,300],[100,300]]}
            ]}),
        );
        run(&mut d, "fill", json!({"region":"box","color":"#ef7f27"}));
        run(
            &mut d,
            "fill",
            json!({"region":"box","color":"#00aa00","style":"solid"}),
        );
        let fills: Vec<(String, FillStyle)> = d
            .document
            .elements
            .iter()
            .filter(|e| e.closed && e.style.fill_style != FillStyle::None)
            .map(|e| (e.style.fill.clone(), e.style.fill_style))
            .collect();
        assert!(
            fills.contains(&("#ef7f27".into(), FillStyle::Marker)),
            "{fills:?}"
        );
        assert!(
            fills.contains(&("#00aa00".into(), FillStyle::Solid)),
            "{fills:?}"
        );
    }

    #[test]
    fn a_closed_hand_stroke_with_a_colour_is_a_marker_by_default() {
        let mut d = draft();
        run(
            &mut d,
            "draw",
            json!({"stage":"colour","strokes":[{"id":"blob","closed":true,"fill":"#ef7f27",
                "points":[[100,100],[300,100],[300,300],[100,300]]}]}),
        );
        let blob = d.document.elements.iter().find(|e| e.id == "blob").unwrap();
        assert_eq!(blob.style.fill_style, FillStyle::Marker);
    }

    #[test]
    fn a_clean_diagram_keeps_a_flat_colour_by_default() {
        let mut d = Draft::new(Document::default(), 0, Profile::Headless, Mode::Diagram);
        run(
            &mut d,
            "shapes",
            json!({"shapes":[{"id":"box","kind":"rect","at":[100,100],"box":[200,80],"fill":"#ef7f27"}]}),
        );
        let boxed = d.document.elements.iter().find(|e| e.id == "box").unwrap();
        assert_eq!(boxed.style.fill_style, FillStyle::Solid);
    }

    /// The element a colour was painted with. Strokes are transparent, so this is the fill.
    fn painted(d: &Draft, colour: &str) -> Element {
        d.document
            .elements
            .iter()
            .find(|e| e.style.fill == colour)
            .cloned()
            .unwrap_or_else(|| panic!("nothing painted {colour}"))
    }

    #[test]
    fn a_path_fill_inside_a_group_takes_that_group_and_moves_with_it() {
        let mut d = draft();
        run(
            &mut d,
            "draw",
            json!({"group":"fox","stage":"contour","strokes":[
                {"points":[[100,100],[400,100],[400,300],[100,300],[100,100]]}
            ]}),
        );
        let value = run(
            &mut d,
            "fill",
            json!({"d":"M150 150 L350 150 L350 250 L150 250 Z","color":"#e8833a"}),
        );
        let fill = painted(&d, "#e8833a");
        assert_eq!(fill.group.as_deref(), Some("fox"), "{value}");
        let before = (fill.x, fill.y);
        run(
            &mut d,
            "revise",
            json!({"move":[{"ids":["fox"],"by":[50,20]}]}),
        );
        let moved = painted(&d, "#e8833a");
        assert_eq!((moved.x, moved.y), (before.0 + 50.0, before.1 + 20.0));
    }

    #[test]
    fn a_point_region_inside_a_group_takes_that_group_too() {
        let mut d = draft();
        run(
            &mut d,
            "draw",
            json!({"group":"fox","strokes":[
                {"points":[[100,100],[400,100],[400,300],[100,300],[100,100]]}
            ]}),
        );
        run(
            &mut d,
            "fill",
            json!({"points":[[150,150],[350,150],[350,250],[150,250]],"color":"#e8833a"}),
        );
        assert_eq!(painted(&d, "#e8833a").group.as_deref(), Some("fox"));
    }

    #[test]
    fn a_path_fill_takes_the_tightest_group_that_covers_it() {
        let mut d = draft();
        run(
            &mut d,
            "draw",
            json!({"strokes":[
                {"group":"body","points":[[100,100],[400,100],[400,300],[100,300],[100,100]]},
                {"group":"eye","points":[[200,150],[240,150],[240,190],[200,190],[200,150]]}
            ]}),
        );
        run(
            &mut d,
            "fill",
            json!({"d":"M210 160 L230 160 L230 180 L210 180 Z","color":"#e8833a"}),
        );
        assert_eq!(painted(&d, "#e8833a").group.as_deref(), Some("eye"));
    }

    #[test]
    fn a_path_fill_outside_every_group_gets_a_named_group_that_moves_it() {
        let mut d = draft();
        run(
            &mut d,
            "draw",
            json!({"group":"fox","strokes":[
                {"points":[[100,100],[400,100],[400,300],[100,300],[100,100]]}
            ]}),
        );
        let value = run(
            &mut d,
            "fill",
            json!({"d":"M600 600 L700 600 L700 700 L600 700 Z","color":"#e8833a"}),
        );
        let fill = painted(&d, "#e8833a");
        let name = fill.group.clone().expect("a path fill always has a group");
        assert_ne!(name, "fox");
        assert_eq!(
            value["groups"][fill.id.as_str()],
            json!(name),
            "the result names the group: {value}"
        );
        let before = (fill.x, fill.y);
        run(
            &mut d,
            "revise",
            json!({"move":[{"ids":[name.clone()],"by":[10,0]}]}),
        );
        let moved = painted(&d, "#e8833a");
        assert_eq!((moved.x, moved.y), (before.0 + 10.0, before.1));
    }

    #[test]
    fn a_generated_group_never_shares_a_name_with_an_element() {
        let mut d = draft();
        run(
            &mut d,
            "draw",
            json!({"strokes":[{"id":"region-1","points":[[100,100],[140,100],[140,140],[100,140],[100,100]]}]}),
        );
        run(
            &mut d,
            "fill",
            json!({"d":"M600 600 L700 600 L700 700 L600 700 Z","color":"#e8833a"}),
        );
        // "region-1" names an element, and a name that names an element would not move the fill.
        assert_eq!(painted(&d, "#e8833a").group.as_deref(), Some("region-2"));
    }

    #[test]
    fn a_path_fill_must_mostly_lie_inside_a_group_to_join_it() {
        let mut d = draft();
        run(
            &mut d,
            "draw",
            json!({"group":"fox","strokes":[
                {"points":[[100,100],[400,100],[400,300],[100,300],[100,100]]}
            ]}),
        );
        // A quarter of this region lies inside the fox, so it is not the fox's colour.
        run(
            &mut d,
            "fill",
            json!({"d":"M350 150 L550 150 L550 250 L350 250 Z","color":"#e8833a"}),
        );
        let group = painted(&d, "#e8833a").group;
        assert!(
            group.is_some() && group.as_deref() != Some("fox"),
            "{group:?}"
        );
    }

    fn draft() -> Draft {
        Draft::new(Document::default(), 0, Profile::Headless, Mode::Draw)
    }

    #[test]
    fn world_strokes_become_elements_with_measured_bounds() {
        let mut d = draft();
        let value = run(
            &mut d,
            "draw",
            json!({
            "stage":"contour","group":"body","color":"#3a241a",
            "strokes":[
                {"points":[[300,200],[340,180],[400,260]],"size":4.6},
                {"d":"M100 100 C100 0 300 0 300 100 Z","brush":"brush","closed":true},
                {"points":[[500,500]]},
                {"points":[[10,10],[20,20]],"x":999,"y":999,"w":400,"h":300}
            ]}),
        );
        let e = &d.document.elements[0];
        assert_eq!([e.x, e.y, e.w, e.h], [300.0, 180.0, 100.0, 80.0]);
        assert_eq!(e.points, [[0.0, 20.0], [40.0, 0.0], [100.0, 80.0]]);
        assert_eq!(
            (e.author, e.stage, e.brush, e.hand),
            (
                Some(Author::Ai),
                Some(Stage::Contour),
                Some(Brush::Ink),
                Some(Hand::Sketch)
            )
        );
        assert_eq!(
            (
                e.style.stroke.as_str(),
                e.style.stroke_width,
                e.style.fill.as_str()
            ),
            ("#3a241a", 4.6, "transparent")
        );
        let curve = &d.document.elements[1];
        assert_eq!(
            [curve.x, curve.y, curve.w, curve.h],
            [100.0, 25.0, 200.0, 75.0]
        );
        assert!(
            curve.closed && curve.d.as_deref().unwrap().starts_with("M0 75C0 -25"),
            "{:?}",
            curve.d
        );
        // The retired `brush` is still accepted, and draws an ink stroke.
        assert_eq!(curve.brush, Some(crate::scene::Brush::Ink));
        assert_eq!(d.document.elements[2].points.len(), 2, "a dot is a stroke");
        assert_eq!(value["counts"]["contour"], 4);
        assert_eq!(value["elements"]["s1"], json!([300, 180, 100, 80]));
        assert!(value["warnings"].to_string().contains("box_ignored"));
        assert_eq!(value["revision"], 1);
    }

    #[test]
    fn models_may_vary_the_spelling_but_not_invent_fields() {
        let mut d = draft();
        run(
            &mut d,
            "draw",
            json!({"strokes": "[{\"path\":\"M0 0 L10 10\",\"stroke\":\"red\",\"width\":\"4\"}]"}),
        );
        run(
            &mut d,
            "draw",
            json!({"strokes": [[[0,0],[5,5]], "M0 0 L9 9", {"pts":[0,0,8,8],"style":{"stroke":"#123456","stroke_width":7}}]}),
        );
        assert_eq!(d.document.elements[0].style.stroke, "#e03131");
        assert_eq!(d.document.elements[3].style.stroke_width, 7.0);
        let error = fails(
            &mut d,
            "draw",
            json!({
            "stage":"outlines","colur":"red",
            "strokes":[
                {"points":[[0,0],[1,1]],"opactiy":0.5,"brush":"charcoal"},
                {"points":[[0,0],["a",1]]},
                {"d":"M0 0","points":[[0,0],[1,1]]},
                {"kind":"ellipse","points":[[0,0],[1,1]]},
                {"style":{"stroke_colr":"red"},"points":[[0,0],[1,1]]}
            ]}),
        );
        for expected in [
            "colur",
            "did you mean `color`",
            "strokes[0].opactiy",
            "did you mean `opacity`",
            "strokes[0].brush",
            "strokes[1].points[1]",
            "not both",
            "use shapes for a ellipse",
            "strokes[4].style.stroke_colr",
            "outlines",
        ] {
            assert!(error.contains(expected), "missing {expected}: {error}");
        }
        assert_eq!(
            d.document.elements.len(),
            4,
            "nothing from a bad call is drawn"
        );
        assert!(fails(&mut d, "draw", json!({"strokes":[]})).contains("is empty"));
        assert!(fails(&mut d, "draw", json!({})).contains("required"));
        assert!(fails(&mut d, "draw", json!({"strokes":"not json"})).contains("strokes[0].d"));
    }

    #[test]
    fn a_path_with_pen_lifts_becomes_several_strokes() {
        let mut d = draft();
        run(
            &mut d,
            "draw",
            json!({"strokes":[{"id":"w","d":"M0 0 L50 10 M0 20 L50 30 M0 40 L50 50"}]}),
        );
        let ids: Vec<_> = d.document.elements.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, ["w.1", "w.2", "w.3"]);
    }

    #[test]
    fn a_marker_region_too_intricate_to_clip_is_named_in_the_fill_result() {
        // A zigzag with 1,600 teeth: its clipping sweep exceeds the budget, so its passes cannot be
        // clipped to it. The fill still paints (as a solid wash), and the result says which element.
        let mut d = draft();
        let mut path = String::from("M0 0");
        for i in 1..=1_600 {
            path.push_str(&format!(" L{} {}", i as f32 * 0.5, (i % 2) * 100));
        }
        path.push_str(" L800 200 L0 200 Z");
        let value = run(
            &mut d,
            "fill",
            json!({"region": path, "color": "#ef7f27", "style": "marker"}),
        );
        let fill = d
            .document
            .elements
            .iter()
            .find(|e| e.style.fill_style == FillStyle::Marker)
            .expect("the fill was added");
        let warning = value["warnings"]
            .as_array()
            .and_then(|w| w.iter().find(|w| w["code"] == "marker_clip_budget"))
            .unwrap_or_else(|| panic!("no budget warning: {value}"));
        assert_eq!(warning["ids"][0], fill.id.as_str());
        assert!(warning["say"].as_str().unwrap().contains(&fill.id));
        // A simple region of the same colour is not reported.
        let mut simple = draft();
        let value = run(
            &mut simple,
            "fill",
            json!({"region": "M0 0 L100 0 L100 100 L0 100 Z", "color": "#ef7f27", "style": "marker"}),
        );
        assert!(!value.to_string().contains("marker_clip_budget"), "{value}");
    }

    #[test]
    fn marker_fill_from_a_group_of_strokes_keeps_its_boundary() {
        let mut d = draft();
        run(
            &mut d,
            "draw",
            json!({"group":"box","stage":"contour","strokes":[
                {"id":"left","points":[[100,300],[100,100]]},
                {"id":"right","points":[[300,300],[300,100]]},
                {"id":"top","points":[[100,100],[300,100]]},
                {"id":"bottom","points":[[300,300],[100,300]]}
            ]}),
        );
        run(
            &mut d,
            "fill",
            json!({"region":"box","color":"#ef7f27","style":"marker"}),
        );
        let fill = d
            .document
            .elements
            .iter()
            .find(|e| e.style.fill_style == FillStyle::Marker)
            .unwrap();
        assert_eq!(fill.group.as_deref(), Some("box"));
        assert!(fill.closed);
        let rings = crate::ink::fill::region(&fill.points, fill.d.as_deref());
        let outside_mark = vec![
            [-50.0, -50.0],
            [fill.w + 50.0, -50.0],
            [fill.w + 50.0, fill.h + 50.0],
            [-50.0, fill.h + 50.0],
        ];
        let clipped = crate::render::fill::intersection(&rings, &outside_mark).unwrap();
        assert!(
            clipped
                .polygons
                .iter()
                .any(|p| crate::geometry::inside([fill.w / 2.0, fill.h / 2.0], p))
        );
        assert!(clipped.polygons.iter().flatten().all(|p| p[0] >= -0.02
            && p[1] >= -0.02
            && p[0] <= fill.w + 0.02
            && p[1] <= fill.h + 0.02));
    }

    #[test]
    fn a_group_of_open_strokes_fills_only_where_they_meet() {
        // A square drawn as four strokes, out of order and some reversed: it closes exactly.
        let mut d = draft();
        run(
            &mut d,
            "draw",
            json!({"group":"box","strokes":[
                {"id":"s1","points":[[100,300],[100,100]]},
                {"id":"s2","points":[[300,300],[300,100]]},
                {"id":"s3","points":[[100,100],[300,100]]},
                {"id":"s4","points":[[300,300],[100,300]]}
            ]}),
        );
        let before = d.document.elements.len();
        let value = run(&mut d, "fill", json!({"region":"box","color":"orange"}));
        assert_eq!(d.document.elements.len(), before + 1, "{value}");
        let fill = d.document.elements.last().unwrap().clone();
        let points: Vec<Point> = geometry::lines(&d.document, &fill)
            .into_iter()
            .flatten()
            .collect();
        let lo = points
            .iter()
            .fold([f32::MAX; 2], |m, p| [m[0].min(p[0]), m[1].min(p[1])]);
        let hi = points
            .iter()
            .fold([f32::MIN; 2], |m, p| [m[0].max(p[0]), m[1].max(p[1])]);
        assert!(
            lo[0] >= 97.0 && lo[1] >= 97.0 && hi[0] <= 303.0 && hi[1] <= 303.0,
            "{lo:?} {hi:?}"
        );
        assert!(
            value
                .get("warnings")
                .is_none_or(|w| !w.to_string().contains("open_region"))
        );

        // A small gap (30 units) is closed, and the warning says so.
        let mut d = draft();
        run(
            &mut d,
            "draw",
            json!({"group":"small","strokes":[
                {"id":"a","points":[[100,300],[100,100]]},
                {"id":"b","points":[[100,100],[300,100]]},
                {"id":"c","points":[[300,100],[300,300]]},
                {"id":"e","points":[[300,300],[130,300]]}
            ]}),
        );
        let value = run(&mut d, "fill", json!({"region":"small","color":"orange"}));
        assert_eq!(d.document.elements.len(), 5, "{value}");
        assert!(value.to_string().contains("open_region"), "{value}");

        // A wide gap (200 units) is not closed: nothing is filled and the strokes are named.
        let mut d = draft();
        run(
            &mut d,
            "draw",
            json!({"group":"cup","strokes":[
                {"id":"left","points":[[100,300],[100,100]]},
                {"id":"top","points":[[100,100],[300,100]]},
                {"id":"right","points":[[300,100],[300,300]]}
            ]}),
        );
        let value = run(&mut d, "fill", json!({"region":"cup","color":"orange"}));
        assert_eq!(d.document.elements.len(), 3, "{value}");
        let warning = value.to_string();
        assert!(
            warning.contains("open_region") && warning.contains("do not meet"),
            "{warning}"
        );
        assert!(
            warning.contains("left") && warning.contains("right"),
            "{warning}"
        );
        assert!(warning.contains("200"), "{warning}");
    }

    #[test]
    fn a_hatch_fill_must_have_a_colour_that_shows() {
        let mut d = draft();
        let error = fails(
            &mut d,
            "fill",
            json!({"region":"M100 100 L400 100 L400 300 L100 300 Z","color":"transparent","style":"hatch"}),
        );
        assert!(
            error.contains("color") && error.contains("draws nothing"),
            "{error}"
        );
        assert!(
            d.document.elements.is_empty(),
            "nothing is added on an error"
        );
        run(
            &mut d,
            "fill",
            json!({"region":"M100 100 L400 100 L400 300 L100 300 Z","color":"#cc3300","style":"hatch","size":1}),
        );
        let e = &d.document.elements[0];
        assert_eq!(
            (e.style.fill_style, e.style.fill.as_str(), e.closed),
            (FillStyle::Hatch, "#cc3300", true)
        );
        assert!(e.style.stroke_width > 0.0 && e.style.fill != "transparent");
    }

    #[test]
    fn a_group_of_closed_strokes_fills_each_loop() {
        let mut d = draft();
        run(
            &mut d,
            "draw",
            json!({"group":"rings","strokes":[
                {"id":"outer","points":[[100,100],[300,100],[300,300],[100,300],[100,100]],"closed":true},
                {"id":"inner","points":[[150,150],[250,150],[250,250],[150,250],[150,150]],"closed":true}
            ]}),
        );
        let value = run(&mut d, "fill", json!({"region":"rings","color":"orange"}));
        assert_eq!(d.document.elements.len(), 4, "{value}");
        assert!(
            value
                .get("warnings")
                .is_none_or(|w| !w.to_string().contains("open_region"))
        );
    }

    #[test]
    fn a_fill_without_a_group_takes_the_group_of_its_closed_region() {
        let mut d = draft();
        run(
            &mut d,
            "draw",
            json!({"group":"head","stage":"detail","strokes":[{"id":"ear","closed":true,"points":[[300,300],[250,200],[300,100],[350,200]]}]}),
        );
        let value = run(
            &mut d,
            "fill",
            json!({"region":["ear"],"color":"#cc3300","style":"marker"}),
        );
        let fill = d
            .document
            .elements
            .iter()
            .find(|e| e.style.fill_style == FillStyle::Marker && e.id != "ear")
            .expect("a marker fill");
        assert_eq!(fill.group, Some(d.group("head")));
        // Every filled element reports its group next to its box.
        let fill_id = fill.id.clone();
        assert_eq!(value["groups"][&fill_id], json!("head"), "{value}");
    }

    fn ids(d: &Draft) -> Vec<String> {
        d.document.elements.iter().map(|e| e.id.clone()).collect()
    }

    fn warns_covers_ink(value: &Value) -> bool {
        value
            .get("warnings")
            .is_some_and(|w| w.to_string().contains("covers_ink"))
    }

    #[test]
    fn a_look_beside_a_list_of_fills_is_every_items_default() {
        let mut d = draft();
        run(
            &mut d,
            "fill",
            json!({"color":"#3366ff","style":"solid","fills":[
                {"id":"f1","region":"M0 0 L100 0 L100 100 Z"},
                {"id":"f2","region":"M200 0 L300 0 L300 100 Z","color":"#ff0000"}]}),
        );
        assert_eq!(d.element("f1").unwrap().style.fill, "#3366ff");
        assert_eq!(d.element("f2").unwrap().style.fill, "#ff0000");
    }

    #[test]
    fn element_id_names_the_new_colour_area_and_a_conflict_refuses() {
        // Where the top-level `id` is the drawing (headless) or is stripped by a script
        // run, `element_id` is the name that reaches this handler for the new area.
        let mut d = draft();
        run(
            &mut d,
            "fill",
            json!({"region":"M0 0 L100 0 L100 100 Z","color":"#ff0000","element_id":"wash"}),
        );
        assert_eq!(d.element("wash").unwrap().style.fill, "#ff0000");
        // Both names with different values refuse, and change nothing.
        let before = d.document.clone();
        let error = fails(
            &mut d,
            "fill",
            json!({"region":"M200 0 L300 0 L300 100 Z","color":"#ff0000","id":"one","element_id":"two"}),
        );
        assert!(error.contains("given twice"), "{error}");
        assert_eq!(d.document, before);
        // The same name under both spellings is one name.
        run(
            &mut d,
            "fill",
            json!({"region":"M200 0 L300 0 L300 100 Z","color":"#00ff00","id":"tint","element_id":"tint"}),
        );
        assert!(d.element("tint").is_some());
        // Each item of several fills keeps its own `id`, nested below the top level.
        run(
            &mut d,
            "fill",
            json!({"fills":[
                {"region":"M400 0 L500 0 L500 100 Z","color":"#0000ff","id":"nested1"},
                {"region":"M600 0 L700 0 L700 100 Z","color":"#ffff00","element_id":"nested2"}]}),
        );
        assert!(d.element("nested1").is_some());
        assert!(d.element("nested2").is_some());
    }

    #[test]
    fn a_receipt_lists_every_new_id_past_sixty() {
        let mut d = draft();
        let strokes: Vec<Value> = (0..70)
            .map(|i| json!({"id": format!("k{i}"), "points": [[i * 10, 0], [i * 10 + 5, 20]]}))
            .collect();
        let value = run(&mut d, "draw", json!({"strokes": strokes}));
        assert_eq!(value["not_listed"], 10);
        assert_eq!(value["more_ids"].as_array().unwrap().len(), 10);
        assert_eq!(value["more_ids"][9], "k69");
    }

    #[test]
    fn colour_areas_stack_by_size_and_lie_under_the_ink() {
        let mut d = draft();
        run(
            &mut d,
            "draw",
            json!({"group":"building","strokes":[{"id":"wall","points":[[100,100],[300,100],[300,300],[100,300],[100,100]]}]}),
        );
        run(
            &mut d,
            "draw",
            json!({"strokes":[{"id":"ink1","points":[[150,150],[250,250]]}]}),
        );
        // The building and one window in the same call; a second window in a later call.
        let same = run(
            &mut d,
            "fill",
            json!({"fills":[
                {"region":["wall"],"color":"#c86432","id":"tint"},
                {"region":"M120 120 H180 V180 H120 Z","color":"#ffffff","id":"window1"}
            ]}),
        );
        assert!(!warns_covers_ink(&same), "{same}");
        run(
            &mut d,
            "fill",
            json!({"region":"M200 200 H240 V240 H200 Z","color":"#224488","id":"window2"}),
        );
        // A sky filled last lies under the building and windows, and hides none of them.
        let sky = run(
            &mut d,
            "fill",
            json!({"region":"M0 0 H400 V400 H0 Z","color":"#99ccff","style":"solid","id":"sky"}),
        );
        assert!(!warns_covers_ink(&sky), "{sky}");
        assert_eq!(
            ids(&d),
            ["sky", "tint", "window1", "window2", "wall", "ink1"]
        );
        // Saved and read back by the next call, the order holds.
        let again = Draft::new(
            (*d.document).clone(),
            d.revision,
            Profile::Headless,
            Mode::Draw,
        );
        assert_eq!(ids(&again), ids(&d));
    }

    #[test]
    fn a_colour_area_never_covers_a_pen_wash_drawn_before_it() {
        let mut d = draft();
        run(
            &mut d,
            "draw",
            json!({"stage":"colour","strokes":[{"id":"pen","points":[[120,120],[180,180]]}]}),
        );
        run(
            &mut d,
            "fill",
            json!({"region":"M100 100 H300 V300 H100 Z","color":"#ff0000","id":"wash"}),
        );
        assert_eq!(ids(&d), ["wash", "pen"]);
    }

    #[test]
    fn revise_moves_a_colour_area_behind_or_in_front_of_another() {
        let mut d = draft();
        run(
            &mut d,
            "fill",
            json!({"region":"M0 0 H200 V200 H0 Z","color":"#eeeeee","id":"ground"}),
        );
        run(
            &mut d,
            "draw",
            json!({"strokes":[{"id":"ink1","points":[[10,10],[90,90]]}]}),
        );
        run(
            &mut d,
            "fill",
            json!({"region":"M10 10 H30 V30 H10 Z","color":"#ff0000","id":"dot"}),
        );
        assert_eq!(ids(&d), ["ground", "dot", "ink1"]);
        run(&mut d, "revise", json!({"back":["dot"]}));
        assert_eq!(ids(&d), ["dot", "ground", "ink1"]);
        run(&mut d, "revise", json!({"front":["dot"]}));
        assert_eq!(ids(&d), ["ground", "ink1", "dot"]);
        run(&mut d, "revise", json!({"backward":["dot"]}));
        assert_eq!(ids(&d), ["ground", "dot", "ink1"]);
        // The same from a fresh draft, as each headless call makes one.
        let mut next = Draft::new(
            (*d.document).clone(),
            d.revision,
            Profile::Headless,
            Mode::Draw,
        );
        run(&mut next, "revise", json!({"back":["dot"]}));
        assert_eq!(ids(&next), ["dot", "ground", "ink1"]);
    }

    #[test]
    fn a_solid_colour_over_pen_washes_is_warned_about_and_a_marker_is_not() {
        let mut d = draft();
        run(
            &mut d,
            "draw",
            json!({"stage":"colour","strokes":[
                {"id":"p1","points":[[120,120],[160,120]]},
                {"id":"p2","points":[[120,140],[160,140]]},
                {"id":"p3","points":[[120,160],[160,160]]},
                {"id":"p4","points":[[120,180],[160,180]]}
            ]}),
        );
        run(
            &mut d,
            "fill",
            json!({"region":"M100 100 H300 V300 H100 Z","color":"#ff0000","style":"solid","id":"sky"}),
        );
        // The rule keeps the fill under the pen washes, so none is hidden and nothing warns.
        assert!(covers_ink(&d.document, "sky", d.canvas).is_none());
        // Put the fill on top by hand to see the warning it would get.
        let at = d
            .document
            .elements
            .iter()
            .position(|e| e.id == "sky")
            .unwrap();
        let sky = d.document_mut().elements.remove(at);
        d.document_mut().elements.push(sky);
        let value = covers_ink(&d.document, "sky", d.canvas).expect("covers_ink");
        assert_eq!(value["count"], json!(4), "{value}");
        assert!(value["say"].as_str().unwrap().contains("marker"));
        d.document_mut()
            .elements
            .last_mut()
            .unwrap()
            .style
            .fill_style = FillStyle::Marker;
        assert!(covers_ink(&d.document, "sky", d.canvas).is_none());
    }

    #[test]
    fn fills_lie_under_their_outline_and_keep_its_group() {
        let mut d = draft();
        run(
            &mut d,
            "draw",
            json!({"group":"far","strokes":[{"id":"hill","points":[[0,400],[600,380],[1200,400]]}]}),
        );
        run(
            &mut d,
            "draw",
            json!({"group":"head","strokes":[{"id":"left","points":[[300,300],[250,200],[300,100]]},{"id":"right","points":[[302,101],[350,200],[301,299]]}]}),
        );
        let value = run(
            &mut d,
            "fill",
            json!({"region":["left","right"],"color":"orange","style":"hatch","angle":45}),
        );
        let order: Vec<_> = d.document.elements.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(order[0], "hill");
        assert_eq!(&order[2..], ["left", "right"]);
        let fill = &d.document.elements[1];
        assert_eq!(
            (fill.group.as_deref(), fill.stage, fill.closed),
            (Some("head"), Some(Stage::Colour), true)
        );
        assert_eq!(
            (
                fill.style.stroke.as_str(),
                fill.style.fill_style,
                fill.style.fill_angle
            ),
            ("transparent", FillStyle::Hatch, Some(45.0))
        );
        assert!(
            value
                .get("warnings")
                .is_none_or(|w| !w.to_string().contains("open_region")),
            "{value}"
        );
        let value = run(&mut d, "fill", json!({"region":"hill","color":"green"}));
        assert!(value["warnings"].to_string().contains("open_region"));
        run(
            &mut d,
            "fill",
            json!({"d":"M0 0 L90 0 L90 90 Z","color":"#abcabc"}),
        );
        run(
            &mut d,
            "fill",
            json!({"fills":[{"region":"M0 0 L90 0 L90 90 Z","color":"#eee"},{"region":[[0,0],[50,0],[50,50]],"color":"#ddd","style":"marker"}]}),
        );
        assert!(
            fails(&mut d, "fill", json!({"region":["nothing"],"color":"red"}))
                .contains("no element or group")
        );
        assert!(
            fails(&mut d, "fill", json!({"region":"M0 0 L9 0","color":"rad"}))
                .contains("not a colour")
        );
        assert!(
            fails(
                &mut d,
                "fill",
                json!({"region":"M0 0 L90 0 L90 90 Z","color":"#eee","colro":"oops"})
            )
            .contains("did you mean"),
            "a single fill call reports its own unknown fields too"
        );
        assert!(
            fails(&mut d, "fill", json!({"region":"M0 0 L90 0","color":"red"}))
                .contains("encloses no area")
        );
        assert!(
            fails(
                &mut d,
                "fill",
                json!({"fills":[{"region":"head","color":"red","stile":"hatch"}]})
            )
            .contains("fills[0].stile")
        );
    }

    #[test]
    fn drawing_behind_keeps_the_nearer_thing_on_top() {
        let mut d = draft();
        run(
            &mut d,
            "draw",
            json!({"group":"pet","strokes":[{"id":"cat","points":[[0,0],[10,10]]}]}),
        );
        run(
            &mut d,
            "draw",
            json!({"behind":"cat","strokes":[{"id":"sofa","points":[[0,0],[10,10]]}]}),
        );
        assert_eq!(
            d.document
                .elements
                .iter()
                .map(|e| e.id.as_str())
                .collect::<Vec<_>>(),
            ["sofa", "cat"]
        );
    }

    #[test]
    fn annotations_attach_to_what_they_mark() {
        let mut doc = Document::default();
        let mut code = Element::new("code", 300.0, 300.0);
        code.id = "card".into();
        code.code = Some(crate::scene::CodeData {
            text: "x".into(),
            ..Default::default()
        });
        doc.elements.push(code);
        let mut d = Draft::new(doc, 0, Profile::Editor, Mode::Annotate);
        run(
            &mut d,
            "draw",
            json!({"strokes":[{"points":[[300,300],[320,310]]},{"points":[[900,900],[950,950]]}]}),
        );
        let added: Vec<_> = d.added().map(|e| e.parent.clone()).collect();
        assert_eq!(added, [Some("card".to_owned()), None]);
    }

    #[test]
    fn letter_alignment_is_measured_from_at() {
        for (align, want) in [("center", 300.0), ("right", 300.0)] {
            let mut d = draft();
            run(
                &mut d,
                "letter",
                json!({"text":"Fox den","at":[300,50],"size":30,"align":align}),
            );
            let e = &d.document.elements[0];
            let centre = e.x + e.w / 2.0;
            let right = e.x + e.w;
            if align == "center" {
                assert!((centre - want).abs() < 1.0, "centre at {centre}");
            } else {
                assert!((right - want).abs() < 1.0, "right edge at {right}");
            }
        }
        let mut d = draft();
        run(
            &mut d,
            "letter",
            json!({"text":"Fox","at":[300,50],"size":30}),
        );
        assert_eq!(d.document.elements[0].x, 300.0);
    }

    #[test]
    fn words_the_brief_asks_for_are_not_flagged() {
        let mut d = draft();
        d.brief = "a sign that says Fox den".into();
        let value = run(
            &mut d,
            "letter",
            json!({"text":"Fox den","at":[100,50],"size":30}),
        );
        assert!(
            !value["warnings"].to_string().contains("unasked_label"),
            "{value}"
        );
        let mut d = draft();
        d.brief = "a fox".into();
        let value = run(
            &mut d,
            "letter",
            json!({"text":"Fox den","at":[100,50],"size":30}),
        );
        assert!(
            value["warnings"].to_string().contains("unasked_label"),
            "{value}"
        );
        assert!(value["warnings"].to_string().contains("brief"), "{value}");
    }

    #[test]
    fn letters_are_editable_handwriting_with_a_measured_box() {
        let mut d = draft();
        d.brief = "a fox".into();
        let value = run(
            &mut d,
            "letter",
            json!({"text":"Fox den","at":[100,50],"size":30,"width":60}),
        );
        let e = &d.document.elements[0];
        assert_eq!(e.kind.as_str(), "freehand");
        assert_eq!(e.style.font, Some(Font::Hand));
        assert_eq!(
            e.label, None,
            "text goes to source, not label, now it is strokes"
        );
        assert_eq!(
            e.source
                .as_ref()
                .map(|s| (s.format.as_str(), s.text.as_str())),
            Some(("text", "Fox den"))
        );
        assert!(e.d.as_deref().is_some_and(|d| d.matches('M').count() > 1));
        assert!(e.h > 60.0, "wrapped to two lines: {}", e.h);
        assert!(value["warnings"].to_string().contains("unasked_label"));
        assert!(fails(&mut d, "letter", json!({"text":" "})).contains("at"));
    }

    #[test]
    fn letter_writes_only_the_hand() {
        // A typeset font used to come out as the hand, so it is refused instead.
        for font in ["sans", "serif", "mono"] {
            let mut d = draft();
            let message = fails(
                &mut d,
                "letter",
                json!({"text":"Fox den","at":[100,50],"font":font}),
            );
            assert!(message.contains("shapes"), "{font}: {message}");
            assert!(d.document.elements.is_empty(), "{font} wrote something");
        }
        for font in ["hand", "handwritten"] {
            let mut d = draft();
            run(
                &mut d,
                "letter",
                json!({"text":"Fox den","at":[100,50],"font":font}),
            );
            let e = &d.document.elements[0];
            assert_eq!(e.kind.as_str(), "freehand");
            assert_eq!(e.style.font, Some(Font::Hand));
        }
    }
}
