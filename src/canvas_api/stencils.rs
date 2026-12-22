//! Shape-pack script API: stencil lookup, placing pack shapes/icons, ports and replacing a
//! placed shape (`docs/next/shape-packs.md` §6).
use super::args::{Object, Problems, at};
use super::{Draft, Host, Outcome, ToolResult};
use crate::ai::{IconLook, Settings};
use crate::assets::Assets;
use crate::icons::IconStyle;
use crate::packs::format::{Dash as PartDash, FillRule, LabelAt, PackShape, Paint, ShapeType};
use crate::packs::{Filter, LoadedPack, PackSource, Registry};
use crate::scene::{
    Anchor, Author, Bindings, Document, Element, FillStyle, Port, ShapeData, ShapePart, StencilRef,
    Style,
};
use serde_json::{Value, json};
use std::collections::HashSet;

/// The most named ports one element may save (`scene::MAX_PORTS`).
const MAX_PORTS: usize = 64;

/// The `canvas.stencils` tool: search enabled packs. Read-only; spends no revision.
pub(super) fn stencils(_draft: &mut Draft, arguments: &Value, _host: &mut dyn Host) -> Outcome {
    let mut problems = Problems::default();
    let call = Object::read(
        arguments,
        "",
        &[
            ("query", &[]),
            ("pack", &[]),
            ("category", &[]),
            ("limit", &[]),
        ],
        &mut problems,
    );
    let query = call.text("query", 200, &mut problems).unwrap_or_default();
    let pack = call.text("pack", 40, &mut problems);
    let category = call.text("category", 64, &mut problems);
    let limit = call.integer("limit", 1..=100, &mut problems).unwrap_or(20) as usize;
    problems.check()?;
    let registry = Registry::load();
    let filter = Filter {
        pack: pack.map(|p| p.to_lowercase()),
        category,
        kind: None,
    };
    let hits = registry.search(&query, &filter, limit);
    let items: Vec<Value> = hits
        .iter()
        .map(|(loaded, shape, _score)| item_json(loaded, shape))
        .collect();
    Ok(ToolResult::ok(Value::Array(items)))
}

fn item_json(pack: &LoadedPack, shape: &PackShape) -> Value {
    let ports: Vec<Value> = shape
        .ports
        .list()
        .into_iter()
        .map(|port| json!({"name": port.name, "at": port.at}))
        .collect();
    json!({
        "stencil": format!("{}/{}", pack.meta.id, shape.id),
        "name": shape.name,
        "pack": pack.meta.id,
        "category": shape.category,
        "type": shape.kind.slug(),
        "size": shape.size,
        "ports": ports,
        "keywords": shape.keywords,
    })
}

/// `crtalo.packs()`: installed packs and broken user packs, as `crtalo pack list --json` shows them.
pub(crate) fn packs_json(registry: &Registry) -> Value {
    let packs: Vec<Value> = registry
        .packs()
        .iter()
        .map(|pack| {
            json!({
                "id": pack.meta.id,
                "name": pack.meta.name,
                "version": pack.meta.version,
                "description": pack.meta.description,
                "license": pack.meta.license,
                "enabled": pack.enabled,
                "source": match &pack.source {
                    PackSource::Bundled => "bundled".to_owned(),
                    PackSource::User(path) => path.display().to_string(),
                },
                "shapes": pack.shapes.len(),
            })
        })
        .collect();
    let broken: Vec<Value> = registry
        .broken()
        .iter()
        .map(|pack| {
            json!({
                "id": pack.id,
                "path": pack.path.display().to_string(),
                "error": pack.error,
            })
        })
        .collect();
    json!({"packs": packs, "broken": broken})
}

/// Looks up `pack/id` in enabled packs, with suggestions when it is unknown.
pub(crate) fn find_stencil<'a>(
    registry: &'a Registry,
    wanted: &str,
) -> Result<(&'a LoadedPack, &'a PackShape), String> {
    let Some((pack_id, shape_id)) = wanted
        .split_once('/')
        .filter(|(p, s)| !p.is_empty() && !s.is_empty())
    else {
        return Err(unknown_stencil_message(registry, wanted));
    };
    registry
        .shape(pack_id, shape_id)
        .ok_or_else(|| unknown_stencil_message(registry, wanted))
}

fn unknown_stencil_message(registry: &Registry, wanted: &str) -> String {
    let id = wanted.split_once('/').map(|(_, id)| id).unwrap_or(wanted);
    let mut queries = vec![id.replace(['-', '_'], " ")];
    let full = wanted.replace(['/', '-', '_'], " ");
    if full != queries[0] {
        queries.push(full);
    }
    if let Some((pack, _)) = wanted.split_once('/')
        && let Some(loaded) = registry.packs().iter().find(|p| p.meta.id == pack)
    {
        queries.push(loaded.meta.name.clone());
    }
    let mut found: Vec<String> = Vec::new();
    for query in queries {
        for (pack, shape, _) in registry.search(&query, &Filter::all(), 8) {
            let key = format!("{}/{}", pack.meta.id, shape.id);
            if !found.contains(&key) {
                found.push(key);
                if found.len() == 5 {
                    break;
                }
            }
        }
        if found.len() == 5 {
            break;
        }
    }
    if found.is_empty() {
        for (pack, shape, _) in registry.search("", &Filter::all(), 5) {
            found.push(format!("{}/{}", pack.meta.id, shape.id));
        }
    }
    if found.is_empty() {
        format!(
            "no stencil {wanted:?}; call canvas.stencils({{query}}) to see what the packs offer"
        )
    } else {
        format!(
            "no stencil {wanted:?}; did you mean {}? Call canvas.stencils({{query}}) to search.",
            found.join(", ")
        )
    }
}

/// Resolves a pack or drawing colour token to a colour a drawing stores.
pub(crate) fn resolve_pack_color(
    doc: &Document,
    pack: &LoadedPack,
    value: &str,
    for_fill: bool,
) -> Result<String, String> {
    let mut current = value.trim().to_owned();
    for _ in 0..9 {
        match current.as_str() {
            "paper" => {
                return Ok(if for_fill {
                    doc.meta
                        .paper
                        .clone()
                        .filter(|paper| paper != "auto" && crate::scene::valid_color(paper))
                        .unwrap_or_else(|| "auto".into())
                } else {
                    "auto".into()
                });
            }
            "ink" | "auto" => return Ok("auto".into()),
            "transparent" => return Ok("transparent".into()),
            other if other.starts_with('$') => {
                let name = &other[1..];
                let next = doc
                    .tokens
                    .iter()
                    .find(|t| t.name.eq_ignore_ascii_case(name))
                    .map(|t| t.value.clone())
                    .or_else(|| pack.meta.tokens.get(name).cloned())
                    .ok_or_else(|| {
                        format!(
                            "token ${name} is not defined in this drawing or pack {}",
                            pack.meta.id
                        )
                    })?;
                current = next;
            }
            other => {
                return super::colour::parse(other)
                    .filter(|c| c != "transparent")
                    .ok_or_else(|| format!("{other:?} is not a colour"));
            }
        }
    }
    Err(format!("token loop while resolving {value:?}"))
}

/// The resolved style defaults of a pack shape: fill, stroke and stroke width.
pub(crate) fn pack_style(
    doc: &Document,
    pack: &LoadedPack,
    shape: &PackShape,
) -> Result<(String, String, f32), String> {
    let style = shape.style.clone().unwrap_or_default();
    let fill = resolve_pack_color(doc, pack, &style.fill, true)?;
    let stroke = resolve_pack_color(doc, pack, &style.stroke, false)?;
    Ok((fill, stroke, style.stroke_width))
}

/// A path shape element from a pack shape at `at` (top left), size from the pack unless given.
#[allow(clippy::too_many_arguments)]
fn path_shape_element(
    doc: &Document,
    pack: &LoadedPack,
    shape: &PackShape,
    at: [f32; 2],
    size: Option<[f32; 2]>,
    label: Option<&str>,
) -> Result<Element, String> {
    let (fill, stroke, width) = pack_style(doc, pack, shape)?;
    let [w, h] = size.unwrap_or(shape.size);
    if !(w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0) {
        return Err("a stencil needs a positive finite size".into());
    }
    let mut e = Element::new("shape", 0.0, 0.0);
    e.x = at[0];
    e.y = at[1];
    e.w = w;
    e.h = h;
    e.shape = Some(crate::shape::from_pack_shape(
        &pack.meta.id,
        &pack.meta.version,
        shape,
    ));
    e.stencil = Some(StencilRef {
        pack: pack.meta.id.clone(),
        id: shape.id.clone(),
        version: pack.meta.version.clone(),
    });
    e.ports = crate::icons::ports_from_shape(shape);
    let has_fill = !fill.is_empty()
        && !fill.eq_ignore_ascii_case("transparent")
        && !fill.eq_ignore_ascii_case("none");
    e.style.fill = if has_fill {
        fill
    } else {
        "transparent".into()
    };
    e.style.stroke = stroke;
    e.style.stroke_width = width;
    e.style.corner_radius = 0.0;
    e.style.fill_style = if has_fill {
        FillStyle::Solid
    } else {
        FillStyle::None
    };
    e.author = Some(Author::Ai);
    e.label = label
        .filter(|text| !text.trim().is_empty())
        .map(str::to_owned);
    Ok(e)
}

/// Places one pack shape or icon at `at` (top left). Icons return the main element and, for a
/// Picture look with a label, the grouped label text second.
#[allow(clippy::too_many_arguments)]
pub(crate) fn place_stencil(
    doc: &Document,
    host: &mut dyn Host,
    pack: &LoadedPack,
    shape: &PackShape,
    at: [f32; 2],
    size: Option<[f32; 2]>,
    label: Option<&str>,
    look_override: Option<IconLook>,
    icon_style: &IconStyle,
    ports_override: Option<Vec<Port>>,
) -> Result<Vec<Element>, String> {
    match shape.kind {
        ShapeType::Path => {
            let mut e = path_shape_element(doc, pack, shape, at, size, label)?;
            if let Some(ports) = ports_override {
                e.ports = ports;
            }
            Ok(vec![e])
        }
        ShapeType::Icon => {
            let look = look_override.unwrap_or_else(|| Settings::load().icon_look);
            let mut elems = icon_elements(host, pack, shape, at, size, label, look, icon_style)?;
            if let Some(ports) = ports_override
                && let Some(main) = elems.first_mut()
            {
                main.ports = ports;
            }
            Ok(elems)
        }
        ShapeType::Component => Err(format!(
            "stencil {}/{} is a component, not a path shape or icon",
            pack.meta.id, shape.id
        )),
    }
}

#[allow(clippy::too_many_arguments)]
fn icon_elements(
    host: &mut dyn Host,
    pack: &LoadedPack,
    shape: &PackShape,
    at: [f32; 2],
    size: Option<[f32; 2]>,
    label: Option<&str>,
    look: IconLook,
    style: &IconStyle,
) -> Result<Vec<Element>, String> {
    let svg = shape
        .svg
        .as_deref()
        .ok_or_else(|| format!("{} has no SVG", shape.name))?;
    let [w, h] = size.unwrap_or(shape.size);
    if !(w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0) {
        return Err("an icon needs a positive finite size".into());
    }
    let (_, natural) = crate::assets::sniff(svg.as_bytes())
        .map_err(|e| format!("Cannot read the icon's SVG: {e}"))?;
    let centre = [at[0] + w / 2.0, at[1] + h / 2.0];
    // icons::place owns the Picture/Ink conversion. Its temporary asset folder is thrown away
    // after placement; the real bytes are stored through the host below.
    let temporary = Assets::untitled();
    let mut elems = crate::icons::place(
        &temporary,
        &pack.meta.id,
        &pack.meta.version,
        shape,
        centre,
        Some([w, h]),
        label,
        look,
        style,
    )?;
    drop(temporary);
    if look == IconLook::Picture {
        let stored = host.place_image(svg.as_bytes(), "svg")?;
        if let Some(main) = elems.first_mut()
            && let Some(image) = main.image.as_mut()
        {
            image.asset = stored;
            image.natural = natural;
        }
    }
    for e in &mut elems {
        e.author = Some(Author::Ai);
    }
    Ok(elems)
}

/// Parses a `ports` value: an explicit `{name, at}` list, or `"box"` / `"none"`.
pub(crate) fn parse_ports_value(
    value: &Value,
    path: &str,
    problems: &mut Problems,
) -> Option<Vec<Port>> {
    if let Value::String(text) = value {
        return match text.trim().to_lowercase().as_str() {
            "box" => Some(box_ports()),
            "none" | "empty" | "" => Some(Vec::new()),
            _ => {
                problems.add(
                    path,
                    "expected a list of {name, at} ports, \"box\" or \"none\"",
                );
                None
            }
        };
    }
    let Value::Array(items) = value else {
        problems.add(
            path,
            format!(
                "expected a list of {{name, at}} ports, \"box\" or \"none\", got {}",
                value
            ),
        );
        return None;
    };
    if items.len() > MAX_PORTS {
        problems.add(
            path,
            format!(
                "has {} ports; at most {} are allowed",
                items.len(),
                MAX_PORTS
            ),
        );
        return None;
    }
    let mut ports = Vec::with_capacity(items.len());
    let mut names: HashSet<String> = HashSet::new();
    for (i, item) in items.iter().enumerate() {
        let item_path = at(path, i);
        let object = Object::read(item, &item_path, &[("name", &[]), ("at", &[])], problems);
        let Some(name) = object.text("name", 80, problems) else {
            object.require("name", "the port name", problems);
            continue;
        };
        let name = name.trim().to_owned();
        if name.is_empty() || name.chars().any(char::is_control) {
            problems.add(object.path("name"), "must not be empty");
            continue;
        }
        if !names.insert(name.to_lowercase()) {
            problems.add(object.path("name"), format!("{name:?} is used twice"));
            continue;
        }
        let Some(at) = object.point("at", problems) else {
            object.require(
                "at",
                "the port position [x,y] as fractions of the box",
                problems,
            );
            continue;
        };
        if at.iter().any(|n| !(0.0..=1.0).contains(n)) {
            problems.add(object.path("at"), "both numbers must be 0–1");
            continue;
        }
        ports.push(Port { name, at });
    }
    Some(ports)
}

pub(crate) fn box_ports() -> Vec<Port> {
    vec![
        Port {
            name: "n".into(),
            at: [0.5, 0.0],
        },
        Port {
            name: "e".into(),
            at: [1.0, 0.5],
        },
        Port {
            name: "s".into(),
            at: [0.5, 1.0],
        },
        Port {
            name: "w".into(),
            at: [0.0, 0.5],
        },
    ]
}

/// The element kinds that may carry named ports (`scene::supports_ports`).
pub(crate) fn supports_ports(kind: &str) -> bool {
    matches!(
        kind,
        "shape" | "image" | "rect" | "ellipse" | "diamond" | "triangle" | "database" | "sticky"
        | "frame"
    ) || kind.starts_with("uml_")
}

/// Parses the `parts` of a hand-made shape and its label/aspect fields.
pub(crate) fn read_raw_shape(object: &Object, problems: &mut Problems) -> Option<ShapeData> {
    let before = problems.len();
    let part_fields: &[(&str, &[&str])] = &[
        ("d", &[]),
        ("paint", &[]),
        ("dash", &[]),
        ("width", &[]),
        ("fill_rule", &[]),
    ];
    let items = object.list("parts", 64, problems);
    let mut parts = Vec::with_capacity(items.len());
    let mut total_chars = 0usize;
    let mut outline_count = 0usize;
    for (i, item) in items.iter().enumerate() {
        let path = at(&object.path("parts"), i);
        let part = Object::read(item, &path, part_fields, problems);
        let d = part.text("d", crate::shape::MAX_PATH_CHARS, problems);
        let paint = part
            .one_of(
                "paint",
                &["outline", "stroke", "ink", "fill"],
                |v| match v {
                    "outline" => Some(Paint::Outline),
                    "stroke" => Some(Paint::Stroke),
                    "ink" => Some(Paint::Ink),
                    "fill" => Some(Paint::Fill),
                    _ => None,
                },
                &[],
                problems,
            )
            .unwrap_or(Paint::Outline);
        let dash = if part.has("dash") {
            part.one_of(
                "dash",
                &["dashed", "dotted"],
                |v| match v {
                    "dashed" => Some(PartDash::Dashed),
                    "dotted" => Some(PartDash::Dotted),
                    _ => None,
                },
                &[],
                problems,
            )
        } else {
            None
        };
        let width = part.number("width", 0.01..=100.0, problems);
        let fill_rule = if part.has("fill_rule") {
            part.one_of(
                "fill_rule",
                &["nonzero", "evenodd"],
                |v| match v {
                    "nonzero" => Some(FillRule::NonZero),
                    "evenodd" => Some(FillRule::EvenOdd),
                    _ => None,
                },
                &[],
                problems,
            )
            .unwrap_or_default()
        } else {
            FillRule::NonZero
        };
        let Some(d) = d else {
            part.require("d", "path data in a unit box", problems);
            continue;
        };
        total_chars = total_chars.saturating_add(d.chars().count());
        if total_chars > crate::shape::MAX_PATH_CHARS {
            problems.add(
                &path,
                format!(
                    "the shape has more than {} path characters",
                    crate::shape::MAX_PATH_CHARS
                ),
            );
            break;
        }
        if let Err(error) = validate_unit_path(&d) {
            problems.add(part.path("d"), error);
            continue;
        }
        if paint == Paint::Outline {
            outline_count += 1;
            if i != 0 || outline_count > 1 {
                problems.add(part.path("paint"), "only the first part may be the outline");
            }
        }
        parts.push(ShapePart {
            d,
            paint,
            dash,
            width,
            fill_rule,
        });
    }
    let keep_aspect = object.flag("keep_aspect", problems).unwrap_or(false);
    let label_at = if object.has("label_at") {
        object
            .one_of(
                "label_at",
                &["inside", "below", "above", "right", "none"],
                |v| match v {
                    "inside" => Some(LabelAt::Inside),
                    "below" => Some(LabelAt::Below),
                    "above" => Some(LabelAt::Above),
                    "right" => Some(LabelAt::Right),
                    "none" => Some(LabelAt::None),
                    _ => None,
                },
                &[],
                problems,
            )
            .unwrap_or_default()
    } else {
        LabelAt::Inside
    };
    let label_box = if object.has("label_box") {
        let box_ = object.rect("label_box", problems);
        if let Some([x, y, w, h]) = box_ {
            let ok = [x, y, w, h].iter().all(|n| (0.0..=1.0).contains(n))
                && w > 0.0
                && h > 0.0
                && x + w <= 1.0005
                && y + h <= 1.0005;
            if !ok {
                problems.add(
                    object.path("label_box"),
                    "expected [x, y, w, h] fractions inside 0–1 with a positive size",
                );
                None
            } else if label_at != LabelAt::Inside {
                problems.add(
                    object.path("label_box"),
                    "label_box is only for an inside label",
                );
                None
            } else {
                Some([x, y, w, h])
            }
        } else {
            None
        }
    } else {
        None
    };
    if problems.len() > before {
        return None;
    }
    Some(ShapeData {
        parts,
        keep_aspect,
        label_at,
        label_box,
    })
}

/// Checks the unit-box path subset: `M L H V C Q Z`, coordinates within the slight overshoot.
fn validate_unit_path(d: &str) -> Result<(), String> {
    #[derive(Clone, Copy)]
    enum Token {
        Cmd(char),
        Num(f32),
    }
    let bytes = d.as_bytes();
    let mut tokens = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() || b == b',' {
            i += 1;
            continue;
        }
        if b.is_ascii_alphabetic() {
            let c = b as char;
            if !matches!(
                c,
                'M' | 'm' | 'L' | 'l' | 'H' | 'h' | 'V' | 'v' | 'C' | 'c' | 'Q' | 'q' | 'Z' | 'z'
            ) {
                return Err(format!(
                    "unsupported path command '{c}' (use M L H V C Q Z)"
                ));
            }
            tokens.push(Token::Cmd(c));
            i += 1;
            continue;
        }
        if matches!(b, b'+' | b'-' | b'.') || b.is_ascii_digit() {
            let start = i;
            if matches!(b, b'+' | b'-') {
                i += 1;
            }
            let mut digits = 0usize;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
                digits += 1;
            }
            if i < bytes.len() && bytes[i] == b'.' {
                i += 1;
                while i < bytes.len() && bytes[i].is_ascii_digit() {
                    i += 1;
                    digits += 1;
                }
            }
            if digits == 0 {
                return Err(format!("malformed number at byte {start}"));
            }
            if i < bytes.len() && matches!(bytes[i], b'e' | b'E') {
                i += 1;
                if i < bytes.len() && matches!(bytes[i], b'+' | b'-') {
                    i += 1;
                }
                let exp_start = i;
                while i < bytes.len() && bytes[i].is_ascii_digit() {
                    i += 1;
                }
                if i == exp_start {
                    return Err(format!("malformed exponent at byte {start}"));
                }
            }
            let text = &d[start..i];
            let number: f32 = text
                .parse()
                .map_err(|_| format!("malformed number {text:?}"))?;
            if !number.is_finite() {
                return Err(format!("number {text:?} is not finite"));
            }
            tokens.push(Token::Num(number));
            continue;
        }
        let ch = d[i..].chars().next().unwrap_or('?');
        return Err(format!("unexpected character {ch:?} in path"));
    }
    if tokens.is_empty() {
        return Err("path has no drawing commands".into());
    }
    let check = |x: f32, y: f32, cmd: char| -> Result<(), String> {
        if !(-0.1005..=1.1005).contains(&x) || !(-0.1005..=1.1005).contains(&y) {
            return Err(format!(
                "command {cmd} coordinate ({x:.4}, {y:.4}) is outside the unit box (-0.1..1.1)"
            ));
        }
        Ok(())
    };
    let mut index = 0usize;
    let mut current = (0.0f32, 0.0f32);
    let mut subpath_start = (0.0f32, 0.0f32);
    let mut first = true;
    while index < tokens.len() {
        let cmd = match tokens[index] {
            Token::Cmd(c) => {
                index += 1;
                c
            }
            Token::Num(_) => return Err("a command letter must precede path numbers".into()),
        };
        if first && !matches!(cmd, 'M' | 'm') {
            return Err("the first path command must be M or m".into());
        }
        first = false;
        if matches!(cmd, 'Z' | 'z') {
            current = subpath_start;
            continue;
        }
        let arity = match cmd {
            'M' | 'm' | 'L' | 'l' => 2usize,
            'H' | 'h' | 'V' | 'v' => 1,
            'C' | 'c' => 6,
            'Q' | 'q' => 4,
            _ => unreachable!(),
        };
        let relative = cmd.is_ascii_lowercase();
        let upper = cmd.to_ascii_uppercase();
        let mut groups = 0usize;
        while index < tokens.len() && matches!(tokens[index], Token::Num(_)) {
            let mut numbers = [0.0f32; 6];
            for slot in numbers.iter_mut().take(arity) {
                match tokens.get(index) {
                    Some(Token::Num(number)) => {
                        *slot = *number;
                        index += 1;
                    }
                    _ => return Err(format!("command {cmd} needs {arity} numbers per group")),
                }
            }
            groups += 1;
            let point = |dx: f32, dy: f32, cur: (f32, f32)| {
                if relative {
                    (cur.0 + dx, cur.1 + dy)
                } else {
                    (dx, dy)
                }
            };
            match upper {
                'M' => {
                    let p = point(numbers[0], numbers[1], current);
                    check(p.0, p.1, cmd)?;
                    current = p;
                    if groups == 1 {
                        subpath_start = p;
                    }
                }
                'L' => {
                    let p = point(numbers[0], numbers[1], current);
                    check(p.0, p.1, cmd)?;
                    current = p;
                }
                'H' => {
                    let x = if relative {
                        current.0 + numbers[0]
                    } else {
                        numbers[0]
                    };
                    check(x, current.1, cmd)?;
                    current = (x, current.1);
                }
                'V' => {
                    let y = if relative {
                        current.1 + numbers[0]
                    } else {
                        numbers[0]
                    };
                    check(current.0, y, cmd)?;
                    current = (current.0, y);
                }
                'Q' => {
                    let c = point(numbers[0], numbers[1], current);
                    let p = point(numbers[2], numbers[3], current);
                    check(c.0, c.1, cmd)?;
                    check(p.0, p.1, cmd)?;
                    current = p;
                }
                'C' => {
                    let c1 = point(numbers[0], numbers[1], current);
                    let c2 = point(numbers[2], numbers[3], current);
                    let p = point(numbers[4], numbers[5], current);
                    check(c1.0, c1.1, cmd)?;
                    check(c2.0, c2.1, cmd)?;
                    check(p.0, p.1, cmd)?;
                    current = p;
                }
                _ => unreachable!(),
            }
        }
        if groups == 0 {
            return Err(format!("command {cmd} has no numbers"));
        }
    }
    Ok(())
}

/// Replaces a placed shape's stencil, keeping its id, place, label, style overrides, group,
/// parent and connector bindings (with ports rebound like Change shape…).
pub(crate) fn replace_stencil(
    draft: &mut Draft,
    doc: &mut Document,
    id: &str,
    wanted: &str,
    registry: &Registry,
    host: &mut dyn Host,
    look_override: Option<IconLook>,
) -> Result<Vec<String>, String> {
    let index = doc
        .elements
        .iter()
        .position(|e| e.id == id)
        .ok_or_else(|| format!("No element called {id}"))?;
    let old = doc.elements[index].clone();
    if !matches!(
        old.kind.as_str(),
        "shape" | "image" | "rect" | "ellipse" | "diamond" | "triangle"
    ) {
        return Err(format!(
            "{id} is a {}; only shapes, icons, rect, ellipse and diamond can change shape",
            old.kind
        ));
    }
    let (pack, shape) = find_stencil(registry, wanted)?;
    if shape.kind == ShapeType::Component {
        return Err(format!(
            "stencil {}/{} is a component, not a path shape or icon",
            pack.meta.id, shape.id
        ));
    }
    let old_ports = crate::ports::ports_of(doc, &old);
    let mut label = old.label.clone();
    let mut label_style = old.style.clone();
    let mut old_label_ids: Vec<String> = Vec::new();
    if old.kind == "image"
        && let Some(group) = old.group.as_deref()
    {
        let mut found = false;
        for e in &doc.elements {
            if e.id != id
                && e.kind == "text"
                && e.group.as_deref() == Some(group)
                && e.label.as_deref().is_some_and(|t| !t.trim().is_empty())
            {
                if !found {
                    label = e.label.clone();
                    label_style = e.style.clone();
                    found = true;
                }
                old_label_ids.push(e.id.clone());
            }
        }
    }
    let old_default = old.stencil.as_ref().and_then(|stencil| {
        let (old_pack, old_shape) = registry.shape(&stencil.pack, &stencil.id)?;
        if old_shape.kind != ShapeType::Path {
            return None;
        }
        pack_style(doc, old_pack, old_shape).ok()
    });
    let old_is_pack_shape = old_default.is_some();
    let (base_fill, base_stroke, base_width) = match old.kind.as_str() {
        "image" => ("transparent".to_owned(), "transparent".to_owned(), 0.0),
        _ if old_is_pack_shape => old_default.clone().unwrap_or_default(),
        _ => (
            Style::default().fill,
            Style::default().stroke,
            Style::default().stroke_width,
        ),
    };
    let fill_override = old.kind != "image" && old.style.fill != base_fill;
    let stroke_override = old.kind != "image" && old.style.stroke != base_stroke;
    let width_override = old.kind != "image" && old.style.stroke_width != base_width;
    let old_size = [old.w, old.h];
    let natural = if shape.kind == ShapeType::Icon {
        shape
            .svg
            .as_deref()
            .and_then(|svg| crate::assets::sniff(svg.as_bytes()).ok().map(|(_, n)| n))
            .unwrap_or(shape.size)
    } else {
        shape.size
    };
    let new_size = if shape.keep_aspect
        && natural[0] > 0.0
        && natural[1] > 0.0
        && old_size[0] > 0.0
        && old_size[1] > 0.0
    {
        let scale = (old_size[0] / natural[0]).min(old_size[1] / natural[1]);
        [
            (natural[0] * scale).min(old_size[0]),
            (natural[1] * scale).min(old_size[1]),
        ]
    } else {
        old_size
    };
    let at = [old.x, old.y];
    let mut touched = Vec::new();
    let mut built: Vec<Element> = match shape.kind {
        ShapeType::Path => {
            let mut e = path_shape_element(doc, pack, shape, at, Some(new_size), label.as_deref())?;
            if fill_override {
                e.style.fill = old.style.fill.clone();
            }
            if stroke_override {
                e.style.stroke = old.style.stroke.clone();
            }
            if width_override {
                e.style.stroke_width = old.style.stroke_width;
            }
            e.style.opacity = old.style.opacity;
            e.style.fill_style = old.style.fill_style;
            e.style.fill_angle = old.style.fill_angle;
            e.style.dash = old.style.dash;
            if old.kind == "image" {
                e.style.font = label_style.font;
                e.style.font_size = label_style.font_size;
                e.style.align = label_style.align;
                e.style.text_color = label_style.text_color.clone();
            } else {
                e.style.font = old.style.font;
                e.style.font_size = old.style.font_size;
                e.style.align = old.style.align;
                e.style.text_color = old.style.text_color.clone();
            }
            e.style.corner_radius = 0.0;
            e.hand = old.hand;
            e.brush = old.brush;
            vec![e]
        }
        ShapeType::Icon => {
            let look = look_override
                .or_else(|| crate::icons::look_of(&old))
                .unwrap_or_else(|| Settings::load().icon_look);
            let icon_style = IconStyle {
                stroke: if stroke_override {
                    old.style.stroke.clone()
                } else {
                    "auto".into()
                },
                stroke_width: if width_override {
                    old.style.stroke_width
                } else {
                    crate::icons::DEFAULT_STROKE_WIDTH
                },
                hand: old.hand,
                opacity: old.style.opacity,
                font: label_style.font.or(old.style.font),
                font_size: label_style.font_size.or(old.style.font_size),
                text_color: label_style
                    .text_color
                    .clone()
                    .or_else(|| old.style.text_color.clone()),
                align: label_style.align.or(old.style.align),
            };
            let mut elems = icon_elements(
                host,
                pack,
                shape,
                at,
                Some(new_size),
                label.as_deref(),
                look,
                &icon_style,
            )?;
            if let Some(main) = elems.first_mut() {
                if look == IconLook::Ink && fill_override {
                    main.style.fill = old.style.fill.clone();
                    main.style.fill_style = old.style.fill_style;
                }
                if look == IconLook::Picture {
                    main.label = None;
                }
            }
            elems
        }
        ShapeType::Component => unreachable!("checked above"),
    };
    let has_label_child = built.len() > 1;
    let main = &mut built[0];
    main.id = old.id.clone();
    main.x = old.x;
    main.y = old.y;
    main.w = new_size[0];
    main.h = new_size[1];
    main.rotation = old.rotation;
    main.group = old.group.clone();
    main.parent = old.parent.clone();
    main.pin = old.pin;
    main.locked = old.locked;
    main.hidden = old.hidden;
    main.author = old.author.or(Some(Author::Ai));
    main.stage = old.stage;
    if old.kind == "image" && has_label_child {
        // The old label text is gone; the new icon's label is its grouped text child.
        main.label = None;
    }
    if has_label_child {
        let group = old
            .group
            .clone()
            .unwrap_or_else(|| format!("icon-{}", uuid::Uuid::new_v4().simple()));
        built[0].group = Some(group.clone());
        let parent = built[0].parent.clone();
        for child in built.iter_mut().skip(1) {
            child.id = draft.new_id();
            child.group = Some(group.clone());
            child.parent = parent.clone();
            child.author = Some(Author::Ai);
            touched.push(child.id.clone());
        }
    }
    let main_ports = built[0].ports.clone();
    let new_ports: Vec<(String, [f32; 2])> =
        main_ports.iter().map(|p| (p.name.clone(), p.at)).collect();
    doc.elements.retain(|e| !old_label_ids.contains(&e.id));
    let Some(index) = doc.elements.iter().position(|e| e.id == id) else {
        return Err(format!("No element called {id}"));
    };
    doc.elements[index] = built.remove(0);
    for (offset, child) in built.into_iter().enumerate() {
        doc.elements.insert(index + 1 + offset, child);
    }
    // Rebind connector ends that used a named port: same name, else nearest new port, else edge.
    let new_ports_ref = &new_ports;
    let old_ports_ref = &old_ports;
    for e in &mut doc.elements {
        if e.id == id {
            continue;
        }
        let Some(bindings) = e.bindings.as_mut() else {
            continue;
        };
        if bindings.start_id.as_deref() == Some(id) {
            rebind_end(bindings, true, new_ports_ref, old_ports_ref);
        }
        if bindings.end_id.as_deref() == Some(id) {
            rebind_end(bindings, false, new_ports_ref, old_ports_ref);
        }
    }
    crate::ports::refresh(doc);
    Ok(touched)
}

fn rebind_end(
    bindings: &mut Bindings,
    start: bool,
    new_ports: &[(String, [f32; 2])],
    old_ports: &[(String, [f32; 2])],
) {
    let (old_name, old_anchor) = if start {
        (bindings.start_port.clone(), bindings.start_anchor.clone())
    } else {
        (bindings.end_port.clone(), bindings.end_anchor.clone())
    };
    let Some(old_name) = old_name else {
        return;
    };
    let old_at = match old_anchor {
        Some(Anchor::At(p)) => p,
        _ => old_ports
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(&old_name))
            .map(|(_, at)| *at)
            .unwrap_or([0.5, 0.5]),
    };
    let chosen = new_ports
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(&old_name))
        .or_else(|| {
            new_ports.iter().min_by(|a, b| {
                let da = (a.1[0] - old_at[0]).powi(2) + (a.1[1] - old_at[1]).powi(2);
                let db = (b.1[0] - old_at[0]).powi(2) + (b.1[1] - old_at[1]).powi(2);
                da.total_cmp(&db)
            })
        });
    if start {
        match chosen {
            Some((name, at)) => {
                bindings.start_port = Some(name.clone());
                bindings.start_anchor = Some(Anchor::At(*at));
            }
            None => {
                bindings.start_port = None;
                bindings.start_anchor = None;
            }
        }
    } else {
        match chosen {
            Some((name, at)) => {
                bindings.end_port = Some(name.clone());
                bindings.end_anchor = Some(Anchor::At(*at));
            }
            None => {
                bindings.end_port = None;
                bindings.end_anchor = None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::Settings;
    use crate::canvas_api::testing::Recorder;
    use crate::packs::Registry;
    use std::fs;
    use uuid::Uuid;

    fn icon_registry() -> (std::path::PathBuf, Registry) {
        let root =
            std::env::temp_dir().join(format!("crtalo-icon-api-{}", Uuid::new_v4().simple()));
        let data = root.join("data");
        let folder = data.join("packs").join("icons");
        fs::create_dir_all(&folder).unwrap();
        let pack = json!({
            "format": "crtalo-pack/1",
            "id": "icons",
            "name": "Icon fixture",
            "version": "1.0.0",
            "license": { "name": "MIT", "attribution": "Test" },
            "description": "A tiny icon pack for the script API test.",
            "categories": [{ "id": "cloud", "name": "Cloud" }],
            "shapes": [{
                "id": "box",
                "name": "Box icon",
                "category": "cloud",
                "keywords": ["box", "container"],
                "type": "icon",
                "size": [64, 64],
                "keep_aspect": true,
                "svg": "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 24 24\" width=\"24\" height=\"24\"><rect x=\"2\" y=\"2\" width=\"20\" height=\"20\" fill=\"#1168bd\"/></svg>",
                "label": { "at": "below" },
                "ports": "box"
            }]
        });
        fs::write(folder.join("pack.json"), serde_json::to_vec(&pack).unwrap()).unwrap();
        let registry = Registry::load_in(&data, &Settings::default());
        (root, registry)
    }

    #[test]
    fn icon_stencils_place_in_picture_and_ink_looks() {
        let (root, registry) = icon_registry();
        let (pack, shape) = find_stencil(&registry, "icons/box").expect("icon stencil");
        let doc = Document::default();
        let mut host = Recorder::default();
        let style = IconStyle::default();
        let picture = place_stencil(
            &doc,
            &mut host,
            pack,
            shape,
            [100.0, 100.0],
            None,
            Some("Box"),
            Some(IconLook::Picture),
            &style,
            None,
        )
        .unwrap();
        assert_eq!(picture.len(), 2, "picture icon and its grouped label");
        assert_eq!(picture[0].kind, "image");
        assert_eq!(picture[0].ports.len(), 4);
        assert_eq!(picture[0].stencil.as_ref().unwrap().id, "box");
        assert_eq!(picture[0].w, 64.0);
        assert_eq!(picture[1].kind, "text");
        assert_eq!(picture[1].label.as_deref(), Some("Box"));
        assert_eq!(picture[0].group, picture[1].group);
        assert_eq!(host.images.len(), 1, "the SVG is stored through the host");
        assert!(picture[0].image.as_ref().unwrap().asset.ends_with(".svg"));

        let ink = place_stencil(
            &doc,
            &mut host,
            pack,
            shape,
            [100.0, 300.0],
            None,
            Some("Box"),
            Some(IconLook::Ink),
            &style,
            None,
        )
        .unwrap();
        assert_eq!(ink.len(), 1);
        assert_eq!(ink[0].kind, "shape");
        assert_eq!(ink[0].stencil.as_ref().unwrap().pack, "icons");
        assert_eq!(ink[0].ports.len(), 4);
        assert_eq!(ink[0].label.as_deref(), Some("Box"));
        assert_eq!(ink[0].style.fill_style, FillStyle::Marker);
        assert!(!ink[0].shape.as_ref().unwrap().parts.is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn pack_tokens_resolve_against_the_drawing_then_the_pack() {
        let root = std::env::temp_dir().join(format!("crtalo-tokens-{}", Uuid::new_v4().simple()));
        let packs_dir = root.join("data").join("packs").join("themed");
        fs::create_dir_all(&packs_dir).unwrap();
        fs::write(
            packs_dir.join("pack.json"),
            serde_json::to_vec(&json!({
                "format": "crtalo-pack/1",
                "id": "themed",
                "name": "Themed fixture",
                "version": "1.0.0",
                "license": {"name": "MIT"},
                "description": "Token resolution fixture.",
                "tokens": {
                    "box-fill": "#e0f2fe",
                    "box-stroke": "#438dd5"
                },
                "shapes": [{
                    "id": "box",
                    "name": "Box",
                    "type": "path",
                    "size": [140, 80],
                    "parts": [{"d": "M0 0 L1 0 L1 1 L0 1 Z"}],
                    "label": {"at": "inside"},
                    "ports": "box",
                    "style": {"fill": "$box-fill", "stroke": "$box-stroke", "stroke_width": 2}
                }]
            }))
            .unwrap(),
        )
        .unwrap();
        let registry = Registry::load_in(&root.join("data"), &Settings::default());
        let (themed, box_shape) = find_stencil(&registry, "themed/box").unwrap();
        let doc = Document::default();
        let (fill, stroke, width) = pack_style(&doc, themed, box_shape).unwrap();
        assert_eq!(fill, "#e0f2fe");
        assert_eq!(stroke, "#438dd5");
        assert_eq!(width, 2.0);
        let mut tuned = Document::default();
        tuned.tokens.push(crate::components::DesignToken {
            name: "box-fill".into(),
            kind: crate::components::TokenKind::Color,
            value: "#abcdef".into(),
        });
        let (fill, stroke, _) = pack_style(&tuned, themed, box_shape).unwrap();
        assert_eq!(fill, "#abcdef");
        assert_eq!(stroke, "#438dd5");
        let (flow, process) = find_stencil(&registry, "flowchart/process").unwrap();
        let (fill, stroke, _) = pack_style(&doc, flow, process).unwrap();
        assert_eq!(fill, "transparent");
        assert_eq!(stroke, "auto");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn replacing_a_stencil_rebinds_ports_by_nearest_and_keeps_overrides() {
        use crate::canvas_api::{Draft, Mode, Profile};
        use crate::scene::{Anchor, Bindings};
        let root = std::env::temp_dir().join(format!("crtalo-replace-{}", Uuid::new_v4().simple()));
        let registry = Registry::load_in(&root.join("data"), &Settings::default());
        let (flow, process) = find_stencil(&registry, "flowchart/process").unwrap();
        let doc = Document::default();
        let mut host = Recorder::default();
        let style = IconStyle::default();
        let mut old = place_stencil(
            &doc,
            &mut host,
            flow,
            process,
            [100.0, 100.0],
            Some([160.0, 80.0]),
            Some("Step"),
            None,
            &style,
            None,
        )
        .unwrap()
        .remove(0);
        old.id = "a".into();
        old.style.fill = "#ff0000".into();
        old.ports = vec![Port {
            name: "out".into(),
            at: [0.0, 0.5],
        }];
        let mut doc = Document::default();
        doc.elements.push(old);
        let mut arrow = Element::new("arrow", 0.0, 0.0);
        arrow.id = "arr".into();
        arrow.w = 40.0;
        arrow.points = vec![[0.0, 0.0], [40.0, 0.0]];
        let bindings = Bindings {
            end_id: Some("a".into()),
            end_port: Some("out".into()),
            end_anchor: Some(Anchor::At([0.0, 0.5])),
            ..Default::default()
        };
        arrow.bindings = Some(bindings);
        doc.elements.push(arrow);
        let mut draft = Draft::new(Document::default(), 0, Profile::Headless, Mode::Draw);
        replace_stencil(
            &mut draft,
            &mut doc,
            "a",
            "bpmn/gateway-exclusive",
            &registry,
            &mut host,
            None,
        )
        .unwrap();
        let shape = doc.elements.iter().find(|e| e.id == "a").unwrap();
        assert_eq!(shape.stencil.as_ref().unwrap().id, "gateway-exclusive");
        assert_eq!(shape.label.as_deref(), Some("Step"));
        assert_eq!(shape.style.fill, "#ff0000", "style override kept");
        assert_eq!(
            (shape.w, shape.h),
            (80.0, 80.0),
            "aspect fit in the old box"
        );
        assert_eq!((shape.x, shape.y), (100.0, 100.0));
        let arrow = doc.elements.iter().find(|e| e.id == "arr").unwrap();
        let b = arrow.bindings.as_ref().unwrap();
        assert_eq!(b.end_port.as_deref(), Some("w"));
        assert_eq!(b.end_anchor, Some(Anchor::At([0.0, 0.5])));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn raw_parts_reject_wrong_units_and_extra_outlines() {
        let mut problems = Problems::default();
        let value = json!({"parts": [
            {"d": "M0.2 0.2 L0.2 0.8", "paint": "outline"},
            {"d": "M0 0 L2 2", "paint": "stroke"}
        ]});
        let object = Object::read(&value, "", &[("parts", &[])], &mut problems);
        assert!(read_raw_shape(&object, &mut problems).is_none());
        assert!(
            problems.to_string().contains("outside the unit box"),
            "{problems}"
        );
    }
}
