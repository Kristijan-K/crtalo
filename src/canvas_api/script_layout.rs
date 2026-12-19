//! Pure layout helpers for PsychoScript programs: 'layout.stack', 'layout.wrap',
//! 'layout.flow', 'layout.tree', 'layout.graph', 'layout.radial', 'layout.fit',
//! 'layout.distribute', 'layout.measureText', 'layout.avoidCollisions' and
//! 'layout.routeOrthogonal' (docs/features/jshelpers.md).
//!
//! One Rust implementation serves both script engines, so a program gets the same
//! answer from either: the Rust engine calls 'compute' on its worker thread, and the
//! TypeScript engine forwards each call to Crtalo (script_ts.rs answers 'layout'
//! calls through the same Progress), which also calls 'compute'. The graph helpers
//! reuse the native auto-layout engine in 'super::auto_layout'; 'measureText' uses
//! the renderer's own text measurement ('crate::render::text'), never an estimate.
//!
//! These helpers are pure: they draw nothing, spend no tool call, and only 'canvas.*'
//! reaches the drawing ('canvas.auto_layout' is the MCP auto-layout tool itself).

use super::auto_layout::{
    Direction, EdgeSpec, LayoutKind, LayoutOptions, NodeSpec, Rect, avoid_collisions, layout_nodes,
    route_orthogonal,
};
use crate::render::text::{LINE, Type, advance, wrap};
use crate::scene::Font;
use serde_json::{Map, Value, json};

/// The helpers computed here. The TypeScript engine forwards calls with these names
/// ('forwardedLayout' in script-engine/src/layout.ts must match).
pub const NAMES: &[&str] = &[
    "stack",
    "wrap",
    "flow",
    "tree",
    "graph",
    "radial",
    "fit",
    "distribute",
    "measureText",
    "avoidCollisions",
    "routeOrthogonal",
];

/// The size a graph node gets when it brings none: the card most diagrams draw.
const DEFAULT_NODE: [f64; 2] = [160.0, 80.0];
/// The gap a graph helper uses when none is given, as the auto-layout tool does.
const DEFAULT_GRAPH_GAP: f64 = 48.0;
/// The most entries a list argument may hold; a program string bounds it anyway.
const MAX_ENTRIES: usize = 5_000;
/// The most characters 'measureText' measures, as the renderer's wrapper accepts.
const MAX_TEXT_CHARS: usize = 8_192;
/// The font size a label gets when none is given ('geometry::font_size').
const DEFAULT_FONT_SIZE: f64 = 14.0;
/// The weight a shape label is set in ('render::text::height_needed').
const DEFAULT_WEIGHT: f64 = 550.0;

/// Computes one helper from its JSON arguments. Both forms work where they are natural:
/// the usual single options object, and positional forms such as
/// 'layout.graph(nodes, edges, options)' or 'layout.measureText("text", options)'.
/// Errors are bare messages (no 'layout.<name>:' prefix); the engines add it, so both
/// report the same TypeError.
pub(crate) fn compute(name: &str, args: &[Value]) -> Result<Value, String> {
    match name {
        "stack" => stack(args),
        "wrap" => wrap_layout(args),
        "flow" => graph_like(LayoutKind::Flow, args),
        "tree" => graph_like(LayoutKind::Tree, args),
        "graph" => graph_like(LayoutKind::Graph, args),
        "radial" => graph_like(LayoutKind::Radial, args),
        "fit" => fit(args),
        "distribute" => distribute(args),
        "measureText" => measure_text(args),
        "avoidCollisions" => avoid(args),
        "routeOrthogonal" => route(args),
        other => Err(format!("unknown layout helper {other}")),
    }
}

/// A finite number, or the reason it is not.
fn num(value: &Value, what: &str) -> Result<f64, String> {
    value
        .as_f64()
        .filter(|n| n.is_finite())
        .ok_or_else(|| format!("{what} must be a number"))
}

/// A pair of numbers, '[a, b]'.
fn pair(value: &Value, what: &str) -> Result<[f64; 2], String> {
    match value {
        Value::Array(items) if items.len() == 2 => {
            Ok([num(&items[0], what)?, num(&items[1], what)?])
        }
        _ => Err(format!("{what} must be [a, b]")),
    }
}

/// The first present, non-null value under any of 'keys'.
fn get<'a>(map: &'a Map<String, Value>, keys: &[&str]) -> Option<&'a Value> {
    keys.iter()
        .filter_map(|k| map.get(*k))
        .find(|v| !v.is_null())
}

/// An options object from a single object argument; absent and null are '{}'.
fn object_arg(args: &[Value]) -> Result<Map<String, Value>, String> {
    match args {
        [] => Ok(Map::new()),
        [Value::Object(map)] => Ok(map.clone()),
        [Value::Null] => Ok(Map::new()),
        _ => Err("the argument must be an object".into()),
    }
}

/// The options object, or one built from positional leading arguments by 'build'.
fn object_form(
    args: &[Value],
    build: impl Fn(&[Value]) -> Option<Map<String, Value>>,
) -> Result<Map<String, Value>, String> {
    if let Some(map) = build(args) {
        return Ok(map);
    }
    object_arg(args)
}

/// A pair argument under 'keys', or 'default' when absent.
fn pair_at(
    map: &Map<String, Value>,
    keys: &[&str],
    default: Option<[f64; 2]>,
) -> Result<[f64; 2], String> {
    match get(map, keys) {
        None => default.ok_or_else(|| format!("{} is required", keys[0])),
        Some(value) => pair(value, keys[0]),
    }
}

/// The gap pair: 'gap' as a number for both axes or '[gx, gy]', with 'h_gap'/'gap_x'
/// and 'v_gap'/'gap_y' overriding one axis. 'default' stands when no gap is given.
fn gap_of(map: &Map<String, Value>, default: [f64; 2]) -> Result<[f64; 2], String> {
    let mut gap = match get(map, &["gap"]) {
        None => default,
        Some(Value::Array(_)) => pair(get(map, &["gap"]).expect("gap"), "gap")?,
        Some(single) => {
            let g = num(single, "gap")?;
            [g, g]
        }
    };
    if let Some(v) = get(map, &["h_gap", "gap_x"]) {
        gap[0] = num(v, "gap")?;
    }
    if let Some(v) = get(map, &["v_gap", "gap_y"]) {
        gap[1] = num(v, "gap")?;
    }
    Ok(gap)
}

/// A rank direction from 'direction'/'dir'/'axis', or 'default' when absent. The
/// auto-layout spellings work, plus 'vertical'/'horizontal' and 'down'/'up'/'left'/'right'.
fn direction_of(
    map: &Map<String, Value>,
    default: Option<Direction>,
) -> Result<Option<Direction>, String> {
    let Some(value) = get(map, &["direction", "dir", "axis"]) else {
        return Ok(default);
    };
    let Some(text) = value.as_str() else {
        return Err("direction must be tb, lr, rl or bt".into());
    };
    parse_direction(text)
        .map(Some)
        .ok_or_else(|| "direction must be tb, lr, rl or bt".to_owned())
}

fn parse_direction(text: &str) -> Option<Direction> {
    match text.to_ascii_lowercase().as_str() {
        "tb" | "top-down" | "topdown" | "vertical" | "down" => Some(Direction::TopDown),
        "lr" | "left-right" | "leftright" | "horizontal" | "right" => Some(Direction::LeftRight),
        "rl" | "right-to-left" | "righttoleft" | "rtl" | "left" => Some(Direction::RightLeft),
        "bt" | "bottom-up" | "bottomup" | "up" => Some(Direction::BottomUp),
        _ => None,
    }
}

/// One slot as a program sees it: '{at: [x, y], box: [w, h]}'.
fn slot(x: f64, y: f64, w: f64, h: f64) -> Value {
    json!({"at": [x, y], "box": [w, h]})
}

/// The sizes for stack, wrap and distribute: 'sizes' (or 'items') as '[w, h]' pairs or
/// '{box}'/'{size}'/'{w, h}' objects, or a uniform 'count' with 'size'.
fn sizes_from(map: &Map<String, Value>) -> Result<Vec<[f64; 2]>, String> {
    let list = if let Some(value) = get(map, &["sizes"]) {
        value
            .as_array()
            .ok_or("sizes must be a list of [w, h]")?
            .iter()
            .map(|item| pair(item, "sizes"))
            .collect::<Result<Vec<_>, _>>()?
    } else if let Some(value) = get(map, &["items"]) {
        let items = value.as_array().ok_or("items must be a list")?;
        let mut out = Vec::with_capacity(items.len());
        for item in items {
            let size = match item {
                Value::Array(_) => pair(item, "items")?,
                Value::Object(obj) => size_of_object(obj, "items")?,
                _ => return Err("items must be a list of [w, h] or {box: [w, h]}".into()),
            };
            out.push(size);
        }
        out
    } else if get(map, &["count"]).is_some() {
        let n = num(get(map, &["count"]).expect("count"), "count")?;
        if n.fract() != 0.0 || !(1.0..=1000.0).contains(&n) {
            return Err("count must be a whole number from 1 to 1000".into());
        }
        let size = pair_at(map, &["size", "box"], None)?;
        vec![size; n as usize]
    } else {
        return Err("sizes is required".into());
    };
    if list.is_empty() {
        return Err("sizes must not be empty".into());
    }
    if list.len() > MAX_ENTRIES {
        return Err("sizes has too many entries".into());
    }
    if list.iter().any(|[w, h]| *w < 0.0 || *h < 0.0) {
        return Err("size must not be negative".into());
    }
    Ok(list)
}

/// The '[w, h]' an object item carries: 'box' or 'size', or 'w'/'width' with 'h'/'height'.
fn size_of_object(map: &Map<String, Value>, what: &str) -> Result<[f64; 2], String> {
    if let Some(value) = get(map, &["box", "size"]) {
        return pair(value, what);
    }
    let w = get(map, &["w", "width"]);
    let h = get(map, &["h", "height"]);
    match (w, h) {
        (Some(w), Some(h)) => Ok([num(w, what)?, num(h, what)?]),
        _ => Err(format!("{what} must be [a, b]")),
    }
}

/// 'layout.stack': the sizes one after another along 'direction' (top-down by default),
/// from 'at', with 'gap' between neighbours. Returns one slot per size, in order.
fn stack(args: &[Value]) -> Result<Value, String> {
    let map = object_form(args, |args| match args {
        [Value::Array(sizes)] => Some(
            [("sizes".to_owned(), Value::Array(sizes.clone()))]
                .into_iter()
                .collect(),
        ),
        _ => None,
    })?;
    let sizes = sizes_from(&map)?;
    let [x, y] = pair_at(&map, &["at", "origin"], Some([0.0, 0.0]))?;
    let [gx, gy] = gap_of(&map, [0.0, 0.0])?;
    let dir = direction_of(&map, Some(Direction::TopDown))?.expect("a default");
    let horizontal = matches!(dir, Direction::LeftRight | Direction::RightLeft);
    let mirrored = matches!(dir, Direction::RightLeft | Direction::BottomUp);
    let mut slots = Vec::with_capacity(sizes.len());
    if horizontal {
        let total: f64 = sizes.iter().map(|s| s[0]).sum::<f64>() + gx * (sizes.len() - 1) as f64;
        let mut cursor = if mirrored { x + total } else { x };
        for [w, h] in sizes {
            if mirrored {
                cursor -= w;
            }
            slots.push(slot(cursor, y, w, h));
            if mirrored {
                cursor -= gx;
            } else {
                cursor += w + gx;
            }
        }
    } else {
        let total: f64 = sizes.iter().map(|s| s[1]).sum::<f64>() + gy * (sizes.len() - 1) as f64;
        let mut cursor = if mirrored { y + total } else { y };
        for [w, h] in sizes {
            if mirrored {
                cursor -= h;
            }
            slots.push(slot(x, cursor, w, h));
            if mirrored {
                cursor -= gy;
            } else {
                cursor += h + gy;
            }
        }
    }
    Ok(Value::Array(slots))
}

/// 'layout.wrap': the sizes packed left to right into rows no wider than 'width'
/// (or 'columns' columns of the widest size), each row as tall as its tallest item,
/// from 'at', with 'gap' between neighbours. Returns one slot per size, in order.
fn wrap_layout(args: &[Value]) -> Result<Value, String> {
    let map = object_form(args, |args| match args {
        [Value::Array(sizes)] => Some(
            [("sizes".to_owned(), Value::Array(sizes.clone()))]
                .into_iter()
                .collect(),
        ),
        _ => None,
    })?;
    let sizes = sizes_from(&map)?;
    let [x, y] = pair_at(&map, &["at", "origin"], Some([0.0, 0.0]))?;
    let [gx, gy] = gap_of(&map, [0.0, 0.0])?;
    let width = match get(&map, &["width", "max_width", "maxWidth"]) {
        Some(value) => {
            let w = num(value, "width")?;
            if w <= 0.0 {
                return Err("width must be positive".into());
            }
            w
        }
        None => match get(&map, &["columns", "cols"]) {
            Some(value) => {
                let cols = num(value, "columns")?;
                if cols.fract() != 0.0 || !(1.0..=1000.0).contains(&cols) {
                    return Err("columns must be a whole number from 1 to 1000".into());
                }
                let widest = sizes.iter().map(|s| s[0]).fold(0.0_f64, f64::max);
                let cols = cols.min(sizes.len() as f64);
                widest * cols + gx * (cols - 1.0).max(0.0)
            }
            None => return Err("width is required".into()),
        },
    };
    let mut slots = Vec::with_capacity(sizes.len());
    let (mut cx, mut cy, mut row_h, mut in_row) = (x, y, 0.0_f64, 0_usize);
    for [w, h] in sizes {
        if in_row > 0 && cx - x + w > width + 0.01 {
            cy += row_h + gy;
            cx = x;
            row_h = 0.0;
            in_row = 0;
        }
        slots.push(slot(cx, cy, w, h));
        cx += w + gx;
        row_h = row_h.max(h);
        in_row += 1;
    }
    Ok(Value::Array(slots))
}

/// 'layout.fit': one box scaled into the 'in' rectangle and centred there. 'mode' is
/// 'contain' (the whole box inside, aspect kept; the default), 'cover' (the rectangle
/// covered, aspect kept) or 'stretch' (exactly the rectangle). Returns one slot.
fn fit(args: &[Value]) -> Result<Value, String> {
    let map = object_arg(args)?;
    let [bw, bh] = pair_at(&map, &["box", "size"], None)?;
    if bw < 0.0 || bh < 0.0 {
        return Err("size must not be negative".into());
    }
    let rect = match get(&map, &["in", "area", "rect"]) {
        Some(Value::Array(items)) if items.len() == 4 => [
            num(&items[0], "in")?,
            num(&items[1], "in")?,
            num(&items[2], "in")?,
            num(&items[3], "in")?,
        ],
        _ => return Err("in must be [x, y, w, h]".into()),
    };
    let [ax, ay, aw, ah] = rect;
    if aw < 0.0 || ah < 0.0 {
        return Err("in must be [x, y, w, h]".into());
    }
    let mode = match get(&map, &["mode"]) {
        None => "contain",
        Some(Value::String(text)) => text.as_str(),
        Some(_) => "",
    };
    let (bw, bh) = match mode {
        "contain" | "cover" => {
            if bw <= 0.0 || bh <= 0.0 {
                return Err("box must be positive to fit".into());
            }
            let scale = if mode == "contain" {
                (aw / bw).min(ah / bh)
            } else {
                (aw / bw).max(ah / bh)
            };
            (bw * scale, bh * scale)
        }
        "stretch" | "fill" => (aw, ah),
        _ => return Err("mode must be contain, cover or stretch".into()),
    };
    Ok(slot(ax + (aw - bw) / 2.0, ay + (ah - bh) / 2.0, bw, bh))
}

/// 'layout.distribute': the sizes spread evenly along 'direction' (horizontal by
/// default) inside 'in' (or 'length' from 'at'), first at the start and last at the
/// end with equal gaps between, never closer than 'gap'. Returns one slot per size.
fn distribute(args: &[Value]) -> Result<Value, String> {
    let map = object_arg(args)?;
    let sizes = sizes_from(&map)?;
    let dir = direction_of(&map, Some(Direction::LeftRight))?.expect("a default");
    let horizontal = matches!(dir, Direction::LeftRight | Direction::RightLeft);
    let mirrored = matches!(dir, Direction::RightLeft | Direction::BottomUp);
    let rect = match get(&map, &["in", "area", "rect"]) {
        Some(Value::Array(items)) if items.len() == 4 => Some([
            num(&items[0], "in")?,
            num(&items[1], "in")?,
            num(&items[2], "in")?,
            num(&items[3], "in")?,
        ]),
        Some(_) => return Err("in must be [x, y, w, h]".into()),
        None => None,
    };
    if let Some(r) = rect
        && (r[2] < 0.0 || r[3] < 0.0)
    {
        return Err("in must be [x, y, w, h]".into());
    }
    let at = pair_at(
        &map,
        &["at", "origin"],
        Some(rect.map_or([0.0, 0.0], |r| [r[0], r[1]])),
    )?;
    let (start, extent) = if let Some(r) = rect {
        if horizontal {
            (at[0], r[2])
        } else {
            (at[1], r[3])
        }
    } else if let Some(value) = get(&map, &["length", "span", "total"]) {
        (
            if horizontal { at[0] } else { at[1] },
            num(value, "length")?,
        )
    } else if horizontal {
        match get(&map, &["width", "max_width", "maxWidth"]) {
            Some(value) => (at[0], num(value, "width")?),
            None => (at[0], f64::NAN),
        }
    } else {
        match get(&map, &["height"]) {
            Some(value) => (at[1], num(value, "height")?),
            None => (at[1], f64::NAN),
        }
    };
    if !extent.is_finite() {
        return Err("in [x, y, w, h] or length is required".into());
    }
    if extent < 0.0 {
        return Err("length must not be negative".into());
    }
    let gap = gap_of(&map, [0.0, 0.0])?;
    let min_gap = if horizontal { gap[0] } else { gap[1] };
    let axis = |s: [f64; 2]| if horizontal { s[0] } else { s[1] };
    let total: f64 = sizes.iter().map(|&s| axis(s)).sum();
    let between = if sizes.len() > 1 {
        ((extent - total) / (sizes.len() - 1) as f64).max(min_gap)
    } else {
        0.0
    };
    let mut slots = Vec::with_capacity(sizes.len());
    let mut cursor = start;
    for [w, h] in sizes {
        let along = axis([w, h]);
        let here = if mirrored {
            start + extent - (cursor - start) - along
        } else {
            cursor
        };
        slots.push(if horizontal {
            slot(here, at[1], w, h)
        } else {
            slot(at[0], here, w, h)
        });
        cursor += along + between;
    }
    Ok(Value::Array(slots))
}

/// The nodes for a graph helper: 'id' strings or objects with 'id' (or 'name'), a
/// 'size'/'box' or 'w'/'h' (default [160, 80]), an optional 'lane', and a fixed place
/// from 'fixed_at' or 'fixed: true' with 'at'.
fn nodes_from(map: &Map<String, Value>) -> Result<Vec<NodeSpec>, String> {
    let Some(value) = get(map, &["nodes", "items"]) else {
        return Err("nodes is required".into());
    };
    let items = value.as_array().ok_or("nodes must be a list")?;
    if items.len() > MAX_ENTRIES {
        return Err("nodes has too many entries".into());
    }
    let mut nodes = Vec::with_capacity(items.len());
    for (i, item) in items.iter().enumerate() {
        let node = match item {
            Value::String(id) if !id.is_empty() => {
                NodeSpec::new(id.clone(), DEFAULT_NODE[0] as f32, DEFAULT_NODE[1] as f32)
            }
            Value::String(_) => return Err(format!("nodes[{i}] must have an id")),
            Value::Object(obj) => {
                let id = get(obj, &["id", "name"])
                    .and_then(Value::as_str)
                    .filter(|id| !id.is_empty())
                    .ok_or_else(|| format!("nodes[{i}] must have an id"))?
                    .to_owned();
                let has_size = get(obj, &["size", "box"]).is_some();
                let has_wh =
                    get(obj, &["w", "width"]).is_some() && get(obj, &["h", "height"]).is_some();
                let [w, h] = if has_size {
                    pair(get(obj, &["box", "size"]).expect("size"), "size")?
                } else if has_wh {
                    [
                        num(get(obj, &["w", "width"]).expect("w"), "size")?,
                        num(get(obj, &["h", "height"]).expect("h"), "size")?,
                    ]
                } else {
                    DEFAULT_NODE
                };
                if w < 0.0 || h < 0.0 {
                    return Err("size must not be negative".into());
                }
                let fixed = match get(obj, &["fixed_at", "fixedAt"]) {
                    Some(value) => Some(pair(value, "fixed_at")?),
                    None if get(obj, &["fixed"]).and_then(Value::as_bool) == Some(true)
                        || get(obj, &["locked"]).and_then(Value::as_bool) == Some(true) =>
                    {
                        match get(obj, &["at", "origin"]) {
                            Some(value) => Some(pair(value, "at")?),
                            None => None,
                        }
                    }
                    None => None,
                };
                match (get(obj, &["lane"]).and_then(Value::as_str), fixed) {
                    (_, Some([fx, fy])) => {
                        NodeSpec::fixed_at(id, w as f32, h as f32, [fx as f32, fy as f32])
                    }
                    (Some(lane), None) => {
                        NodeSpec::in_lane(id, w as f32, h as f32, lane.to_owned())
                    }
                    _ => NodeSpec::new(id, w as f32, h as f32),
                }
            }
            _ => {
                return Err(format!(
                    "nodes[{i}] must be a string id or an object with id"
                ));
            }
        };
        nodes.push(node);
    }
    Ok(nodes)
}

/// The edges for a graph helper: '[from, to]' pairs or '{from, to}' objects
/// ('source'/'target' and 'start'/'end' spell the ends too).
fn edges_from(map: &Map<String, Value>) -> Result<Vec<EdgeSpec>, String> {
    let list = match get(map, &["edges", "links"]) {
        None => return Ok(Vec::new()),
        Some(value) => value.as_array().ok_or("edges must be a list")?,
    };
    if list.len() > 2 * MAX_ENTRIES {
        return Err("edges has too many entries".into());
    }
    let mut edges = Vec::with_capacity(list.len());
    for (i, item) in list.iter().enumerate() {
        let bad = || format!("edges[{i}] must be [from, to] or {{from, to}}");
        let edge = match item {
            Value::Array(pair_items) if pair_items.len() == 2 => {
                let from = pair_items[0].as_str().filter(|s| !s.is_empty());
                let to = pair_items[1].as_str().filter(|s| !s.is_empty());
                match (from, to) {
                    (Some(from), Some(to)) => EdgeSpec::new(from.to_owned(), to.to_owned()),
                    _ => return Err(bad()),
                }
            }
            Value::Object(obj) => {
                let from = get(obj, &["from", "source", "start"]).and_then(Value::as_str);
                let to = get(obj, &["to", "target", "end"]).and_then(Value::as_str);
                match (from, to) {
                    (Some(from), Some(to)) => EdgeSpec::new(from.to_owned(), to.to_owned()),
                    _ => return Err(bad()),
                }
            }
            _ => return Err(bad()),
        };
        edges.push(edge);
    }
    Ok(edges)
}

/// The options object for a graph helper: 'graph(nodes, edges, options)' positionally,
/// or the single options object.
fn graph_object(args: &[Value]) -> Option<Map<String, Value>> {
    let mut map = Map::new();
    match args.first() {
        Some(Value::Array(nodes)) => {
            map.insert("nodes".to_owned(), Value::Array(nodes.clone()));
        }
        _ => return None,
    }
    match args.get(1) {
        None | Some(Value::Null) => {}
        Some(Value::Array(edges)) => {
            map.insert("edges".to_owned(), Value::Array(edges.clone()));
        }
        Some(Value::Object(obj)) if get(obj, &["from", "source", "start"]).is_some() => {
            map.insert("edges".to_owned(), json!([Value::Object(obj.clone())]));
        }
        Some(Value::Object(obj)) => {
            for (k, v) in obj {
                map.insert(k.clone(), v.clone());
            }
            map.insert(
                "nodes".to_owned(),
                Value::Array(args[0].as_array().expect("nodes").clone()),
            );
        }
        Some(_) => return None,
    }
    match args.get(2) {
        None => {}
        Some(Value::Object(opts)) => {
            for (k, v) in opts {
                map.entry(k.clone()).or_insert_with(|| v.clone());
            }
        }
        Some(_) => return None,
    }
    if args.len() > 3 {
        return None;
    }
    Some(map)
}

/// 'layout.flow', 'layout.tree', 'layout.graph' and 'layout.radial': the native
/// auto-layout engines over plain nodes and edges. Returns '{kind, direction, slots,
/// positions, bounds, backEdges, warnings}'; each slot is '{id, at, box}' in node
/// order, ready to spread into a 'canvas.shapes' item.
fn graph_like(kind: LayoutKind, args: &[Value]) -> Result<Value, String> {
    let map = object_form(args, graph_object)?;
    let nodes = nodes_from(&map)?;
    let edges = edges_from(&map)?;
    let [gx, gy] = gap_of(&map, [DEFAULT_GRAPH_GAP, DEFAULT_GRAPH_GAP])?;
    let rect = match get(&map, &["in", "area", "rect"]) {
        Some(Value::Array(items)) if items.len() == 4 => Some([
            num(&items[0], "in")? as f32,
            num(&items[1], "in")? as f32,
            num(&items[2], "in")? as f32,
            num(&items[3], "in")? as f32,
        ]),
        Some(_) => return Err("in must be [x, y, w, h]".into()),
        None => None,
    };
    let origin = match get(&map, &["at", "origin"]) {
        Some(value) => {
            let [x, y] = pair(value, "at")?;
            Some([x as f32, y as f32])
        }
        None => rect.map(|r| [r[0], r[1]]),
    };
    let width = match get(&map, &["width", "max_width", "maxWidth"]) {
        Some(value) => {
            let w = num(value, "width")?;
            if w <= 0.0 {
                return Err("width must be positive".into());
            }
            Some(w as f32)
        }
        None => rect.map(|r| r[2]).filter(|w| *w > 0.0),
    };
    let columns = match get(&map, &["columns", "cols"]) {
        Some(value) => {
            let cols = num(value, "columns")?;
            if cols.fract() != 0.0 || !(1.0..=1000.0).contains(&cols) {
                return Err("columns must be a whole number from 1 to 1000".into());
            }
            Some(cols as usize)
        }
        None => None,
    };
    let root = get(&map, &["root", "center", "centre"])
        .and_then(Value::as_str)
        .map(str::to_owned);
    let opts = LayoutOptions {
        kind,
        direction: direction_of(&map, None)?,
        h_gap: gx as f32,
        v_gap: gy as f32,
        columns,
        origin,
        width,
        root,
        lane_order: Vec::new(),
        route_connectors: true,
    };
    let result = layout_nodes(&nodes, &edges, &opts);
    let mut size_of: std::collections::BTreeMap<&str, [f32; 2]> = std::collections::BTreeMap::new();
    for node in &nodes {
        size_of.entry(node.id.as_str()).or_insert(node.size);
    }
    let mut slots = Vec::with_capacity(result.placed.len());
    let mut positions = Map::new();
    for placed in &result.placed {
        let [w, h] = size_of
            .get(placed.id.as_str())
            .copied()
            .unwrap_or([0.0, 0.0]);
        slots.push(json!({
            "id": placed.id,
            "at": [placed.at[0], placed.at[1]],
            "box": [w, h],
        }));
        positions.insert(placed.id.clone(), json!([placed.at[0], placed.at[1]]));
    }
    Ok(json!({
        "kind": kind.name(),
        "direction": opts.resolved_direction(kind).name(),
        "slots": slots,
        "positions": Value::Object(positions),
        "bounds": result.bounds,
        "backEdges": result
            .back_edges
            .iter()
            .map(|e| json!({"from": e.from, "to": e.to}))
            .collect::<Vec<_>>(),
        "warnings": result.warnings,
    }))
}

/// One rectangle as '[x, y, w, h]': an array, a slot '{at, box}', or '{x, y, w, h}'.
fn rect_of(value: &Value, what: &str) -> Result<Rect, String> {
    let bad = || format!("{what} must be [x, y, w, h] or {{at, box}}");
    let rect = match value {
        Value::Array(items) if items.len() == 4 => [
            num(&items[0], what)? as f32,
            num(&items[1], what)? as f32,
            num(&items[2], what)? as f32,
            num(&items[3], what)? as f32,
        ],
        Value::Object(obj) => {
            if get(obj, &["at"]).is_some() && get(obj, &["box"]).is_some() {
                let [x, y] = pair(get(obj, &["at"]).expect("at"), what)?;
                let [w, h] = pair(get(obj, &["box"]).expect("box"), what)?;
                [x as f32, y as f32, w as f32, h as f32]
            } else {
                let x = get(obj, &["x"]).ok_or_else(bad)?;
                let y = get(obj, &["y"]).ok_or_else(bad)?;
                let w = get(obj, &["w", "width"]).ok_or_else(bad)?;
                let h = get(obj, &["h", "height"]).ok_or_else(bad)?;
                [
                    num(x, what)? as f32,
                    num(y, what)? as f32,
                    num(w, what)? as f32,
                    num(h, what)? as f32,
                ]
            }
        }
        _ => return Err(bad()),
    };
    if rect[2] < 0.0 || rect[3] < 0.0 {
        return Err(bad());
    }
    Ok(rect)
}

/// The rects of 'avoidCollisions'/'routeOrthogonal', keeping each rect's own form so
/// the answer can hand it back in the same shape.
fn rects_from(value: &Value, what: &str) -> Result<Vec<(Rect, Value)>, String> {
    let items = value
        .as_array()
        .ok_or_else(|| format!("{what} must be a list"))?;
    if items.len() > MAX_ENTRIES {
        return Err(format!("{what} has too many entries"));
    }
    items
        .iter()
        .enumerate()
        .map(|(i, item)| Ok((rect_of(item, &format!("{what}[{i}]"))?, item.clone())))
        .collect()
}

/// Rebuilds one rect in the form it arrived in: arrays stay arrays, slot objects keep
/// their other fields ('id' and friends) with a fresh 'at'/'box'.
fn rect_value(form: &Value, rect: Rect) -> Value {
    match form {
        Value::Object(obj) if get(obj, &["at"]).is_some() => {
            let mut out = obj.clone();
            out.insert("at".to_owned(), json!([rect[0], rect[1]]));
            out.insert("box".to_owned(), json!([rect[2], rect[3]]));
            Value::Object(out)
        }
        Value::Object(obj) if get(obj, &["x"]).is_some() => {
            let mut out = obj.clone();
            out.insert("x".to_owned(), json!(rect[0]));
            out.insert("y".to_owned(), json!(rect[1]));
            if get(obj, &["w"]).is_some() {
                out.insert("w".to_owned(), json!(rect[2]));
            }
            if get(obj, &["width"]).is_some() {
                out.insert("width".to_owned(), json!(rect[2]));
            }
            if get(obj, &["h"]).is_some() {
                out.insert("h".to_owned(), json!(rect[3]));
            }
            if get(obj, &["height"]).is_some() {
                out.insert("height".to_owned(), json!(rect[3]));
            }
            Value::Object(out)
        }
        _ => json!([rect[0], rect[1], rect[2], rect[3]]),
    }
}

/// 'layout.avoidCollisions({rects, obstacles, gap})', also '(rects, obstacles, gap)':
/// each rect, in order, pushed straight down past anything it overlaps (obstacles and
/// rects already placed), plus 'gap'. Clean input comes back unchanged. Rects may be
/// '[x, y, w, h]' arrays or '{at, box}' slots; the answer keeps each rect's form.
fn avoid(args: &[Value]) -> Result<Value, String> {
    let map = object_form(args, |args| {
        let mut map = Map::new();
        match args {
            [Value::Array(rects)] => {
                map.insert("rects".to_owned(), Value::Array(rects.clone()));
                Some(map)
            }
            [Value::Array(rects), rest @ ..] => {
                map.insert("rects".to_owned(), Value::Array(rects.clone()));
                match rest {
                    [Value::Array(obstacles)] => {
                        map.insert("obstacles".to_owned(), Value::Array(obstacles.clone()));
                    }
                    [Value::Array(obstacles), Value::Number(gap)] => {
                        map.insert("obstacles".to_owned(), Value::Array(obstacles.clone()));
                        map.insert("gap".to_owned(), Value::Number(gap.clone()));
                    }
                    [Value::Array(obstacles), Value::Object(opts)] => {
                        map.insert("obstacles".to_owned(), Value::Array(obstacles.clone()));
                        for (k, v) in opts {
                            map.entry(k.clone()).or_insert_with(|| v.clone());
                        }
                    }
                    [Value::Object(opts)] => {
                        for (k, v) in opts {
                            map.entry(k.clone()).or_insert_with(|| v.clone());
                        }
                    }
                    [Value::Null] | [] => {}
                    [Value::Null, Value::Number(gap)] => {
                        map.insert("gap".to_owned(), Value::Number(gap.clone()));
                    }
                    _ => return None,
                }
                Some(map)
            }
            _ => None,
        }
    })?;
    let Some(rects_value) = get(&map, &["rects", "items"]).cloned() else {
        return Err("rects is required".into());
    };
    let rects = rects_from(&rects_value, "rects")?;
    let obstacles = match get(&map, &["obstacles", "blockers"]) {
        Some(value) => rects_from(value, "obstacles")?
            .into_iter()
            .map(|(rect, _)| rect)
            .collect::<Vec<_>>(),
        None => Vec::new(),
    };
    let gap = match get(&map, &["gap", "push_gap"]) {
        Some(value) => num(value, "gap")? as f32,
        None => 0.0,
    };
    let input: Vec<Rect> = rects.iter().map(|(rect, _)| *rect).collect();
    let placed = avoid_collisions(&input, &obstacles, gap);
    Ok(Value::Array(
        rects
            .iter()
            .zip(placed)
            .map(|((_, form), rect)| rect_value(form, rect))
            .collect(),
    ))
}

/// 'layout.routeOrthogonal({from, to, obstacles, clearance})', also
/// '(from, to, obstacles, clearance)': the engine's obstacle-avoiding orthogonal route
/// between two points, as world points '[[x, y], …]' starting at 'from', ending at 'to'.
fn route(args: &[Value]) -> Result<Value, String> {
    let map = object_form(args, |args| {
        let mut map = Map::new();
        match args {
            [Value::Array(from), Value::Array(to), rest @ ..] => {
                map.insert("from".to_owned(), Value::Array(from.clone()));
                map.insert("to".to_owned(), Value::Array(to.clone()));
                match rest {
                    [] => {}
                    [Value::Array(obstacles)] => {
                        map.insert("obstacles".to_owned(), Value::Array(obstacles.clone()));
                    }
                    [Value::Array(obstacles), Value::Number(clearance)] => {
                        map.insert("obstacles".to_owned(), Value::Array(obstacles.clone()));
                        map.insert("clearance".to_owned(), Value::Number(clearance.clone()));
                    }
                    [Value::Object(opts)] => {
                        for (k, v) in opts {
                            map.entry(k.clone()).or_insert_with(|| v.clone());
                        }
                    }
                    [Value::Null, Value::Number(clearance)] => {
                        map.insert("clearance".to_owned(), Value::Number(clearance.clone()));
                    }
                    _ => return None,
                }
                Some(map)
            }
            _ => None,
        }
    })?;
    let from = match get(&map, &["from", "start", "a"]) {
        Some(value) => pair(value, "from")?,
        None => return Err("from is required".into()),
    };
    let to = match get(&map, &["to", "end", "b"]) {
        Some(value) => pair(value, "to")?,
        None => return Err("to is required".into()),
    };
    let obstacles = match get(&map, &["obstacles", "blockers"]) {
        Some(value) => rects_from(value, "obstacles")?
            .into_iter()
            .map(|(rect, _)| rect)
            .collect::<Vec<_>>(),
        None => Vec::new(),
    };
    let clearance = match get(&map, &["clearance"]) {
        Some(value) => num(value, "clearance")? as f32,
        None => 10.0,
    };
    let points = route_orthogonal(
        [from[0] as f32, from[1] as f32],
        [to[0] as f32, to[1] as f32],
        &obstacles,
        clearance,
    );
    Ok(Value::Array(
        points.iter().map(|p| json!([p[0], p[1]])).collect(),
    ))
}

/// 'layout.measureText({text, size, font, weight, width})', also '(text, options)':
/// what the renderer itself measures — the widest wrapped line and the height of all
/// wrapped lines at 'size' (default 14) in 'font' (default sans, weight 550), wrapped
/// to 'width' when given. Returns '{width, height, lines, wrapped}' ('cut: true' when
/// the renderer left text out). This is the measurement 'text_clipped' warnings use.
fn measure_text(args: &[Value]) -> Result<Value, String> {
    let map = object_form(args, |args| {
        let mut map = Map::new();
        match args {
            [Value::String(text)] => {
                map.insert("text".to_owned(), Value::String(text.clone()));
                Some(map)
            }
            [Value::String(text), Value::Object(opts)] => {
                map.insert("text".to_owned(), Value::String(text.clone()));
                for (k, v) in opts {
                    map.entry(k.clone()).or_insert_with(|| v.clone());
                }
                Some(map)
            }
            [Value::String(text), Value::Number(size)] => {
                map.insert("text".to_owned(), Value::String(text.clone()));
                map.insert("size".to_owned(), Value::Number(size.clone()));
                Some(map)
            }
            _ => None,
        }
    })?;
    let text = match get(&map, &["text", "content"]) {
        Some(Value::String(text)) => text.clone(),
        Some(_) => return Err("text must be a string".into()),
        None => return Err("text is required".into()),
    };
    if text.chars().count() > MAX_TEXT_CHARS {
        return Err(format!("text must be at most {MAX_TEXT_CHARS} characters"));
    }
    let size = match get(&map, &["size", "font_size", "fontSize"]) {
        Some(value) => num(value, "size")?,
        None => DEFAULT_FONT_SIZE,
    };
    if !(1.0..=1000.0).contains(&size) {
        return Err("size must be a number from 1 to 1000".into());
    }
    let font = match get(&map, &["font"]) {
        None => Font::Sans,
        Some(Value::String(text)) => Font::parse(text)
            .ok_or_else(|| format!("font must be one of {}", Font::NAMES.join(", ")))?,
        Some(_) => {
            return Err(format!("font must be one of {}", Font::NAMES.join(", ")));
        }
    };
    let weight = match get(&map, &["weight"]) {
        Some(value) => num(value, "weight")?,
        None => DEFAULT_WEIGHT,
    };
    if !(1.0..=1000.0).contains(&weight) {
        return Err("weight must be a number from 1 to 1000".into());
    }
    let width = match get(&map, &["width", "max_width", "maxWidth"]) {
        Some(value) => {
            let width = num(value, "width")?;
            if width <= 0.0 {
                return Err("width must be positive".into());
            }
            width as f32
        }
        None => f32::INFINITY,
    };
    let look = Type {
        font,
        size: size as f32,
        weight: weight as f32,
        italic: false,
    };
    let wrapped = wrap(&text, look, width, 1000);
    let widest = wrapped
        .lines
        .iter()
        .map(|line| advance(line, look))
        .fold(0.0_f32, f32::max);
    let height = wrapped.lines.len() as f32 * look.size * LINE;
    let mut out = json!({
        "width": widest,
        "height": height,
        "lines": wrapped.lines.len(),
        "wrapped": wrapped.lines,
    });
    if wrapped.cut {
        out["cut"] = json!(true);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas_api::testing::Recorder;
    use crate::canvas_api::{Draft, Mode, Profile};
    use crate::scene::Document;

    fn at(value: &Value, id: &str) -> Option<(f64, f64)> {
        value["positions"]
            .get(id)
            .and_then(|p| p.as_array())
            .map(|p| (p[0].as_f64().expect("x"), p[1].as_f64().expect("y")))
    }

    fn plain_draft() -> Draft {
        Draft::new(Document::default(), 0, Profile::Headless, Mode::Draw)
    }

    fn run(draft: &mut Draft, code: &str, key: &str) -> crate::canvas_api::script::ScriptOutcome {
        crate::canvas_api::script::run_in(
            draft,
            code,
            &crate::canvas_api::script::Context {
                key: key.to_owned(),
                ..Default::default()
            },
            &mut Recorder::default(),
        )
    }

    #[test]
    fn names_match_the_forwarded_list_both_engines_share() {
        assert_eq!(
            NAMES,
            &[
                "stack",
                "wrap",
                "flow",
                "tree",
                "graph",
                "radial",
                "fit",
                "distribute",
                "measureText",
                "avoidCollisions",
                "routeOrthogonal"
            ]
        );
    }

    #[test]
    fn stack_lays_variable_sizes_down_and_sideways() {
        let down = compute(
            "stack",
            &[json!({"sizes": [[100.0, 40.0], [80.0, 60.0], [120.0, 30.0]], "at": [10.0, 20.0], "gap": 5.0})],
        )
        .expect("stack down");
        assert_eq!(
            down,
            json!([
                {"at": [10.0, 20.0], "box": [100.0, 40.0]},
                {"at": [10.0, 65.0], "box": [80.0, 60.0]},
                {"at": [10.0, 130.0], "box": [120.0, 30.0]},
            ])
        );
        let right = compute(
            "stack",
            &[json!({"sizes": [[100.0, 40.0], [80.0, 60.0]], "direction": "lr", "gap": [7.0, 9.0]})],
        )
        .expect("stack right");
        assert_eq!(right[1]["at"], json!([107.0, 0.0]));
        let reversed = compute(
            "stack",
            &[json!({"sizes": [[100.0, 40.0], [80.0, 60.0]], "direction": "rl", "gap": 10.0})],
        )
        .expect("stack reversed");
        // The whole stack spans [0, 190]: the first item sits at its right end.
        assert_eq!(reversed[0]["at"], json!([90.0, 0.0]));
        assert_eq!(reversed[1]["at"], json!([0.0, 0.0]));
        let upward = compute(
            "stack",
            &[json!({"sizes": [[100, 40], [80, 60]], "direction": "bt", "gap": 10})],
        )
        .expect("stack upward");
        assert_eq!(upward[0]["at"], json!([0.0, 70.0]));
        assert_eq!(upward[1]["at"], json!([0.0, 0.0]));
        let uniform = compute(
            "stack",
            &[json!({"count": 2.0, "size": [10.0, 10.0], "gap": 3.0})],
        )
        .expect("stack uniform");
        assert_eq!(uniform[1]["at"], json!([0.0, 13.0]));
        let positional =
            compute("stack", &[json!([[10.0, 10.0], [20.0, 20.0]])]).expect("stack positional");
        assert_eq!(positional[1]["at"], json!([0.0, 10.0]));
    }

    #[test]
    fn wrap_breaks_rows_at_the_width_and_columns_derive_it() {
        let wrapped = compute(
            "wrap",
            &[json!({"sizes": [[100.0, 40.0], [100.0, 60.0], [100.0, 30.0], [50.0, 20.0]], "width": 220.0, "gap": [10.0, 5.0]})],
        )
        .expect("wrap");
        // Two 100-wide items and a 10 gap fit in 220; the third starts a new row below
        // the tallest item of the first row (60).
        assert_eq!(
            wrapped,
            json!([
                {"at": [0.0, 0.0], "box": [100.0, 40.0]},
                {"at": [110.0, 0.0], "box": [100.0, 60.0]},
                {"at": [0.0, 65.0], "box": [100.0, 30.0]},
                {"at": [110.0, 65.0], "box": [50.0, 20.0]},
            ])
        );
        let by_columns = compute(
            "wrap",
            &[json!({"sizes": [[100.0, 40.0], [100.0, 40.0], [100.0, 40.0]], "columns": 2.0, "gap": 10.0})],
        )
        .expect("wrap by columns");
        assert_eq!(by_columns[2]["at"], json!([0.0, 50.0]));
        assert_eq!(
            compute("wrap", &[json!({"sizes": [[10.0, 10.0]]})]).expect_err("no width"),
            "width is required"
        );
    }

    #[test]
    fn fit_scales_contain_cover_and_stretch_into_the_rect() {
        let contain = compute(
            "fit",
            &[json!({"box": [100.0, 50.0], "in": [0.0, 0.0, 200.0, 200.0]})],
        )
        .expect("contain");
        assert_eq!(contain, json!({"at": [0.0, 50.0], "box": [200.0, 100.0]}));
        let cover = compute(
            "fit",
            &[json!({"box": [100.0, 50.0], "in": [0.0, 0.0, 200.0, 200.0], "mode": "cover"})],
        )
        .expect("cover");
        assert_eq!(cover, json!({"at": [-100.0, 0.0], "box": [400.0, 200.0]}));
        let stretch = compute(
            "fit",
            &[json!({"box": [100.0, 50.0], "in": [10.0, 20.0, 200.0, 200.0], "mode": "stretch"})],
        )
        .expect("stretch");
        assert_eq!(stretch, json!({"at": [10.0, 20.0], "box": [200.0, 200.0]}));
        assert_eq!(
            compute(
                "fit",
                &[json!({"box": [0.0, 50.0], "in": [0.0, 0.0, 10.0, 10.0]})]
            )
            .expect_err("zero box"),
            "box must be positive to fit"
        );
        assert_eq!(
            compute(
                "fit",
                &[json!({"box": [1.0, 1.0], "in": [0.0, 0.0, 10.0, 10.0], "mode": "squash"})]
            )
            .expect_err("bad mode"),
            "mode must be contain, cover or stretch"
        );
    }

    #[test]
    fn distribute_spreads_first_to_last_with_equal_gaps() {
        let spread = compute(
            "distribute",
            &[json!({"count": 3.0, "size": [50.0, 20.0], "in": [10.0, 5.0, 350.0, 40.0]})],
        )
        .expect("distribute");
        // Extent 350, sizes 150: two gaps of 100, first at 10, last ending at 360.
        assert_eq!(
            spread,
            json!([
                {"at": [10.0, 5.0], "box": [50.0, 20.0]},
                {"at": [160.0, 5.0], "box": [50.0, 20.0]},
                {"at": [310.0, 5.0], "box": [50.0, 20.0]},
            ])
        );
        let vertical = compute(
            "distribute",
            &[json!({"sizes": [[20.0, 50.0], [20.0, 50.0]], "direction": "vertical", "length": 200.0, "at": [3.0, 7.0]}),
            ],
        )
        .expect("distribute vertical");
        assert_eq!(vertical[1]["at"], json!([3.0, 157.0]));
        let single = compute(
            "distribute",
            &[json!({"sizes": [[50.0, 20.0]], "in": [0.0, 0.0, 300.0, 20.0]})],
        )
        .expect("single");
        assert_eq!(single[0]["at"], json!([0.0, 0.0]));
        let packed = compute(
            "distribute",
            &[json!({"sizes": [[100.0, 20.0], [100.0, 20.0]], "in": [0.0, 0.0, 150.0, 20.0]})],
        )
        .expect("packed overflow");
        assert_eq!(packed[1]["at"], json!([100.0, 0.0]));
        assert_eq!(
            compute("distribute", &[json!({"sizes": [[10.0, 10.0]]})]).expect_err("no extent"),
            "in [x, y, w, h] or length is required"
        );
    }

    #[test]
    fn graph_flow_tree_and_radial_return_slots_in_node_order() {
        let nodes = json!({
            "nodes": [
                {"id": "a", "size": [100.0, 40.0]},
                {"id": "b", "box": [100.0, 40.0]},
                {"id": "c", "size": [100.0, 40.0]},
            ],
            "edges": [["a", "b"], {"from": "b", "to": "c"}],
            "gap": 20.0,
        });
        let graph = compute("graph", std::slice::from_ref(&nodes)).expect("graph");
        assert_eq!(graph["kind"], json!("graph"));
        assert_eq!(graph["direction"], json!("lr"));
        assert_eq!(graph["slots"][0]["id"], json!("a"));
        assert_eq!(graph["slots"][0]["box"], json!([100.0, 40.0]));
        let (ax, _) = at(&graph, "a").expect("a placed");
        let (bx, _) = at(&graph, "b").expect("b placed");
        let (cx, _) = at(&graph, "c").expect("c placed");
        assert!(ax < bx && bx < cx, "graph ranks run left to right");

        let flow = compute("flow", std::slice::from_ref(&nodes)).expect("flow");
        assert_eq!(flow["direction"], json!("tb"));
        let (_, ay) = at(&flow, "a").expect("a placed");
        let (_, by) = at(&flow, "b").expect("b placed");
        assert!(ay < by, "flow ranks run top down");

        let tree = compute(
            "tree",
            &[json!({
                "nodes": [{"id": "root"}, "l", "r"],
                "edges": [["root", "l"], ["root", "r"]],
            })],
        )
        .expect("tree");
        assert_eq!(
            tree["slots"][0]["box"],
            json!([160.0, 80.0]),
            "default node size"
        );
        let (_, ry) = at(&tree, "root").expect("root placed");
        let (_, ly) = at(&tree, "l").expect("l placed");
        assert!(ry < ly, "the root sits above its children");

        let radial = compute(
            "radial",
            &[json!({
                "nodes": ["o", "a", "b"],
                "edges": [["o", "a"], ["o", "b"]],
            })],
        )
        .expect("radial");
        assert_eq!(radial["slots"].as_array().expect("slots").len(), 3);
        let (ox, oy) = at(&radial, "o").expect("centre placed");
        for id in ["a", "b"] {
            let (x, y) = at(&radial, id).expect("ring node");
            let d = ((x - ox).powi(2) + (y - oy).powi(2)).sqrt();
            assert!(d > 100.0, "{id} is off the centre at {d}");
        }

        let cycle = compute(
            "graph",
            &[json!({
                "nodes": ["a", "b"],
                "edges": [["a", "b"], ["b", "a"]],
            })],
        )
        .expect("cycle");
        assert_eq!(cycle["backEdges"].as_array().expect("back").len(), 1);
        assert!(
            cycle["warnings"]
                .as_array()
                .expect("warnings")
                .iter()
                .any(|w| w.as_str().expect("warning").contains("back edge")),
            "{cycle}"
        );

        let positional = compute(
            "graph",
            &[
                json!([{"id": "a", "size": [100.0, 40.0]}, {"id": "b", "size": [100.0, 40.0]}]),
                json!([["a", "b"]]),
                json!({"at": [5.0, 6.0]}),
            ],
        )
        .expect("positional graph");
        let (ax, _) = at(&positional, "a").expect("a placed");
        let (bx, _) = at(&positional, "b").expect("b placed");
        assert!(ax < bx, "positional nodes and edges rank a before b");
        assert!(ax >= 5.0, "the options origin is honoured");
    }

    #[test]
    fn graph_rejects_bad_nodes_and_edges_by_name() {
        assert_eq!(
            compute("graph", &[json!({})]).expect_err("no nodes"),
            "nodes is required"
        );
        assert_eq!(
            compute("graph", &[json!({"nodes": [{"size": [1.0, 1.0]}]})]).expect_err("no id"),
            "nodes[0] must have an id"
        );
        assert_eq!(
            compute("graph", &[json!({"nodes": ["a"], "edges": [["a"]]})]).expect_err("bad edge"),
            "edges[0] must be [from, to] or {from, to}"
        );
        assert_eq!(
            compute("graph", &[json!({"nodes": ["a"], "direction": "sideways"})])
                .expect_err("bad direction"),
            "direction must be tb, lr, rl or bt"
        );
        assert_eq!(
            compute("nope", &[]).expect_err("unknown"),
            "unknown layout helper nope"
        );
    }

    #[test]
    fn fixed_nodes_keep_their_place_in_graph_helpers() {
        let fixed = compute(
            "graph",
            &[json!({
                "nodes": [
                    {"id": "pin", "size": [100.0, 40.0], "fixed_at": [500.0, 500.0]},
                    {"id": "a", "size": [100.0, 40.0]},
                ],
                "edges": [["a", "pin"]],
            })],
        )
        .expect("fixed");
        assert_eq!(at(&fixed, "pin"), Some((500.0, 500.0)));
    }

    #[test]
    fn avoid_collisions_pushes_down_and_preserves_each_form() {
        let arrays = compute(
            "avoidCollisions",
            &[json!({
                "rects": [[0.0, 0.0, 100.0, 50.0], [0.0, 25.0, 100.0, 50.0], [300.0, 0.0, 50.0, 50.0]],
                "obstacles": [[0.0, 60.0, 100.0, 50.0]],
                "gap": 10.0,
            })],
        )
        .expect("arrays");
        // The second rect overlaps the first: pushed below it, then below the
        // obstacle, landing clear. The clean rects never move.
        assert_eq!(
            arrays,
            json!([
                [0.0, 0.0, 100.0, 50.0],
                [0.0, 120.0, 100.0, 50.0],
                [300.0, 0.0, 50.0, 50.0]
            ])
        );
        let slots = compute(
            "avoidCollisions",
            &[json!([
                {"id": "x", "at": [0.0, 0.0], "box": [100.0, 50.0]},
                {"id": "y", "at": [0.0, 0.0], "box": [100.0, 50.0]},
            ])],
        )
        .expect("slot form");
        assert_eq!(slots[0]["id"], json!("x"));
        assert_eq!(slots[1]["at"], json!([0.0, 50.0]));
        assert_eq!(slots[1]["box"], json!([100.0, 50.0]));
        let clean = compute(
            "avoidCollisions",
            &[json!({"rects": [[0.0, 0.0, 10.0, 10.0], [20.0, 0.0, 10.0, 10.0]]})],
        )
        .expect("clean");
        assert_eq!(
            clean,
            json!([[0.0, 0.0, 10.0, 10.0], [20.0, 0.0, 10.0, 10.0]])
        );
    }

    #[test]
    fn route_orthogonal_goes_around_a_box_with_axis_aligned_segments() {
        let points = compute(
            "routeOrthogonal",
            &[json!({
                "from": [0.0, 25.0],
                "to": [200.0, 25.0],
                "obstacles": [[80.0, 0.0, 40.0, 50.0]],
                "clearance": 10.0,
            })],
        )
        .expect("route");
        let pts: Vec<(f64, f64)> = points
            .as_array()
            .expect("points")
            .iter()
            .map(|p| (p[0].as_f64().expect("x"), p[1].as_f64().expect("y")))
            .collect();
        assert_eq!(pts.first().copied(), Some((0.0, 25.0)));
        assert_eq!(pts.last().copied(), Some((200.0, 25.0)));
        assert!(pts.len() > 2, "the route bends around the box: {pts:?}");
        for w in pts.windows(2) {
            assert!(
                w[0].0 == w[1].0 || w[0].1 == w[1].1,
                "segment {w:?} is not orthogonal"
            );
            // No segment passes through the obstacle interior (80..120, 0..50).
            let (x1, y1) = w[0];
            let (x2, y2) = w[1];
            let crossed = if y1 == y2 {
                y1 > 0.0
                    && y1 < 50.0
                    && x1.min(x2) < 120.0
                    && x1.max(x2) > 80.0
                    && x2.max(80.0) - x1.min(120.0) > 0.0
            } else {
                x1 > 80.0 && x1 < 120.0 && y1.min(y2) < 50.0 && y1.max(y2) > 0.0
            };
            assert!(!crossed, "segment {w:?} crosses the obstacle");
        }
        let positional = compute(
            "routeOrthogonal",
            &[json!([0.0, 25.0]), json!([200.0, 25.0])],
        )
        .expect("positional route");
        assert_eq!(positional, json!([[0.0, 25.0], [200.0, 25.0]]));
        assert_eq!(
            compute("routeOrthogonal", &[json!({"to": [1.0, 1.0]})]).expect_err("no from"),
            "from is required"
        );
    }

    #[test]
    fn measure_text_uses_the_renderers_wrapping_and_widths() {
        let one = compute(
            "measureText",
            &[json!({"text": "hello world", "size": 20.0})],
        )
        .expect("one line");
        assert_eq!(one["lines"], json!(1));
        assert_eq!(one["wrapped"], json!(["hello world"]));
        let width = one["width"].as_f64().expect("width");
        assert!(width > 50.0 && width < 250.0, "reasonable width {width}");
        let line_h = one["height"].as_f64().expect("height");
        assert!((line_h - 20.0 * LINE as f64).abs() < 0.01, "one line tall");

        let narrow = compute(
            "measureText",
            &[json!({"text": "hello world again", "size": 20.0, "width": 60.0})],
        )
        .expect("wrapped");
        assert!(
            narrow["lines"].as_u64().expect("lines") >= 2,
            "wraps to several lines: {narrow}"
        );
        assert!(
            narrow["height"].as_f64().expect("height") > line_h,
            "wrapped text is taller"
        );
        for line in narrow["wrapped"].as_array().expect("wrapped lines") {
            let text = line.as_str().expect("line text");
            let measured = compute("measureText", &[json!({"text": text, "size": 20.0})])
                .expect("line measure");
            assert!(
                measured["width"].as_f64().expect("width") <= 60.01,
                "line {text:?} measures wider than its wrap width"
            );
        }

        let positional =
            compute("measureText", &[json!("hello"), json!({"size": 20.0})]).expect("positional");
        assert_eq!(positional["lines"], json!(1));
        let empty = compute("measureText", &[json!({"text": ""})]).expect("empty");
        assert_eq!(empty["width"], json!(0.0));
        assert_eq!(empty["lines"], json!(1));

        let hand = compute(
            "measureText",
            &[json!({"text": "hello", "font": "hand", "size": 20.0})],
        )
        .expect("hand");
        assert!(hand["width"].as_f64().expect("hand width") > 0.0);
        assert_eq!(
            compute("measureText", &[json!({"text": "x", "font": "comic"})]).expect_err("font"),
            "font must be one of sans, hand, mono, serif"
        );
        assert_eq!(
            compute("measureText", &[json!({})]).expect_err("no text"),
            "text is required"
        );
        let too_long = "x".repeat(MAX_TEXT_CHARS + 1);
        assert_eq!(
            compute("measureText", &[json!({"text": too_long})]).expect_err("long"),
            format!("text must be at most {MAX_TEXT_CHARS} characters")
        );
    }

    #[test]
    fn the_rust_engine_runs_the_helpers_and_canvas_auto_layout() {
        let mut d = plain_draft();
        let out = run(
            &mut d,
            "const g = layout.graph({ nodes: [{id:'a', size:[100,40]}, {id:'b', size:[100,40]}], edges: [['a','b']] });
             canvas.shapes({ shapes: g.slots.map((s) => ({ ...s, kind: 'rect', label: 'Node ' + s.id })), arrows: [{ id: 'e1', from: 'a', to: 'b' }] });
             const m = layout.measureText({ text: 'Node a label', size: 14, width: 60 });
             canvas.auto_layout({ ids: ['a', 'b'], kind: 'graph', direction: 'lr' });
             [g.slots.length, g.slots[1].at[0] > g.slots[0].at[0], m.lines >= 1, m.width > 0]",
            "jshelpers-rust",
        );
        assert!(out.ok, "{:?}", out.error);
        assert_eq!(out.value, json!([2, true, true, true]));
        assert!(d.element("a").is_some() && d.element("b").is_some());
        let a = d.element("a").expect("a");
        let b = d.element("b").expect("b");
        assert!(b.x > a.x, "auto_layout kept the left-to-right order");
    }

    #[test]
    fn both_engines_answer_the_same_layout_program_the_same_way() {
        // The Rust engine first (the test default).
        let program = "const g = layout.graph({ nodes: [{id:'a', size:[100,40]}, {id:'b', size:[100,40]}], edges: [['a','b']], gap: 24 });
             const t = layout.tree({ nodes: ['r','x','y'], edges: [['r','x'],['r','y']] });
             const s = layout.stack({ sizes: [[10,10],[20,30]], gap: 5 });
             const w = layout.wrap({ sizes: [[100,40],[100,40],[100,40]], width: 220, gap: 10 });
             const f = layout.fit({ box: [100,50], in: [0,0,200,200] });
             const d = layout.distribute({ count: 3, size: [50,20], in: [10,5,350,40] });
             const m = layout.measureText({ text: 'hello world again', size: 20, width: 60 });
             const c = layout.avoidCollisions({ rects: [[0,0,100,50],[0,25,100,50]], obstacles: [[0,60,100,50]], gap: 10 });
             const r = layout.routeOrthogonal({ from: [0,25], to: [200,25], obstacles: [[80,0,40,50]] });
             const p = layout.radial({ nodes: ['o','a'], edges: [['o','a']] });
             const fl = layout.flow({ nodes: [{id:'a', size:[100,40]},{id:'b', size:[100,40]}], edges: [['a','b']] });
             const st = layout.stack([[10,10],[20,20]]);
             const ms = layout.measureText('hello', { size: 20 });
             const gp = layout.graph([{id:'a', size:[100,40]},{id:'b', size:[100,40]}], [['a','b']], { gap: 24 });
             const rp = layout.routeOrthogonal([0,25], [200,25]);
             const cp = layout.avoidCollisions([[0,0,10,10],[0,0,10,10]], [], 4);
             [g, t.slots.length, s, w, f, d, m, c, r, p.kind, fl.direction, st, ms.lines, gp.slots.length, rp, cp]";
        let mut rust_draft = plain_draft();
        let rust = run(&mut rust_draft, program, "jshelpers-compare-rust");
        assert!(rust.ok, "{:?}", rust.error);

        // The real TypeScript engine (the shipped bundle) second, when a runtime is here.
        let Some(f) = crate::canvas_api::script_ts::testing::fake() else {
            eprintln!("skipped TS comparison: no bun or node to run the engine");
            return;
        };
        crate::canvas_api::script_ts::force_runtime(Some(Some(f.runtime.clone())));
        crate::canvas_api::script_ts::force_bundle(Some(
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("script-engine/dist/engine.mjs"),
        ));
        crate::canvas_api::script::force_engine(Some("ts"));
        let mut ts_draft = plain_draft();
        let ts = run(&mut ts_draft, program, "jshelpers-compare-ts");
        crate::canvas_api::script_ts::force_runtime(None);
        crate::canvas_api::script_ts::force_bundle(None);
        crate::canvas_api::script::force_engine(None);
        assert!(ts.ok, "{:?}", ts.error);
        assert_eq!(ts.engine, "ts");
        assert_eq!(ts.value, rust.value, "both engines must agree exactly");
        drop(f);
    }

    #[test]
    fn canvas_auto_layout_applies_through_the_ts_engine_too() {
        let Some(f) = crate::canvas_api::script_ts::testing::fake() else {
            eprintln!("skipped TS auto_layout: no bun or node to run the engine");
            return;
        };
        crate::canvas_api::script_ts::force_runtime(Some(Some(f.runtime.clone())));
        crate::canvas_api::script_ts::force_bundle(Some(
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("script-engine/dist/engine.mjs"),
        ));
        crate::canvas_api::script::force_engine(Some("ts"));
        let mut d = plain_draft();
        let applied = run(
            &mut d,
            "canvas.shapes({ shapes: layout.graph({ nodes: [{id:'a', size:[100,40]},{id:'b', size:[100,40]}], edges: [['a','b']] }).slots.map(s => ({...s, kind:'rect', label:s.id})), arrows: [{ id: 'e1', from: 'a', to: 'b' }] });
             const before = canvas.element('b').x;
             canvas.auto_layout({ ids: ['a','b'], kind: 'flow', direction: 'tb' });
             const after = canvas.element('b').y;
             [before >= 0, after > 0]",
            "jshelpers-ts-autolayout",
        );
        crate::canvas_api::script_ts::force_runtime(None);
        crate::canvas_api::script_ts::force_bundle(None);
        crate::canvas_api::script::force_engine(None);
        assert!(applied.ok, "{:?}", applied.error);
        assert_eq!(applied.value, json!([true, true]));
        assert!(d.element("b").expect("b").y > 0.0);
    }
}
