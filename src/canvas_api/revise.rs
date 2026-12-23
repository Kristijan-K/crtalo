//! Changing part of a drawing without resending the rest.
use super::args::{Field, Object, Problems, at};
use super::draw::{self, LOOK, Look, fields};
use super::geometry::{self, Point, Rect};
use super::shapes::{SMART_GRID_FIELDS, SmartGridStyle};
use super::stencils;
use super::{Draft, Host, Outcome, ToolResult, review};
use crate::scene::{Document, Element, Font, detach_deleted};
use kurbo::Affine;
use serde_json::{Value, json};
use std::collections::HashSet;

/// Keeps only a connector's two end points, dropping interior route vertices left by smart-grid
/// routing or a pinned drag. Manual via points on a non-smart connector are never dropped here.
fn keep_connector_endpoints(e: &mut Element) {
    if !matches!(e.kind.as_str(), "line" | "arrow") || e.points.len() <= 2 {
        return;
    }
    let first = e.points[0];
    let last = *e.points.last().expect("at least two points");
    e.points.clear();
    e.points.push(first);
    e.points.push(last);
}

const IDS: Field = ("ids", &["id", "group", "elements"]);

/// Moves, scales or turns an element's geometry.
fn transform(e: &mut Element, f: impl Fn(Point) -> Point, affine: Affine) {
    let line = e.d.is_some() || e.points.len() >= 2;
    if line {
        if let Some(d) = &e.d {
            let local = Affine::translate((f64::from(e.x), f64::from(e.y)));
            if let Some(path) = geometry::transform_path(d, affine * local)
                .and_then(|d| geometry::parse_path(&d).ok())
            {
                let time = std::mem::take(&mut e.time_ms);
                draw::set_line(e, &draw::Line::Path(Box::new(path)));
                e.time_ms = time;
            }
            return;
        }
        let points: Vec<Point> = e
            .points
            .iter()
            .map(|p| f([e.x + p[0], e.y + p[1]]))
            .collect();
        // Point counts must not change, or recorded pressure, tilt and time would no longer match.
        let b = geometry::bounds(&points)
            .unwrap_or_default()
            .map(geometry::round);
        [e.x, e.y, e.w, e.h] = b;
        e.points = points
            .iter()
            .map(|p| [geometry::round(p[0] - b[0]), geometry::round(p[1] - b[1])])
            .collect();
        return;
    }
    let corners = [[e.x, e.y], [e.x + e.w, e.y + e.h]].map(f);
    if let Some(b) = geometry::bounds(&corners) {
        [e.x, e.y, e.w, e.h] = b.map(geometry::round);
    }
}

fn centre(document: &Document, ids: &[String]) -> Point {
    let b: Rect = geometry::union_all(
        document
            .elements
            .iter()
            .filter(|e| ids.contains(&e.id))
            .map(|e| geometry::element_bounds(document, e)),
    )
    .unwrap_or_default();
    [b[0] + b[2] / 2.0, b[1] + b[3] / 2.0]
}

/// Marks travel with what they are attached to.
fn with_children(document: &Document, ids: &[String]) -> Vec<String> {
    crate::objects::descendants(document, ids)
}

/// A colour area laid by `fill`: a closed stroke with no outline of its own.
pub(super) fn is_fill(e: &Element) -> bool {
    e.kind == "freehand"
        && e.closed
        && e.style.stroke == "transparent"
        && !e.style.fill.is_empty()
        && e.style.fill != "transparent"
}

/// Whether a fill's area is the region an outline encloses: it lies inside the outline's
/// bounds and covers at least half of them. A fill of something small inside the outline (an
/// eye inside a head) does not count.
fn fills_region(fill: Rect, outline: Rect) -> bool {
    let slack = (geometry::diagonal(outline) * 0.03).max(4.0);
    geometry::inside(fill, outline, slack) && fill[2] * fill[3] >= 0.5 * outline[2] * outline[3]
}

/// Colour areas that belong to these strokes: each fills one of them, or the region they make
/// together. They are separate elements, so without this a moved, scaled or turned outline would
/// leave its colour behind.
fn fills_of(document: &Document, ids: &[String]) -> Vec<String> {
    let outlines: Vec<Rect> = document
        .elements
        .iter()
        .filter(|e| ids.contains(&e.id) && !is_fill(e))
        .filter(|e| matches!(e.kind.as_str(), "freehand" | "line" | "arrow"))
        .map(|e| geometry::element_bounds(document, e))
        .collect();
    let Some(all) = geometry::union_all(outlines.iter().copied()) else {
        return Vec::new();
    };
    document
        .elements
        .iter()
        .filter(|e| is_fill(e) && !ids.contains(&e.id))
        .filter(|e| {
            let b = geometry::element_bounds(document, e);
            fills_region(b, all) || outlines.iter().any(|o| fills_region(b, *o))
        })
        .map(|e| e.id.clone())
        .collect()
}

/// What a move, scale or turn of `ids` carries: their marks and their colour areas.
fn carried(document: &Document, ids: &[String]) -> Vec<String> {
    let mut all = with_children(document, ids);
    for id in fills_of(document, &all) {
        if !all.contains(&id) {
            all.push(id);
        }
    }
    all
}

pub(super) fn revise(draft: &mut Draft, arguments: &Value, host: &mut dyn Host) -> Outcome {
    let mut problems = Problems::default();
    let call = Object::read(
        arguments,
        "",
        &[
            ("move", &["translate"]),
            ("scale", &["resize"]),
            ("rotate", &["turn"]),
            ("style", &["restyle"]),
            ("recolor", &["recolour"]),
            ("replace", &["redraw", "update"]),
            ("delete", &["remove", "delete_ids"]),
            ("front", &["to_front"]),
            ("back", &["to_back"]),
            ("duplicate", &["clone"]),
            ("group", &["group_into"]),
            ("ungroup", &["ungroup_all"]),
            ("lock", &[]),
            ("unlock", &[]),
            ("hide", &[]),
            ("show", &[]),
            ("forward", &["raise", "bring_forward"]),
            ("backward", &["lower", "send_backward"]),
            ("flip", &["mirror"]),
            ("match", &["match_size", "size_to"]),
            ("boolean", &["combine"]),
            ("ports", &[]),
            ("stencil", &[]),
            ("link", &[]),
            ("ids", &["id", "elements"]),
        ],
        &mut problems,
    );
    let mut next = draft.stage();
    let mut touched: Vec<String> = Vec::new();
    let mut stale: Vec<Value> = Vec::new();
    let mut registry: Option<crate::packs::Registry> = None;
    let top_ids = if call.has("ids") {
        let names = call.strings("ids", 2_000, &mut problems);
        draft.resolve(&names, &call.path("ids"), &mut problems)
    } else {
        Vec::new()
    };

    for (i, item) in call.list("replace", 200, &mut problems).iter().enumerate() {
        let path = at("replace", i);
        let own = fields(&[
            ("id", &[]),
            ("points", &["pts", "coords"]),
            ("d", &["path"]),
            ("pressure", &[]),
            ("label", &["text"]),
            ("at", &["position"]),
            ("size_wh", &["box"]),
            ("style", &[]),
            ("stencil", &[]),
            ("look", &[]),
        ]);
        let mut object = Object::read(item, &path, &own, &mut problems);
        object.flatten("style", LOOK, &mut problems);
        if !object.require("id", "the element to replace", &mut problems) {
            continue;
        }
        let Some(name) = object.id("id", &mut problems) else {
            continue;
        };
        let found = draft.resolve(
            std::slice::from_ref(&name),
            &object.path("id"),
            &mut problems,
        );
        let [id] = found.as_slice() else {
            if found.len() > 1 {
                problems.add(object.path("id"), format!("{name:?} is a group of {}; replace its strokes one by one, or delete it and draw again", found.len()));
            }
            continue;
        };
        if object.has("stencil") {
            let Some(wanted) = object.text("stencil", 200, &mut problems) else {
                continue;
            };
            let icon_look = if object.has("look") {
                object.one_of(
                    "look",
                    &["picture", "ink"],
                    |v| match v {
                        "picture" => Some(crate::ai::IconLook::Picture),
                        "ink" => Some(crate::ai::IconLook::Ink),
                        _ => None,
                    },
                    &[],
                    &mut problems,
                )
            } else {
                None
            };
            let reg = registry.get_or_insert_with(crate::packs::Registry::load);
            match stencils::replace_stencil(draft, &mut next, id, &wanted, reg, host, icon_look) {
                Ok(extra) => {
                    touched.push(id.clone());
                    touched.extend(extra);
                }
                Err(error) => problems.add(&path, error),
            }
            continue;
        }
        let look = Look::read(&object, &mut problems);
        let line = (object.has("points") || object.has("d"))
            .then(|| draw::read_line(&object, &mut problems))
            .flatten();
        let label = object.text("label", 20_000, &mut problems);
        let position = object.point("at", &mut problems);
        let size = object.pair("size_wh", 0.0..=20_000.0, &mut problems);
        // The colour areas this outline encloses, found while it still has its old shape.
        let colour = if line.is_some() {
            fills_of(&next, std::slice::from_ref(id))
        } else {
            Vec::new()
        };
        let Some(e) = next.elements.iter_mut().find(|e| &e.id == id) else {
            continue;
        };
        if let Some(line) = &line {
            if !matches!(e.kind.as_str(), "freehand" | "line" | "arrow") {
                problems.add(
                    &object.path,
                    format!("{id} is a {}, which has no points", e.kind),
                );
                continue;
            }
            draw::set_line(e, line);
        }
        if let Some(label) = label {
            e.label = (!label.is_empty()).then_some(label);
        }
        if let Some([x, y]) = position {
            (e.x, e.y) = (x, y);
        }
        if let Some([w, h]) = size {
            (e.w, e.h) = (w, h);
        }
        look.apply(e, draft);
        touched.push(id.clone());
        let closed = line.as_ref().is_some_and(draw::is_closed_path);
        let old = draft
            .element(id)
            .map(|o| geometry::element_bounds(&draft.document, o));
        let shape = next.elements.iter().find(|e| &e.id == id).cloned();
        // A colour area that was this one closed outline takes its new shape; one made from
        // several strokes cannot be worked out again here, so it is named for a new fill.
        for fill_id in colour {
            let Some(f) = next.elements.iter_mut().find(|f| f.id == fill_id) else {
                continue;
            };
            let own = closed
                && old
                    .is_some_and(|o| fills_region(geometry::element_bounds(&draft.document, f), o));
            match &shape {
                Some(s) if own => {
                    (f.x, f.y, f.w, f.h) = (s.x, s.y, s.w, s.h);
                    f.points = s.points.clone();
                    f.d = s.d.clone();
                    f.pressure.clear();
                    f.time_ms.clear();
                    f.tilt.clear();
                    f.closed = true;
                    touched.push(fill_id);
                }
                _ => stale.push(json!({"code":"stale_fill","ids":[fill_id, id],"say":format!("{fill_id} is the colour of the region {id} helped enclose and was not reshaped with it. Delete {fill_id} and fill the region again.")})),
            }
        }
    }

    for (i, item) in call.list("move", 100, &mut problems).iter().enumerate() {
        let path = at("move", i);
        let object = Object::read(
            item,
            &path,
            &[IDS, ("by", &["delta", "offset", "d"]), ("to", &[])],
            &mut problems,
        );
        let ids = target(draft, &object, &mut problems);
        // A pin directly named here is being moved on purpose, not just carried along by its
        // host, so it comes free of the mark it was bound to, drawn from where that left it.
        let index = crate::geometry::Index::new(&next);
        let detaching: Vec<Element> = ids
            .iter()
            .filter_map(|id| {
                next.elements
                    .iter()
                    .find(|e| &e.id == id)
                    .and_then(|e| crate::geometry::detach_pin(&index, e))
            })
            .collect();
        drop(index);
        for e in detaching {
            if let Some(slot) = next.elements.iter_mut().find(|el| el.id == e.id) {
                *slot = e;
            }
        }
        let by = match (
            object.point("by", &mut problems),
            object.point("to", &mut problems),
        ) {
            (Some(by), _) => Some(by),
            (None, Some(to)) => {
                let c = centre(&next, &ids);
                Some([to[0] - c[0], to[1] - c[1]])
            }
            (None, None) => {
                if !object.has("by") && !object.has("to") {
                    problems.add(&path, "needs by [dx,dy], or to [x,y] for the new centre");
                }
                None
            }
        };
        let Some([dx, dy]) = by else { continue };
        for id in carried(&next, &ids) {
            if let Some(e) = next.elements.iter_mut().find(|e| e.id == id) {
                e.x = geometry::round(e.x + dx);
                e.y = geometry::round(e.y + dy);
                touched.push(id);
            }
        }
    }

    for (i, item) in call.list("scale", 100, &mut problems).iter().enumerate() {
        let path = at("scale", i);
        let object = Object::read(
            item,
            &path,
            &[IDS, ("by", &["factor"]), ("about", &["around", "origin"])],
            &mut problems,
        );
        let ids = target(draft, &object, &mut problems);
        object.require("by", "a factor such as 1.3, or [sx,sy]", &mut problems);
        let by = object.pair("by", 0.01..=100.0, &mut problems);
        let about = object
            .point("about", &mut problems)
            .unwrap_or_else(|| centre(&next, &ids));
        let Some([sx, sy]) = by else { continue };
        let affine = Affine::new([
            f64::from(sx),
            0.0,
            0.0,
            f64::from(sy),
            f64::from(about[0] * (1.0 - sx)),
            f64::from(about[1] * (1.0 - sy)),
        ]);
        for id in carried(&next, &ids) {
            if let Some(e) = next.elements.iter_mut().find(|e| e.id == id) {
                transform(
                    e,
                    |p| {
                        [
                            about[0] + (p[0] - about[0]) * sx,
                            about[1] + (p[1] - about[1]) * sy,
                        ]
                    },
                    affine,
                );
                if let Some(size) = e.style.font_size {
                    e.style.font_size = Some((size * sx.min(sy)).clamp(1.0, 2_000.0));
                }
                touched.push(id);
            }
        }
    }

    for (i, item) in call.list("rotate", 100, &mut problems).iter().enumerate() {
        let path = at("rotate", i);
        let object = Object::read(
            item,
            &path,
            &[
                IDS,
                ("degrees", &["by", "angle"]),
                ("about", &["around", "origin"]),
            ],
            &mut problems,
        );
        let ids = target(draft, &object, &mut problems);
        object.require("degrees", "clockwise degrees", &mut problems);
        let about = object
            .point("about", &mut problems)
            .unwrap_or_else(|| centre(&next, &ids));
        let Some(degrees) = object.number("degrees", -360.0..=360.0, &mut problems) else {
            continue;
        };
        let (sin, cos) = degrees.to_radians().sin_cos();
        let turn = |p: Point| {
            let (x, y) = (p[0] - about[0], p[1] - about[1]);
            [about[0] + x * cos - y * sin, about[1] + x * sin + y * cos]
        };
        let pivot = kurbo::Point::new(f64::from(about[0]), f64::from(about[1]));
        let affine = Affine::rotate_about(f64::from(degrees).to_radians(), pivot);
        for id in carried(&next, &ids) {
            if let Some(e) = next.elements.iter_mut().find(|e| e.id == id) {
                if e.d.is_some() || e.points.len() >= 2 {
                    transform(e, turn, affine);
                } else {
                    let c = turn([e.x + e.w / 2.0, e.y + e.h / 2.0]);
                    (e.x, e.y) = (
                        geometry::round(c[0] - e.w / 2.0),
                        geometry::round(c[1] - e.h / 2.0),
                    );
                    e.rotation = (e.rotation + degrees).rem_euclid(360.0);
                }
                touched.push(id);
            }
        }
    }

    // A stamp's palette entries, recoloured by name on the elements given, as one revision.
    for (i, item) in call.list("recolor", 100, &mut problems).iter().enumerate() {
        let path = at("recolor", i);
        let object = Object::read(
            item,
            &path,
            &fields(&[("ids", &["id", "elements"]), ("colors", &["colours"])]),
            &mut problems,
        );
        let ids = target(draft, &object, &mut problems);
        let colors = object.get("colors").and_then(Value::as_object).map(|map| {
            map.iter()
                .filter_map(|(name, colour)| Some((name.clone(), colour.as_str()?.to_owned())))
                .collect::<std::collections::HashMap<String, String>>()
        });
        let Some(colors) = colors else {
            problems.add(
                object.path("colors"),
                "expected an object of palette name to #rrggbb colour",
            );
            continue;
        };
        if ids.is_empty() {
            continue;
        }
        let mut picked: Vec<Element> = next
            .elements
            .iter()
            .filter(|e| ids.contains(&e.id))
            .cloned()
            .collect();
        match crate::stamps::recolor(&mut picked, &colors) {
            Ok(()) => {
                for copy in picked {
                    if let Some(slot) = next.elements.iter_mut().find(|e| e.id == copy.id) {
                        *slot = copy;
                    }
                }
                touched.extend(ids);
            }
            Err(error) => problems.add(&path, error),
        }
    }

    for (i, item) in call.list("style", 100, &mut problems).iter().enumerate() {
        let path = at("style", i);
        // Here "group" moves elements to another group, so it cannot also pick them.
        let mut own: Vec<Field> = vec![
            ("ids", &["id", "elements"]),
            ("label", &["text"]),
            ("font", &["font_family", "fontFamily"]),
            ("font_size", &["fontSize"]),
            ("align", &["text_align", "textAlign"]),
            (
                "text_color",
                &[
                    "label_color",
                    "labelColor",
                    "label_colour",
                    "labelColour",
                    "textColor",
                ],
            ),
            ("corner_radius", &["radius", "cornerRadius"]),
            ("route", &["routing"]),
            ("head", &["arrow_end"]),
            ("tail", &["arrow_start"]),
            ("relation", &[]),
            ("start_label", &["start_text"]),
            ("end_label", &["end_text"]),
            ("flow", &[]),
            ("effect", &[]),
        ];
        own.extend_from_slice(SMART_GRID_FIELDS);
        let own = fields(&own);
        let object = Object::read(item, &path, &own, &mut problems);
        let ids = target(draft, &object, &mut problems);
        let look = Look::read(&object, &mut problems);
        let label = object.text("label", 20_000, &mut problems);
        let font = object.one_of(
            "font",
            Font::NAMES,
            Font::parse,
            &[("handwritten", "hand")],
            &mut problems,
        );
        let font_size = object.number("font_size", 1.0..=2_000.0, &mut problems);
        let align = object.align(&mut problems);
        let text_color = object.colour("text_color", &mut problems);
        let corner_radius = object.number("corner_radius", 0.0..=1_000.0, &mut problems);
        let route = object.route(&mut problems);
        let smart = SmartGridStyle::read(&object, &mut problems);
        let flow = super::shapes::read_flow(&object, &mut problems);
        let effect = super::shapes::read_effect(&object, &mut problems);
        let head = object.arrowhead("head", &mut problems);
        let tail = object.arrowhead("tail", &mut problems);
        let relation = super::shapes::read_relation(&object, &mut problems);
        let start_label =
            super::shapes::read_connector_label(&object, "start_label", &mut problems);
        let end_label = super::shapes::read_connector_label(&object, "end_label", &mut problems);
        for id in ids {
            if let Some(e) = next.elements.iter_mut().find(|e| e.id == id) {
                if (route.is_some()
                    || head.is_some()
                    || tail.is_some()
                    || relation.is_some()
                    || start_label.is_some()
                    || end_label.is_some()
                    || smart.any()
                    || flow.is_some())
                    && !matches!(e.kind.as_str(), "line" | "arrow")
                {
                    problems.add(&path, format!("{} is not a connector", e.id));
                    continue;
                }
                if effect.is_some() && e.kind == "scene" {
                    problems.add(
                        &path,
                        format!("{} is a scene; scenes cannot have an effect", e.id),
                    );
                    continue;
                }
                let was_smart = e.style.smart_grid;
                // A coloured region's colour is its fill; its outline is deliberately invisible.
                if e.kind == "freehand" && e.style.stroke == "transparent" && look.fill.is_none() {
                    let mut look = look.clone();
                    look.fill = look.color.take();
                    look.apply(e, draft);
                } else {
                    look.apply(e, draft);
                }
                if let Some(label) = &label {
                    e.label = (!label.is_empty()).then(|| label.clone());
                }
                if let Some(font) = font {
                    e.style.font = Some(font);
                }
                if let Some(size) = font_size {
                    e.style.font_size = Some(size);
                }
                if let Some(align) = align {
                    e.style.align = Some(align);
                }
                // The label colour is separate from the outline, as it is in the editor.
                if let Some(color) = &text_color {
                    e.style.text_color = Some(color.clone());
                }
                if let Some(radius) = corner_radius {
                    e.style.corner_radius = radius;
                }
                match relation {
                    Some(Some(relation)) => {
                        super::shapes::apply_relation(
                            e,
                            Some(relation),
                            look.dash.is_some(),
                            head,
                            tail,
                        );
                    }
                    Some(None) => {
                        if let Some(extras) = e.connector.as_mut() {
                            extras.relation = None;
                        }
                        if let Some(head) = head {
                            e.style.arrow_end = Some(head);
                        }
                        if let Some(tail) = tail {
                            e.style.arrow_start = Some(tail);
                        }
                    }
                    None => {
                        if let Some(head) = head {
                            e.style.arrow_end = Some(head);
                        }
                        if let Some(tail) = tail {
                            e.style.arrow_start = Some(tail);
                        }
                    }
                }
                if let Some(label) = &start_label
                    && (label.is_some() || e.connector.is_some())
                {
                    e.connector
                        .get_or_insert_with(crate::scene::ConnectorExtras::default)
                        .start_label = label.clone();
                }
                if let Some(label) = &end_label
                    && (label.is_some() || e.connector.is_some())
                {
                    e.connector
                        .get_or_insert_with(crate::scene::ConnectorExtras::default)
                        .end_label = label.clone();
                }
                super::shapes::tidy_connector_extras(e);
                smart.apply(&mut e.style);
                if let Some(flow) = &flow {
                    e.style.flow = flow.clone();
                }
                if let Some(effect) = &effect {
                    e.style.effect = effect.clone();
                }
                if let Some(route) = route {
                    e.style.route = route;
                }
                if matches!(
                    route,
                    Some(crate::scene::Route::Straight | crate::scene::Route::Curved)
                ) {
                    e.style.smart_grid = false;
                    e.style.pinned_segment = None;
                } else if smart.smart_grid == Some(true) {
                    e.style.route = crate::scene::Route::Elbow;
                }
                // A smart connector stores its routed vertices in `points`; switching it to a
                // non-smart route or turning smart grid off must drop those vertices so the new
                // route uses its two real ends. Manual via points on ordinary connectors stay.
                if was_smart && !e.style.smart_grid {
                    keep_connector_endpoints(e);
                    e.style.pinned_segment = None;
                }
                // A style the assistant gives is its own choice; the editor records the person's the same way.
                e.author.get_or_insert(crate::scene::Author::Ai);
                touched.push(id);
            }
        }
    }

    // Named ports on any element that allows them.
    if let Some(ports_value) = call.get("ports") {
        let is_ops = matches!(ports_value, Value::Array(items) if items.first().is_some_and(|v| {
            v.get("ports").is_some() || v.get("ids").is_some() || v.get("id").is_some() || v.get("elements").is_some()
        }));
        if call.has("ids") && !is_ops {
            if let Some(ports) =
                stencils::parse_ports_value(ports_value, &call.path("ports"), &mut problems)
            {
                let ids = main_ids(&next, top_ids.clone());
                if apply_ports(
                    &mut next,
                    &ids,
                    &ports,
                    &call.path("ports"),
                    &mut problems,
                    &mut touched,
                ) {
                    crate::ports::refresh(&mut next);
                }
            }
        } else {
            let entries: Vec<Value> = match ports_value {
                Value::Array(list) => list.clone(),
                Value::Object(_) => vec![ports_value.clone()],
                _ => {
                    problems.add(
                        call.path("ports"),
                        "expected a list of {ids, ports} entries",
                    );
                    Vec::new()
                }
            };
            if entries.len() > 200 {
                problems.add(
                    call.path("ports"),
                    format!("has {} entries; send at most 200 per call", entries.len()),
                );
            }
            for (i, entry) in entries.iter().take(200).enumerate() {
                let path = at("ports", i);
                let object = Object::read(
                    entry,
                    &path,
                    &[("ids", &["id", "elements"]), ("ports", &[])],
                    &mut problems,
                );
                let ids = if object.has("ids") {
                    target(draft, &object, &mut problems)
                } else if call.has("ids") {
                    top_ids.clone()
                } else {
                    object.require("ids", "element ids or group names", &mut problems);
                    Vec::new()
                };
                let Some(ports) = object.get("ports").and_then(|value| {
                    stencils::parse_ports_value(value, &object.path("ports"), &mut problems)
                }) else {
                    object.require(
                        "ports",
                        "a list of {name, at} ports, \"box\" or \"none\"",
                        &mut problems,
                    );
                    continue;
                };
                let ids = main_ids(&next, ids);
                if apply_ports(&mut next, &ids, &ports, &path, &mut problems, &mut touched) {
                    crate::ports::refresh(&mut next);
                }
            }
        }
    }
    // Setting or clearing clickable element links (web URL or local file).
    if let Some(link_value) = call.get("link") {
        let parsed = super::shapes::parse_link_value(link_value, &call.path("link"), &mut problems);
        if !call.has("ids") {
            problems.add(call.path("link"), "give ids with link");
        } else if let Some(new_link) = parsed {
            for id in main_ids(&next, top_ids.clone()) {
                if let Some(el) = next.elements.iter_mut().find(|e| e.id == id) {
                    if el.link != new_link {
                        el.link = new_link.clone();
                        touched.push(id);
                    }
                }
            }
        }
    }
    // Replacing a shape or icon with another stencil (Change shape...).
    if let Some(stencil_value) = call.get("stencil") {
        let mut ops: Vec<(String, Vec<String>, String, Option<crate::ai::IconLook>)> = Vec::new();
        if let Value::String(text) = stencil_value {
            if call.has("ids") {
                ops.push((call.path("stencil"), top_ids.clone(), text.clone(), None));
            } else {
                problems.add(
                    call.path("stencil"),
                    "give ids with stencil, or a list of {ids, stencil} entries",
                );
            }
        } else {
            let entries: Vec<Value> = match stencil_value {
                Value::Array(list) => list.clone(),
                Value::Object(_) => vec![stencil_value.clone()],
                _ => {
                    problems.add(
                        call.path("stencil"),
                        "expected a stencil 'pack/id', or a list of {ids, stencil} entries",
                    );
                    Vec::new()
                }
            };
            if entries.len() > 200 {
                problems.add(
                    call.path("stencil"),
                    format!("has {} entries; send at most 200 per call", entries.len()),
                );
            }
            for (i, entry) in entries.iter().take(200).enumerate() {
                let path = at("stencil", i);
                let object = Object::read(
                    entry,
                    &path,
                    &[
                        ("ids", &["id", "elements"]),
                        ("stencil", &[]),
                        ("look", &["icon_look"]),
                    ],
                    &mut problems,
                );
                let ids = if object.has("ids") {
                    target(draft, &object, &mut problems)
                } else if call.has("ids") {
                    top_ids.clone()
                } else {
                    object.require("ids", "element ids or group names", &mut problems);
                    Vec::new()
                };
                let Some(wanted) = object.text("stencil", 200, &mut problems) else {
                    object.require("stencil", "a stencil 'pack/id'", &mut problems);
                    continue;
                };
                let icon_look = if object.has("look") {
                    object.one_of(
                        "look",
                        &["picture", "ink"],
                        |v| match v {
                            "picture" => Some(crate::ai::IconLook::Picture),
                            "ink" => Some(crate::ai::IconLook::Ink),
                            _ => None,
                        },
                        &[],
                        &mut problems,
                    )
                } else {
                    None
                };
                ops.push((path, ids, wanted, icon_look));
            }
        }
        for (path, ids, wanted, icon_look) in ops {
            if ids.is_empty() {
                continue;
            }
            let reg = registry.get_or_insert_with(crate::packs::Registry::load);
            for id in main_ids(&next, ids) {
                if !next.elements.iter().any(|e| e.id == id) {
                    continue;
                }
                if !draft.may_edit(&id) {
                    problems.add(
                        &path,
                        format!("{id} is outside what this request may change"),
                    );
                    continue;
                }
                match stencils::replace_stencil(
                    draft, &mut next, &id, &wanted, reg, host, icon_look,
                ) {
                    Ok(extra) => {
                        touched.push(id);
                        touched.extend(extra);
                    }
                    Err(error) => problems.add(&path, error),
                }
            }
        }
    }

    let mut duplicated: Vec<(String, String)> = Vec::new();
    super::objects::actions(
        &call,
        draft,
        &mut next,
        &mut touched,
        &mut duplicated,
        &mut problems,
    );

    let names = call.strings("delete", 2_000, &mut problems);
    let gone = draft.resolve(&names, "delete", &mut problems);
    if !gone.is_empty() {
        let deleted: HashSet<&str> = gone.iter().map(String::as_str).collect();
        let before = next.clone();
        if let Err(error) = crate::chart_source::check_unlinks(&before, &deleted) {
            problems.add("delete", error);
        }
        next.elements.retain(|e| !deleted.contains(e.id.as_str()));
        for e in &mut next.elements {
            // A connector that was already there keeps the end it had, so the deletion explains it.
            let untouched = draft
                .base
                .elements
                .iter()
                .find(|b| b.id == e.id)
                .is_some_and(|b| b == e);
            let source = if untouched && draft.is_fixed(&e.id) {
                &draft.base
            } else {
                &before
            };
            if let Err(error) = detach_deleted(source, e, &deleted) {
                problems.add("delete", error);
            }
        }
        touched.retain(|id| !deleted.contains(id.as_str()));
        // Deleting a scene leaves the others numbered 1 to n.
        if gone
            .iter()
            .any(|id| draft.element(id).is_some_and(|e| e.kind == "scene"))
        {
            crate::scenes::renumber(&mut next);
        }
    }

    for (name, front) in [("back", false), ("front", true)] {
        let names = call.strings(name, 500, &mut problems);
        let ids = draft.resolve(&names, name, &mut problems);
        if let Some(id) = ids.iter().find(|id| draft.is_fixed(id)) {
            problems.add(
                name,
                format!("{id} was already on the canvas, so its place in the order cannot change"),
            );
            continue;
        }
        if ids.is_empty() {
            continue;
        }
        let (moved, mut rest): (Vec<Element>, Vec<Element>) =
            next.elements.into_iter().partition(|e| ids.contains(&e.id));
        let index = if front {
            rest.len()
        } else {
            rest.iter()
                .position(|e| !draft.is_fixed(&e.id))
                .unwrap_or(rest.len())
        };
        touched.extend(moved.iter().map(|e| e.id.clone()));
        rest.splice(index..index, moved);
        next.elements = rest;
    }

    // One layer at a time, inside the block this run may reorder. Elements that were already
    // on the canvas keep their place, as they do for front and back.
    let first_new = next
        .elements
        .iter()
        .position(|e| !draft.is_fixed(&e.id))
        .unwrap_or(next.elements.len());
    for (name, forward) in [("backward", false), ("forward", true)] {
        let names = call.strings(name, 500, &mut problems);
        let ids = draft.resolve(&names, name, &mut problems);
        if ids.is_empty() {
            continue;
        }
        if let Some(id) = ids.iter().find(|id| draft.is_fixed(id)) {
            problems.add(
                name,
                format!("{id} was already on the canvas, so its place in the order cannot change"),
            );
            continue;
        }
        let selected: HashSet<String> = ids.into_iter().collect();
        if crate::objects::raise(&mut next.elements, &selected, forward, first_new) {
            touched.extend(selected);
        }
    }

    // Native boolean shape operations over closed outlines (see crate::boolean_ops).
    // Operands keep the order given: the first is the subject (style source and,
    // for subtract, what the rest cut away from). The core refuses locked, hidden
    // or non-shape operands whole; scope is checked here per operand and again by
    // accept over the patch the results make.
    let mut boolean_reports: Vec<Value> = Vec::new();
    for (i, item) in call.list("boolean", 20, &mut problems).iter().enumerate() {
        let path = at("boolean", i);
        let object = Object::read(
            item,
            &path,
            &[IDS, ("op", &["operation", "kind"])],
            &mut problems,
        );
        if !object.require(
            "op",
            "a boolean op: union, intersect, subtract or xor",
            &mut problems,
        ) {
            continue;
        }
        let Some(op_name) = object.text("op", 20, &mut problems) else {
            continue;
        };
        let Some(op) = crate::boolean_ops::BooleanOp::parse(&op_name.trim().to_lowercase()) else {
            problems.add(
                path,
                format!("{op_name:?} is not a boolean op; use union, intersect, subtract or xor"),
            );
            continue;
        };
        let ids = target(draft, &object, &mut problems);
        if ids.len() < 2 {
            problems.add(path, "a boolean operation needs at least two shapes");
            continue;
        }
        let mut refused = false;
        for id in &ids {
            if !draft.may_edit(id) {
                problems.add(
                    &path,
                    format!("{id} is outside what this request may change"),
                );
                refused = true;
            }
        }
        if refused {
            continue;
        }
        let mut fresh_id = || draft.new_id();
        match crate::boolean_ops::apply(&next, &ids, op, &mut fresh_id) {
            Ok(outcome) => {
                touched.extend(outcome.result_ids.iter().cloned());
                boolean_reports.push(json!({
                    "op": op.name(),
                    "results": outcome.result_ids,
                    "removed": outcome.removed_ids,
                    "area": outcome.net_area,
                }));
                next = outcome.document;
            }
            Err(error) => problems.add(path, error),
        }
    }

    let acted = [
        "move",
        "scale",
        "rotate",
        "style",
        "recolor",
        "replace",
        "delete",
        "duplicate",
        "group",
        "ungroup",
        "lock",
        "unlock",
        "hide",
        "show",
        "flip",
        "match",
        "forward",
        "backward",
        "front",
        "back",
        "boolean",
        "ports",
        "stencil",
        "link",
    ]
    .iter()
    .any(|name| call.has(name));
    if problems.is_empty() && !acted && touched.is_empty() && gone.is_empty() {
        problems.add(
            "arguments",
            "nothing to do: give move, scale, rotate, style, recolor, replace, delete, duplicate, group, ungroup, lock, unlock, hide, show, flip, match, forward, backward, front, back, boolean, ports, stencil or link",
        );
    }
    problems.check()?;
    draft.accept(next, None, host)?;
    touched.sort();
    touched.dedup();
    let mut warnings = review::off_canvas(draft, &touched);
    warnings.extend(stale);
    warnings.extend(review::general(draft));
    let mut result: ToolResult = draw::receipt(draft, &touched, warnings);
    if !gone.is_empty() {
        result.value["deleted"] = json!(gone.len());
    }
    if !boolean_reports.is_empty() {
        result.value["boolean"] = json!(boolean_reports);
    }
    if !duplicated.is_empty() {
        let map: serde_json::Map<String, Value> = duplicated
            .iter()
            .filter(|(_, to)| draft.document.elements.iter().any(|e| &e.id == to))
            .map(|(from, to)| (from.clone(), json!(to)))
            .collect();
        if !map.is_empty() {
            result.value["duplicated"] = Value::Object(map);
        }
    }
    Ok(result)
}

/// Drops a picture icon's grouped label text when its group also names the main icon.
fn main_ids(next: &Document, ids: Vec<String>) -> Vec<String> {
    let icon_groups: HashSet<String> = ids
        .iter()
        .filter_map(|id| {
            next.elements
                .iter()
                .find(|e| &e.id == id)
                .and_then(|e| e.group.clone())
                .filter(|group| group.starts_with("icon-"))
        })
        .collect();
    ids.into_iter()
        .filter(|id| {
            !next.elements.iter().any(|e| {
                &e.id == id
                    && e.kind == "text"
                    && e.group
                        .as_deref()
                        .is_some_and(|group| icon_groups.contains(group))
            })
        })
        .collect()
}

fn apply_ports(
    next: &mut Document,
    ids: &[String],
    ports: &[crate::scene::Port],
    path: &str,
    problems: &mut Problems,
    touched: &mut Vec<String>,
) -> bool {
    let mut changed = false;
    for id in ids {
        let Some(index) = next.elements.iter().position(|e| &e.id == id) else {
            continue;
        };
        let kind = next.elements[index].kind.clone();
        if !stencils::supports_ports(&kind) {
            problems.add(
                path,
                format!(
                    "{id} is a {kind}; ports are allowed on shape, image, rect, ellipse, diamond, database, sticky, frame and uml_* elements"
                ),
            );
            continue;
        }
        next.elements[index].ports = ports.to_vec();
        touched.push(id.clone());
        changed = true;
    }
    changed
}

fn target(draft: &Draft, object: &Object, problems: &mut Problems) -> Vec<String> {
    if !object.require("ids", "element ids or group names", problems) {
        return Vec::new();
    }
    let names = object.strings("ids", 2_000, problems);
    draft.resolve(&names, &object.path("ids"), problems)
}

#[cfg(test)]
mod tests {
    use super::super::testing::{fails, run};
    use super::super::{Draft, Mode, Profile};
    use super::*;
    use crate::scene::Align;

    fn diagram() -> Draft {
        let mut d = Draft::new(Document::default(), 0, Profile::Headless, Mode::Diagram);
        run(
            &mut d,
            "shapes",
            json!({
                "shapes":[
                    {"id":"title","kind":"text","at":[40,40],"box":[260,40],"label":"Status"},
                    {"id":"box","kind":"rect","at":[40,140],"box":[200,100],"label":"API"},
                    {"id":"other","kind":"rect","at":[460,140],"box":[200,100],"label":"DB"}
                ],
                "arrows":[{"id":"rel","from":"box","to":"other"}]
            }),
        );
        d
    }

    fn drawing() -> Draft {
        let mut d = Draft::new(Document::default(), 0, Profile::Headless, Mode::Draw);
        run(
            &mut d,
            "draw",
            json!({"group":"tail","strokes":[
            {"id":"t1","points":[[100,100],[200,100],[200,200]],"pressure":[0.1,0.5,0.9]},
            {"id":"t2","d":"M100 100 C100 150 150 200 200 200"}]}),
        );
        run(
            &mut d,
            "draw",
            json!({"group":"body","color":"#111111","strokes":[{"id":"b1","points":[[400,100],[500,300]]}]}),
        );
        run(
            &mut d,
            "fill",
            json!({"id":"f1","region":"M0 0 L100 0 L100 100 Z","color":"#ffaa00"}),
        );
        d
    }

    /// A closed outline "o" with its fill, a pupil "p" inside it with its own fill, and a region
    /// "r" filled from two open strokes.
    fn filled() -> Draft {
        let mut d = Draft::new(Document::default(), 0, Profile::Headless, Mode::Draw);
        run(
            &mut d,
            "draw",
            json!({"strokes":[
                {"id":"o","d":"M100 100 L300 100 L300 300 L100 300 Z"},
                {"id":"p","d":"M180 180 L220 180 L220 220 L180 220 Z"},
                {"id":"r1","points":[[500,100],[700,100],[700,300]]},
                {"id":"r2","points":[[700,300],[500,300],[500,100]]}
            ]}),
        );
        run(
            &mut d,
            "fill",
            json!({"fills":[
                {"id":"of","region":["o"],"color":"#ffcc00"},
                {"id":"pf","region":["p"],"color":"#000000"},
                {"id":"rf","region":["r1","r2"],"color":"#3366ff"}
            ]}),
        );
        d
    }

    fn bounds(d: &Draft, id: &str) -> Rect {
        geometry::element_bounds(&d.document, d.element(id).unwrap())
    }

    #[test]
    fn colour_moves_scales_and_turns_with_its_outline() {
        let mut d = filled();
        let pupil = bounds(&d, "pf");
        run(
            &mut d,
            "revise",
            json!({"move":[{"ids":["o"],"by":[50,20]}]}),
        );
        let (o, of) = (bounds(&d, "o"), bounds(&d, "of"));
        assert!(
            (o[0] - of[0]).abs() < 6.0 && (o[1] - of[1]).abs() < 6.0,
            "{o:?} {of:?}"
        );
        // The pupil's colour belongs to the pupil, not to the head around it.
        assert_eq!(bounds(&d, "pf"), pupil);
        run(
            &mut d,
            "revise",
            json!({"scale":[{"ids":["r1","r2"],"by":2}]}),
        );
        let rf = bounds(&d, "rf");
        assert!(rf[2] > 350.0 && rf[3] > 350.0, "{rf:?}");
    }

    #[test]
    fn a_redrawn_closed_outline_takes_its_colour_along() {
        let mut d = filled();
        let out = run(
            &mut d,
            "revise",
            json!({"replace":[{"id":"o","d":"M100 100 L400 100 L400 400 L100 400 Z"}]}),
        );
        let of = bounds(&d, "of");
        assert!(of[2] > 290.0 && of[3] > 290.0, "{of:?}");
        assert!(!out.to_string().contains("stale_fill"), "{out}");
        // A region made by two strokes cannot be worked out again, so it is named.
        let out = run(
            &mut d,
            "revise",
            json!({"replace":[{"id":"r1","points":[[500,50],[750,50],[700,300]]}]}),
        );
        assert!(out.to_string().contains("stale_fill"), "{out}");
        assert!(out.to_string().contains("rf"), "{out}");
    }

    #[test]
    fn parts_move_scale_and_turn_with_exact_bounds() {
        let mut d = drawing();
        run(
            &mut d,
            "revise",
            json!({"move":[{"ids":["tail"],"by":[50,-20]}]}),
        );
        let t1 = d.element("t1").unwrap();
        assert_eq!([t1.x, t1.y, t1.w, t1.h], [150.0, 80.0, 100.0, 100.0]);
        let t1 = d
            .document_mut()
            .elements
            .iter_mut()
            .find(|e| e.id == "t1")
            .unwrap();
        t1.tilt = vec![[0.1, 0.0], [0.2, 0.0], [0.3, -0.4]];
        run(
            &mut d,
            "revise",
            json!({"scale":[{"ids":"tail","by":2,"about":[150,80]}]}),
        );
        assert_eq!(
            d.element("t1").unwrap().tilt,
            [[0.1, 0.0], [0.2, 0.0], [0.3, -0.4]],
            "recorded tilt survives a scale, as pressure does"
        );
        for id in ["t1", "t2"] {
            let e = d.element(id).unwrap();
            assert_eq!([e.x, e.y, e.w, e.h], [150.0, 80.0, 200.0, 200.0], "{id}");
        }
        assert_eq!(
            d.element("t1").unwrap().pressure,
            [0.1, 0.5, 0.9],
            "recorded pressure survives"
        );
        run(
            &mut d,
            "revise",
            json!({"rotate":[{"ids":["t1"],"degrees":90,"about":[150,80]}]}),
        );
        let t1 = d.element("t1").unwrap();
        assert_eq!([t1.x, t1.y], [-50.0, 80.0]);
        run(
            &mut d,
            "revise",
            json!({"move":[{"ids":["b1"],"to":[600,400]}]}),
        );
        let b1 = d.element("b1").unwrap();
        assert_eq!([b1.x + b1.w / 2.0, b1.y + b1.h / 2.0], [600.0, 400.0]);
    }

    #[test]
    fn style_edits_text_radius_and_route_in_place() {
        use crate::scene::{Dash, FillStyle, Route};

        let mut d = diagram();
        let before = d.document.clone();
        let revision = d.revision;
        run(
            &mut d,
            "revise",
            json!({"style":[
                {"ids":["title"],"font":"mono","font_size":31,"align":"right","text_color":"#c2255c"},
                {"ids":["box"],"corner_radius":27.5,"dash":"dashed","fill_style":"hatch","fill_angle":45},
                {"ids":["rel"],"route":"elbow"}
            ]}),
        );
        assert_eq!(d.revision, revision + 1, "one revision for the whole call");
        let old = |id: &str| before.elements.iter().find(|e| e.id == id).unwrap().clone();
        let title = d.element("title").unwrap();
        assert_eq!((title.id.as_str(), title.kind.as_str()), ("title", "text"));
        assert_eq!(title.label.as_deref(), Some("Status"));
        assert_eq!(
            (title.style.font, title.style.font_size, title.style.align),
            (Some(Font::Mono), Some(31.0), Some(Align::Right))
        );
        assert_eq!(title.style.text_color.as_deref(), Some("#c2255c"));
        assert_eq!(
            [title.x, title.y, title.w, title.h],
            [
                old("title").x,
                old("title").y,
                old("title").w,
                old("title").h
            ],
            "the text keeps its id and box"
        );
        let boxed = d.element("box").unwrap();
        assert_eq!(boxed.id, "box");
        assert_eq!(boxed.style.corner_radius, 27.5);
        assert_eq!(boxed.style.dash, Dash::Dashed);
        assert_eq!(boxed.style.fill_style, FillStyle::Hatch);
        assert_eq!(boxed.style.fill_angle, Some(45.0));
        assert_eq!(
            [boxed.x, boxed.y, boxed.w, boxed.h],
            [old("box").x, old("box").y, old("box").w, old("box").h]
        );
        let rel = d.element("rel").unwrap();
        assert_eq!(rel.style.route, Route::Elbow);
        assert_eq!(
            rel.bindings,
            old("rel").bindings,
            "the connector keeps both ends"
        );

        let state = run(
            &mut d,
            "get_state",
            json!({"detail":"full","ids":["title","box","rel"]}),
        );
        let full = state["full_elements"].as_array().unwrap();
        let find = |id: &str| full.iter().find(|e| e["id"].as_str() == Some(id)).unwrap();
        assert_eq!(find("title")["style"]["font"], "mono");
        assert_eq!(find("title")["style"]["font_size"], 31.0);
        assert_eq!(find("title")["style"]["align"], "right");
        assert_eq!(find("title")["style"]["text_color"], "#c2255c");
        assert_eq!(find("box")["style"]["corner_radius"], 27.5);
        assert_eq!(find("box")["style"]["dash"], "dashed");
        assert_eq!(find("box")["style"]["fill_angle"], 45.0);
        assert_eq!(find("rel")["style"]["route"], "elbow");
    }

    #[test]
    fn style_edits_smart_grid_connector_settings_and_implies_elbow() {
        use crate::scene::{LineJump, Route};

        let mut d = diagram();
        run(
            &mut d,
            "revise",
            json!({"style":[{
                "ids":["rel"],"corner_radius":16,"smart_grid":true,"grid_step":8,
                "line_spacing":12,"clearance":32,"avoid_crossings":false,
                "pinned_segment":[[10,20],[110,20]],"line_jump":"bridge"
            }]}),
        );
        let rel = d.element("rel").unwrap();
        assert_eq!(
            rel.style.route,
            Route::Elbow,
            "smart_grid:true implies elbow"
        );
        assert!(rel.style.smart_grid);
        assert_eq!(rel.style.grid_step, 8.0);
        assert_eq!(rel.style.line_spacing, 12.0);
        assert_eq!(rel.style.clearance, 32.0);
        assert!(!rel.style.avoid_crossings);
        assert_eq!(
            rel.style.pinned_segment,
            Some([[10.0, 20.0], [110.0, 20.0]])
        );
        assert_eq!(rel.style.line_jump, LineJump::Bridge);
        assert_eq!(rel.style.corner_radius, 16.0);

        let state = run(&mut d, "get_state", json!({"detail":"full","ids":["rel"]}));
        let saved = &state["full_elements"][0]["style"];
        assert_eq!(saved["smart_grid"], true);
        assert_eq!(saved["grid_step"], 8.0);
        assert_eq!(saved["line_spacing"], 12.0);
        assert_eq!(saved["clearance"], 32.0);
        assert_eq!(saved["avoid_crossings"], false);
        assert_eq!(
            saved["pinned_segment"],
            json!([[10.0, 20.0], [110.0, 20.0]])
        );
        assert_eq!(saved["line_jump"], "bridge");
        assert_eq!(saved["corner_radius"], 16.0);
        assert_eq!(saved["route"], "elbow");

        let before = d.document.clone();
        let error = fails(
            &mut d,
            "revise",
            json!({"style":[{"ids":["box"],"smart_grid":true}]}),
        );
        assert!(error.contains("not a connector"), "{error}");
        assert_eq!(d.document, before);
    }

    #[test]
    fn pins_clear_with_empty_list_and_non_smart_routes_disable_smart_grid() {
        use crate::scene::Route;

        let mut d = diagram();
        run(
            &mut d,
            "revise",
            json!({"style":[{
                "ids":["rel"],"smart_grid":true,"pinned_segment":[[10,20],[110,20]]
            }]}),
        );
        assert_eq!(
            d.element("rel").unwrap().style.pinned_segment,
            Some([[10.0, 20.0], [110.0, 20.0]])
        );

        run(
            &mut d,
            "revise",
            json!({"style":[{"ids":["rel"],"pinned_segment":[]}]}),
        );
        let rel = d.element("rel").unwrap();
        assert_eq!(rel.style.pinned_segment, None);
        assert!(rel.style.smart_grid, "clearing a pin keeps smart_grid");

        run(
            &mut d,
            "revise",
            json!({"style":[{"ids":["rel"],"route":"straight"}]}),
        );
        let rel = d.element("rel").unwrap();
        assert_eq!(rel.style.route, Route::Straight);
        assert!(!rel.style.smart_grid);

        run(
            &mut d,
            "revise",
            json!({"style":[{"ids":["rel"],"smart_grid":true}]}),
        );
        let rel = d.element("rel").unwrap();
        assert_eq!(rel.style.route, Route::Elbow);
        assert!(rel.style.smart_grid);

        run(
            &mut d,
            "revise",
            json!({"style":[{"ids":["rel"],"route":"curved"}]}),
        );
        let rel = d.element("rel").unwrap();
        assert_eq!(rel.style.route, Route::Curved);
        assert!(!rel.style.smart_grid);

        run(
            &mut d,
            "revise",
            json!({"style":[{"ids":["rel"],"smart_grid":true,"route":"curved"}]}),
        );
        let rel = d.element("rel").unwrap();
        assert_eq!(
            rel.style.route,
            Route::Curved,
            "an explicit non-smart route wins"
        );
        assert!(!rel.style.smart_grid);
    }

    #[test]
    fn route_changes_clear_residual_smart_vertices_but_keep_manual_waypoints() {
        use crate::scene::Route;

        let mut d = diagram();
        {
            let rel = d
                .document_mut()
                .elements
                .iter_mut()
                .find(|e| e.id == "rel")
                .unwrap();
            rel.style.route = Route::Elbow;
            rel.style.smart_grid = true;
            rel.style.pinned_segment = Some([[10.0, 20.0], [110.0, 20.0]]);
            rel.points = vec![[0.0, 0.0], [50.0, 0.0], [50.0, 50.0], [100.0, 50.0]];
        }
        run(
            &mut d,
            "revise",
            json!({"style":[{"ids":["rel"],"route":"straight"}]}),
        );
        let rel = d.element("rel").unwrap();
        assert_eq!(rel.style.route, Route::Straight);
        assert!(!rel.style.smart_grid);
        assert_eq!(rel.style.pinned_segment, None);
        assert_eq!(
            rel.points,
            vec![[0.0, 0.0], [100.0, 50.0]],
            "smart-routed vertices are dropped when switching to straight"
        );

        {
            let rel = d
                .document_mut()
                .elements
                .iter_mut()
                .find(|e| e.id == "rel")
                .unwrap();
            rel.style.route = Route::Elbow;
            rel.style.smart_grid = true;
            rel.style.pinned_segment = Some([[10.0, 20.0], [110.0, 20.0]]);
            rel.points = vec![[0.0, 0.0], [50.0, 0.0], [50.0, 50.0], [100.0, 50.0]];
        }
        run(
            &mut d,
            "revise",
            json!({"style":[{"ids":["rel"],"smart_grid":false}]}),
        );
        let rel = d.element("rel").unwrap();
        assert!(!rel.style.smart_grid);
        assert_eq!(rel.style.route, Route::Elbow);
        assert_eq!(rel.style.pinned_segment, None);
        assert_eq!(rel.points, vec![[0.0, 0.0], [100.0, 50.0]]);

        let mut d = diagram();
        let manual_points = vec![[0.0, 0.0], [50.0, 0.0], [50.0, 50.0], [100.0, 50.0]];
        {
            let rel = d
                .document_mut()
                .elements
                .iter_mut()
                .find(|e| e.id == "rel")
                .unwrap();
            rel.style.route = Route::Straight;
            rel.style.smart_grid = false;
            rel.points = manual_points.clone();
        }
        run(
            &mut d,
            "revise",
            json!({"style":[{"ids":["rel"],"route":"curved"}]}),
        );
        let rel = d.element("rel").unwrap();
        assert_eq!(rel.style.route, Route::Curved);
        assert!(!rel.style.smart_grid);
        assert_eq!(rel.points, manual_points, "manual via points are kept");

        run(
            &mut d,
            "revise",
            json!({"style":[{"ids":["rel"],"route":"straight"}]}),
        );
        let rel = d.element("rel").unwrap();
        assert_eq!(rel.style.route, Route::Straight);
        assert_eq!(rel.points, manual_points);
    }

    #[test]
    fn invalid_smart_grid_style_values_are_reported_and_change_nothing() {
        let mut d = diagram();
        let before = d.document.clone();
        let revision = d.revision;
        let error = fails(
            &mut d,
            "revise",
            json!({"style":[
                {
                    "ids":["rel"],"grid_step":-1,"line_spacing":0,"clearance":-2,
                    "pinned_segment":[[0,0]],"line_jump":"hop"
                },
                {"ids":["rel"],"pinned_segment":[[0,0],[10,10]]},
                {"ids":["rel"],"pinned_segment":[[5,5],[5,5]]}
            ]}),
        );
        for expected in [
            "style[0].grid_step",
            "style[0].line_spacing",
            "style[0].clearance",
            "style[0].pinned_segment",
            "style[0].line_jump",
            "style[1].pinned_segment",
            "style[2].pinned_segment",
            "horizontal or vertical",
            "zero length",
        ] {
            assert!(error.contains(expected), "missing {expected}: {error}");
        }
        assert_eq!(d.document, before);
        assert_eq!(d.revision, revision);
    }

    #[test]
    fn invalid_style_values_are_reported_together_and_change_nothing() {
        let mut d = diagram();
        let before = d.document.clone();
        let revision = d.revision;
        let error = fails(
            &mut d,
            "revise",
            json!({"style":[
                {"ids":["title"],"font":"comic","font_size":5000,"align":"middle","text_color":"not-a-colour"},
                {"ids":["box"],"corner_radius":-1,"dash":"wavy","fill_angle":1000},
                {"ids":["rel"],"route":"zigzag"}
            ]}),
        );
        for expected in [
            "style[0].font",
            "style[0].font_size",
            "style[0].align",
            "style[0].text_color",
            "style[1].corner_radius",
            "style[1].dash",
            "style[1].fill_angle",
            "style[2].route",
        ] {
            assert!(error.contains(expected), "missing {expected}: {error}");
        }
        assert_eq!(d.document, before);
        assert_eq!(d.revision, revision);
    }

    #[test]
    fn a_route_edit_on_a_shape_is_refused_and_changes_nothing() {
        let mut d = diagram();
        let before = d.document.clone();
        let error = fails(
            &mut d,
            "revise",
            json!({"style":[{"ids":["box"],"corner_radius":8,"route":"elbow"}]}),
        );
        assert!(error.contains("not a connector"), "{error}");
        assert_eq!(d.document, before);
    }

    #[test]
    fn a_restyled_element_records_the_assistant_as_its_author() {
        // An element from an old plan has no author; a colour given to it now is the assistant's.
        let mut doc = crate::scene::Document::default();
        let mut old = crate::scene::Element::new("ellipse", 100.0, 100.0);
        old.id = "s_body".into();
        old.author = None;
        doc.elements.push(old);
        let mut d = Draft::new(doc, 0, Profile::Headless, Mode::Draw);
        run(
            &mut d,
            "revise",
            json!({"style":[{"ids":["s_body"],"color":"#eeebff"}]}),
        );
        assert_eq!(
            d.element("s_body").unwrap().author,
            Some(crate::scene::Author::Ai)
        );
    }

    #[test]
    fn strokes_are_redrawn_restyled_reordered_and_removed_in_one_call() {
        let mut d = drawing();
        let value = run(
            &mut d,
            "revise",
            json!({
            "replace":[{"id":"b1","d":"M400 100 Q450 200 500 300","size":6}],
            "style":[{"ids":["tail"],"color":"brown","brush":"pencil"},{"ids":["f1"],"color":"#00ff00"}],
            "delete":["t2"],"front":["f1"]}),
        );
        assert_eq!(value["deleted"], 1);
        let b1 = d.element("b1").unwrap();
        assert!(b1.points.is_empty() && b1.d.is_some());
        assert_eq!(
            (b1.style.stroke.as_str(), b1.style.stroke_width),
            ("#111111", 6.0),
            "unmentioned style stays"
        );
        assert_eq!(d.element("t1").unwrap().style.stroke, "#8b5a2b");
        let f1 = d.element("f1").unwrap();
        assert_eq!(
            (f1.style.fill.as_str(), f1.style.stroke.as_str()),
            ("#00ff00", "transparent")
        );
        assert_eq!(
            d.document
                .elements
                .iter()
                .map(|e| e.id.as_str())
                .collect::<Vec<_>>(),
            ["t1", "b1", "f1"]
        );
    }

    #[test]
    fn every_revision_problem_is_reported_together() {
        let mut d = drawing();
        let error = fails(
            &mut d,
            "revise",
            json!({
            "move":[{"ids":["tial"],"by":[1,1]},{"ids":["b1"]}],
            "scale":[{"ids":["b1"],"by":0}],
            "replace":[{"id":"tail","d":"M0 0 L1 1"},{"d":"M0 0 L1 1"}],
            "delete":["ghost"],"mvoe":[]}),
        );
        for expected in [
            "did you mean `tail`",
            "move[1]",
            "scale[0].by",
            "is a group of 2",
            "replace[1].id",
            "delete[0]",
            "did you mean `move`",
        ] {
            assert!(error.contains(expected), "missing {expected}: {error}");
        }
        assert!(fails(&mut d, "revise", json!({})).contains("nothing to do"));
    }

    #[test]
    fn marks_move_with_what_they_are_attached_to() {
        let mut d = drawing();
        run(
            &mut d,
            "draw",
            json!({"on":"b1","strokes":[{"id":"mark","points":[[410,110],[420,120]]}]}),
        );
        run(
            &mut d,
            "revise",
            json!({"move":[{"ids":["b1"],"by":[100,0]}]}),
        );
        assert_eq!(d.element("mark").unwrap().x, 510.0);
    }

    fn shapes_draft() -> Draft {
        let mut d = Draft::new(Document::default(), 0, Profile::Headless, Mode::Diagram);
        run(
            &mut d,
            "shapes",
            json!({"shapes":[
                {"id":"frame","kind":"frame","at":[100,100],"box":[300,200],"label":"Panel"},
                {"id":"other","kind":"rect","at":[600,160],"box":[80,40]}
            ]}),
        );
        run(
            &mut d,
            "shapes",
            json!({"on":"frame","shapes":[
                {"id":"inside","kind":"rect","at":[140,160],"box":[80,40],"group":"panel"},
                {"id":"child","kind":"rect","at":[140,240],"box":[80,40],"group":"panel"}
            ],"arrows":[{"id":"rel","from":"inside","to":"other"}]}),
        );
        d
    }

    #[test]
    fn duplicate_copies_children_groups_and_copied_bindings() {
        let mut d = shapes_draft();
        let before = d.document.clone();
        let value = run(
            &mut d,
            "revise",
            json!({"duplicate":[{"ids":["frame"],"by":[50,0]}]}),
        );
        let copy = value["duplicated"]["frame"].as_str().unwrap().to_owned();
        assert_eq!(
            value["duplicated"].as_object().unwrap().len(),
            4,
            "the frame, its two children and the connector: {value}"
        );
        assert_eq!(d.element(&copy).unwrap().x, 150.0);
        let copied: Vec<String> = d
            .document
            .elements
            .iter()
            .filter(|e| e.parent.as_deref() == Some(copy.as_str()))
            .map(|e| e.id.clone())
            .collect();
        assert_eq!(
            copied.len(),
            3,
            "two children and the connector: {copied:?}"
        );
        let groups: Vec<String> = copied
            .iter()
            .filter_map(|id| d.element(id).and_then(|e| e.group.clone()))
            .collect();
        assert_eq!(groups.len(), 2, "both copied children are grouped");
        assert_eq!(groups[0], groups[1]);
        assert_ne!(groups[0], "panel", "the copy gets its own group");
        let copied_rel = copied
            .iter()
            .find(|id| d.element(id).unwrap().kind == "arrow")
            .unwrap();
        let bindings = d.element(copied_rel).unwrap().bindings.clone().unwrap();
        assert!(
            bindings
                .start_id
                .as_deref()
                .is_some_and(|id| id != "inside")
        );
        assert_eq!(
            bindings.end_id, None,
            "an end left outside the copy is dropped, not pointed at the original"
        );
        assert_eq!(
            d.element("rel").unwrap().bindings.as_ref(),
            before
                .elements
                .iter()
                .find(|e| e.id == "rel")
                .unwrap()
                .bindings
                .as_ref(),
            "the original keeps its bindings"
        );

        // Copied together, both ends of a connector point at the copies.
        let value = run(
            &mut d,
            "revise",
            json!({"duplicate":[{"ids":["inside","other","rel"],"by":[-20,20]}]}),
        );
        let map = value["duplicated"].as_object().unwrap();
        let rel = map["rel"].as_str().unwrap();
        let bindings = d.element(rel).unwrap().bindings.clone().unwrap();
        assert_eq!(
            bindings.start_id.as_deref(),
            Some(map["inside"].as_str().unwrap())
        );
        assert_eq!(
            bindings.end_id.as_deref(),
            Some(map["other"].as_str().unwrap())
        );

        let before = d.document.clone();
        assert!(
            fails(
                &mut d,
                "revise",
                json!({"duplicate":[{"ids":["frame"]}],"move":[{"ids":["ghost"],"by":[1,1]}]})
            )
            .contains("ghost")
        );
        assert_eq!(d.document, before, "a failed call copies nothing");
    }

    #[test]
    fn group_and_ungroup_work_on_lanes_connectors_and_members() {
        let mut d = shapes_draft();
        let value = run(
            &mut d,
            "revise",
            json!({"group":[{"ids":["frame","rel"],"name":"team"}]}),
        );
        assert_eq!(d.element("frame").unwrap().group.as_deref(), Some("team"));
        assert_eq!(d.element("rel").unwrap().group.as_deref(), Some("team"));
        assert_eq!(value["groups"]["frame"], "team");
        run(
            &mut d,
            "revise",
            json!({"group":[{"ids":["inside","child"],"name":"panel2"}]}),
        );
        // Ungrouping one member's group clears the whole group.
        run(&mut d, "revise", json!({"ungroup":["inside"]}));
        assert!(d.element("inside").unwrap().group.is_none());
        assert!(d.element("child").unwrap().group.is_none());
        assert_eq!(
            d.element("frame").unwrap().group.as_deref(),
            Some("team"),
            "other groups stay"
        );
        run(&mut d, "revise", json!({"ungroup":["team"]}));
        assert!(d.element("frame").unwrap().group.is_none());
        assert!(d.element("rel").unwrap().group.is_none());
        assert!(fails(&mut d, "revise", json!({"ungroup":["inside"]})).contains("in a group"));
    }

    #[test]
    fn lock_hide_show_and_unlock_are_atomic() {
        let mut d = Draft::new(Document::default(), 0, Profile::Headless, Mode::Diagram);
        run(
            &mut d,
            "shapes",
            json!({"shapes":[{"id":"a","kind":"rect","at":[0,0],"box":[80,40]},{"id":"b","kind":"rect","at":[200,0],"box":[80,40]}]}),
        );
        run(&mut d, "revise", json!({"lock":["a"]}));
        assert!(d.element("a").unwrap().locked);
        assert!(
            fails(
                &mut d,
                "revise",
                json!({"move":[{"ids":["a"],"by":[10,0]}]})
            )
            .contains("locked")
        );
        assert!(fails(&mut d, "revise", json!({"hide":["a"]})).contains("locked"));
        let before = d.document.clone();
        assert!(
            fails(
                &mut d,
                "revise",
                json!({"unlock":["a"],"move":[{"ids":["a"],"by":[10,0]}]})
            )
            .contains("locked"),
            "unlocking and changing in one call is refused"
        );
        assert_eq!(d.document, before, "a failed call changes nothing");
        run(&mut d, "revise", json!({"unlock":["a"]}));
        assert!(!d.element("a").unwrap().locked);
        run(
            &mut d,
            "revise",
            json!({"move":[{"ids":["a"],"by":[10,0]}]}),
        );
        assert_eq!(d.element("a").unwrap().x, 10.0);
        run(&mut d, "revise", json!({"hide":["a"]}));
        assert!(d.element("a").unwrap().hidden);
        let state = run(&mut d, "get_state", json!({}));
        let listed = state["canvas"]["elements"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["id"] == "a")
            .unwrap();
        assert_eq!(listed["hidden"], true);
        run(&mut d, "revise", json!({"show":["a"]}));
        assert!(!d.element("a").unwrap().hidden);
    }

    #[test]
    fn unlocking_respects_the_editor_scope() {
        let mut doc = Document::default();
        for (id, x) in [("a", 0.0), ("b", 300.0)] {
            let mut e = Element::new("rect", x, 0.0);
            e.id = id.into();
            e.locked = true;
            doc.elements.push(e);
        }
        let mut d = Draft::new(doc, 7, Profile::Editor, Mode::Draw);
        d.scope = Mode::Draw.scope(&["a".into()], &[]);
        d.selection = vec!["a".into()];
        run(&mut d, "revise", json!({"unlock":["a"]}));
        assert!(!d.element("a").unwrap().locked);
        // The unlock is what lets the next call change it, even though the frozen base still
        // says it was locked.
        run(
            &mut d,
            "revise",
            json!({"move":[{"ids":["a"],"by":[10,0]}]}),
        );
        assert_eq!(d.element("a").unwrap().x, -70.0);
        let error = fails(&mut d, "revise", json!({"unlock":["b"]}));
        assert!(error.contains("outside"), "{error}");
        assert!(d.element("b").unwrap().locked);
    }

    #[test]
    fn flip_mirrors_points_paths_rotation_and_children() {
        let mut d = Draft::new(Document::default(), 0, Profile::Headless, Mode::Draw);
        run(
            &mut d,
            "draw",
            json!({"group":"tail","strokes":[{"id":"t1","points":[[100,100],[200,100],[200,200]],"pressure":[0.1,0.5,0.9]}]}),
        );
        run(
            &mut d,
            "draw",
            json!({"on":"t1","strokes":[{"id":"mark","points":[[110,110],[120,120]]}]}),
        );
        {
            let t1 = d
                .document_mut()
                .elements
                .iter_mut()
                .find(|e| e.id == "t1")
                .unwrap();
            t1.rotation = 30.0;
            t1.tilt = vec![[0.3, 0.2], [0.0, 0.0], [0.0, 0.0]];
        }
        run(
            &mut d,
            "revise",
            json!({"flip":[{"ids":["t1"],"axis":"horizontal"}]}),
        );
        let t1 = d.element("t1").unwrap();
        assert_eq!(t1.rotation, 330.0);
        assert_eq!(t1.tilt[0], [-0.3, 0.2]);
        assert_eq!(t1.pressure, [0.1, 0.5, 0.9], "recorded pressure survives");
        let lines = geometry::lines(&d.document, t1);
        assert_eq!(
            lines[0],
            [[200.0, 100.0], [100.0, 100.0], [100.0, 200.0]],
            "mirrored about the selection's centre line"
        );
        let mark = d.element("mark").unwrap();
        assert_eq!(
            geometry::lines(&d.document, mark)[0],
            [[190.0, 110.0], [180.0, 120.0]],
            "children follow"
        );

        // A path keeps its curves and is mirrored in its own coordinates.
        let mut path = Element::new("freehand", 0.0, 0.0);
        path.id = "p".into();
        (path.x, path.y, path.w, path.h) = (300.0, 300.0, 40.0, 10.0);
        path.d = Some("M0 0 L20 0 Q30 10 40 0".into());
        d.document_mut().elements.push(path);
        run(
            &mut d,
            "revise",
            json!({"flip":[{"ids":["p"],"axis":"horizontal"}]}),
        );
        let p = d.element("p").unwrap();
        let strokes = crate::geometry::svg_path(p.d.as_deref().unwrap());
        assert!((strokes[0][0][0] - 40.0).abs() < 0.01, "{:?}", strokes[0]);
        assert!(
            p.d.as_deref().unwrap().contains('Q'),
            "the curve stays a curve"
        );
        run(
            &mut d,
            "revise",
            json!({"flip":[{"ids":["p"],"axis":"vertical"}]}),
        );
        let p = d.element("p").unwrap();
        let strokes = crate::geometry::svg_path(p.d.as_deref().unwrap());
        assert!((strokes[0][0][1] - 10.0).abs() < 0.01, "{:?}", strokes[0]);
    }

    #[test]
    fn match_copies_one_size_and_refuses_an_empty_reference() {
        let mut d = Draft::new(Document::default(), 0, Profile::Headless, Mode::Diagram);
        run(
            &mut d,
            "shapes",
            json!({"shapes":[
                {"id":"a","kind":"rect","at":[0,0],"box":[120,80]},
                {"id":"b","kind":"rect","at":[300,0],"box":[50,30]},
                {"id":"c","kind":"rect","at":[500,0],"box":[70,20]}
            ]}),
        );
        run(
            &mut d,
            "revise",
            json!({"match":[{"ids":["a","b"],"width":true}]}),
        );
        assert_eq!(
            (d.element("b").unwrap().w, d.element("b").unwrap().h),
            (120.0, 30.0)
        );
        run(
            &mut d,
            "revise",
            json!({"match":[{"ids":["b"],"of":"a","height":true}]}),
        );
        assert_eq!(
            (d.element("b").unwrap().w, d.element("b").unwrap().h),
            (120.0, 80.0)
        );
        assert_eq!(
            d.element("c").unwrap().w,
            70.0,
            "only named elements change"
        );
        let mut line = Element::new("line", 0.0, 0.0);
        line.id = "flat".into();
        (line.x, line.y, line.w, line.h) = (0.0, 300.0, 100.0, 0.0);
        line.points = vec![[0.0, 0.0], [100.0, 0.0]];
        d.document_mut().elements.push(line);
        assert!(
            fails(
                &mut d,
                "revise",
                json!({"match":[{"ids":["b","flat"],"of":"flat"}]})
            )
            .contains("no height")
        );
    }

    #[test]
    fn layer_moves_go_one_step_and_respect_what_was_already_there() {
        let order = |d: &Draft| {
            d.document
                .elements
                .iter()
                .map(|e| e.id.clone())
                .collect::<Vec<_>>()
        };
        let mut d = Draft::new(Document::default(), 0, Profile::Headless, Mode::Draw);
        run(
            &mut d,
            "shapes",
            json!({"shapes":[
                {"id":"a","kind":"rect","at":[0,0]},
                {"id":"b","kind":"rect","at":[200,0]},
                {"id":"c","kind":"rect","at":[400,0]}
            ]}),
        );
        run(&mut d, "revise", json!({"forward":["a"]}));
        assert_eq!(order(&d), ["b", "a", "c"]);
        run(&mut d, "revise", json!({"forward":["a"]}));
        assert_eq!(order(&d), ["b", "c", "a"]);
        run(&mut d, "revise", json!({"backward":["a"]}));
        assert_eq!(order(&d), ["b", "a", "c"]);
        run(&mut d, "revise", json!({"backward":["b"]}));
        assert_eq!(order(&d), ["b", "a", "c"], "nothing above b to pass");

        let mut doc = Document::default();
        for (id, x) in [("a", 0.0), ("b", 200.0)] {
            let mut e = Element::new("rect", x, 0.0);
            e.id = id.into();
            doc.elements.push(e);
        }
        let mut d = Draft::new(doc, 3, Profile::Editor, Mode::Draw);
        run(
            &mut d,
            "draw",
            json!({"strokes":[{"id":"n1","points":[[10,10],[90,20]]}]}),
        );
        run(
            &mut d,
            "draw",
            json!({"strokes":[{"id":"n2","points":[[10,40],[90,50]]}]}),
        );
        assert_eq!(order(&d), ["a", "b", "n1", "n2"]);
        run(&mut d, "revise", json!({"forward":["n1"]}));
        assert_eq!(order(&d), ["a", "b", "n2", "n1"]);
        run(&mut d, "revise", json!({"backward":["n1"]}));
        assert_eq!(order(&d), ["a", "b", "n1", "n2"]);
        assert!(
            fails(&mut d, "revise", json!({"forward":["a"]})).contains("already on the canvas")
        );
        let before = d.document.clone();
        assert!(
            fails(
                &mut d,
                "revise",
                json!({"forward":["n1"],"move":[{"ids":["ghost"],"by":[1,1]}]})
            )
            .contains("ghost")
        );
        assert_eq!(d.document, before, "a failed call reorders nothing");
    }

    #[test]
    fn object_actions_need_the_current_revision() {
        let mut d = shapes_draft();
        let revision = d.revision;
        assert!(
            fails(
                &mut d,
                "revise",
                json!({"revision":revision - 1,"lock":["frame"]})
            )
            .contains("revision")
        );
        assert!(!d.element("frame").unwrap().locked);
    }

    #[test]
    fn boolean_union_subtract_and_refusals_are_atomic() {
        let mut d = Draft::new(Document::default(), 0, Profile::Headless, Mode::Diagram);
        let mut a = Element::new("rect", 0.0, 0.0);
        a.id = "a".into();
        (a.w, a.h) = (100.0, 100.0);
        let mut b = Element::new("rect", 50.0, 50.0);
        b.id = "b".into();
        (b.w, b.h) = (100.0, 100.0);
        d.document_mut().elements = vec![a, b];
        d.base = d.document.clone();

        let r = run(
            &mut d,
            "revise",
            json!({"boolean":[{"op":"union","ids":["a","b"]}]}),
        );
        let results = r["boolean"][0]["results"].as_array().unwrap();
        assert_eq!(results.len(), 1, "{r:?}");
        let area = r["boolean"][0]["area"].as_f64().unwrap();
        assert!(
            (17_000.0..=17_500.0).contains(&area),
            "union area {area} (two 100x100 squares overlapping by 50x50, corners rounded)"
        );
        assert!(d.element("a").is_none() && d.element("b").is_none());
        let made = d.element(results[0].as_str().unwrap()).unwrap();
        assert_eq!(made.kind, "freehand");
        assert!(made.closed);

        let mut c = Element::new("rect", 25.0, 25.0);
        c.id = "c".into();
        (c.w, c.h) = (50.0, 50.0);
        d.document_mut().elements.push(c);
        d.base = d.document.clone();
        let rid = results[0].as_str().unwrap().to_owned();
        let r = run(
            &mut d,
            "revise",
            json!({"boolean":[{"op":"subtract","ids":[rid.clone(), "c"]}]}),
        );
        assert_eq!(r["boolean"][0]["op"], "subtract", "{r:?}");
        assert!(d.element("c").is_none());

        let mut d2 = Draft::new(Document::default(), 0, Profile::Headless, Mode::Diagram);
        let mut a = Element::new("rect", 0.0, 0.0);
        a.id = "a".into();
        (a.w, a.h) = (80.0, 80.0);
        a.locked = true;
        let mut b = Element::new("rect", 40.0, 40.0);
        b.id = "b".into();
        (b.w, b.h) = (80.0, 80.0);
        d2.document_mut().elements = vec![a, b];
        d2.base = d2.document.clone();
        let before = d2.document.clone();
        let msg = fails(
            &mut d2,
            "revise",
            json!({"boolean":[{"op":"union","ids":["a","b"]}]}),
        );
        assert!(msg.contains("locked"), "{msg}");
        assert_eq!(d2.document, before);
        assert!(
            fails(
                &mut d2,
                "revise",
                json!({"boolean":[{"op":"xor","ids":["b"]}]})
            )
            .contains("two")
        );
        assert!(
            fails(
                &mut d2,
                "revise",
                json!({"boolean":[{"op":"smush","ids":["a","b"]}]})
            )
            .contains("boolean op")
        );
        assert_eq!(d2.document, before);
    }

    #[test]
    fn recolor_changes_a_stamps_named_colours_on_the_elements_given_and_names_what_there_is() {
        let mut doc = crate::scene::Document::default();
        let mut button = crate::scene::Element::new("rect", 0.0, 0.0);
        button.id = "btn".into();
        (button.w, button.h) = (60.0, 40.0);
        button.style.fill = "#ff0000".into();
        button.style.stroke = "transparent".into();
        button.palette = Some(crate::scene::PaletteTags {
            stamp: Some("Button".into()),
            fill: Some("Brand".into()),
            stroke: None,
            text: None,
        });
        let mut plain = crate::scene::Element::new("rect", 200.0, 0.0);
        plain.id = "plain".into();
        plain.style.fill = "#ff0000".into();
        doc.elements.push(button);
        doc.elements.push(plain);
        let mut d = Draft::new(doc, 0, Profile::Headless, Mode::Draw);

        let value = run(
            &mut d,
            "revise",
            json!({"recolor":[{"ids":["btn","plain"],"colors":{"Brand":"#123456"}}]}),
        );
        assert_eq!(d.element("btn").unwrap().style.fill, "#123456");
        assert_eq!(
            d.element("plain").unwrap().style.fill,
            "#ff0000",
            "an element without the entry is not changed"
        );
        assert!(value.to_string().contains("btn"), "{value}");

        let error = fails(
            &mut d,
            "revise",
            json!({"recolor":[{"ids":["btn"],"colors":{"Nope":"#000000"}}]}),
        );
        assert!(error.contains("Brand"), "{error}");
        assert_eq!(
            d.element("btn").unwrap().style.fill,
            "#123456",
            "a refused call changes nothing"
        );
    }
}
