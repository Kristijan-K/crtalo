//! Filtered, paginated reads of the canvas: the matcher behind get_state paging and the script
//! canvas.query(filters) shorthand. Everything here reads the draft directly, so a script never
//! has to page a 120 KB-capped get_state response (or lose elements to it) to find its matches.
//!
//! Order is document order everywhere, and paging is by offset into the matched list. A page
//! also stops at a byte budget, so one response stays bounded; paging with page.next_offset
//! always reaches every match. See docs/features/query.md for the full contract.

use super::args::{Object, Problems, arguments, at, closest};
use super::geometry::{self, Rect};
use super::{Draft, colour};
use crate::scene::{Dash, EffectKind, Element, Font, KINDS, Route};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

/// Bytes one get_state page of full elements may carry (the old full-view cap, now a page size).
pub const PAGE_BYTES: usize = 120_000;
/// Bytes one internal page of a script query may carry; the query loops over pages in Rust, so a
/// program still receives every match in one canvas.query(...) call.
const QUERY_CHUNK_BYTES: usize = 64_000;
/// Matches per internal page of a script query.
const QUERY_CHUNK: usize = 250;
/// A single full element larger than this is trimmed, explicitly, in an unbounded script query:
/// fetching it whole is always one canvas.element(id) (or a one-element page) away.
const SCRIPT_OVERSIZED: usize = 100_000;
/// Default page size when a caller pages without saying.
const DEFAULT_LIMIT: usize = 200;
/// The most matches one page may return when the caller names a limit.
const MAX_LIMIT: u64 = 1_000;

/// How much of each matched element a call returns.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Projection {
    /// Just the id: the cheapest way to find everything a bulk edit needs.
    Ids,
    /// Id, kind, box and the everyday facts (label, group, parent, scene, style stroke and fill,
    /// bindings, hidden, locked). The default for queries.
    #[default]
    Brief,
    /// The element exactly as stored, plus scene_id when it belongs to a scene, world lines
    /// when asked, chart_summary for charts, and diagram counts and warnings for diagram blocks.
    Full,
}

impl Projection {
    pub fn name(self) -> &'static str {
        match self {
            Projection::Ids => "ids",
            Projection::Brief => "brief",
            Projection::Full => "full",
        }
    }
    fn parse(word: &str) -> Option<Self> {
        match word {
            "ids" | "id" => Some(Projection::Ids),
            "brief" | "summary" => Some(Projection::Brief),
            "full" => Some(Projection::Full),
            _ => None,
        }
    }
}

/// Which scene an element must belong to.
#[derive(Clone, Debug, PartialEq)]
enum SceneFilter {
    /// The id of a scene element (or of a frame used as one when the drawing has no scenes).
    Id(String),
    /// Its 1-based place in replay order.
    Number(u32),
    /// No scene: every element a scene does not hold. Scene elements themselves never match.
    Unassigned,
}

/// The style fields a query may match on. Each is an effective value: unset font, alignment,
/// font size and label colour compare as the canvas draws them.
#[derive(Clone, Debug, Default)]
struct StyleFilter {
    stroke: Option<String>,
    fill: Option<String>,
    text_color: Option<String>,
    stroke_width: Option<f32>,
    corner_radius: Option<f32>,
    opacity: Option<f32>,
    font_size: Option<f32>,
    fill_style: Option<String>,
    dash: Option<String>,
    route: Option<String>,
    font: Option<String>,
    align: Option<String>,
}

impl StyleFilter {
    fn any(&self) -> bool {
        let s = self;
        s.stroke.is_some()
            || s.fill.is_some()
            || s.text_color.is_some()
            || s.stroke_width.is_some()
            || s.corner_radius.is_some()
            || s.opacity.is_some()
            || s.font_size.is_some()
            || s.fill_style.is_some()
            || s.dash.is_some()
            || s.route.is_some()
            || s.font.is_some()
            || s.align.is_some()
    }
}

/// The filters of one query. Every field present must match (AND); absent fields match anything.
/// A filter naming an element, group or scene that does not exist matches nothing rather than
/// failing: a query is a question, and "nothing" is an answer a script can act on.
#[derive(Clone, Debug, Default)]
pub struct Filters {
    kinds: Option<HashSet<String>>,
    /// Outer: a group filter was given. Inner None: group: null, elements with no group.
    group: Option<Option<String>>,
    scene: Option<SceneFilter>,
    /// Outer: a parent filter was given. Inner None: parent: null, root elements.
    parent: Option<Option<String>>,
    style: StyleFilter,
    text: Option<String>,
    label_prefix: Option<String>,
    hidden: Option<bool>,
    locked: Option<bool>,
    /// Overlap this rectangle (the get_state region rule, with half a unit of slack).
    region: Option<Rect>,
    /// Lie wholly inside this rectangle.
    inside: Option<Rect>,
    bound_to: Option<String>,
    bound: Option<bool>,
    related_to: Option<String>,
    /// Whether the element's connector has an animated flow.
    has_flow: Option<bool>,
    /// Whether the element has an attached visual effect.
    has_effect: Option<bool>,
    /// Match elements with a specific effect kind.
    effect_kind: Option<EffectKind>,
}

/// One parsed query: its filters and its paging, each paging field only when the caller gave it.
pub struct QuerySpec {
    pub filters: Filters,
    pub offset: Option<usize>,
    pub limit: Option<usize>,
    pub projection: Option<Projection>,
}

const QUERY_FIELDS: &[super::args::Field] = &[
    ("kind", &["type", "kinds"]),
    ("group", &[]),
    ("scene", &[]),
    ("parent", &["children_of", "childrenOf"]),
    ("style", &[]),
    ("stroke", &[]),
    ("fill", &[]),
    ("text", &[]),
    ("label_prefix", &["labelPrefix", "label_starts_with"]),
    ("hidden", &[]),
    ("locked", &[]),
    ("visible", &[]),
    ("region", &["bounds", "area", "rect"]),
    ("inside", &["within"]),
    ("bound_to", &["boundTo", "attached_to"]),
    ("bound", &[]),
    ("related_to", &["relatedTo", "related"]),
    ("has_flow", &["flow"]),
    ("has_effect", &["effect"]),
    ("effect_kind", &["effectKind"]),
    ("offset", &[]),
    ("limit", &["count", "page_size"]),
    ("projection", &["format"]),
];

const STYLE_FIELDS: &[super::args::Field] = &[
    ("stroke", &["color", "colour"]),
    ("fill", &["fill_color", "fillColor"]),
    ("text_color", &["textColor", "label_color"]),
    ("stroke_width", &["width", "strokeWidth"]),
    ("corner_radius", &["radius", "cornerRadius"]),
    ("opacity", &["alpha"]),
    ("font_size", &["fontSize"]),
    ("fill_style", &["fillStyle"]),
    ("dash", &[]),
    ("route", &[]),
    ("font", &[]),
    ("align", &[]),
];

/// Parses one query object (get_state query, or a script canvas.query({...}) argument).
/// path names it in problems, so a script failure points at the filter that was wrong.
pub fn parse(value: &Value, path: &str, problems: &mut Problems) -> QuerySpec {
    // Null means "none" for group, parent and scene, but Object drops nulls, so read them raw.
    let raw = arguments(value);
    let nulls = |key: &str| raw.get(key).is_some_and(Value::is_null);
    let call = Object::read(value, path, QUERY_FIELDS, problems);
    let mut filters = Filters {
        group: nulls("group").then_some(None),
        parent: (nulls("parent") || nulls("childrenOf") || nulls("children_of")).then_some(None),
        scene: nulls("scene").then_some(SceneFilter::Unassigned),
        ..Filters::default()
    };
    if call.has("kind") {
        let mut kinds = HashSet::new();
        for (i, item) in call.list("kind", 100, problems).iter().enumerate() {
            match item {
                Value::String(kind) if KINDS.contains(&kind.as_str()) => {
                    kinds.insert(kind.clone());
                }
                Value::String(kind) => {
                    let hint = closest(kind, KINDS.iter().copied())
                        .map_or(String::new(), |k| format!("; did you mean '{k}'?"));
                    problems.add(
                        at(&call.path("kind"), i),
                        format!(
                            "{kind:?} is not an element kind ({}){hint}",
                            KINDS.join(", ")
                        ),
                    );
                }
                other => problems.add(
                    at(&call.path("kind"), i),
                    format!("expected an element kind, got {other}"),
                ),
            }
        }
        filters.kinds = Some(kinds);
    }
    if let Some(group) = call.id("group", problems) {
        if filters.group.is_some() {
            problems.add(call.path("group"), "given twice");
        }
        filters.group = Some(Some(group));
    }
    if let Some(parent) = call.id("parent", problems) {
        if filters.parent.is_some() {
            problems.add(call.path("parent"), "given twice");
        }
        filters.parent = Some(Some(parent));
    }
    match call.get("scene") {
        None => {}
        Some(Value::Number(n)) => match n.as_u64().and_then(|num| u32::try_from(num).ok()) {
            Some(number) => filters.scene = Some(SceneFilter::Number(number)),
            None => problems.add(
                call.path("scene"),
                "expected a scene id, a scene number, or \"none\"",
            ),
        },
        Some(Value::String(word)) => {
            let word = word.trim();
            filters.scene = Some(match word.to_ascii_lowercase().as_str() {
                "none" | "outside" | "unassigned" => SceneFilter::Unassigned,
                _ => SceneFilter::Id(word.to_owned()),
            });
            if word.is_empty() {
                problems.add(
                    call.path("scene"),
                    "must not be empty; use null or \"none\" for no scene",
                );
            }
        }
        Some(other) => problems.add(
            call.path("scene"),
            format!("expected a scene id, a scene number, or \"none\", got {other}"),
        ),
    }
    filters.style = parse_style(&call, problems);
    if let Some(text) = call.text("text", 10_000, problems) {
        filters.text = Some(text);
    }
    if let Some(prefix) = call.text("label_prefix", 10_000, problems) {
        filters.label_prefix = Some(prefix);
    }
    let hidden = call.flag("hidden", problems);
    let visible = call.flag("visible", problems);
    match (hidden, visible) {
        (Some(h), Some(v)) if h == v => {
            problems.add(
                call.path("visible"),
                format!("contradicts hidden: {h}; give one of them"),
            );
            filters.hidden = Some(h);
        }
        (Some(h), None) => filters.hidden = Some(h),
        (None, Some(v)) => filters.hidden = Some(!v),
        (Some(h), Some(_)) => filters.hidden = Some(h),
        (None, None) => {}
    }
    filters.locked = call.flag("locked", problems);
    filters.region = call.rect("region", problems);
    filters.inside = call.rect("inside", problems);
    filters.bound_to = call.id("bound_to", problems);
    filters.bound = call.flag("bound", problems);
    filters.related_to = call.id("related_to", problems);
    filters.has_flow = call.flag("has_flow", problems);
    filters.has_effect = call.flag("has_effect", problems);
    filters.effect_kind =
        call.one_of("effect_kind", EffectKind::NAMES, EffectKind::parse, &[], problems);
    let offset = call
        .integer("offset", 0..=u64::MAX, problems)
        .map(|n| n as usize);
    let limit = call
        .integer("limit", 1..=MAX_LIMIT, problems)
        .map(|n| n as usize);
    let projection = call.one_of(
        "projection",
        &["ids", "brief", "full"],
        Projection::parse,
        &[("id", "ids"), ("summary", "brief")],
        problems,
    );
    QuerySpec {
        filters,
        offset,
        limit,
        projection,
    }
}

/// The style object (and the stroke/fill shorthands) of a query, checked.
fn parse_style(call: &Object, problems: &mut Problems) -> StyleFilter {
    let mut style = StyleFilter::default();
    if let Some(raw) = call.get("style") {
        let nested = Object::read(raw, &call.path("style"), STYLE_FIELDS, problems);
        style.stroke = nested.colour("stroke", problems);
        style.fill = nested.colour("fill", problems);
        style.text_color = nested.colour("text_color", problems);
        style.stroke_width = nested.number("stroke_width", 0.0..=100.0, problems);
        style.corner_radius = nested.number("corner_radius", 0.0..=1_000.0, problems);
        style.opacity = nested.number("opacity", 0.0..=1.0, problems);
        style.font_size = nested.number("font_size", 1.0..=2_000.0, problems);
        style.fill_style = nested
            .fill_style("fill_style", problems)
            .map(|v| v.name().to_owned());
        style.dash = nested
            .one_of("dash", Dash::NAMES, Dash::parse, &[], problems)
            .map(|v: Dash| v.name().to_owned());
        style.route = nested.route(problems).map(|v: Route| v.name().to_owned());
        style.font = nested
            .one_of("font", Font::NAMES, Font::parse, &[], problems)
            .map(|v: Font| v.name().to_owned());
        style.align = nested.align(problems).map(|v| v.name().to_owned());
    }
    for name in ["stroke", "fill"] {
        let Some(wanted) = call.colour(name, problems) else {
            continue;
        };
        let slot = if name == "stroke" {
            &mut style.stroke
        } else {
            &mut style.fill
        };
        match slot {
            Some(old) if !colour_eq(old, &wanted) => problems.add(
                call.path(name),
                format!("style.{name} was also given, differently"),
            ),
            _ => *slot = Some(wanted),
        }
    }
    style
}

/// Whether two colours are the same, spelling aside (#f00 is #ff0000, red is its hex).
fn colour_eq(stored: &str, wanted: &str) -> bool {
    match (colour::parse(stored), colour::parse(wanted)) {
        (Some(a), Some(b)) => a == b,
        _ => stored.eq_ignore_ascii_case(wanted),
    }
}

/// What matching needs once per query, built once: bounds and scene membership per element.
pub struct Context<'a> {
    draft: &'a Draft,
    bounds: Vec<Rect>,
    /// The scene each element belongs to, as the scenes tool counts membership.
    scene_of: Vec<Option<String>>,
    /// Scene ids in replay order, for a numeric scene filter.
    scene_ids: Vec<String>,
    by_id: HashMap<&'a str, usize>,
}

impl<'a> Context<'a> {
    fn build(draft: &'a Draft) -> Self {
        let document = &draft.document;
        let scenes = crate::scenes::scenes(document);
        let assigned = crate::scenes::assign(document, &scenes);
        // One index, and the draft's remembered arrow bounds: this used to build an
        // index of the whole document per element.
        let index = crate::geometry::Index::new(document);
        Context {
            draft,
            bounds: document
                .elements
                .iter()
                .map(|e| draft.bounds_with(&index, e))
                .collect(),
            scene_of: assigned
                .iter()
                .map(|a| a.map(|j| scenes[j].id.clone()))
                .collect(),
            scene_ids: scenes.into_iter().map(|s| s.id).collect(),
            by_id: document
                .elements
                .iter()
                .enumerate()
                .map(|(i, e)| (e.id.as_str(), i))
                .collect(),
        }
    }

    fn scene_id(&self, index: usize) -> Option<&str> {
        self.scene_of[index].as_deref()
    }

    /// The bounds of one element, as matching and projections report them.
    pub fn bound(&self, index: usize) -> Rect {
        self.bounds[index]
    }
}

/// The indices, in document order, of every element matching filters.
pub fn select<'a>(draft: &'a Draft, filters: &Filters) -> (Context<'a>, Vec<usize>) {
    let ctx = Context::build(draft);
    let indices = draft
        .document
        .elements
        .iter()
        .enumerate()
        .filter(|(i, e)| matches(&ctx, *i, e, filters))
        .map(|(i, _)| i)
        .collect();
    (ctx, indices)
}

fn matches(ctx: &Context, index: usize, e: &Element, f: &Filters) -> bool {
    if let Some(kinds) = &f.kinds
        && !kinds.contains(&e.kind)
    {
        return false;
    }
    if let Some(group) = &f.group {
        let ok = match group {
            None => e.group.is_none(),
            Some(name) => e.group.as_deref().is_some_and(|stored| {
                stored == name
                    || ctx.draft.group_name(stored) == name
                    || stored == ctx.draft.group(name)
            }),
        };
        if !ok {
            return false;
        }
    }
    if let Some(scene) = &f.scene {
        let assigned = ctx.scene_id(index);
        let ok = match scene {
            SceneFilter::Id(id) => assigned == Some(id.as_str()),
            SceneFilter::Number(n) => {
                *n >= 1 && ctx.scene_ids.get((*n - 1) as usize).map(String::as_str) == assigned
            }
            SceneFilter::Unassigned => e.kind != "scene" && assigned.is_none(),
        };
        if !ok {
            return false;
        }
    }
    if let Some(parent) = &f.parent
        && e.parent.as_deref() != parent.as_deref()
    {
        return false;
    }
    if f.style.any() && !style_matches(e, &f.style) {
        return false;
    }
    if let Some(needle) = &f.text
        && !searchable(e)
            .to_lowercase()
            .contains(&needle.to_lowercase())
    {
        return false;
    }
    if let Some(prefix) = &f.label_prefix
        && !e
            .label
            .as_deref()
            .is_some_and(|label| label.starts_with(prefix.as_str()))
    {
        return false;
    }
    if f.hidden.is_some_and(|h| e.hidden != h) {
        return false;
    }
    if f.locked.is_some_and(|l| e.locked != l) {
        return false;
    }
    let bounds = ctx.bounds[index];
    if let Some(region) = f.region
        && geometry::overlap_area(region, geometry::grow(bounds, 0.5)) <= 0.0
    {
        return false;
    }
    if let Some(inside) = f.inside
        && !geometry::inside(bounds, inside, 0.5)
    {
        return false;
    }
    let bound_ids = e
        .bindings
        .as_ref()
        .and_then(|b| match (&b.start_id, &b.end_id) {
            (None, None) => None,
            (start, end) => Some((start.as_deref(), end.as_deref())),
        });
    if f.bound.is_some_and(|want| bound_ids.is_some() != want) {
        return false;
    }
    if let Some(to) = &f.bound_to
        && !bound_ids.is_some_and(|(s, en)| s == Some(to.as_str()) || en == Some(to.as_str()))
    {
        return false;
    }
    if let Some(want) = f.has_flow
        && e.style.flow.is_some() != want
    {
        return false;
    }
    if let Some(want) = f.has_effect
        && e.style.effect.is_some() != want
    {
        return false;
    }
    if let Some(kind) = f.effect_kind
        && e.style.effect.as_ref().map(|eff| eff.kind) != Some(kind)
    {
        return false;
    }
    if let Some(id) = &f.related_to {
        let parent_of_target = ctx
            .by_id
            .get(id.as_str())
            .and_then(|&j| ctx.draft.document.elements[j].parent.as_deref());
        let related = e.parent.as_deref() == Some(id.as_str())
            || parent_of_target == Some(e.id.as_str())
            || bound_ids.is_some_and(|(s, en)| s == Some(id.as_str()) || en == Some(id.as_str()));
        if !related {
            return false;
        }
    }
    true
}

fn style_matches(e: &Element, w: &StyleFilter) -> bool {
    let s = &e.style;
    let near = |a: f32, b: f32| (a - b).abs() <= 0.001;
    w.stroke.as_ref().is_none_or(|v| colour_eq(&s.stroke, v))
        && w.fill.as_ref().is_none_or(|v| colour_eq(&s.fill, v))
        && w.text_color
            .as_ref()
            .is_none_or(|v| colour_eq(s.text_color.as_deref().unwrap_or("auto"), v))
        && w.stroke_width.is_none_or(|v| near(s.stroke_width, v))
        && w.corner_radius.is_none_or(|v| near(s.corner_radius, v))
        && w.opacity.is_none_or(|v| near(s.opacity, v))
        && w.font_size
            .is_none_or(|v| near(crate::geometry::font_size(e), v))
        && w.fill_style
            .as_ref()
            .is_none_or(|v| s.fill_style.name() == v.as_str())
        && w.dash.as_ref().is_none_or(|v| s.dash.name() == v.as_str())
        && w.route
            .as_ref()
            .is_none_or(|v| s.route.name() == v.as_str())
        && w.font
            .as_ref()
            .is_none_or(|v| crate::geometry::font(e).name() == v.as_str())
        && w.align
            .as_ref()
            .is_none_or(|v| crate::geometry::align(e).name() == v.as_str())
}

/// Every text an element carries, for a text filter: its label and the text of its cards.
pub(crate) fn searchable(e: &Element) -> String {
    let mut out = String::new();
    let mut push = |text: &str| {
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(text);
    };
    if let Some(label) = &e.label {
        push(label);
    }
    if let Some(code) = &e.code {
        push(&code.text);
    }
    if let Some(markdown) = &e.markdown {
        push(&markdown.text);
    }
    if let Some(table) = &e.table {
        for row in &table.rows {
            push(&row.join(" "));
        }
    }
    if let Some(source) = &e.source {
        push(&source.text);
    }
    for text in crate::source_element::searchable(e) {
        push(&text);
    }
    out
}

/// The brief projection of one element: how get_state summary lists it, plus its scene,
/// parent, bindings and stroke and fill, so a query answer is something a script can act on.
pub fn brief(ctx: &Context, index: usize, e: &Element) -> Value {
    let mut value = json!({
        "id": e.id,
        "kind": e.kind,
        "box": geometry::report(ctx.bounds[index]),
        "style": {"stroke": e.style.stroke, "fill": e.style.fill},
    });
    if let Some(label) = &e.label {
        value["label"] = json!(label.chars().take(60).collect::<String>());
    }
    if let Some(group) = &e.group {
        value["group"] = json!(ctx.draft.group_name(group));
    }
    if let Some(parent) = &e.parent {
        value["parent"] = json!(parent);
    }
    if let Some(scene) = ctx.scene_id(index) {
        value["scene_id"] = json!(scene);
    }
    if let Some(bindings) = &e.bindings {
        value["bindings"] = json!(bindings);
    }
    if let Some(flow) = &e.style.flow {
        value["flow"] = serde_json::to_value(flow).unwrap_or(Value::Null);
    }
    if let Some(effect) = &e.style.effect {
        value["effect"] = serde_json::to_value(effect).unwrap_or(Value::Null);
    }
    if e.locked {
        value["locked"] = json!(true);
    }
    if e.hidden {
        value["hidden"] = json!(true);
    }
    value
}

/// One element exactly as stored, plus its assigned scene and, when asked, its lines in canvas
/// units and a chart parsed summary. This is the shape get_state has always returned for a
/// full element, and what canvas.element(id) answers.
pub fn full_element(
    draft: &Draft,
    e: &Element,
    include_world: bool,
    scene_id: Option<&str>,
) -> Value {
    let mut value = serde_json::to_value(e).unwrap_or(Value::Null);
    if let Some(scene) = scene_id {
        value["scene_id"] = json!(scene);
    }
    if include_world && let Some(map) = value.as_object_mut() {
        map.insert(
            "world".into(),
            super::state::world_lines(&draft.document, e),
        );
    }
    if e.kind == "chart" {
        let resolved =
            crate::chart::linked(e, &|id| draft.document.elements.iter().find(|x| x.id == id));
        let shown = resolved.as_ref().ok().and_then(Option::as_ref).unwrap_or(e);
        if let Some(data) = shown.chart.as_ref()
            && let Ok(chart) = crate::chart::parse(&data.text)
        {
            value["chart_summary"] = crate::chart::summary(&chart, shown);
        }
    }
    if let Some(summary) = diagram_summary(e) {
        if let Some(map) = value.get_mut("diagram").and_then(Value::as_object_mut) {
            if let Some(extra) = summary.as_object() {
                for (key, item) in extra {
                    map.insert(key.clone(), item.clone());
                }
            }
        } else {
            value["diagram"] = summary;
        }
    }
    value
}

/// The parsed summary of a diagram block: its language, node and edge counts and any parse
/// warnings (or the parse error as the one warning when the source currently does not parse).
pub(crate) fn diagram_summary(e: &Element) -> Option<Value> {
    let data = e.diagram.as_ref()?;
    let mut warnings = Vec::new();
    let (nodes, edges) = match crate::diagram::parse(data.lang, &data.text) {
        Ok((model, parsed)) => {
            warnings = parsed;
            match model {
                crate::diagram::Model::Graph(graph) => (graph.nodes.len(), graph.edges.len()),
                crate::diagram::Model::Sequence(sequence) => {
                    let edges = sequence
                        .events
                        .iter()
                        .filter(|event| {
                            matches!(event, crate::import::mermaid::sequence::Event::Message(_))
                        })
                        .count();
                    (sequence.people.len(), edges)
                }
                crate::diagram::Model::Chart(dsl) => match crate::chart::parse(&dsl) {
                    Ok(chart) => (chart.categories.len(), chart.series.len()),
                    Err(_) => (0, 0),
                },
            }
        }
        Err(err) => {
            warnings.push(err.full());
            (0, 0)
        }
    };
    Some(json!({
        "lang": data.lang.name(),
        "nodes": nodes,
        "edges": edges,
        "warnings": warnings,
    }))
}

fn project(
    draft: &Draft,
    ctx: &Context,
    index: usize,
    projection: Projection,
    include_world: bool,
) -> Value {
    let e = &draft.document.elements[index];
    match projection {
        Projection::Ids => json!(e.id),
        Projection::Brief => brief(ctx, index, e),
        Projection::Full => full_element(draft, e, include_world, ctx.scene_id(index)),
    }
}

/// An oversized full element, cut down to what a script needs to know it exists and fetch it:
/// its brief facts, the fields that were omitted, and how big the whole thing is.
fn trimmed(draft: &Draft, ctx: &Context, index: usize, full: &Value, bytes: usize) -> Value {
    let e = &draft.document.elements[index];
    let mut value = brief(ctx, index, e);
    let Some(map) = value.as_object_mut() else {
        return value;
    };
    map.insert("oversized".into(), json!(true));
    map.insert("bytes".into(), json!(bytes));
    let omitted: Vec<&str> = match full.as_object() {
        Some(full) => full
            .keys()
            .filter(|key| !map.contains_key(key.as_str()))
            .map(String::as_str)
            .collect(),
        None => Vec::new(),
    };
    map.insert("omitted".into(), json!(omitted));
    if !e.points.is_empty() {
        map.insert("points_count".into(), json!(e.points.len()));
    }
    let text_chars = e.code.as_ref().map_or(0, |c| c.text.chars().count())
        + e.markdown.as_ref().map_or(0, |m| m.text.chars().count())
        + e.source.as_ref().map_or(0, |s| s.text.chars().count())
        + crate::source_element::of(e)
            .and_then(|kind| kind.source(e))
            .map_or(0, |text| text.chars().count());
    if text_chars > 0 {
        map.insert("text_chars".into(), json!(text_chars));
    }
    value
}

/// One page of matched elements, and where the next page starts.
pub struct Page {
    pub elements: Vec<Value>,
    pub total: usize,
    pub offset: usize,
    pub limit: usize,
    pub bytes: usize,
    /// Elements that were too big for the byte budget and came whole anyway: {id, bytes}.
    pub oversized: Vec<Value>,
}

impl Page {
    pub fn returned(&self) -> usize {
        self.elements.len()
    }
    pub fn has_more(&self) -> bool {
        self.offset + self.returned() < self.total
    }
    pub fn next_offset(&self) -> Option<usize> {
        self.has_more().then(|| self.offset + self.returned())
    }
    /// The page object of a script query with limit or offset: everything a caller paging by
    /// hand needs, and nothing it does not.
    pub fn to_json(&self, projection: Projection, byte_limit: usize) -> Value {
        json!({
            "elements": self.elements,
            "total": self.total,
            "offset": self.offset,
            "limit": self.limit,
            "returned": self.returned(),
            "next_offset": self.next_offset(),
            "has_more": self.has_more(),
            "bytes": self.bytes,
            "byte_limit": byte_limit,
            "projection": projection.name(),
            "oversized": self.oversized,
        })
    }
}

/// Renders the page of indices at offset: at most limit elements and at most byte_limit
/// serialized bytes, except that a page always carries at least one element, so paging always
/// makes progress. An element too big for the budget alone comes whole and is named in
/// Page.oversized (and marked on itself), unless trim_over is set, as an unbounded script
/// query sets it: then it comes trimmed and marked instead.
#[allow(clippy::too_many_arguments)]
pub fn render_page(
    draft: &Draft,
    ctx: &Context,
    indices: &[usize],
    offset: usize,
    limit: usize,
    projection: Projection,
    include_world: bool,
    byte_limit: usize,
    trim_over: Option<usize>,
) -> Page {
    let total = indices.len();
    let mut elements = Vec::new();
    let mut oversized = Vec::new();
    let mut bytes = 0usize;
    for &index in indices.iter().skip(offset) {
        if elements.len() >= limit {
            break;
        }
        let mut value = project(draft, ctx, index, projection, include_world);
        let size = value.to_string().len();
        if size > byte_limit && !elements.is_empty() {
            break;
        }
        if let Some(cap) = trim_over
            && size > cap
        {
            let kept = trimmed(draft, ctx, index, &value, size);
            oversized.push(json!({"id": draft.document.elements[index].id, "bytes": size}));
            bytes += kept.to_string().len();
            elements.push(kept);
            continue;
        }
        if size > byte_limit {
            oversized.push(json!({"id": draft.document.elements[index].id, "bytes": size}));
            if let Some(map) = value.as_object_mut() {
                map.insert("oversized".into(), json!(true));
            }
            bytes += value.to_string().len();
            elements.push(value);
            continue;
        }
        bytes += size;
        elements.push(value);
    }
    Page {
        elements,
        total,
        offset,
        limit,
        bytes,
        oversized,
    }
}

/// canvas.query(filters) for a script, against the draft as it is now. Without limit or
/// offset it returns every match as one list, paging internally in bounded chunks so no match
/// is lost to a response cap; a single oversized full element is trimmed and marked (never
/// dropped). With either, it returns one page object, for a caller walking a huge canvas.
pub fn script_query(draft: &Draft, args: &Value) -> Result<Value, Problems> {
    let mut problems = Problems::default();
    let spec = parse(args, "query", &mut problems);
    problems.check()?;
    let (ctx, indices) = select(draft, &spec.filters);
    let projection = spec.projection.unwrap_or_default();
    let include_world = projection == Projection::Full;
    if spec.limit.is_some() || spec.offset.is_some() {
        let page = render_page(
            draft,
            &ctx,
            &indices,
            spec.offset.unwrap_or(0),
            spec.limit.unwrap_or(DEFAULT_LIMIT),
            projection,
            include_world,
            PAGE_BYTES,
            None,
        );
        return Ok(page.to_json(projection, PAGE_BYTES));
    }
    let mut all = Vec::new();
    let mut offset = 0;
    loop {
        let page = render_page(
            draft,
            &ctx,
            &indices,
            offset,
            QUERY_CHUNK,
            projection,
            include_world,
            QUERY_CHUNK_BYTES,
            Some(SCRIPT_OVERSIZED),
        );
        if page.returned() == 0 {
            break;
        }
        let next = page.next_offset();
        all.extend(page.elements);
        match next {
            Some(next) => offset = next,
            None => break,
        }
    }
    Ok(json!(all))
}

#[cfg(test)]
mod tests {
    use super::super::testing::{fails, run};
    use super::super::{Draft, Mode, Profile};
    use super::*;
    use crate::scene::{Bindings, Document, Element, MarkdownData, SlideSettings};

    fn rect(d: &mut Document, id: &str, x: f32, y: f32) {
        let mut e = Element::new("rect", x, y);
        e.id = id.into();
        (e.x, e.y, e.w, e.h) = (x, y, 100.0, 60.0);
        d.elements.push(e);
    }

    #[test]
    fn every_filter_and_projection() {
        let mut doc = Document::default();
        doc.meta.slides = Some(SlideSettings {
            show_for: Some(9.0),
            ..SlideSettings::default()
        });
        rect(&mut doc, "a", 10.0, 10.0);
        rect(&mut doc, "b", 500.0, 10.0);
        rect(&mut doc, "c", 510.0, 20.0);
        let mut conn = Element::new("arrow", 0.0, 0.0);
        conn.id = "rel".into();
        conn.bindings = Some(Bindings {
            start_id: Some("a".into()),
            end_id: Some("b".into()),
            ..Bindings::default()
        });
        doc.elements.push(conn);
        let mut d = Draft::new(doc, 0, Profile::Headless, Mode::Diagram);
        d.document_mut().elements[0].label = Some("Pending alpha".into());
        d.document_mut().elements[0].group = Some("todo".into());
        d.document_mut().elements[1].label = Some("Pending beta".into());
        d.document_mut().elements[1].style.fill = "#112233".into();
        d.document_mut().elements[2].label = Some("Done gamma".into());
        d.document_mut().elements[2].hidden = true;
        d.document_mut().elements[2].parent = Some("a".into());
        d.document_mut().elements[2].locked = true;
        let ids = |args: Value| -> Vec<String> {
            let out = script_query(&d, &args).expect("query parses");
            out.as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().or_else(|| v["id"].as_str()).unwrap().to_owned())
                .collect()
        };
        assert_eq!(
            ids(json!({"kind": "rect", "projection": "ids"})),
            ["a", "b", "c"]
        );
        assert_eq!(
            ids(json!({"type": ["rect", "arrow"], "projection": "ids"})),
            ["a", "b", "c", "rel"]
        );
        assert_eq!(
            ids(json!({"label_prefix": "Pending", "projection": "ids"})),
            ["a", "b"]
        );
        assert_eq!(ids(json!({"text": "ALPHA", "projection": "ids"})), ["a"]);
        assert_eq!(ids(json!({"group": "todo", "projection": "ids"})), ["a"]);
        assert_eq!(
            ids(json!({"group": null, "kind": "rect", "projection": "ids"})),
            ["b", "c"]
        );
        assert_eq!(
            ids(json!({"style": {"fill": "#112233"}, "projection": "ids"})),
            ["b"]
        );
        assert_eq!(
            ids(json!({"fill": "#eeebff", "kind": "rect", "projection": "ids"})),
            ["a", "c"]
        );
        assert_eq!(ids(json!({"hidden": true, "projection": "ids"})), ["c"]);
        assert_eq!(ids(json!({"visible": false, "projection": "ids"})), ["c"]);
        assert_eq!(ids(json!({"locked": true, "projection": "ids"})), ["c"]);
        assert_eq!(ids(json!({"parent": "a", "projection": "ids"})), ["c"]);
        assert_eq!(
            ids(json!({"parent": null, "kind": "rect", "projection": "ids"})),
            ["a", "b"]
        );
        // The bound arrow reaches into the region too, so it matches as well.
        assert_eq!(
            ids(json!({"region": [490, 0, 120, 100], "projection": "ids"})),
            ["b", "c", "rel"]
        );
        assert_eq!(
            ids(json!({"inside": [0, 0, 200, 100], "projection": "ids"})),
            ["a"]
        );
        assert_eq!(ids(json!({"bound_to": "b", "projection": "ids"})), ["rel"]);
        assert_eq!(ids(json!({"bound": true, "projection": "ids"})), ["rel"]);
        assert_eq!(
            ids(json!({"bound": false, "kind": "rect", "projection": "ids"})),
            ["a", "b", "c"]
        );
        assert_eq!(
            ids(json!({"related_to": "b", "projection": "ids"})),
            ["rel"]
        );
        assert_eq!(
            ids(json!({"related_to": "a", "projection": "ids"})),
            ["c", "rel"]
        );
        assert_eq!(
            ids(json!({"parent": "ghost", "projection": "ids"})),
            Vec::<String>::new()
        );
        let briefs = script_query(&d, &json!({"kind": "rect", "label_prefix": "Pending"})).unwrap();
        assert_eq!(briefs.as_array().unwrap().len(), 2);
        assert_eq!(briefs[0]["group"], "todo");
        assert_eq!(briefs[0]["style"]["fill"], "#eeebff");
        assert_eq!(briefs[0]["box"], json!([10, 10, 100, 60]));
        let full = script_query(&d, &json!({"kind": "arrow", "projection": "full"})).unwrap();
        assert_eq!(full[0]["bindings"]["end_id"], "b");
        assert!(full[0].get("world").is_some(), "{full}");
        let error = fails(&mut d, "get_state", json!({"query": {"kind": "round"}}));
        assert!(error.contains("query.kind"), "{error}");
        let error = fails(&mut d, "get_state", json!({"query": {"hiden": true}}));
        assert!(error.contains("query.hiden"), "{error}");
        let error = fails(
            &mut d,
            "get_state",
            json!({"query": {"hidden": true, "visible": true}}),
        );
        assert!(error.contains("contradicts"), "{error}");
    }

    #[test]
    fn scene_filters_use_the_scenes_membership() {
        let mut d = Draft::new(Document::default(), 0, Profile::Headless, Mode::Draw);
        run(
            &mut d,
            "shapes",
            json!({"shapes": [
                {"id": "in_a", "kind": "rect", "at": [20, 20], "box": [60, 40]},
                {"id": "in_b", "kind": "rect", "at": [420, 20], "box": [60, 40]},
                {"id": "loose", "kind": "rect", "at": [900, 600], "box": [60, 40]},
            ]}),
        );
        run(
            &mut d,
            "scenes",
            json!({"set": [
                {"id": "sa", "at": [0, 0], "box": [300, 200], "label": "A"},
                {"id": "sb", "at": [400, 0], "box": [300, 200], "label": "B"},
            ]}),
        );
        let ids = |args: Value| -> Vec<String> {
            script_query(&d, &args)
                .unwrap()
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().or_else(|| v["id"].as_str()).unwrap().to_owned())
                .collect()
        };
        assert_eq!(ids(json!({"scene": "sa", "projection": "ids"})), ["in_a"]);
        assert_eq!(ids(json!({"scene": 2, "projection": "ids"})), ["in_b"]);
        assert_eq!(
            ids(json!({"scene": "none", "kind": "rect", "projection": "ids"})),
            ["loose"]
        );
        assert_eq!(
            ids(json!({"scene": null, "kind": "rect", "projection": "ids"})),
            ["loose"]
        );
        let briefs = script_query(&d, &json!({"scene": "sa"})).unwrap();
        assert_eq!(briefs[0]["scene_id"], "sa");
    }

    #[test]
    fn paging_reaches_every_match_and_an_oversized_element_does_not_stall_it() {
        let mut doc = Document::default();
        for i in 0..30 {
            rect(&mut doc, &format!("r{i}"), i as f32 * 10.0, 0.0);
        }
        let mut big = Element::new("markdown", 0.0, 0.0);
        big.id = "big".into();
        (big.x, big.y, big.w, big.h) = (0.0, 500.0, 400.0, 300.0);
        big.markdown = Some(MarkdownData {
            text: "x".repeat(150_000),
            plain: false,
        });
        doc.elements.insert(15, big);
        let mut after = Element::new("rect", 0.0, 600.0);
        after.id = "after".into();
        doc.elements.push(after);
        let d = Draft::new(doc, 0, Profile::Headless, Mode::Draw);
        let mut seen: Vec<String> = Vec::new();
        let mut offset = 0usize;
        loop {
            let page = script_query(
                &d,
                &json!({"kind": ["rect", "markdown"], "limit": 16, "offset": offset, "projection": "full"}),
            )
            .unwrap();
            assert_eq!(page["total"], 32, "{page}");
            for e in page["elements"].as_array().unwrap() {
                seen.push(e["id"].as_str().unwrap().to_owned());
                if e["id"] == "big" {
                    assert_eq!(e["oversized"], true, "{e}");
                    assert!(
                        page["oversized"][0]["bytes"].as_u64().unwrap() > PAGE_BYTES as u64,
                        "{page}"
                    );
                }
            }
            match page["next_offset"].as_u64() {
                Some(next) => offset = next as usize,
                None => break,
            }
        }
        assert_eq!(seen.len(), 32, "{seen:?}");
        assert_eq!(seen.last().unwrap(), "after");
        assert_eq!(seen.iter().filter(|id| *id == "big").count(), 1);
        let all = script_query(&d, &json!({"kind": "markdown", "projection": "full"})).unwrap();
        assert_eq!(all.as_array().unwrap().len(), 1);
        assert_eq!(all[0]["oversized"], true);
        assert!(
            all[0]["bytes"].as_u64().unwrap() > SCRIPT_OVERSIZED as u64,
            "{all}"
        );
        assert!(all[0]["omitted"].to_string().contains("markdown"), "{all}");
        assert_eq!(all[0]["text_chars"], 150_000);
    }
}
