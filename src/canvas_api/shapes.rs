//! Diagram shapes with bound connectors, and alignment.
use super::args::{self, End, Field, Object, Problems, at};
use super::draw::{Look, fields, parent, receipt, text_width};
use super::{Draft, Host, Mode, Outcome, ToolResult, geometry, marks, review, stencils};
use crate::ai::IconLook;
use crate::icons::{DEFAULT_STROKE_WIDTH, IconStyle};
use crate::packs::Registry;
use crate::render::text::{fit_text_box, height_needed};
use crate::scene::{
    Arrowhead, Author, Bindings, ConnectorExtras, Document, Effect, EffectKind, EffectTrigger,
    Element, FillStyle, Flow, FlowDirection, FlowLook, Font, LineJump, Relation, Route,
};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

pub const KINDS: &[&str] = &[
    "rect",
    "ellipse",
    "diamond",
    "triangle",
    "text",
    "sticky",
    "frame",
    "lane",
    "database",
    "erd_table",
    "line",
    "ui_button",
    "ui_input",
    "ui_card",
    "ui_modal",
    "ui_navbar",
    "shape",
    "uml_class",
];

const SHAPE: &[Field] = &[
    ("id", &[]),
    ("kind", &["type", "shape"]),
    ("at", &["position", "pos"]),
    ("box", &["wh", "dimensions"]),
    ("x", &[]),
    ("y", &[]),
    ("w", &["width"]),
    ("h", &["height"]),
    ("label", &["text", "title"]),
    ("rotation", &[]),
    ("font_size", &["fontSize"]),
    ("align", &["text_align", "textAlign"]),
    ("text_color", &["textColor"]),
    ("corner_radius", &["radius"]),
    ("style", &[]),
    ("points", &[]),
    ("parent", &[]),
    ("orientation", &[]),
    ("fields", &[]),
    ("uml", &[]),
    ("stencil", &[]),
    ("parts", &[]),
    ("look", &["icon_look"]),
    ("ports", &[]),
    ("keep_aspect", &[]),
    ("label_at", &[]),
    ("label_box", &[]),
    ("link", &[]),
    ("effect", &[]),
];

const ARROW: &[Field] = &[
    ("id", &[]),
    ("from", &["start", "source", "start_id"]),
    ("to", &["end", "target", "end_id"]),
    ("label", &["text"]),
    ("route", &["routing"]),
    ("corner_radius", &["radius"]),
    ("head", &["arrow_end", "end_head"]),
    ("tail", &["arrow_start", "start_head"]),
    ("relation", &[]),
    ("start_label", &["start_text"]),
    ("end_label", &["end_text"]),
    ("via", &["points", "waypoints"]),
    ("flow", &[]),
    ("effect", &[]),
    ("link", &[]),
    ("style", &[]),
];

/// Parses an element `link` value from MCP script JSON.
/// Accepts `null` (clears), or `{ kind: "web", url, label? }`, or `{ kind: "file", path, line?, column?, end_line?, label? }`.
pub(super) fn parse_link_value(
    value: &Value,
    path: &str,
    problems: &mut Problems,
) -> Option<Option<crate::scene::ElementLink>> {
    if value.is_null() {
        return Some(None);
    }
    match serde_json::from_value::<crate::scene::ElementLink>(value.clone()) {
        Ok(link) => match crate::links::validate_link(&link) {
            Ok(()) => Some(Some(link)),
            Err(err) => {
                problems.add(path, format!("invalid link: {err}"));
                None
            }
        },
        Err(err) => {
            problems.add(
                path,
                format!("expected {{kind: 'web', url, label?}} or {{kind: 'file', path, line?, column?, end_line?, label?}} or null: {err}"),
            );
            None
        }
    }
}

/// Read a UML relationship name. Present as "none" (or empty) clears the relationship; present
/// as one of the ten names sets it with its preset; absent leaves it alone.
pub(super) fn read_relation(object: &Object, problems: &mut Problems) -> Option<Option<Relation>> {
    let value = object.get("relation")?;
    let path = object.path("relation");
    let Value::String(text) = value else {
        problems.add(
            path,
            format!("expected a relation name or none, got {value}"),
        );
        return None;
    };
    let wanted = text.trim().to_lowercase();
    if wanted.is_empty() || wanted == "none" {
        return Some(None);
    }
    if let Some(relation) = Relation::parse(&wanted) {
        return Some(Some(relation));
    }
    let hint = args::closest(&wanted, Relation::NAMES.iter().copied())
        .map_or(String::new(), |name| format!("; did you mean `{name}`?"));
    problems.add(
        path,
        format!(
            "{text:?} is not one of {}, or none{hint}",
            Relation::NAMES.join(", ")
        ),
    );
    None
}

/// Read a connector end label: absent leaves it alone (for revise), an empty string clears it, and
/// a label over 200 characters is refused.
pub(super) fn read_connector_label(
    object: &Object,
    name: &str,
    problems: &mut Problems,
) -> Option<Option<String>> {
    let value = object.get(name)?;
    let path = object.path(name);
    let Value::String(text) = value else {
        problems.add(path, format!("expected text, got {value}"));
        return None;
    };
    let text = text.trim();
    if text.is_empty() {
        return Some(None);
    }
    if text.chars().count() > 200 {
        problems.add(path, "must be at most 200 characters");
        return None;
    }
    Some(Some(text.to_owned()))
}

/// Apply a relation preset to an element's style and connector meaning, letting explicit style
/// fields override the preset. `explicit_dash`/`head`/`tail` are the call's own values.
pub(super) fn apply_relation(
    e: &mut Element,
    relation: Option<Relation>,
    explicit_dash: bool,
    head: Option<Arrowhead>,
    tail: Option<Arrowhead>,
) {
    match relation {
        Some(relation) => {
            let (dash, preset_tail, preset_head, label) = crate::uml::relation::preset(relation);
            if !explicit_dash {
                e.style.dash = dash;
            }
            e.style.arrow_start = Some(tail.or(preset_tail).unwrap_or(Arrowhead::None));
            e.style.arrow_end = Some(head.or(preset_head).unwrap_or(Arrowhead::None));
            let extras = e.connector.get_or_insert_with(ConnectorExtras::default);
            extras.relation = Some(relation);
            if let Some(label) = label {
                let is_preset = Relation::ALL
                    .iter()
                    .any(|r| crate::uml::relation::preset_label(*r) == e.label.as_deref());
                if e.label.as_deref().is_none_or(|text| text.is_empty()) || is_preset {
                    e.label = Some(label.to_owned());
                }
            }
        }
        None => {
            if let Some(extras) = e.connector.as_mut() {
                extras.relation = None;
            }
            tidy_connector_extras(e);
        }
    }
}

pub(super) fn tidy_connector_extras(e: &mut Element) {
    if e.connector.as_ref().is_some_and(ConnectorExtras::is_empty) {
        e.connector = None;
    }
}

const FLOW_FIELDS: &[Field] = &[
    ("look", &[]),
    ("speed", &[]),
    ("spacing", &[]),
    ("direction", &["dir"]),
    ("color", &["colour"]),
    ("end_color", &["endColor", "end_colour"]),
    ("width_pulse", &["widthPulse"]),
    ("size", &[]),
    ("scenes", &[]),
    ("delay", &[]),
];

const EFFECT_FIELDS: &[Field] = &[
    ("kind", &[]),
    ("trigger", &[]),
    ("speed", &[]),
    ("intensity", &[]),
    ("color", &["colour"]),
    ("end_color", &["endColor", "end_colour"]),
    ("scenes", &[]),
    ("delay", &[]),
];

fn read_effect_color(
    nested: &Object,
    key: &str,
    problems: &mut Problems,
) -> Option<Option<String>> {
    let color = nested.text(key, 64, problems)?;
    let trimmed = color.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("auto") {
        return Some(None);
    }
    let ok = crate::scene::valid_color(&color)
        || color
            .strip_prefix('$')
            .is_some_and(|name| !name.is_empty() && name.len() <= 64);
    if ok {
        Some(Some(color))
    } else {
        problems.add(
            nested.path(key),
            format!("{color:?} is not a colour; use #rrggbb or a $token"),
        );
        None
    }
}

/// An arrow's or revise style's `flow`: absent leaves it alone, true gives the defaults, false
/// removes it, and an object sets its fields. Unknown keys are refused with the list.
pub(super) fn read_flow(object: &Object, problems: &mut Problems) -> Option<Option<Flow>> {
    let value = object.get("flow")?;
    let path = object.path("flow");
    match value {
        Value::Bool(true) => Some(Some(Flow::default())),
        Value::Bool(false) => Some(None),
        Value::Object(_) => {
            let nested = Object::read(value, &path, FLOW_FIELDS, problems);
            let mut flow = Flow::default();
            if let Some(look) =
                nested.one_of("look", FlowLook::NAMES, FlowLook::parse, &[], problems)
            {
                flow.look = look;
            }
            if let Some(speed) = nested.number("speed", 5.0..=1000.0, problems) {
                flow.speed = speed;
            }
            if let Some(spacing) = nested.number("spacing", 8.0..=2000.0, problems) {
                flow.spacing = spacing;
            }
            if let Some(direction) = nested.one_of(
                "direction",
                FlowDirection::NAMES,
                FlowDirection::parse,
                &[],
                problems,
            ) {
                flow.direction = direction;
            }
            if let Some(color) = read_effect_color(&nested, "color", problems) {
                flow.color = color;
            }
            if let Some(end_color) = read_effect_color(&nested, "end_color", problems) {
                flow.end_color = end_color;
            }
            if let Some(width_pulse) = nested.number("width_pulse", 0.0..=1.0, problems) {
                flow.width_pulse = width_pulse;
            }
            if let Some(size) = nested.number("size", 1.0..=6.0, problems) {
                flow.size = size;
            }
            if nested.has("scenes") {
                flow.scenes = nested.strings("scenes", 64, problems);
            }
            if let Some(delay) = nested.number("delay", 0.0..=60.0, problems) {
                flow.delay = delay;
            }
            Some(Some(flow))
        }
        other => {
            problems.add(
                path,
                format!(
                    "expected true, false, or an object of flow settings, got {}",
                    other
                ),
            );
            None
        }
    }
}

/// An element's `effect`: absent leaves it alone, true gives the defaults, false removes it, and
/// an object sets its fields. Unknown keys are refused with the list.
pub(super) fn read_effect(object: &Object, problems: &mut Problems) -> Option<Option<Effect>> {
    let value = object.get("effect")?;
    let path = object.path("effect");
    match value {
        Value::Bool(true) => Some(Some(Effect::default())),
        Value::Bool(false) => Some(None),
        Value::Object(_) => {
            let nested = Object::read(value, &path, EFFECT_FIELDS, problems);
            let mut effect = Effect::default();
            if let Some(kind) =
                nested.one_of("kind", EffectKind::NAMES, EffectKind::parse, &[], problems)
            {
                effect.kind = kind;
            }
            if let Some(trigger) = nested.one_of(
                "trigger",
                EffectTrigger::NAMES,
                EffectTrigger::parse,
                &[],
                problems,
            ) {
                effect.trigger = trigger;
            }
            if let Some(speed) = nested.number("speed", 0.1..=5.0, problems) {
                effect.speed = speed;
            }
            if let Some(intensity) = nested.number("intensity", 0.1..=2.0, problems) {
                effect.intensity = intensity;
            }
            if let Some(color) = read_effect_color(&nested, "color", problems) {
                effect.color = color;
            }
            if let Some(end_color) = read_effect_color(&nested, "end_color", problems) {
                effect.end_color = end_color;
            }
            if nested.has("scenes") {
                effect.scenes = nested.strings("scenes", 64, problems);
            }
            if let Some(delay) = nested.number("delay", 0.0..=60.0, problems) {
                effect.delay = delay;
            }
            Some(Some(effect))
        }
        other => {
            problems.add(
                path,
                format!(
                    "expected true, false, or an object of effect settings, got {}",
                    other
                ),
            );
            None
        }
    }
}

pub(super) const SMART_GRID_FIELDS: &[Field] = &[
    ("smart_grid", &["smartGrid"]),
    ("grid_step", &["gridStep"]),
    ("line_spacing", &["lineSpacing"]),
    ("clearance", &[]),
    ("avoid_crossings", &["avoidCrossings"]),
    ("pinned_segment", &["pinnedSegment"]),
    ("line_jump", &["lineJump"]),
];

const STYLE: &[Field] = &[
    ("color", &["stroke", "colour"]),
    ("fill", &[]),
    ("size", &["stroke_width"]),
    ("fill_style", &[]),
    ("corner_radius", &["radius", "cornerRadius"]),
    ("opacity", &[]),
    ("dash", &[]),
    ("text_color", &[]),
    ("font_size", &[]),
    ("fill_angle", &[]),
];

pub(super) const LINE_JUMP_NAMES: &[&str] = &["none", "bridge", "gap"];

fn parse_line_jump(text: &str) -> Option<LineJump> {
    match text {
        "none" => Some(LineJump::None),
        "bridge" => Some(LineJump::Bridge),
        "gap" => Some(LineJump::Gap),
        _ => None,
    }
}

/// Smart-grid routing fields of an arrow, parsed from creation args or a revise style patch.
#[derive(Default, Clone)]
pub(super) struct SmartGridStyle {
    pub smart_grid: Option<bool>,
    pub grid_step: Option<f32>,
    pub line_spacing: Option<f32>,
    pub clearance: Option<f32>,
    pub avoid_crossings: Option<bool>,
    pub pinned_segment: Option<[[f32; 2]; 2]>,
    pub pinned_segment_clear: bool,
    pub line_jump: Option<LineJump>,
}

impl SmartGridStyle {
    pub(super) fn read(object: &Object, problems: &mut Problems) -> Self {
        let limit = 0.0..=1_000_000.0;
        let line_spacing = object
            .number("line_spacing", limit.clone(), problems)
            .and_then(|value| {
                if value <= 0.0 {
                    problems.add(object.path("line_spacing"), "must be greater than 0");
                    None
                } else {
                    Some(value)
                }
            });
        let (pinned_segment, pinned_segment_clear) = pinned_segment(object, problems);
        Self {
            smart_grid: object.flag("smart_grid", problems),
            grid_step: object.number("grid_step", limit.clone(), problems),
            line_spacing,
            clearance: object.number("clearance", limit, problems),
            avoid_crossings: object.flag("avoid_crossings", problems),
            pinned_segment,
            pinned_segment_clear,
            line_jump: object.one_of("line_jump", LINE_JUMP_NAMES, parse_line_jump, &[], problems),
        }
    }

    pub(super) fn any(&self) -> bool {
        self.smart_grid.is_some()
            || self.grid_step.is_some()
            || self.line_spacing.is_some()
            || self.clearance.is_some()
            || self.avoid_crossings.is_some()
            || self.pinned_segment.is_some()
            || self.pinned_segment_clear
            || self.line_jump.is_some()
    }

    pub(super) fn apply(&self, style: &mut crate::scene::Style) {
        if let Some(value) = self.smart_grid {
            style.smart_grid = value;
        }
        if let Some(value) = self.grid_step {
            style.grid_step = value;
        }
        if let Some(value) = self.line_spacing {
            style.line_spacing = value;
        }
        if let Some(value) = self.clearance {
            style.clearance = value;
        }
        if let Some(value) = self.avoid_crossings {
            style.avoid_crossings = value;
        }
        if self.pinned_segment_clear {
            style.pinned_segment = None;
        } else if let Some(value) = self.pinned_segment {
            style.pinned_segment = Some(value);
        }
        if let Some(value) = self.line_jump {
            style.line_jump = value;
        }
    }
}

fn pinned_segment(object: &Object, problems: &mut Problems) -> (Option<[[f32; 2]; 2]>, bool) {
    let Some(value) = object.get("pinned_segment") else {
        return (None, false);
    };
    if matches!(value, Value::Array(list) if list.is_empty()) {
        return (None, true);
    }
    let path = object.path("pinned_segment");
    let before = problems.len();
    let points = args::points(value, &path, problems);
    if problems.len() > before {
        return (None, false);
    }
    match points.as_slice() {
        [a, b] => {
            if a == b {
                problems.add(path, "a pinned segment cannot have zero length");
                (None, false)
            } else if a[0] != b[0] && a[1] != b[1] {
                problems.add(path, "a pinned segment must be horizontal or vertical");
                (None, false)
            } else {
                (Some([*a, *b]), false)
            }
        }
        _ => {
            problems.add(
                path,
                "expected two world points [[x1,y1],[x2,y2]], or [] to clear",
            );
            (None, false)
        }
    }
}

/// The look fields, except that a shape's width is its size in the world, not its line.
fn shape_fields(own: &[Field]) -> Vec<Field> {
    let taken: HashSet<&str> = own
        .iter()
        .flat_map(|(n, a)| std::iter::once(*n).chain(a.iter().copied()))
        .collect();
    fields(&[])
        .into_iter()
        .map(|(name, aliases)| match name {
            "size" => ("size", &["stroke_width", "line_width"] as &[&str]),
            _ => (name, aliases),
        })
        .filter(|(name, _)| !taken.contains(name))
        .chain(own.iter().copied())
        .collect()
}

fn parse_icon_look(text: &str) -> Option<IconLook> {
    match text {
        "picture" => Some(IconLook::Picture),
        "ink" => Some(IconLook::Ink),
        _ => None,
    }
}

pub(super) fn shapes(draft: &mut Draft, arguments: &Value, host: &mut dyn Host) -> Outcome {
    let mut problems = Problems::default();
    let call = Object::read(
        arguments,
        "",
        &shape_fields(&[
            ("shapes", &["elements", "nodes"]),
            ("arrows", &["connectors", "edges", "links"]),
            ("on", &["parent"]),
        ]),
        &mut problems,
    );
    let defaults = Look::read(&call, &mut problems);
    let on = parent(draft, &call, &mut problems);
    let list = call.list("shapes", 200, &mut problems);
    let links = call.list("arrows", 300, &mut problems);
    if list.is_empty() && links.is_empty() && problems.is_empty() {
        problems.add("arguments", "give shapes, arrows or both");
    }
    // One index pass for the whole batch: explicit-id checks, parent lookups and arrow
    // ends used to rescan the document (and the base) for every item made.
    // Positions, not references, so the draft stays borrowable for new ids below.
    let doc_by_id: HashMap<String, usize> = draft
        .document
        .elements
        .iter()
        .enumerate()
        .map(|(i, e)| (e.id.clone(), i))
        .collect();
    // Owned keys, like doc_by_id: the draft is borrowed mutably for new ids below.
    let taken_ids: HashSet<String> = draft
        .document
        .elements
        .iter()
        .map(|e| e.id.clone())
        .chain(draft.base.elements.iter().map(|e| e.id.clone()))
        .collect();
    let explicit_ids: Vec<String> = list
        .iter()
        .chain(links.iter())
        .filter_map(|item| item.get("id").and_then(Value::as_str).map(str::to_owned))
        .collect();
    let auto_count = list
        .iter()
        .chain(links.iter())
        .filter(|item| item.get("id").and_then(Value::as_str).is_none())
        .count();
    let mut auto_ids: std::collections::VecDeque<String> =
        draft.reserve_ids(auto_count, &explicit_ids).into();
    let shape_item_fields = shape_fields(SHAPE);
    let arrow_item_fields = {
        let mut own = ARROW.to_vec();
        own.extend_from_slice(SMART_GRID_FIELDS);
        shape_fields(&own)
    };
    let arrow_style_fields = [STYLE, SMART_GRID_FIELDS].concat();
    // check_id against the prebuilt taken set, with the same refusals.
    let check_taken = |id: &str,
                       path: String,
                       fresh: &mut HashSet<String>,
                       problems: &mut Problems| {
        if id.starts_with('-') || id.contains([',', '"', '\\']) {
            problems.add(path, "ids may not start with - or contain , \" or \\");
        } else if taken_ids.contains(id) {
            problems.add(
                path,
                format!("{id:?} is already used; leave id out, or change that element with revise"),
            );
        } else if !fresh.insert(id.to_owned()) {
            problems.add(path, format!("{id:?} is used twice in this call"));
        }
    };
    let mut made: Vec<Element> = Vec::new();
    let mut lane_parents: Vec<(String, String)> = Vec::new();
    let mut fresh = HashSet::new();
    let mut registry: Option<Registry> = None;
    for (i, item) in list.iter().enumerate() {
        let path = at("shapes", i);
        let mut object = Object::read(item, &path, &shape_item_fields, &mut problems);
        if object.get("kind").and_then(Value::as_str) == Some("scene") {
            problems.add(
                object.path("kind"),
                "a scene is not a shape: the scenes tool numbers it and places its camera",
            );
            continue;
        }
        object.flatten("style", STYLE, &mut problems);
        let look = Look::read(&object, &mut problems).or(&defaults);
        let kind = if !object.has("kind") && object.has("stencil") {
            Some("shape")
        } else {
            object.require("kind", &KINDS.join(", "), &mut problems);
            object.one_of(
                "kind",
                KINDS,
                |k| KINDS.iter().copied().find(|n| *n == k),
                &[
                    ("rectangle", "rect"),
                    ("box", "rect"),
                    ("circle", "ellipse"),
                    ("oval", "ellipse"),
                    ("rhombus", "diamond"),
                    ("decision", "diamond"),
                    ("note", "sticky"),
                    ("button", "ui_button"),
                    ("input", "ui_input"),
                    ("card", "ui_card"),
                    ("modal", "ui_modal"),
                    ("navbar", "ui_navbar"),
                    ("label", "text"),
                    ("cylinder", "database"),
                    ("swimlane", "lane"),
                    ("erd", "erd_table"),
                ],
                &mut problems,
            )
        };
        let icon_look = if object.has("look") {
            object.one_of(
                "look",
                &["picture", "ink"],
                parse_icon_look,
                &[],
                &mut problems,
            )
        } else {
            None
        };
        let label = object.text("label", 20_000, &mut problems);
        let font_size = object.number("font_size", 4.0..=400.0, &mut problems);
        let align = object.align(&mut problems);
        let text_color = object.colour("text_color", &mut problems);
        let radius = object.number("corner_radius", 0.0..=1_000.0, &mut problems);
        let rotation = object.number("rotation", -360.0..=360.0, &mut problems);
        let effect = read_effect(&object, &mut problems);
        let id = object.id("id", &mut problems);
        if let Some(id) = &id {
            check_taken(id, object.path("id"), &mut fresh, &mut problems);
        }
        let limit = -args::MAX_COORDINATE..=args::MAX_COORDINATE;
        let corner = object.point("at", &mut problems).or_else(|| {
            Some([
                object.number("x", limit.clone(), &mut problems)?,
                object.number("y", limit.clone(), &mut problems)?,
            ])
        });
        let size = object
            .pair("box", 0.0..=20_000.0, &mut problems)
            .or_else(|| {
                Some([
                    object.number("w", 0.0..=20_000.0, &mut problems)?,
                    object.number("h", 0.0..=20_000.0, &mut problems)?,
                ])
            });
        let Some(kind) = kind else { continue };
        let line = (kind == "line").then(|| {
            args::points(
                object.get("points").unwrap_or(&Value::Null),
                &object.path("points"),
                &mut problems,
            )
        });
        if corner.is_none() && line.is_none() {
            problems.add(&path, "needs at [x,y], its top left corner");
        }
        let orientation = object
            .one_of(
                "orientation",
                &["horizontal", "vertical"],
                |v| match v {
                    "horizontal" => Some(crate::scene::LaneOrientation::Horizontal),
                    "vertical" => Some(crate::scene::LaneOrientation::Vertical),
                    _ => None,
                },
                &[],
                &mut problems,
            )
            .unwrap_or_default();
        let shape_parent = object.id("parent", &mut problems);
        let mut extra_elements: Vec<Element> = Vec::new();
        let mut is_picture_icon = false;
        let mut e = if kind == "shape" {
            let has_stencil = object.has("stencil");
            let has_parts = object.has("parts");
            if has_stencil && has_parts {
                problems.add(&path, "give stencil or parts, not both");
                continue;
            }
            if !has_stencil && !has_parts {
                problems.add(&path, "kind shape needs stencil ('pack/id') or parts");
                continue;
            }
            let [x, y] = corner.unwrap_or([0.0, 0.0]);
            if has_stencil {
                let Some(stencil_text) = object.text("stencil", 200, &mut problems) else {
                    continue;
                };
                if registry.is_none() {
                    registry = Some(Registry::load());
                }
                let reg = registry.as_ref().expect("registry loaded");
                let (pack, pack_shape) = match stencils::find_stencil(reg, &stencil_text) {
                    Ok(found) => found,
                    Err(message) => {
                        problems.add(object.path("stencil"), message);
                        continue;
                    }
                };
                let ports_override = if object.has("ports") {
                    let parsed = stencils::parse_ports_value(
                        object.get("ports").unwrap_or(&Value::Null),
                        &object.path("ports"),
                        &mut problems,
                    );
                    if parsed.is_none() {
                        continue;
                    }
                    parsed
                } else {
                    None
                };
                let icon_style = IconStyle {
                    stroke: look.color.clone().unwrap_or_else(|| "auto".into()),
                    stroke_width: look.size.unwrap_or(DEFAULT_STROKE_WIDTH),
                    hand: look.hand,
                    opacity: look.opacity.unwrap_or(1.0),
                    font: None,
                    font_size,
                    text_color: text_color.clone(),
                    align,
                };
                match stencils::place_stencil(
                    &draft.document,
                    host,
                    pack,
                    pack_shape,
                    [x, y],
                    size,
                    label.as_deref(),
                    icon_look,
                    &icon_style,
                    ports_override,
                ) {
                    Ok(mut elems) => {
                        let main = elems.remove(0);
                        is_picture_icon = main.kind == "image" && main.stencil.is_some();
                        extra_elements = elems;
                        main
                    }
                    Err(message) => {
                        problems.add(&path, message);
                        continue;
                    }
                }
            } else {
                let Some(data) = stencils::read_raw_shape(&object, &mut problems) else {
                    continue;
                };
                let ports = if object.has("ports") {
                    let parsed = stencils::parse_ports_value(
                        object.get("ports").unwrap_or(&Value::Null),
                        &object.path("ports"),
                        &mut problems,
                    );
                    if parsed.is_none() {
                        continue;
                    }
                    parsed.unwrap_or_default()
                } else {
                    Vec::new()
                };
                let mut made_shape = Element::new("shape", 0.0, 0.0);
                made_shape.shape = Some(data);
                made_shape.ports = ports;
                made_shape
            }
        } else if kind == "uml_class" {
            let Some(value) = object.get("uml") else {
                problems.add(
                    &path,
                    "kind uml_class needs uml { name, kind, stereotypes, attributes, operations }",
                );
                continue;
            };
            let before = problems.len();
            let nested = Object::read(
                value,
                &object.path("uml"),
                super::uml_edit::UML_FIELDS,
                &mut problems,
            );
            let data = super::uml_edit::read_uml_data(&nested, label.as_deref(), &mut problems);
            if problems.len() > before {
                continue;
            }
            let Some(data) = data else { continue };
            let mut made_class = Element::new("uml_class", 0.0, 0.0);
            made_class.uml_class = Some(data);
            crate::uml::class::sync_height(&mut made_class);
            made_class
        } else if kind == "lane" {
            crate::architecture::lane(0.0, 0.0, orientation, label.as_deref().unwrap_or("Lane"))
        } else if kind == "erd_table" {
            let fields: Vec<crate::architecture::Field> = match serde_json::from_value(
                object.get("fields").cloned().unwrap_or_else(|| json!([])),
            ) {
                Ok(v) => v,
                Err(err) => {
                    problems.add(
                        object.path("fields"),
                        format!("expected fields with id, name, type and key: {err}"),
                    );
                    continue;
                }
            };
            match crate::architecture::erd(label.as_deref().unwrap_or("Entity"), &fields, 0.0, 0.0)
            {
                Ok(e) => e,
                Err(err) => {
                    problems.add(&path, err);
                    continue;
                }
            }
        } else {
            Element::new(kind, 0.0, 0.0)
        };
        if kind != "lane" && object.has("orientation") {
            problems.add(object.path("orientation"), "only lanes have an orientation");
        }
        if kind != "erd_table" && object.has("fields") {
            problems.add(object.path("fields"), "fields are only for erd_table");
        }
        if kind != "uml_class" && object.has("uml") {
            problems.add(object.path("uml"), "uml is only for uml_class");
        }
        if kind != "shape" && object.has("ports") {
            if !stencils::supports_ports(kind) {
                problems.add(
                    object.path("ports"),
                    format!("{kind} elements cannot carry named ports"),
                );
            } else if let Some(ports) = stencils::parse_ports_value(
                object.get("ports").unwrap_or(&Value::Null),
                &object.path("ports"),
                &mut problems,
            ) {
                e.ports = ports;
            } else {
                continue;
            }
        }
        if let Some(link_value) = object.get("link") {
            match parse_link_value(link_value, &object.path("link"), &mut problems) {
                Some(parsed) => e.link = parsed,
                None => continue,
            }
        }
        if kind == "text" {
            let size = font_size.unwrap_or(16.0);
            let text = label.as_deref().unwrap_or("");
            e.w = text
                .split('\n')
                .map(|l| text_width(l, size, Font::Sans))
                .fold(20.0, f32::max)
                + 12.0;
            e.h = text.split('\n').count() as f32 * size * 1.4;
            e.style.fill = "transparent".into();
        }
        if let Some([w, h]) = size {
            (e.w, e.h) = (w, h);
        }
        if kind == "uml_class" {
            // The height follows the members; a supplied width is the person's.
            crate::uml::class::sync_height(&mut e);
        }
        if let Some([x, y]) = corner {
            (e.x, e.y) = (x, y);
        }
        if let Some(points) = line {
            if points.len() < 2 {
                problems.add(object.path("points"), "a line needs at least two points");
                continue;
            }
            super::draw::set_line(&mut e, &super::draw::Line::Points(points, Vec::new()));
        }
        e.id = match id {
            Some(id) => id,
            None => auto_ids.pop_front().unwrap_or_else(|| draft.new_id()),
        };
        // A frame is labelled "Frame" by default in the editor; from this tool it has a label only when
        // one is given, so a slide shows no tag unless the caller asks for one.
        if !is_picture_icon
            && (kind == "frame" || (label.is_some() && kind != "erd_table" && kind != "uml_class"))
        {
            e.label = label.filter(|l| !l.is_empty());
        }
        e.author = Some(Author::Ai);
        // A shape is exact geometry by default, in every mode; `look` gives it a hand only when
        // the call asks for one.
        e.style.font_size = font_size;
        e.style.align = align.or(e.style.align);
        e.style.text_color = text_color;
        e.style.corner_radius = radius.unwrap_or(e.style.corner_radius);
        if let Some(effect) = effect {
            e.style.effect = effect;
        }
        e.rotation = rotation.unwrap_or(0.0).rem_euclid(360.0);
        if let Some(parent) = &shape_parent {
            lane_parents.push((e.id.clone(), parent.clone()));
        }
        e.parent = shape_parent.or_else(|| on.clone());
        look.apply(&mut e, draft);
        if !extra_elements.is_empty() {
            let group = match e.group.clone() {
                Some(group) if !group.starts_with("icon-") => group,
                _ => format!("icon-{}", uuid::Uuid::new_v4().simple()),
            };
            e.group = Some(group.clone());
            for extra in &mut extra_elements {
                extra.id.clear();
                extra.group = Some(group.clone());
                extra.author = Some(Author::Ai);
                extra.parent = e.parent.clone();
            }
        }
        if kind == "text" {
            // A text box grows to its words, downwards from its top, so the label is never lost.
            let top = e.y;
            fit_text_box(&mut e);
            e.y = top;
        }
        made.push(e);
        made.extend(extra_elements);
    }
    {
        let blanks: Vec<usize> = made
            .iter()
            .enumerate()
            .filter(|(_, e)| e.id.is_empty())
            .map(|(i, _)| i)
            .collect();
        if !blanks.is_empty() {
            let all_ids: Vec<String> = made
                .iter()
                .filter(|e| !e.id.is_empty())
                .map(|e| e.id.clone())
                .collect();
            let fresh_ids = draft.reserve_ids(blanks.len(), &all_ids);
            for (index, id) in blanks.into_iter().zip(fresh_ids) {
                made[index].id = id;
            }
        }
    }
    let made_ids: HashSet<String> = made.iter().map(|e| e.id.clone()).collect();
    let mut made_by_id: HashMap<String, usize> = HashMap::new();
    for (i, e) in made.iter().enumerate() {
        made_by_id.insert(e.id.clone(), i);
    }
    for (child, parent) in lane_parents {
        if !lookup(
            &parent,
            &made,
            &made_by_id,
            &draft.document.elements,
            &doc_by_id,
        )
        .is_some_and(|e| e.kind == "lane")
        {
            problems.add(
                "shapes.parent",
                format!(
                    "{parent:?} must be a lane (for other parents use the call-level on field)"
                ),
            );
        }
        if made_by_id
            .get(&child)
            .map(|&i| &made[i])
            .is_some_and(|e| matches!(e.kind.as_str(), "lane" | "line" | "arrow"))
        {
            problems.add(
                "shapes.parent",
                "lanes and connectors cannot belong to a lane",
            );
        }
    }
    for e in &made {
        if let Some(id) = &e.parent {
            let target = lookup(id, &made, &made_by_id, &draft.document.elements, &doc_by_id);
            if target.is_none() {
                problems.add("shapes.parent", format!("no parent {id:?}"));
            }
            if e.id == *id {
                problems.add("shapes.parent", "an element cannot be its own parent");
            }
            if target.is_some_and(|p| p.kind == "lane") && e.kind == "lane" {
                problems.add("shapes.parent", "lanes cannot be nested in lanes");
            }
        }
    }
    for (i, item) in links.iter().enumerate() {
        let path = at("arrows", i);
        let mut object = Object::read(item, &path, &arrow_item_fields, &mut problems);
        object.flatten("style", &arrow_style_fields, &mut problems);
        let look = Look::read(&object, &mut problems).or(&Look {
            fill: None,
            fill_style: None,
            ..defaults.clone()
        });
        let mut ends = Vec::new();
        for name in ["from", "to"] {
            object.require(name, "an element id or [x,y]", &mut problems);
            let end = object.get(name).and_then(|v| {
                // Stable ERD field IDs are converted to the ordinary row anchor used by all
                // existing rendering and persistence code.
                if let Some(field) = v.get("field") {
                    if v.get("row").is_some()
                        || v.get("line").is_some()
                        || v.get("at").is_some()
                        || v.get("port").is_some()
                    {
                        problems.add(
                            object.path(name),
                            "field cannot be combined with row, line, at or port",
                        );
                        return None;
                    }
                    let Some(field) = field.as_str() else {
                        problems.add(object.path(name), "field must be an id");
                        return None;
                    };
                    let Some(id) = v.get("id").and_then(Value::as_str) else {
                        problems.add(object.path(name), "field anchor needs an element id");
                        return None;
                    };
                    let target =
                        lookup(id, &made, &made_by_id, &draft.document.elements, &doc_by_id);
                    let row = target
                        .and_then(|e| e.table.as_ref())
                        .and_then(|t| t.row_ids.iter().position(|f| f == field));
                    if let Some(row) = row {
                        let mut value = v.clone();
                        if let Some(map) = value.as_object_mut() {
                            map.remove("field");
                            map.insert("row".into(), json!(row));
                        }
                        args::end(&value, &object.path(name), &mut problems)
                    } else if let Some(member) = target
                        .and_then(|e| e.uml_class.as_ref())
                        .and_then(|d| crate::uml::class::member_by_name(d, field))
                    {
                        let mut value = v.clone();
                        if let Some(map) = value.as_object_mut() {
                            map.remove("field");
                            map.insert("mark".into(), json!(member.id));
                        }
                        args::end(&value, &object.path(name), &mut problems)
                    } else {
                        problems.add(object.path(name), format!("no field {field:?} on {id:?}"));
                        None
                    }
                } else {
                    args::end(v, &object.path(name), &mut problems)
                }
            });
            let target_id = match &end {
                Some(End::Element(id, _) | End::Port(id, _)) => Some(id.as_str()),
                _ => None,
            };
            if let Some(id) = target_id
                && !made_ids.contains(id)
                && !doc_by_id.contains_key(id)
            {
                let known = made_ids
                    .iter()
                    .map(String::as_str)
                    .chain(draft.document.elements.iter().map(|e| e.id.as_str()));
                let hint = args::closest(id, known)
                    .map_or(String::new(), |k| format!("; did you mean `{k}`?"));
                problems.add(object.path(name), format!("no element {id:?}{hint}"));
            }
            if let Some(End::Element(id, Some(anchor))) = &end {
                check_mark(&made, draft, object.path(name), id, anchor, &mut problems);
            }
            if let Some(End::Port(id, port)) = &end
                && (made_ids.contains(id) || doc_by_id.contains_key(id.as_str()))
            {
                let ports = target_ports(&draft.document, &made, &made_by_id, &doc_by_id, id);
                if !ports
                    .iter()
                    .any(|(name, _, _)| name.eq_ignore_ascii_case(port))
                {
                    let message = if ports.is_empty() {
                        format!(
                            "{id} has no named connection points; give it ports with canvas.revise, or bind to its edge with {{\"id\": {id:?}}}"
                        )
                    } else {
                        format!(
                            "{id} has no connection point {port}. Its points are: {}",
                            ports
                                .iter()
                                .map(|(name, _, _)| name.as_str())
                                .collect::<Vec<_>>()
                                .join(", ")
                        )
                    };
                    problems.add(object.path(name), message);
                }
            }
            ends.extend(end);
        }
        let label = object.text("label", 2_000, &mut problems);
        let route = object.route(&mut problems);
        let corner_radius = object.number("corner_radius", 0.0..=1_000.0, &mut problems);
        let smart = SmartGridStyle::read(&object, &mut problems);
        let flow = read_flow(&object, &mut problems);
        let effect = read_effect(&object, &mut problems);
        let head = object.arrowhead("head", &mut problems);
        let tail = object.arrowhead("tail", &mut problems);
        let relation_edit = read_relation(&object, &mut problems);
        let start_label = read_connector_label(&object, "start_label", &mut problems);
        let end_label = read_connector_label(&object, "end_label", &mut problems);
        let via = if object.has("via") {
            args::points(
                object.get("via").unwrap_or(&Value::Null),
                &object.path("via"),
                &mut problems,
            )
        } else {
            Vec::new()
        };
        let id = object.id("id", &mut problems);
        if let Some(id) = &id {
            check_taken(id, object.path("id"), &mut fresh, &mut problems);
        }
        let [from, to] = ends.as_slice() else {
            continue;
        };
        let mut binding = Bindings::default();
        let place = |end: &End| match end {
            End::Point(p) => *p,
            End::Element(id, _) | End::Port(id, _) => {
                lookup(id, &made, &made_by_id, &draft.document.elements, &doc_by_id)
                    .map_or([0.0, 0.0], |e| [e.x + e.w / 2.0, e.y + e.h / 2.0])
            }
        };
        let mut points = vec![place(from)];
        points.extend(via);
        points.push(place(to));
        if let End::Element(id, anchor) = from {
            (binding.start_id, binding.start_anchor) = (Some(id.clone()), anchor.clone());
        }
        if let End::Element(id, anchor) = to {
            (binding.end_id, binding.end_anchor) = (Some(id.clone()), anchor.clone());
        }
        if let End::Port(id, port) = from {
            binding.start_id = Some(id.clone());
            if let Some((name, at, is_explicit)) =
                target_ports(&draft.document, &made, &made_by_id, &doc_by_id, id)
                    .into_iter()
                    .find(|(name, _, _)| name.eq_ignore_ascii_case(port))
            {
                binding.start_port = is_explicit.then_some(name);
                binding.start_anchor = Some(crate::scene::Anchor::At(at));
            }
        }
        if let End::Port(id, port) = to {
            binding.end_id = Some(id.clone());
            if let Some((name, at, is_explicit)) =
                target_ports(&draft.document, &made, &made_by_id, &doc_by_id, id)
                    .into_iter()
                    .find(|(name, _, _)| name.eq_ignore_ascii_case(port))
            {
                binding.end_port = is_explicit.then_some(name);
                binding.end_anchor = Some(crate::scene::Anchor::At(at));
            }
        }
        if binding.start_id.is_some() && binding.start_id == binding.end_id {
            problems.add(&path, "an arrow cannot start and end at the same element");
            continue;
        }
        let mut e = Element::new("arrow", 0.0, 0.0);
        e.id = match id {
            Some(id) => id,
            None => auto_ids.pop_front().unwrap_or_else(|| draft.new_id()),
        };
        super::draw::set_line(&mut e, &super::draw::Line::Points(points, Vec::new()));
        if binding != Bindings::default() {
            e.bindings = Some(binding);
        }
        e.label = label.filter(|l| !l.is_empty());
        e.author = Some(Author::Ai);
        e.style.fill = "transparent".into();
        e.style.fill_style = FillStyle::None;
        let explicit_non_smart = matches!(route, Some(Route::Straight | Route::Curved));
        e.style.route = if smart.smart_grid == Some(true) && !explicit_non_smart {
            Route::Elbow
        } else {
            route.unwrap_or(Route::Straight)
        };
        if let Some(radius) = corner_radius {
            e.style.corner_radius = radius;
        }
        e.style.arrow_end = head;
        e.style.arrow_start = tail;
        if let Some(relation) = relation_edit.unwrap_or(None) {
            apply_relation(&mut e, Some(relation), look.dash.is_some(), head, tail);
        }
        if let Some(label) = start_label
            && (label.is_some() || e.connector.is_some())
        {
            e.connector
                .get_or_insert_with(ConnectorExtras::default)
                .start_label = label;
        }
        if let Some(label) = end_label
            && (label.is_some() || e.connector.is_some())
        {
            e.connector
                .get_or_insert_with(ConnectorExtras::default)
                .end_label = label;
        }
        tidy_connector_extras(&mut e);
        smart.apply(&mut e.style);
        if let Some(flow) = flow {
            e.style.flow = flow;
        }
        if let Some(effect) = effect {
            e.style.effect = effect;
        }
        if explicit_non_smart {
            e.style.smart_grid = false;
        }
        e.parent = on.clone();
        look.apply(&mut e, draft);
        made_by_id.insert(e.id.clone(), made.len());
        made.push(e);
    }
    problems.check()?;
    let ids: Vec<String> = made.iter().map(|e| e.id.clone()).collect();
    let mut next = draft.stage();
    draft.insert(&mut next, made, None);
    settle_arrows(&mut next, &ids);
    draft.accept(next, defaults.stage, host)?;
    let mut warnings = review::off_canvas(draft, &ids);
    warnings.extend(label_fit(draft, &ids));
    if let Some(overlap) = overlapping(draft, &ids) {
        warnings.push(overlap);
    }
    let mut result = receipt(draft, &ids, warnings);
    let mut member_ids = serde_json::Map::new();
    for e in draft
        .document
        .elements
        .iter()
        .filter(|e| ids.contains(&e.id) && e.kind == "uml_class")
    {
        member_ids.extend(super::uml_edit::member_ids_map(e));
    }
    if !member_ids.is_empty() {
        result.value["ids"] = Value::Object(member_ids);
    }
    Ok(result)
}

/// The connection points of an element made by this call or already on the canvas: explicit ports
/// first (with `true`), else virtual default anchor ports (with `false`).
fn target_ports(
    doc: &Document,
    made: &[Element],
    made_by_id: &HashMap<String, usize>,
    doc_by_id: &HashMap<String, usize>,
    id: &str,
) -> Vec<(String, [f32; 2], bool)> {
    let element = made_by_id
        .get(id)
        .map(|&i| &made[i])
        .or_else(|| doc_by_id.get(id).map(|&i| &doc.elements[i]));
    let Some(element) = element else {
        return Vec::new();
    };
    let explicit = crate::ports::ports_of(doc, element);
    if !explicit.is_empty() {
        return explicit
            .into_iter()
            .map(|(name, at)| (name, at, true))
            .collect();
    }
    crate::ports::effective_ports(doc, element)
        .into_iter()
        .map(|(name, at)| (name, at, false))
        .collect()
}

/// An element made by this call first, then one already on the canvas.
fn lookup<'a>(
    id: &str,
    made: &'a [Element],
    made_by_id: &HashMap<String, usize>,
    doc_elements: &'a [Element],
    doc_by_id: &HashMap<String, usize>,
) -> Option<&'a Element> {
    made_by_id
        .get(id)
        .map(|&i| &made[i])
        .or_else(|| doc_by_id.get(id).map(|&i| &doc_elements[i]))
}

/// Labels that cannot show in full in the box they were given, with the box height they need.
fn label_fit(draft: &Draft, ids: &[String]) -> Vec<Value> {
    let wanted: HashSet<&str> = ids.iter().map(String::as_str).collect();
    let mut boxes = Vec::new();
    for e in draft
        .document
        .elements
        .iter()
        .filter(|e| wanted.contains(e.id.as_str()))
        // A connector's label is not held by a box the caller can size, so there is nothing to fix.
        .filter(|e| !matches!(e.kind.as_str(), "arrow" | "line"))
    {
        if let Some(height) = height_needed(e) {
            boxes.push(json!({"id": e.id, "height": height}));
        }
    }
    if boxes.is_empty() {
        return Vec::new();
    }
    boxes.truncate(12);
    vec![
        json!({"code":"text_clipped","boxes":boxes,"say":"A label is taller than its box, so it is cut or not drawn. Give each box the height in boxes with box [w,h] (revise replace with box does the same), or use a smaller font_size."}),
    ]
}

/// Store the resolved endpoints without turning automatic routes into fixed waypoints.
/// One shared index resolves every new arrow; resolving each used to rebuild an index
/// of the whole document per arrow, and finding each by id rescanned it per arrow.
fn settle_arrows(document: &mut Document, ids: &[String]) {
    let wanted: HashSet<&str> = ids.iter().map(String::as_str).collect();
    let index = crate::geometry::Index::new(document);
    let resolved: Vec<(usize, Vec<[f32; 2]>)> = document
        .elements
        .iter()
        .enumerate()
        .filter(|(_, e)| wanted.contains(e.id.as_str()) && e.kind == "arrow")
        .filter_map(|(i, e)| {
            let path = crate::geometry::arrow_points_with(&index, e);
            let mut points: Vec<_> = e.points.iter().map(|&[x, y]| [e.x + x, e.y + y]).collect();
            if points.len() < 2 || path.len() < 2 {
                return None;
            }
            let last = points.len() - 1;
            points[0] = path[0];
            points[last] = *path.last().unwrap();
            Some((i, points))
        })
        .collect();
    for (i, points) in resolved {
        super::draw::set_line(
            &mut document.elements[i],
            &super::draw::Line::Points(points, Vec::new()),
        );
    }
}

/// New shapes that cover each other or something already there.
fn overlapping(draft: &Draft, ids: &[String]) -> Option<Value> {
    use super::geometry as g;
    let solid = |e: &Element| {
        !matches!(
            e.kind.as_str(),
            "freehand" | "line" | "arrow" | "text" | "frame" | "lane" | "image" | "code"
        ) && !e.hidden
    };
    let wanted: HashSet<&str> = ids.iter().map(String::as_str).collect();
    let all: Vec<&Element> = draft
        .document
        .elements
        .iter()
        .filter(|e| solid(e))
        .collect();
    // A uniform grid over the solid boxes: a new box can only partly cover boxes in its
    // own cells (or the few boxes too large for the grid). Pairs are still reported in
    // the same order as comparing every pair in document order: new boxes in document
    // order, partners in document order within each.
    const CELL: f32 = 256.0;
    const MAX_CELLS: i64 = 64;
    let cell_range = |e: &Element| -> Option<(i64, i64, i64, i64)> {
        let x0 = (e.x / CELL).floor() as i64;
        let x1 = ((e.x + e.w) / CELL).floor() as i64;
        let y0 = (e.y / CELL).floor() as i64;
        let y1 = ((e.y + e.h) / CELL).floor() as i64;
        ((x1 - x0 + 1).saturating_mul(y1 - y0 + 1) <= MAX_CELLS).then_some((x0, y0, x1, y1))
    };
    let mut buckets: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    let mut big: Vec<usize> = Vec::new();
    for (i, e) in all.iter().enumerate() {
        match cell_range(e) {
            Some((x0, y0, x1, y1)) => {
                for cx in x0..=x1 {
                    for cy in y0..=y1 {
                        buckets.entry((cx, cy)).or_default().push(i);
                    }
                }
            }
            None => big.push(i),
        }
    }
    let mut found = Vec::new();
    let mut seen = vec![0u32; all.len()];
    let mut stamp = 0u32;
    'outer: for a in all.iter().filter(|e| wanted.contains(e.id.as_str())) {
        stamp += 1;
        let mut candidates: Vec<usize> = Vec::new();
        match cell_range(a) {
            Some((x0, y0, x1, y1)) => {
                for cx in x0..=x1 {
                    for cy in y0..=y1 {
                        if let Some(cell) = buckets.get(&(cx, cy)) {
                            for &i in cell {
                                if seen[i] != stamp {
                                    seen[i] = stamp;
                                    candidates.push(i);
                                }
                            }
                        }
                    }
                }
                for &i in &big {
                    if seen[i] != stamp {
                        seen[i] = stamp;
                        candidates.push(i);
                    }
                }
            }
            None => candidates.extend(0..all.len()),
        }
        candidates.sort_unstable();
        for &i in &candidates {
            if found.len() >= 6 {
                break 'outer;
            }
            let b = all[i];
            if a.id == b.id || (wanted.contains(b.id.as_str()) && a.id > b.id) {
                continue;
            }
            let (ra, rb) = ([a.x, a.y, a.w, a.h], [b.x, b.y, b.w, b.h]);
            let shared = g::overlap_area(ra, rb);
            let smaller = g::area(ra).min(g::area(rb));
            // Something wholly inside is usually a nested component.
            if shared > smaller * 0.05 && shared < smaller * 0.98 {
                found.push(json!([a.id, b.id]));
            }
        }
    }
    (!found.is_empty()).then(|| json!({"code":"shapes_overlap","pairs":found,"say":"These shapes partly cover each other. Move them apart with revise or layout_align."}))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Layout {
    Grid,
    Row,
    Column,
    Align(crate::objects::Edge),
    Distribute(bool),
}

pub(super) fn layout_align(
    draft: &mut Draft,
    arguments: &Value,
    host: &mut dyn Host,
    apply: bool,
) -> Outcome {
    let mut problems = Problems::default();
    let call = Object::read(
        arguments,
        "",
        &[
            ("ids", &["elements"]),
            ("mode", &["layout"]),
            ("gap", &["spacing"]),
        ],
        &mut problems,
    );
    call.require("ids", "the elements to align", &mut problems);
    let names = call.strings("ids", 500, &mut problems);
    let ids = draft.resolve(&names, "ids", &mut problems);
    let mode = call
        .one_of(
            "mode",
            &[
                "grid",
                "row",
                "column",
                "left",
                "right",
                "top",
                "bottom",
                "center_h",
                "center_v",
                "distribute_h",
                "distribute_v",
            ],
            |m| match m {
                "grid" => Some(Layout::Grid),
                "row" => Some(Layout::Row),
                "column" => Some(Layout::Column),
                "left" => Some(Layout::Align(crate::objects::Edge::Left)),
                "right" => Some(Layout::Align(crate::objects::Edge::Right)),
                "top" => Some(Layout::Align(crate::objects::Edge::Top)),
                "bottom" => Some(Layout::Align(crate::objects::Edge::Bottom)),
                "center_h" => Some(Layout::Align(crate::objects::Edge::HorizontalCentre)),
                "center_v" => Some(Layout::Align(crate::objects::Edge::VerticalCentre)),
                "distribute_h" => Some(Layout::Distribute(true)),
                "distribute_v" => Some(Layout::Distribute(false)),
                _ => None,
            },
            &[
                ("center", "center_h"),
                ("centre", "center_h"),
                ("centre_h", "center_h"),
                ("horizontal_center", "center_h"),
                ("middle", "center_v"),
                ("centre_v", "center_v"),
                ("vertical_center", "center_v"),
                ("distribute", "distribute_h"),
                ("distribute_horizontal", "distribute_h"),
                ("space_h", "distribute_h"),
                ("distribute_vertical", "distribute_v"),
                ("space_v", "distribute_v"),
            ],
            &mut problems,
        )
        .unwrap_or(Layout::Grid);
    let gap = call
        .number("gap", 0.0..=1_000.0, &mut problems)
        .unwrap_or(24.0);
    if ids.is_empty() && call.has("ids") && problems.is_empty() {
        problems.add("ids", "is empty");
    }
    if matches!(mode, Layout::Distribute(_)) && (1..3).contains(&ids.len()) {
        problems.add("ids", "distributing evenly needs at least three elements");
    }
    if !draft.selection.is_empty()
        && draft.mode == Mode::Tidy
        && let Some(id) = ids.iter().find(|id| !draft.may_edit(id))
    {
        problems.add("ids", format!("{id} is outside the selection"));
    }
    problems.check()?;
    let grid = draft.document.meta.grid_size;
    let by_id: HashMap<&str, &Element> = draft
        .document
        .elements
        .iter()
        .map(|e| (e.id.as_str(), e))
        .collect();
    let elements: Vec<Element> = ids
        .iter()
        .filter_map(|id| by_id.get(id.as_str()).map(|e| (*e).clone()))
        .collect();
    let Some(first) = elements.first() else {
        return Ok(ToolResult::error("Unknown or empty ids"));
    };
    let mut offsets: HashMap<String, [f32; 2]> = HashMap::new();
    match mode {
        Layout::Row | Layout::Column => {
            let (mut x, mut y) = (first.x, first.y);
            for e in &elements {
                offsets.insert(e.id.clone(), [x - e.x, y - e.y]);
                if mode == Layout::Row {
                    x += e.w + gap;
                } else {
                    y += e.h + gap;
                }
            }
        }
        Layout::Grid => {
            for e in &elements {
                offsets.insert(
                    e.id.clone(),
                    [
                        (e.x / grid).round() * grid - e.x,
                        (e.y / grid).round() * grid - e.y,
                    ],
                );
            }
        }
        Layout::Align(edge) => {
            let index = crate::geometry::Index::new(&draft.document);
            let bounds: Vec<(String, [f32; 4])> = elements
                .iter()
                .map(|e| {
                    (
                        e.id.clone(),
                        crate::objects::corners(draft.bounds_with(&index, e)),
                    )
                })
                .collect();
            let Some(whole) = bounds.iter().map(|(_, b)| *b).reduce(geometry::union) else {
                return Ok(ToolResult::error("Unknown or empty ids"));
            };
            for (id, b) in bounds {
                offsets.insert(id, crate::objects::align_offset(whole, b, edge));
            }
        }
        Layout::Distribute(horizontal) => {
            let index = crate::geometry::Index::new(&draft.document);
            let bounds: Vec<(String, [f32; 4])> = elements
                .iter()
                .map(|e| {
                    (
                        e.id.clone(),
                        crate::objects::corners(draft.bounds_with(&index, e)),
                    )
                })
                .collect();
            for (id, along) in crate::objects::distribute_offsets(&bounds, horizontal) {
                offsets.insert(
                    id,
                    if horizontal {
                        [along, 0.0]
                    } else {
                        [0.0, along]
                    },
                );
            }
        }
    }
    let mut next = draft.stage();
    // A lane, frame or picture takes its members with it, and each selected element moves once.
    let carried = crate::objects::move_carrying(&draft.document, &mut next, &offsets)
        .map_err(|error| Problems::one("ids", error))?;
    if !apply {
        let all: Vec<_> = next
            .elements
            .iter()
            .filter(|e| ids.contains(&e.id) || carried.contains(&e.id))
            .collect();
        return Ok(ToolResult::ok(
            json!({"upsert_elements":all,"note":"This is a proposal only. Include these elements in canvas_apply_patch to apply."}),
        ));
    }
    draft.accept(next, None, host)?;
    let all: Vec<String> = ids.iter().cloned().chain(carried).collect();
    Ok(receipt(draft, &all, review::off_canvas(draft, &all)))
}

/// Fails when an arrow end names a mark its host does not have, or one that is not shown. The message
/// lists the marks the host does have.
fn check_mark(
    made: &[Element],
    draft: &Draft,
    path: String,
    id: &str,
    anchor: &crate::scene::Anchor,
    problems: &mut Problems,
) {
    let crate::scene::Anchor::Mark(mark) = anchor else {
        return;
    };
    let find = |name: &str| {
        made.iter()
            .find(|e| e.id == name)
            .or_else(|| draft.element(name))
    };
    let Some(target) = find(id) else {
        return;
    };
    if let Err(message) = marks::check(target, &find, mark) {
        problems.add(path, message);
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::{fails, run};
    use super::super::{Draft, Mode, Profile};
    use super::*;
    use crate::scene::{Anchor, Arrowhead, Hand};

    fn diagram() -> Draft {
        Draft::new(Document::default(), 0, Profile::Headless, Mode::Diagram)
    }

    #[test]
    fn shapes_and_bound_arrows_in_one_call() {
        let mut d = diagram();
        run(
            &mut d,
            "shapes",
            json!({
            "shapes":[
                {"id":"web","kind":"rect","at":[100,100],"box":[200,80],"label":"Browser","fill":"#e7f5ff","color":"#1971c2"},
                {"id":"api","kind":"rectangle","x":500,"y":100,"width":200,"height":80,"label":"API"}],
            "arrows":[
                {"id":"call","from":"web","to":"api","label":"HTTPS","head":"triangle"},
                {"from":"api","to":[600,400],"route":"elbow"}]}),
        );
        let call = d.element("call").unwrap();
        assert_eq!(
            [call.x, call.y, call.w, call.h],
            [300.0, 140.0, 200.0, 0.0],
            "from edge to edge"
        );
        assert_eq!(
            call.bindings.as_ref().unwrap().end_id.as_deref(),
            Some("api")
        );
        assert_eq!(call.style.arrow_end, Some(Arrowhead::Triangle));
        let api = d.element("api").unwrap();
        assert_eq!(
            [api.w, api.h, api.style.stroke_width],
            [200.0, 80.0, 2.0],
            "width is the shape's, not the line's"
        );
        assert!(api.hand.is_none(), "diagrams are clean by default");
        run(
            &mut d,
            "revise",
            json!({"move":[{"ids":["api"],"by":[0,200]}]}),
        );
        let call = d.element("call").unwrap();
        assert!(
            crate::geometry::arrow_points(&d.document, call)[1][1] > 200.0,
            "connectors follow"
        );
        assert_eq!(d.group("x"), "x");
    }

    #[test]
    fn shapes_and_arrows_are_clean_by_default_in_a_drawing_unless_a_hand_is_asked_for() {
        let mut d = Draft::new(Document::default(), 0, Profile::Headless, Mode::Draw);
        run(
            &mut d,
            "shapes",
            json!({
            "shapes":[
                {"id":"plain","kind":"rect","at":[0,0]},
                {"id":"pen","kind":"rect","at":[300,0],"hand":"sketch"}],
            "arrows":[{"id":"plain-arrow","from":"plain","to":"pen"}]}),
        );
        assert!(
            d.element("plain").unwrap().hand.is_none(),
            "a shape is exact even in Draw mode"
        );
        assert!(
            d.element("plain-arrow").unwrap().hand.is_none(),
            "so is its arrow"
        );
        assert_eq!(
            d.element("pen").unwrap().hand,
            Some(Hand::Sketch),
            "an asked-for hand is kept"
        );
    }

    #[test]
    fn anchors_and_bad_ends() {
        let mut d = diagram();
        run(
            &mut d,
            "shapes",
            json!({"shapes":[{"id":"a","kind":"rect","at":[0,0]},{"id":"b","kind":"ellipse","at":[300,0]}],
            "arrows":[{"id":"l","from":{"id":"a","line":4},"to":{"id":"b","at":[0.5,0]}}]}),
        );
        let b = d.element("l").unwrap().bindings.clone().unwrap();
        assert_eq!(
            (b.start_anchor, b.end_anchor),
            (Some(Anchor::Line(4)), Some(Anchor::At([0.5, 0.0])))
        );
        let error = fails(
            &mut d,
            "shapes",
            json!({
            "shapes":[{"kind":"hexagon","at":[0,0]},{"kind":"rect"},{"kind":"rect","at":[0,0],"lable":"x"}],
            "arrows":[{"from":"aa","to":"b"},{"from":"a"},{"from":"a","to":"a"}]}),
        );
        let problems: Value = serde_json::from_str(&error).unwrap();
        let problems = problems["problems"].as_array().unwrap();
        for (path, expected) in [
            ("shapes[0].kind", "hexagon"),
            ("shapes[1]", "needs at"),
            ("shapes[2].lable", "did you mean `label`"),
            ("arrows[0].from", "did you mean `a`"),
            ("arrows[1].to", "required"),
            ("arrows[2]", "same element"),
        ] {
            assert!(
                problems.iter().any(|p| p["path"] == path
                    && p["problem"].as_str().is_some_and(|s| s.contains(expected))),
                "missing {path}: {expected}: {error}"
            );
        }
    }

    #[test]
    fn smart_grid_arrow_args_apply_on_creation_and_imply_elbow() {
        use crate::scene::LineJump;

        let mut d = diagram();
        run(
            &mut d,
            "shapes",
            json!({
                "shapes":[
                    {"id":"a","kind":"rect","at":[0,0],"box":[120,60]},
                    {"id":"b","kind":"rect","at":[360,240],"box":[120,60]}
                ],
                "arrows":[
                    {"id":"smart","from":"a","to":"b","smart_grid":true,"corner_radius":16,
                     "grid_step":8,"line_spacing":12,"clearance":32,"avoid_crossings":false,
                     "pinned_segment":[[130,30],[200,30]],"line_jump":"bridge"},
                    {"id":"nested","from":"a","to":"b",
                     "style":{"smart_grid":true,"line_jump":"gap","corner_radius":4}},
                    {"id":"unpinned","from":"a","to":"b","smart_grid":true,"pinned_segment":[]},
                    {"id":"curved","from":"a","to":"b","smart_grid":true,"route":"curved"},
                    {"id":"straight","from":"a","to":"b","smart_grid":true,"route":"straight"},
                    {"id":"plain","from":"a","to":"b"}
                ]
            }),
        );
        let smart = d.element("smart").unwrap();
        assert_eq!(
            smart.style.route,
            Route::Elbow,
            "smart_grid:true implies elbow"
        );
        assert!(smart.style.smart_grid);
        assert_eq!(smart.style.grid_step, 8.0);
        assert_eq!(smart.style.line_spacing, 12.0);
        assert_eq!(smart.style.clearance, 32.0);
        assert!(!smart.style.avoid_crossings);
        assert_eq!(
            smart.style.pinned_segment,
            Some([[130.0, 30.0], [200.0, 30.0]])
        );
        assert_eq!(smart.style.line_jump, LineJump::Bridge);
        assert_eq!(smart.style.corner_radius, 16.0);
        let nested = d.element("nested").unwrap();
        assert_eq!(nested.style.route, Route::Elbow);
        assert!(nested.style.smart_grid);
        assert_eq!(nested.style.line_jump, LineJump::Gap);
        assert_eq!(nested.style.corner_radius, 4.0);
        let unpinned = d.element("unpinned").unwrap();
        assert!(unpinned.style.smart_grid);
        assert_eq!(unpinned.style.pinned_segment, None);
        let curved = d.element("curved").unwrap();
        assert_eq!(curved.style.route, Route::Curved);
        assert!(!curved.style.smart_grid);
        let straight = d.element("straight").unwrap();
        assert_eq!(straight.style.route, Route::Straight);
        assert!(!straight.style.smart_grid);
        let plain = d.element("plain").unwrap();
        assert_eq!(plain.style.route, Route::Straight);
        assert!(!plain.style.smart_grid);
    }

    #[test]
    fn invalid_smart_grid_arrow_args_are_reported_together() {
        let mut d = diagram();
        run(
            &mut d,
            "shapes",
            json!({"shapes":[
                {"id":"a","kind":"rect","at":[0,0],"box":[120,60]},
                {"id":"b","kind":"rect","at":[360,240],"box":[120,60]}
            ]}),
        );
        let error = fails(
            &mut d,
            "shapes",
            json!({"arrows":[
                {
                    "from":"a","to":"b","grid_step":-1,"line_spacing":0,"clearance":-2,
                    "pinned_segment":[[0,0]],"line_jump":"hop"
                },
                {"from":"a","to":"b","pinned_segment":[[0,0],[10,10]]},
                {"from":"a","to":"b","pinned_segment":[[5,5],[5,5]]}
            ]}),
        );
        for expected in [
            "arrows[0].grid_step",
            "arrows[0].line_spacing",
            "arrows[0].clearance",
            "arrows[0].pinned_segment",
            "arrows[0].line_jump",
            "arrows[1].pinned_segment",
            "arrows[2].pinned_segment",
            "horizontal or vertical",
            "zero length",
        ] {
            assert!(error.contains(expected), "missing {expected}: {error}");
        }
    }

    #[test]
    fn field_elbows_reroute_after_a_reorder_and_manual_waypoints_are_kept() {
        let mut d = diagram();
        run(
            &mut d,
            "shapes",
            json!({"shapes":[
                {"id":"customer","kind":"erd_table","at":[40,60],"box":[200,100],"label":"Customer",
                 "fields":[{"id":"pk","name":"id"}]},
                {"id":"order","kind":"erd_table","at":[400,60],"box":[200,100],"label":"Order",
                 "fields":[{"id":"pk","name":"id"},{"id":"fk","name":"customer_id"}]}
            ],"arrows":[
                {"id":"rel","from":{"id":"customer","field":"pk"},"to":{"id":"order","field":"fk"},"route":"elbow"},
                {"id":"manual","from":"customer","to":"order","route":"elbow","via":[[280,260],[360,260]]}
            ]}),
        );
        let rel = d.element("rel").unwrap();
        assert_eq!(rel.points.len(), 2);
        let before = crate::geometry::connector_vertices(&d.document, rel);
        let manual = d.element("manual").unwrap();
        let via = &crate::geometry::connector_vertices(&d.document, manual)[1..3];
        assert_eq!(via, &[[280.0, 260.0], [360.0, 260.0]]);
        run(
            &mut d,
            "diagram",
            json!({"tables":[{"id":"order","title":"Order","fields":[
                {"id":"fk","name":"customer_id"},{"id":"pk","name":"id"}
            ]}]}),
        );
        let rel = d.element("rel").unwrap();
        let after = crate::geometry::connector_vertices(&d.document, rel);
        assert!(after.last().unwrap()[1] < before.last().unwrap()[1]);
        assert!(
            after
                .windows(2)
                .all(|p| p[0][0] == p[1][0] || p[0][1] == p[1][1]),
            "automatic elbow should remain orthogonal after its endpoint moves: {after:?}"
        );
    }

    #[test]
    fn overlapping_shapes_warn_and_alignment_applies() {
        let mut d = diagram();
        let value = run(
            &mut d,
            "shapes",
            json!({"shapes":[{"id":"a","kind":"rect","at":[0,0],"box":[100,50]},{"id":"b","kind":"rect","at":[60,20],"box":[100,50]}]}),
        );
        assert!(value["warnings"].to_string().contains("shapes_overlap"));
        run(
            &mut d,
            "layout_align",
            json!({"ids":["a","b"],"mode":"row","gap":20}),
        );
        assert_eq!(
            (d.element("b").unwrap().x, d.element("b").unwrap().y),
            (120.0, 0.0)
        );
        let before = d.document.clone();
        let value = run(
            &mut d,
            "canvas_layout_align",
            json!({"ids":["a","b"],"mode":"column"}),
        );
        assert_eq!(d.document, before, "the legacy tool only proposes");
        assert_eq!(value["upsert_elements"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn a_text_box_too_short_for_its_words_grows_and_its_align_applies_at_creation() {
        let mut d = diagram();
        run(
            &mut d,
            "shapes",
            json!({"shapes":[{"id":"title","kind":"text","at":[40,40],"box":[900,60],"label":"Quarterly results","font_size":48,"align":"left"},
                {"id":"plain","kind":"text","at":[40,200],"box":[900,80],"label":"Centred","font_size":20}]}),
        );
        let title = d.element("title").unwrap();
        assert!(
            crate::render::text::place(title).is_some(),
            "the words are drawn, not lost"
        );
        assert!(
            title.h >= 48.0 * 1.3,
            "the box grew to the words: {}",
            title.h
        );
        assert_eq!(title.y, 40.0, "it grows downwards from its top");
        assert_eq!(title.style.align, Some(crate::scene::Align::Left));
        assert_eq!(
            d.element("plain").unwrap().style.align,
            None,
            "centred by default"
        );
    }

    #[test]
    fn a_label_too_tall_for_its_box_warns_with_the_height_it_needs() {
        let mut d = diagram();
        let value = run(
            &mut d,
            "shapes",
            json!({"shapes":[
                {"id":"title","kind":"text","at":[40,40],"box":[900,60],"label":"Quarterly results","font_size":48},
                {"id":"tiny","kind":"rect","at":[40,200],"box":[160,30],"label":"Quarterly results","font_size":40},
                {"id":"roomy","kind":"rect","at":[300,200],"box":[300,120],"label":"Fine","font_size":40}]}),
        );
        let warning = value["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .find(|w| w["code"] == "text_clipped")
            .expect("a text_clipped warning");
        let boxes = warning["boxes"].as_array().unwrap();
        assert_eq!(
            boxes.len(),
            1,
            "only the label that does not fit: {warning}"
        );
        assert_eq!(boxes[0]["id"], "tiny");
        assert!(boxes[0]["height"].as_f64().unwrap() > 30.0);
    }

    #[test]
    fn a_connector_label_is_never_reported_as_clipped() {
        let mut d = diagram();
        let value = run(
            &mut d,
            "shapes",
            json!({"shapes":[
                {"id":"a","kind":"rect","at":[0,0],"box":[100,60]},
                {"id":"b","kind":"rect","at":[0,300],"box":[100,60]}],
              "arrows":[{"id":"ab","from":"a","to":"b","label":"writes to the orders database"}]}),
        );
        assert!(!value.to_string().contains("text_clipped"), "{value}");
    }

    #[test]
    fn a_frame_made_without_a_label_has_none_and_a_given_label_is_kept() {
        let mut d = diagram();
        run(
            &mut d,
            "shapes",
            json!({"shapes":[
                {"id":"plain","kind":"frame","at":[0,0],"box":[640,400]},
                {"id":"named","kind":"frame","at":[700,0],"box":[640,400],"label":"Overview"}]}),
        );
        assert_eq!(d.element("plain").unwrap().label, None);
        assert_eq!(
            d.element("named").unwrap().label.as_deref(),
            Some("Overview")
        );
    }

    #[test]
    fn align_and_distribute_carry_lane_members_and_keep_bindings() {
        let mut d = diagram();
        run(
            &mut d,
            "shapes",
            json!({"shapes":[
                {"id":"lane","kind":"lane","at":[200,100],"box":[400,300],"label":"Team"},
                {"id":"anchor","kind":"rect","at":[40,40],"box":[100,60]}
            ]}),
        );
        run(
            &mut d,
            "shapes",
            json!({"parent":"lane","shapes":[
                {"id":"a","kind":"rect","at":[240,160],"box":[80,40]},
                {"id":"b","kind":"rect","at":[420,160],"box":[80,40]}
            ],"arrows":[{"id":"rel","from":"a","to":"b"}]}),
        );
        let bindings = d.element("rel").unwrap().bindings.clone();
        run(
            &mut d,
            "layout_align",
            json!({"ids":["lane","anchor"],"mode":"left"}),
        );
        assert_eq!(d.element("lane").unwrap().x, 40.0);
        assert_eq!(
            d.element("a").unwrap().x,
            80.0,
            "members move with the lane"
        );
        assert_eq!(d.element("b").unwrap().x, 260.0);
        assert_eq!(
            d.element("rel").unwrap().bindings.as_ref(),
            bindings.as_ref(),
            "bindings stay with the shapes"
        );
        let start = crate::geometry::arrow_points(&d.document, d.element("rel").unwrap())[0];
        assert!((80.0..=160.0).contains(&start[0]), "{start:?}");

        // Distribute the centres evenly; the first and last stay put.
        let (anchor, a) = (d.element("anchor").unwrap().x, d.element("a").unwrap().x);
        let b = d.element("b").unwrap().x;
        run(
            &mut d,
            "layout_align",
            json!({"ids":["anchor","a","b"],"mode":"distribute_h"}),
        );
        assert_eq!(d.element("anchor").unwrap().x, anchor);
        assert_eq!(d.element("b").unwrap().x, b);
        assert!(d.element("a").unwrap().x > a, "the middle element moves");

        // A centre alias, and a lane named with one of its members, which is ambiguous.
        run(
            &mut d,
            "layout_align",
            json!({"ids":["a","b"],"mode":"centre"}),
        );
        let (a, b) = (d.element("a").unwrap(), d.element("b").unwrap());
        assert!((a.x + a.w / 2.0 - (b.x + b.w / 2.0)).abs() < 0.01);
        let error = fails(
            &mut d,
            "layout_align",
            json!({"ids":["lane","a"],"mode":"left"}),
        );
        assert!(error.contains("both move"), "{error}");
        assert!(
            fails(
                &mut d,
                "layout_align",
                json!({"ids":["a","b"],"mode":"distribute_h"})
            )
            .contains("at least three")
        );

        // A locked element is refused by the same lock protection as revise.
        let mut locked = diagram();
        run(
            &mut locked,
            "shapes",
            json!({"shapes":[{"id":"x","kind":"rect","at":[0,0]},{"id":"y","kind":"rect","at":[200,0]}]}),
        );
        run(&mut locked, "revise", json!({"lock":["x"]}));
        assert!(
            fails(
                &mut locked,
                "layout_align",
                json!({"ids":["x","y"],"mode":"right"})
            )
            .contains("locked")
        );
    }
}

#[cfg(test)]
mod mark_tests {
    use super::super::testing::{fails, run};
    use super::super::{Draft, Mode, Profile};
    use super::*;
    use crate::scene::{Anchor, TimelineData};

    fn diagram_with_timeline() -> Draft {
        let mut d = Draft::new(Document::default(), 0, Profile::Headless, Mode::Diagram);
        let mut tl = Element::new("timeline", 100.0, 50.0);
        tl.id = "life".into();
        tl.timeline = Some(TimelineData {
            text: crate::timeline::MILESTONE_EXAMPLE.into(),
            until: None,
        });
        d.document_mut().elements.push(tl);
        d
    }

    #[test]
    fn an_arrow_can_start_on_a_milestone() {
        let mut d = diagram_with_timeline();
        run(
            &mut d,
            "shapes",
            json!({"shapes":[{"id":"shot","kind":"rect","at":[820,120],"box":[300,180]}],
            "arrows":[{"id":"a","from":{"id":"life","mark":"job"},"to":"shot"}]}),
        );
        let b = d.element("a").unwrap().bindings.clone().unwrap();
        assert_eq!(b.start_anchor, Some(Anchor::Mark("job".into())));
        assert_eq!(b.start_id.as_deref(), Some("life"));
    }

    fn diagram_with_chart() -> Draft {
        let mut d = Draft::new(Document::default(), 0, Profile::Headless, Mode::Diagram);
        let mut c = Element::new("chart", 100.0, 50.0);
        c.id = "sales".into();
        c.w = 640.0;
        c.h = 420.0;
        c.chart = Some(crate::scene::ChartData {
            text: "chart bar\ndata\nQ,A\nq1,50\nq2,80\n".into(),
            reveal: None,
        });
        d.document_mut().elements.push(c);
        d
    }

    #[test]
    fn an_arrow_can_end_on_a_data_point_of_a_chart_and_an_unknown_one_is_refused() {
        let mut d = diagram_with_chart();
        run(
            &mut d,
            "shapes",
            json!({"shapes":[{"id":"note","kind":"rect","at":[820,120]}],
            "arrows":[{"id":"a","from":"note","to":{"id":"sales","mark":"q2"}}]}),
        );
        let bindings = d
            .element("a")
            .and_then(|a| a.bindings.clone())
            .expect("bound");
        assert_eq!(bindings.end_id.as_deref(), Some("sales"));
        assert!(
            matches!(&bindings.end_anchor, Some(Anchor::Mark(m)) if m == "q2"),
            "{bindings:?}"
        );
        let error = fails(
            &mut d,
            "shapes",
            json!({"arrows":[{"from":"note","to":{"id":"sales","mark":"q9"}}]}),
        );
        assert!(error.contains("data point"), "{error}");
        assert!(error.contains("q9"), "{error}");
        assert!(error.contains("its data points are q1, q2"), "{error}");
    }

    #[test]
    fn an_unknown_milestone_lists_the_ones_the_timeline_has() {
        let mut d = diagram_with_timeline();
        let error = fails(
            &mut d,
            "shapes",
            json!({"shapes":[{"id":"shot","kind":"rect","at":[820,120]}],
            "arrows":[{"from":{"id":"life","mark":"nope"},"to":"shot"}]}),
        );
        assert!(error.contains("nope"), "{error}");
        assert!(error.contains("job, lead, covid"), "{error}");
    }

    #[test]
    fn auto_ids_avoid_the_explicit_ids_of_the_same_batch() {
        let mut d = Draft::new(Document::default(), 0, Profile::Headless, Mode::Diagram);
        run(
            &mut d,
            "shapes",
            json!({"shapes": [
                {"kind": "rect", "at": [0, 0], "box": [10, 10]},
                {"id": "s1", "kind": "rect", "at": [50, 0], "box": [10, 10]}
            ]}),
        );
        assert!(d.element("s2").is_some(), "the unnamed box took s2");
        assert!(d.element("s1").is_some(), "the named box kept s1");
    }

    #[test]
    fn overlap_warnings_report_pairs_in_document_order() {
        let mut d = Draft::new(Document::default(), 0, Profile::Headless, Mode::Diagram);
        d.canvas = [0.0, 0.0, 2000.0, 2000.0];
        let value = run(
            &mut d,
            "shapes",
            json!({"shapes": [
                {"id": "a", "kind": "rect", "at": [0, 0], "box": [100, 100]},
                {"id": "b", "kind": "rect", "at": [50, 0], "box": [100, 100]},
                {"id": "c", "kind": "rect", "at": [500, 0], "box": [100, 100]}
            ]}),
        );
        let warnings = value["warnings"].as_array().unwrap();
        let overlap = warnings
            .iter()
            .find(|w| w["code"] == "shapes_overlap")
            .expect("a and b partly cover each other");
        assert_eq!(overlap["pairs"], json!([["a", "b"]]));
    }

    #[test]
    fn overlap_warnings_find_a_box_too_large_for_the_grid() {
        let mut d = Draft::new(Document::default(), 0, Profile::Headless, Mode::Diagram);
        d.canvas = [0.0, 0.0, 4000.0, 3000.0];
        let value = run(
            &mut d,
            "shapes",
            json!({"shapes": [
                {"id": "big", "kind": "rect", "at": [0, 0], "box": [3000, 2000]},
                {"id": "edge", "kind": "rect", "at": [2950, 500], "box": [100, 100]}
            ]}),
        );
        let warnings = value["warnings"].as_array().unwrap();
        let overlap = warnings
            .iter()
            .find(|w| w["code"] == "shapes_overlap")
            .expect("edge hangs halfway out of big");
        assert_eq!(overlap["pairs"], json!([["big", "edge"]]));
    }
}

#[cfg(test)]
mod connector_extras_api_tests {
    use super::super::testing::{fails, run};
    use super::super::{Draft, Mode, Profile};
    use crate::scene::{
        Arrowhead, Dash, Document, EffectKind, EffectTrigger, Element, FlowLook, Relation,
    };
    use serde_json::json;

    fn diagram() -> Draft {
        Draft::new(Document::default(), 0, Profile::Headless, Mode::Diagram)
    }

    #[test]
    fn shapes_relation_sets_preset_heads_and_end_labels() {
        let mut d = diagram();
        run(
            &mut d,
            "shapes",
            json!({
                "shapes": [
                    {"id": "parent", "kind": "rect", "at": [40, 40], "box": [160, 80]},
                    {"id": "child", "kind": "rect", "at": [40, 260], "box": [160, 80]}
                ],
                "arrows": [{
                    "id": "inherits", "from": "child", "to": "parent",
                    "relation": "generalization", "start_label": "1", "end_label": "0..*"
                }]
            }),
        );
        let arrow = d.element("inherits").unwrap();
        assert_eq!(arrow.style.dash, Dash::Solid);
        assert_eq!(arrow.style.arrow_start, Some(Arrowhead::None));
        assert_eq!(arrow.style.arrow_end, Some(Arrowhead::TriangleOpen));
        let extras = arrow.connector.as_ref().expect("connector extras");
        assert_eq!(extras.relation, Some(Relation::Generalization));
        assert_eq!(extras.start_label.as_deref(), Some("1"));
        assert_eq!(extras.end_label.as_deref(), Some("0..*"));

        run(
            &mut d,
            "shapes",
            json!({
                "arrows": [
                    {"id": "real", "from": "child", "to": "parent", "relation": "realization",
                     "start_label": "1", "end_label": "0..*"},
                    {"id": "agg", "from": "child", "to": "parent", "relation": "aggregation"}
                ]
            }),
        );
        let real = d.element("real").unwrap();
        assert_eq!(real.style.dash, Dash::Dashed);
        assert_eq!(real.style.arrow_end, Some(Arrowhead::TriangleOpen));
        let agg = d.element("agg").unwrap();
        assert_eq!(agg.style.arrow_start, Some(Arrowhead::DiamondOpen));
        assert_eq!(agg.style.arrow_end, Some(Arrowhead::None));

        run(
            &mut d,
            "revise",
            json!({"style": [{"ids": ["inherits"], "head": "arrow"}]}),
        );
        let arrow = d.element("inherits").unwrap();
        assert_eq!(arrow.style.arrow_end, Some(Arrowhead::Arrow));
        assert_eq!(
            arrow.connector.as_ref().unwrap().relation,
            Some(Relation::Generalization),
            "hand edits keep the relation meaning"
        );
        run(
            &mut d,
            "revise",
            json!({"style": [{"ids": ["inherits"], "relation": "none", "start_label": "", "end_label": ""}]}),
        );
        let arrow = d.element("inherits").unwrap();
        assert_eq!(arrow.style.arrow_end, Some(Arrowhead::Arrow));
        assert!(arrow.connector.is_none(), "empty extras are dropped");

        let refused = fails(
            &mut d,
            "revise",
            json!({"style": [{"ids": ["inherits"], "relation": "not-a-relation"}]}),
        );
        assert!(refused.contains("not one of"), "{refused}");
    }

    #[test]
    fn relation_end_labels_reject_overlong_text() {
        let mut d = diagram();
        let long = "x".repeat(201);
        let refused = fails(
            &mut d,
            "shapes",
            json!({
                "shapes": [{"id": "a", "kind": "rect", "at": [0, 0], "box": [80, 40]},
                           {"id": "b", "kind": "rect", "at": [200, 0], "box": [80, 40]}],
                "arrows": [{"from": "a", "to": "b", "start_label": long}]
            }),
        );
        assert!(refused.contains("200 characters"), "{refused}");
    }

    #[test]
    fn flow_color_auto_and_empty_clear_to_none() {
        let mut d = diagram();
        run(
            &mut d,
            "shapes",
            json!({
                "shapes": [
                    {"id": "a", "kind": "rect", "at": [0, 0], "box": [80, 40]},
                    {"id": "b", "kind": "rect", "at": [200, 0], "box": [80, 40]}
                ],
                "arrows": [
                    {"id": "f_auto", "from": "a", "to": "b", "flow": {"color": "auto"}},
                    {"id": "f_empty", "from": "a", "to": "b", "flow": {"color": ""}},
                    {"id": "f_hex", "from": "a", "to": "b", "flow": {"color": "#ff00aa"}},
                    {"id": "f_tok", "from": "a", "to": "b", "flow": {"color": "$accent"}}
                ]
            }),
        );
        assert_eq!(
            d.element("f_auto").unwrap().style.flow.as_ref().unwrap().color,
            None
        );
        assert_eq!(
            d.element("f_empty").unwrap().style.flow.as_ref().unwrap().color,
            None
        );
        assert_eq!(
            d.element("f_hex").unwrap().style.flow.as_ref().unwrap().color.as_deref(),
            Some("#ff00aa")
        );
        assert_eq!(
            d.element("f_tok").unwrap().style.flow.as_ref().unwrap().color.as_deref(),
            Some("$accent")
        );
    }

    #[test]
    fn arrow_binds_virtual_default_ports_on_plain_rects() {
        let mut d = diagram();
        run(
            &mut d,
            "shapes",
            json!({
                "shapes": [
                    {"id": "box1", "kind": "rect", "at": [0, 0], "box": [100, 60]},
                    {"id": "box2", "kind": "rect", "at": [240, 0], "box": [100, 60]}
                ],
                "arrows": [
                    {"id": "conn", "from": {"id": "box1", "port": "right"}, "to": {"id": "box2", "port": "left"}}
                ]
            }),
        );
        let b = d.element("conn").unwrap().bindings.as_ref().unwrap();
        assert_eq!(b.start_id.as_deref(), Some("box1"));
        assert_eq!(b.end_id.as_deref(), Some("box2"));
        assert_eq!(b.start_port, None);
        assert_eq!(b.end_port, None);
        assert_eq!(b.start_anchor, Some(crate::scene::Anchor::At([1.0, 0.5])));
        assert_eq!(b.end_anchor, Some(crate::scene::Anchor::At([0.0, 0.5])));
    }

    #[test]
    fn flow_accepts_new_looks_end_color_and_width_pulse() {
        let mut d = diagram();
        run(
            &mut d,
            "shapes",
            json!({
                "shapes": [
                    {"id": "a", "kind": "rect", "at": [0, 0], "box": [80, 40]},
                    {"id": "b", "kind": "rect", "at": [200, 0], "box": [80, 40]}
                ],
                "arrows": [
                    {
                        "id": "surge_arrow",
                        "from": "a",
                        "to": "b",
                        "flow": {
                            "look": "surge",
                            "color": "#339af0",
                            "end_color": "#51cf66",
                            "width_pulse": 0.6
                        }
                    },
                    {
                        "id": "clear_end",
                        "from": "a",
                        "to": "b",
                        "flow": {"look": "beam", "end_color": "auto", "width_pulse": 0.0}
                    }
                ]
            }),
        );
        let surge = d.element("surge_arrow").unwrap().style.flow.as_ref().unwrap();
        assert_eq!(surge.look, FlowLook::Surge);
        assert_eq!(surge.color.as_deref(), Some("#339af0"));
        assert_eq!(surge.end_color.as_deref(), Some("#51cf66"));
        assert!((surge.width_pulse - 0.6).abs() < 1e-4);

        let cleared = d.element("clear_end").unwrap().style.flow.as_ref().unwrap();
        assert_eq!(cleared.look, FlowLook::Beam);
        assert_eq!(cleared.end_color, None);
        assert_eq!(cleared.width_pulse, 0.0);

        let bad_pulse = fails(
            &mut d,
            "shapes",
            json!({
                "arrows": [{"from": "a", "to": "b", "flow": {"width_pulse": 1.5}}]
            }),
        );
        assert!(bad_pulse.contains("width_pulse"), "{bad_pulse}");
    }

    #[test]
    fn effect_round_trips_and_refuses_scenes() {
        let mut d = diagram();
        run(
            &mut d,
            "shapes",
            json!({
                "shapes": [
                    {
                        "id": "pill",
                        "kind": "rect",
                        "at": [0, 0],
                        "box": [120, 60],
                        "effect": {
                            "kind": "ripple",
                            "trigger": "arrival",
                            "speed": 1.5,
                            "intensity": 1.2,
                            "color": "#339af0",
                            "end_color": "#51cf66",
                            "scenes": ["s1"],
                            "delay": 0.5
                        }
                    },
                    {"id": "plain", "kind": "rect", "at": [200, 0], "box": [120, 60]}
                ],
                "arrows": [
                    {
                        "id": "conn",
                        "from": "pill",
                        "to": "plain",
                        "effect": true
                    }
                ]
            }),
        );
        run(
            &mut d,
            "draw",
            json!({
                "strokes": [
                    {
                        "id": "spiral",
                        "points": [[0, 100], [40, 100], [40, 140], [10, 140]],
                        "effect": {"kind": "trace"}
                    }
                ]
            }),
        );

        let pill_effect = d.element("pill").unwrap().style.effect.as_ref().unwrap();
        assert_eq!(pill_effect.kind, EffectKind::Ripple);
        assert_eq!(pill_effect.trigger, EffectTrigger::Arrival);
        assert!((pill_effect.speed - 1.5).abs() < 1e-4);
        assert!((pill_effect.intensity - 1.2).abs() < 1e-4);
        assert_eq!(pill_effect.color.as_deref(), Some("#339af0"));
        assert_eq!(pill_effect.end_color.as_deref(), Some("#51cf66"));
        assert_eq!(pill_effect.scenes, vec!["s1"]);
        assert!((pill_effect.delay - 0.5).abs() < 1e-4);

        assert_eq!(
            d.element("conn").unwrap().style.effect.as_ref().unwrap().kind,
            EffectKind::Glow
        );
        assert_eq!(
            d.element("spiral").unwrap().style.effect.as_ref().unwrap().kind,
            EffectKind::Trace
        );

        // Revise can set and clear effects on regular elements.
        run(
            &mut d,
            "revise",
            json!({"style": [{"ids": ["plain"], "effect": {"kind": "orbit"}}]}),
        );
        assert_eq!(
            d.element("plain").unwrap().style.effect.as_ref().unwrap().kind,
            EffectKind::Orbit
        );
        run(
            &mut d,
            "revise",
            json!({"style": [{"ids": ["conn"], "effect": false}]}),
        );
        assert!(d.element("conn").unwrap().style.effect.is_none());

        // Query filters match has_effect and effect_kind.
        let res = super::super::query::script_query(
            &d,
            &json!({"has_effect": true, "effect_kind": "ripple"}),
        )
        .unwrap();
        let items = res.as_array().unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["id"], "pill");
        assert_eq!(items[0]["effect"]["kind"], "ripple");

        // Scenes cannot carry effects.
        let mut scene = Element::new("scene", 0.0, 0.0);
        scene.id = "scene1".into();
        std::sync::Arc::make_mut(&mut d.document).elements.push(scene);
        let refused = fails(
            &mut d,
            "revise",
            json!({"style": [{"ids": ["scene1"], "effect": true}]}),
        );
        assert!(refused.contains("scene"), "{refused}");
    }
}
