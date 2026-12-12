//! Reusable component masters, linked instances, parameters, ports, design tokens,
//! named styles and the shared project library, as one MCP tool.
//!
//! Every operation is a thin, validating surface over the pure core in
//! crate::components: the tool clones the draft document, runs one core operation
//! on the clone, and accepts the clone through the draft, so a core error, a scope
//! refusal or a validation failure leaves the drawing untouched and spends no
//! revision. Read operations (list, get, export_library) never accept.
//!
//! Scope and locks: the named elements of an operation must be inside the draft
//! scope (Draft::may_edit), and Draft::accept re-checks the whole resulting
//! patch, including every element a propagation reaches, against the scope and
//! the lock state, so an out-of-scope or locked element anywhere in the blast
//! radius refuses the call atomically. Library import and export are data-only
//! JSON values in the call and the answer; no path is read or written.
use super::args::{Field, Object, Problems, at};
use super::{Draft, Host, Outcome, ToolResult, draw, review};
use crate::components::{
    self, End, ImportConflict, NamedStyle, ParamDef, ParamKind, ParamValue, TokenKind,
};
use crate::scene::{Dash, Document, Font, valid_color};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashSet};

const OPS: &[&str] = &[
    "list",
    "get",
    "create",
    "insert",
    "update",
    "set_param",
    "reset",
    "detach",
    "adopt",
    "rename_master",
    "delete_master",
    "add_port",
    "rename_port",
    "move_port",
    "remove_port",
    "bind_port",
    "define_token",
    "set_token",
    "rename_token",
    "delete_token",
    "define_style",
    "update_style",
    "apply_style",
    "remove_style",
    "clear_style",
    "propagate",
    "export_library",
    "import_library",
];

/// The one element a call acts on. Direct editor/live calls name it `id` and headless
/// calls name it `element_id` (their `id` is the drawing); accepting both spellings in
/// every profile is what lets a script - which strips the drawing `id` before the call
/// reaches a handler - address the element as `element_id` in editor and live drafts
/// too. Naming both with different values is reported as a conflict by `Object::read`.
const TARGET: &str = "id";

fn fields() -> Vec<Field> {
    vec![
        ("op", &[]),
        (TARGET, &["element_id"]),
        ("ids", &["elements"]),
        ("master", &["component"]),
        ("name", &[]),
        ("new_name", &["new"]),
        ("old", &[]),
        ("at", &["centre", "center", "position"]),
        ("params", &["parameter_values"]),
        ("parameters", &["params_def"]),
        ("replace", &[]),
        ("value", &[]),
        ("kind", &[]),
        ("end", &[]),
        ("target", &["to"]),
        ("port", &[]),
        ("template_id", &["template"]),
        ("masters", &[]),
        ("library", &[]),
        ("text", &["source"]),
        ("conflict", &[]),
        ("style", &["style_id", "named_style"]),
        ("stroke", &["color", "colour"]),
        ("fill", &[]),
        ("text_color", &["textColor"]),
        ("stroke_width", &[]),
        ("corner_radius", &[]),
        ("opacity", &[]),
        ("font_size", &[]),
        ("dash", &[]),
        ("fill_style", &[]),
        ("font", &[]),
        ("align", &[]),
    ]
}

fn master_id(document: &Document, text: &str) -> Option<String> {
    components::master(document, text)
        .map(|m| m.id.clone())
        .or_else(|| components::master_by_name(document, text).map(|m| m.id.clone()))
}

fn style_id(document: &Document, text: &str) -> Option<String> {
    components::named_style(document, text)
        .map(|s| s.id.clone())
        .or_else(|| components::named_style_by_name(document, text).map(|s| s.id.clone()))
}

fn one_element(
    draft: &Draft,
    object: &Object,
    field: &'static str,
    problems: &mut Problems,
) -> Option<String> {
    let name = object.id(field, problems)?;
    let found = draft.resolve(std::slice::from_ref(&name), &object.path(field), problems);
    match found.as_slice() {
        [id] => Some(id.clone()),
        _ => {
            if found.len() > 1 {
                problems.add(
                    object.path(field),
                    format!(
                        "{name:?} is a group of {}; name one element of the instance instead",
                        found.len()
                    ),
                );
            }
            None
        }
    }
}

fn many_elements(
    draft: &Draft,
    object: &Object,
    field: &'static str,
    problems: &mut Problems,
) -> Option<Vec<String>> {
    if !object.has(field) {
        return None;
    }
    let names = object.strings(field, 2_000, problems);
    if names.is_empty() {
        problems.add(object.path(field), "give at least one element id");
        return None;
    }
    Some(draft.resolve(&names, &object.path(field), problems))
}

fn editable(draft: &Draft, ids: &[String], path: &str, problems: &mut Problems, what: &str) {
    for id in ids {
        if !draft.may_edit(id) {
            problems.add(
                path,
                format!("{id} is outside what this request may change ({what})"),
            );
        } else if draft.element(id).is_some_and(|e| e.locked) {
            problems.add(path, format!("{id} is locked; unlock it first ({what})"));
        }
    }
}

fn changed_ids(before: &Document, after: &Document) -> Vec<String> {
    let old: std::collections::HashMap<&str, &crate::scene::Element> =
        before.elements.iter().map(|e| (e.id.as_str(), e)).collect();
    after
        .elements
        .iter()
        .filter(|e| old.get(e.id.as_str()).is_none_or(|o| *o != *e))
        .map(|e| e.id.clone())
        .collect()
}

fn finish(
    draft: &mut Draft,
    next: Document,
    host: &mut dyn Host,
    touched: Vec<String>,
    mut extra: Map<String, Value>,
) -> Outcome {
    // The patch carries the library sections this op changed (see
    // Draft::patch and scene::Patch), so a masters/tokens/styles change
    // commits on the window with its elements as one undo step. Whether it
    // may is decided in Draft::accept through the scope check: only a
    // whole-drawing scope may change the library, and a confined scope is
    // refused there whole, before anything is accepted.
    draft.accept(next, None, host)?;
    let mut warnings = review::off_canvas(draft, &touched);
    warnings.extend(review::general(draft));
    let mut result = draw::receipt(draft, &touched, warnings);
    let base = result.value.as_object().cloned().unwrap_or_default();
    let mut merged = base;
    merged.extend(std::mem::take(&mut extra));
    result.value = Value::Object(merged);
    Ok(result)
}

fn param_value(value: &Value) -> Option<ParamValue> {
    match value {
        Value::String(s) => Some(ParamValue::Text(s.clone())),
        Value::Bool(b) => Some(ParamValue::Bool(*b)),
        Value::Number(n) => n.as_f64().map(ParamValue::Number),
        _ => None,
    }
}

fn param_kind(text: &str) -> Option<ParamKind> {
    match text.trim().to_lowercase().as_str() {
        "text" => Some(ParamKind::Text),
        "number" | "integer" | "float" => Some(ParamKind::Number),
        "bool" | "boolean" => Some(ParamKind::Bool),
        "color" | "colour" => Some(ParamKind::Color),
        _ => None,
    }
}

fn kind_for(property: &str) -> Option<ParamKind> {
    match property {
        "label" => Some(ParamKind::Text),
        "width" | "height" => Some(ParamKind::Number),
        "visible" => Some(ParamKind::Bool),
        "stroke" | "fill" | "text_color" => Some(ParamKind::Color),
        _ => None,
    }
}

fn default_for(kind: ParamKind) -> ParamValue {
    match kind {
        ParamKind::Text | ParamKind::Color => ParamValue::Text(String::new()),
        ParamKind::Number => ParamValue::Number(0.0),
        ParamKind::Bool => ParamValue::Bool(false),
    }
}

fn read_parameters(object: &Object, problems: &mut Problems) -> Vec<ParamDef> {
    const KNOWN: &[Field] = &[
        ("name", &[]),
        ("kind", &[]),
        ("default", &["value"]),
        ("template_id", &["template", "on"]),
        ("property", &["drives", "target"]),
    ];
    let mut out = Vec::new();
    for (i, item) in object
        .list("parameters", components::MAX_PARAMS, problems)
        .iter()
        .enumerate()
    {
        let path = at(&object.path("parameters"), i);
        let own = Object::read(item, &path, KNOWN, problems);
        let Some(name) = own
            .text("name", 80, problems)
            .filter(|n| !n.trim().is_empty())
        else {
            problems.add(own.path("name"), "a parameter needs a name");
            continue;
        };
        let property = own
            .text("property", 40, problems)
            .unwrap_or_else(|| "label".to_owned());
        let Some(expected) = kind_for(&property) else {
            problems.add(
                own.path("property"),
                format!("unknown property {property:?}; use label, stroke, fill, text_color, visible, width or height"),
            );
            continue;
        };
        let kind = match own.text("kind", 20, problems) {
            Some(text) => match param_kind(&text) {
                Some(kind) => kind,
                None => {
                    problems.add(
                        own.path("kind"),
                        format!("{text:?} is not a kind; use text, number, bool or color"),
                    );
                    continue;
                }
            },
            None => expected,
        };
        if kind != expected {
            problems.add(
                own.path("kind"),
                format!(
                    "parameter {name} drives {property} but is a {} parameter",
                    kind.name()
                ),
            );
            continue;
        }
        let default = match own.get("default") {
            Some(value) => match param_value(value) {
                Some(value) => value,
                None => {
                    problems.add(
                        own.path("default"),
                        "a parameter default is text, a number or true/false",
                    );
                    continue;
                }
            },
            None => default_for(kind),
        };
        let mut def = ParamDef::new(&name, kind, default);
        def.property = property;
        if let Some(template_id) = own.text("template_id", 128, problems) {
            def.template_id = Some(template_id);
        }
        out.push(def);
    }
    out
}

fn read_params(object: &Object, problems: &mut Problems) -> BTreeMap<String, ParamValue> {
    let mut out = BTreeMap::new();
    let Some(Value::Object(map)) = object.get("params") else {
        return out;
    };
    for (name, value) in map {
        match param_value(value) {
            Some(value) => {
                out.insert(name.clone(), value);
            }
            None => problems.add(
                object.path("params"),
                format!("parameter {name:?} must be text, a number or true/false"),
            ),
        }
    }
    out
}

fn read_style(object: &Object, base: Option<&NamedStyle>, problems: &mut Problems) -> NamedStyle {
    let mut style = base.cloned().unwrap_or(NamedStyle {
        id: String::new(),
        name: String::new(),
        stroke: None,
        fill: None,
        text_color: None,
        stroke_width: None,
        corner_radius: None,
        opacity: None,
        font_size: None,
        dash: None,
        fill_style: None,
        font: None,
        align: None,
    });
    for (field, slot) in [
        ("stroke", &mut style.stroke),
        ("fill", &mut style.fill),
        ("text_color", &mut style.text_color),
    ] {
        if let Some(value) = object.text(field, 128, problems) {
            *slot = Some(value);
        }
    }
    if let Some(value) = object.number("stroke_width", 0.0..=1_000.0, problems) {
        style.stroke_width = Some(value);
    }
    if let Some(value) = object.number("corner_radius", 0.0..=1_000.0, problems) {
        style.corner_radius = Some(value);
    }
    if let Some(value) = object.number("opacity", 0.0..=1.0, problems) {
        style.opacity = Some(value);
    }
    if let Some(value) = object.number("font_size", 1.0..=2_000.0, problems) {
        style.font_size = Some(value);
    }
    if let Some(value) = object.one_of("dash", Dash::NAMES, Dash::parse, &[], problems) {
        style.dash = Some(value);
    }
    if let Some(value) = object.fill_style("fill_style", problems) {
        style.fill_style = Some(value);
    }
    if let Some(value) = object.one_of("font", Font::NAMES, Font::parse, &[], problems) {
        style.font = Some(value);
    }
    if let Some(value) = object.align(problems) {
        style.align = Some(value);
    }
    style
}

fn check_style_colours(style: &NamedStyle, path: &str, problems: &mut Problems) {
    for value in [&style.stroke, &style.fill, &style.text_color]
        .into_iter()
        .flatten()
    {
        if !value.starts_with('$') && !valid_color(value) {
            problems.add(
                path,
                format!("{value:?} is not a colour or a token reference"),
            );
        }
    }
}

fn master_summary(m: &components::ComponentMaster) -> Value {
    json!({
        "id": m.id,
        "name": m.name,
        "description": m.description,
        "revision": m.revision,
        "size": m.size,
        "root_template_id": m.root_template_id,
        "templates": m.elements.iter().map(|e| e.id.clone()).collect::<Vec<_>>(),
        "ports": m.ports.iter().map(|p| json!({"name":p.name,"template_id":p.template_id,"at":p.at})).collect::<Vec<_>>(),
        "parameters": m.parameters.iter().map(|p| {
            let mut v = json!({"name":p.name,"kind":p.kind.name(),"default":serde_json::to_value(&p.default).unwrap_or(Value::Null),"property":p.property});
            if let Some(t) = &p.template_id { v["template_id"] = json!(t); }
            v
        }).collect::<Vec<_>>(),
    })
}

fn instance_summary(document: &Document, info: &components::InstanceInfo) -> Value {
    json!({
        "group": info.group,
        "root_id": info.root_id,
        "master_id": info.master_id,
        "master": components::master(document, &info.master_id).map(|m| m.name.clone()),
        "params": serde_json::to_value(&info.params).unwrap_or(Value::Null),
    })
}

pub(super) fn components(draft: &mut Draft, arguments: &Value, host: &mut dyn Host) -> Outcome {
    let target = TARGET;
    let mut problems = Problems::default();
    let call = Object::read(arguments, "", &fields(), &mut problems);
    let Some(op) = call.text("op", 40, &mut problems) else {
        problems.add("op", format!("give an op: {}", OPS.join(", ")));
        return Err(problems);
    };
    if !OPS.contains(&op.as_str()) {
        problems.add("op", format!("unknown op {op:?}; use {}", OPS.join(", ")));
        return Err(problems);
    }

    match op.as_str() {
        "list" => {
            problems.check()?;
            let document = &draft.document;
            return Ok(ToolResult::ok(json!({
                "masters": document.components.iter().map(master_summary).collect::<Vec<_>>(),
                "tokens": document.tokens.iter().map(|t| json!({"name":t.name,"kind":match t.kind { TokenKind::Color => "color", TokenKind::Text => "text" },"value":t.value})).collect::<Vec<_>>(),
                "named_styles": document.named_styles.iter().map(|s| serde_json::to_value(s).unwrap_or(Value::Null)).collect::<Vec<_>>(),
                "instances": components::instances(document, None).iter().map(|i| instance_summary(document, i)).collect::<Vec<_>>(),
            })));
        }
        "get" => {
            problems.check()?;
            let document = &draft.document;
            if let Some(text) = call.text("master", 200, &mut problems) {
                let Some(id) = master_id(document, &text) else {
                    return Err(Problems::one(
                        "master",
                        format!("no component master called {text:?}"),
                    ));
                };
                let m = components::master(document, &id).unwrap();
                return Ok(ToolResult::ok(json!({"master": master_summary(m)})));
            }
            let Some(id) = one_element(draft, &call, target, &mut problems) else {
                problems.add(
                    target,
                    "give the id of an instance element (or master: for its definition)",
                );
                return Err(problems);
            };
            let Some(info) = components::locate_instance(document, &id) else {
                return Err(Problems::one(
                    target,
                    format!("{id} is not part of a component instance"),
                ));
            };
            let m = components::master(document, &info.master_id);
            let effective: Map<String, Value> = m
                .map(|m| {
                    m.parameters
                        .iter()
                        .map(|p| {
                            let value = info.params.get(&p.name).unwrap_or(&p.default);
                            (
                                p.name.clone(),
                                serde_json::to_value(value).unwrap_or(Value::Null),
                            )
                        })
                        .collect()
                })
                .unwrap_or_default();
            let elements: Vec<Value> = components::instance_elements(document, &info.group)
                .iter()
                .map(|e| {
                    let link = e.component.as_ref().unwrap();
                    json!({
                        "id": e.id,
                        "template_id": link.template_id,
                        "kind": e.kind,
                        "root": link.root,
                        "label": e.label,
                        "x": e.x, "y": e.y, "w": e.w, "h": e.h,
                        "overrides": serde_json::to_value(&link.overrides).unwrap_or(Value::Null),
                    })
                })
                .collect();
            return Ok(ToolResult::ok(json!({
                "instance": instance_summary(document, &info),
                "master": m.map(master_summary),
                "effective_params": Value::Object(effective),
                "elements": elements,
            })));
        }
        "export_library" => {
            problems.check()?;
            let mut ids = Vec::new();
            for name in call.strings("masters", 512, &mut problems) {
                match master_id(&draft.document, &name) {
                    Some(id) => ids.push(id),
                    None => problems.add("masters", format!("no component master called {name:?}")),
                }
            }
            problems.check()?;
            let text = components::export_library(&draft.document, &ids)
                .map_err(|e| Problems::one("masters", e))?;
            let library: Value =
                serde_json::from_str(&text).unwrap_or_else(|_| json!({"text": text}));
            return Ok(ToolResult::ok(json!({"library": library})));
        }
        _ => {}
    }

    let mut next = draft.document.as_ref().clone();
    let mut touched: Vec<String> = Vec::new();
    let mut extra = Map::new();

    match op.as_str() {
        "create" => {
            let ids = many_elements(draft, &call, "ids", &mut problems).unwrap_or_default();
            let name = call.text("name", 80, &mut problems).unwrap_or_default();
            if name.trim().is_empty() {
                problems.add("name", "give the component a name");
            }
            let parameters = read_parameters(&call, &mut problems);
            editable(
                draft,
                &ids,
                "ids",
                &mut problems,
                "make a component from these elements",
            );
            problems.check()?;
            let replace = call.flag("replace", &mut problems).unwrap_or(false);
            let created_id = if replace {
                let (master, root) =
                    components::create_master_and_replace(&mut next, &name, &ids, parameters)
                        .map_err(|e| Problems::one("ids", e))?;
                touched = changed_ids(&draft.document, &next);
                extra.insert("root_id".into(), json!(root));
                extra.insert("replaced".into(), json!(true));
                master
            } else {
                let master = components::create_master(&mut next, &name, &ids, parameters)
                    .map_err(|e| Problems::one("ids", e))?;
                extra.insert("replaced".into(), json!(false));
                master
            };
            extra.insert("master_id".into(), json!(created_id.clone()));
            if let Some(m) = next.components.iter().find(|m| m.id == created_id) {
                extra.insert("master".into(), master_summary(m));
            }
        }
        "insert" => {
            let Some(master_text) = call.text("master", 200, &mut problems) else {
                problems.add("master", "give the master id or name to insert");
                return Err(problems);
            };
            let Some(id) = master_id(&draft.document, &master_text) else {
                return Err(Problems::one(
                    "master",
                    format!("no component master called {master_text:?}"),
                ));
            };
            let Some(at) = call.point("at", &mut problems) else {
                problems.add("at", "give the centre [x,y] to place the instance at");
                return Err(problems);
            };
            let params = read_params(&call, &mut problems);
            problems.check()?;
            let ids = components::instantiate(&mut next, &id, at, &params)
                .map_err(|e| Problems::one("params", e))?;
            touched = ids.clone();
            extra.insert("ids".into(), json!(ids.clone()));
            if let Some(first) = touched
                .first()
                .and_then(|i| next.elements.iter().find(|e| &e.id == i))
            {
                extra.insert(
                    "group".into(),
                    json!(draft.group_name(first.group.as_deref().unwrap_or(""))),
                );
                if let Some(root) = touched.iter().find_map(|i| {
                    next.elements
                        .iter()
                        .find(|e| &e.id == i)
                        .filter(|e| e.component.as_ref().is_some_and(|l| l.root))
                }) {
                    extra.insert("root_id".into(), json!(root.id));
                }
            }
        }
        "update" => {
            if call.has("ids") {
                let ids = many_elements(draft, &call, "ids", &mut problems).unwrap_or_default();
                editable(
                    draft,
                    &ids,
                    "ids",
                    &mut problems,
                    "update a component instance",
                );
                problems.check()?;
                let mut seen: HashSet<String> = HashSet::new();
                let mut roots: Vec<String> = Vec::new();
                for id in &ids {
                    match components::locate_instance(&draft.document, id) {
                        Some(info) => {
                            if seen.insert(info.group.clone()) {
                                roots.push(info.root_id);
                            }
                        }
                        None => {
                            problems.add("ids", format!("{id} is not part of a component instance"))
                        }
                    }
                }
                problems.check()?;
                let mut total = 0;
                for root in &roots {
                    total += components::update_instance(&mut next, root)
                        .map_err(|e| Problems::one("ids", e))?;
                }
                touched = changed_ids(&draft.document, &next);
                extra.insert("updated".into(), json!(roots.len()));
                extra.insert("elements".into(), json!(total));
            } else {
                let infos = components::instances(&draft.document, None);
                editable(
                    draft,
                    &infos.iter().map(|i| i.root_id.clone()).collect::<Vec<_>>(),
                    "op",
                    &mut problems,
                    "update all component instances",
                );
                problems.check()?;
                let total =
                    components::update_all(&mut next, None).map_err(|e| Problems::one("op", e))?;
                touched = changed_ids(&draft.document, &next);
                extra.insert("updated".into(), json!(infos.len()));
                extra.insert("elements".into(), json!(total));
            }
        }
        "set_param" => {
            let Some(id) = one_element(draft, &call, target, &mut problems) else {
                return Err(problems);
            };
            let Some(name) = call.text("name", 80, &mut problems) else {
                problems.add("name", "give the parameter name");
                return Err(problems);
            };
            let Some(value) = call.get("value").and_then(param_value) else {
                problems.add(
                    "value",
                    "give the parameter value: text, a number or true/false",
                );
                return Err(problems);
            };
            editable(
                draft,
                std::slice::from_ref(&id),
                target,
                &mut problems,
                "set a component parameter",
            );
            problems.check()?;
            components::set_param(&mut next, &id, &name, value)
                .map_err(|e| Problems::one(target, e))?;
            touched = changed_ids(&draft.document, &next);
            extra.insert("id".into(), json!(id));
            extra.insert("name".into(), json!(name));
        }
        "reset" => {
            let Some(id) = one_element(draft, &call, target, &mut problems) else {
                return Err(problems);
            };
            editable(
                draft,
                std::slice::from_ref(&id),
                target,
                &mut problems,
                "reset a component instance",
            );
            problems.check()?;
            let count =
                components::reset_instance(&mut next, &id).map_err(|e| Problems::one(target, e))?;
            touched = changed_ids(&draft.document, &next);
            extra.insert("elements".into(), json!(count));
        }
        "detach" => {
            let ids = many_elements(draft, &call, "ids", &mut problems).unwrap_or_default();
            editable(
                draft,
                &ids,
                "ids",
                &mut problems,
                "detach a component instance",
            );
            problems.check()?;
            let mut seen: HashSet<String> = HashSet::new();
            let mut total = 0;
            for id in &ids {
                let Some(info) = components::locate_instance(&draft.document, id) else {
                    problems.add("ids", format!("{id} is not part of a component instance"));
                    continue;
                };
                if seen.insert(info.group.clone()) {
                    total += components::detach_instance(&mut next, &info.root_id)
                        .map_err(|e| Problems::one("ids", e))?;
                }
            }
            problems.check()?;
            touched = changed_ids(&draft.document, &next);
            extra.insert("elements".into(), json!(total));
        }
        "adopt" => {
            let Some(id) = one_element(draft, &call, target, &mut problems) else {
                return Err(problems);
            };
            editable(
                draft,
                std::slice::from_ref(&id),
                target,
                &mut problems,
                "update the master from this instance",
            );
            problems.check()?;
            let master = components::adopt_to_master(&mut next, &id)
                .map_err(|e| Problems::one(target, e))?;
            touched = changed_ids(&draft.document, &next);
            extra.insert("master_id".into(), json!(master));
        }
        "rename_master" => {
            let Some(master) = master_ref(draft, &call, &mut problems) else {
                return Err(problems);
            };
            let Some(name) = call
                .text("name", 80, &mut problems)
                .filter(|n| !n.trim().is_empty())
            else {
                problems.add("name", "give the new name");
                return Err(problems);
            };
            problems.check()?;
            components::rename_master(&mut next, &master, &name)
                .map_err(|e| Problems::one("name", e))?;
            extra.insert("master_id".into(), json!(master));
            extra.insert("name".into(), json!(name));
        }
        "delete_master" => {
            let Some(master) = master_ref(draft, &call, &mut problems) else {
                return Err(problems);
            };
            problems.check()?;
            let detached = components::delete_master(&mut next, &master)
                .map_err(|e| Problems::one("master", e))?;
            touched = changed_ids(&draft.document, &next);
            extra.insert("master_id".into(), json!(master));
            extra.insert("detached".into(), json!(detached));
        }
        "add_port" => {
            let Some(master) = master_ref(draft, &call, &mut problems) else {
                return Err(problems);
            };
            let Some(name) = call.text("name", 64, &mut problems) else {
                problems.add("name", "give the connection point a name");
                return Err(problems);
            };
            let Some(template_id) = call.text("template_id", 128, &mut problems) else {
                problems.add("template_id", "give the template element the point sits on");
                return Err(problems);
            };
            let Some(at) = call.point("at", &mut problems) else {
                problems.add(
                    "at",
                    "give the point as [x,y] fractions of that template element",
                );
                return Err(problems);
            };
            problems.check()?;
            components::add_port(&mut next, &master, &name, &template_id, at)
                .map_err(|e| Problems::one("name", e))?;
            extra.insert("master_id".into(), json!(master));
            extra.insert(
                "port".into(),
                json!({"name":name,"template_id":template_id,"at":at}),
            );
        }
        "rename_port" => {
            let Some(master) = master_ref(draft, &call, &mut problems) else {
                return Err(problems);
            };
            let Some(old) = call.text("old", 64, &mut problems) else {
                problems.add("old", "give the connection point to rename");
                return Err(problems);
            };
            let new = call
                .text("new_name", 64, &mut problems)
                .or_else(|| call.text("name", 64, &mut problems));
            let Some(new) = new.filter(|n| !n.trim().is_empty()) else {
                problems.add("new_name", "give the new name");
                return Err(problems);
            };
            problems.check()?;
            components::rename_port(&mut next, &master, &old, &new)
                .map_err(|e| Problems::one("old", e))?;
            touched = changed_ids(&draft.document, &next);
            extra.insert("port".into(), json!(new));
        }
        "move_port" => {
            let Some(master) = master_ref(draft, &call, &mut problems) else {
                return Err(problems);
            };
            let Some(name) = call.text("name", 64, &mut problems) else {
                problems.add("name", "give the connection point to move");
                return Err(problems);
            };
            let Some(at) = call.point("at", &mut problems) else {
                problems.add(
                    "at",
                    "give the point as [x,y] fractions of its template element",
                );
                return Err(problems);
            };
            problems.check()?;
            components::move_port(&mut next, &master, &name, at)
                .map_err(|e| Problems::one("name", e))?;
            touched = changed_ids(&draft.document, &next);
            extra.insert("port".into(), json!({"name":name,"at":at}));
        }
        "remove_port" => {
            let Some(master) = master_ref(draft, &call, &mut problems) else {
                return Err(problems);
            };
            let Some(name) = call.text("name", 64, &mut problems) else {
                problems.add("name", "give the connection point to remove");
                return Err(problems);
            };
            problems.check()?;
            components::remove_port(&mut next, &master, &name)
                .map_err(|e| Problems::one("name", e))?;
            touched = changed_ids(&draft.document, &next);
            extra.insert("port".into(), json!(name));
        }
        "bind_port" => {
            let Some(connector) = one_element(draft, &call, target, &mut problems) else {
                return Err(problems);
            };
            let Some(target_id) = one_element(draft, &call, "target", &mut problems) else {
                return Err(problems);
            };
            let Some(end_name) = call.text("end", 20, &mut problems) else {
                problems.add("end", "give the end to bind: start or end");
                return Err(problems);
            };
            let end = match end_name.trim().to_lowercase().as_str() {
                "start" => End::Start,
                "end" => End::End,
                _ => {
                    problems.add(
                        "end",
                        format!("{end_name:?} is not an end; use start or end"),
                    );
                    return Err(problems);
                }
            };
            let port = call.text("port", 64, &mut problems);
            editable(
                draft,
                std::slice::from_ref(&connector),
                target,
                &mut problems,
                "bind a connector to a connection point",
            );
            problems.check()?;
            components::bind_port(&mut next, &connector, end, &target_id, port.as_deref())
                .map_err(|e| Problems::one("port", e))?;
            touched = vec![connector.clone()];
            extra.insert("id".into(), json!(connector));
            extra.insert("target".into(), json!(target_id));
            extra.insert(
                "port".into(),
                serde_json::to_value(&port).unwrap_or(Value::Null),
            );
        }
        "define_token" => {
            let Some(name) = call.text("name", 64, &mut problems) else {
                problems.add("name", "give the token a name");
                return Err(problems);
            };
            let Some(value) = call.text("value", 256, &mut problems) else {
                problems.add("value", "give the token value");
                return Err(problems);
            };
            let kind = match call.text("kind", 20, &mut problems) {
                Some(text) => match text.trim().to_lowercase().as_str() {
                    "text" => TokenKind::Text,
                    "color" | "colour" => TokenKind::Color,
                    _ => {
                        problems.add(
                            "kind",
                            format!("{text:?} is not a token kind; use color or text"),
                        );
                        TokenKind::Color
                    }
                },
                None => TokenKind::Color,
            };
            problems.check()?;
            components::define_token(&mut next, &name, kind, &value)
                .map_err(|e| Problems::one("name", e))?;
            extra.insert("token".into(), json!({"name":name,"value":value}));
        }
        "set_token" => {
            let Some(name) = call.text("name", 64, &mut problems) else {
                problems.add("name", "give the token name");
                return Err(problems);
            };
            let Some(value) = call.text("value", 256, &mut problems) else {
                problems.add(
                    "value",
                    "give the new token value; every style and instance using it re-resolves",
                );
                return Err(problems);
            };
            problems.check()?;
            let changed = components::set_token(&mut next, &name, &value)
                .map_err(|e| Problems::one("name", e))?;
            touched = changed_ids(&draft.document, &next);
            extra.insert("token".into(), json!(name));
            extra.insert("re_resolved".into(), json!(changed));
        }
        "rename_token" => {
            let Some(old) = call.text("name", 64, &mut problems) else {
                problems.add("name", "give the token to rename");
                return Err(problems);
            };
            let Some(new) = call
                .text("new_name", 64, &mut problems)
                .filter(|n| !n.trim().is_empty())
            else {
                problems.add("new_name", "give the new token name");
                return Err(problems);
            };
            problems.check()?;
            components::rename_token(&mut next, &old, &new)
                .map_err(|e| Problems::one("name", e))?;
            touched = changed_ids(&draft.document, &next);
            extra.insert("token".into(), json!(new));
        }
        "delete_token" => {
            let Some(name) = call.text("name", 64, &mut problems) else {
                problems.add("name", "give the token to delete");
                return Err(problems);
            };
            problems.check()?;
            components::delete_token(&mut next, &name).map_err(|e| Problems::one("name", e))?;
            extra.insert("token".into(), json!(name));
        }
        "define_style" => {
            let Some(name) = call
                .text("name", 80, &mut problems)
                .filter(|n| !n.trim().is_empty())
            else {
                problems.add("name", "give the style a name");
                return Err(problems);
            };
            let style = read_style(&call, None, &mut problems);
            check_style_colours(&style, "style", &mut problems);
            problems.check()?;
            if next.named_styles.len() >= components::MAX_STYLES {
                return Err(Problems::one(
                    "name",
                    "This drawing already has as many named styles as it can hold",
                ));
            }
            if components::named_style_by_name(&next, &name).is_some() {
                return Err(Problems::one(
                    "name",
                    format!("A style called {name} already exists"),
                ));
            }
            let id = format!("sty_{}", uuid::Uuid::new_v4().simple());
            let mut style = style;
            style.id = id.clone();
            style.name = name;
            next.named_styles.push(style.clone());
            extra.insert("style_id".into(), json!(id));
            extra.insert(
                "style".into(),
                serde_json::to_value(&style).unwrap_or(Value::Null),
            );
        }
        "update_style" => {
            let Some(text) = call
                .text(target, 200, &mut problems)
                .or_else(|| call.text("style", 200, &mut problems))
            else {
                problems.add(target, "give the style id or name to update");
                return Err(problems);
            };
            let Some(id) = style_id(&draft.document, &text) else {
                return Err(Problems::one(
                    target,
                    format!("no named style called {text:?}"),
                ));
            };
            let base = components::named_style(&draft.document, &id)
                .unwrap()
                .clone();
            let mut style = read_style(&call, Some(&base), &mut problems);
            if let Some(name) = call
                .text("name", 80, &mut problems)
                .filter(|n| !n.trim().is_empty())
            {
                style.name = name;
            }
            style.id = id.clone();
            check_style_colours(&style, "style", &mut problems);
            problems.check()?;
            let changed = components::update_named_style(&mut next, &id, &style)
                .map_err(|e| Problems::one("style", e))?;
            touched = changed_ids(&draft.document, &next);
            extra.insert("style_id".into(), json!(id));
            extra.insert("re_resolved".into(), json!(changed));
        }
        "apply_style" => {
            let ids = many_elements(draft, &call, "ids", &mut problems).unwrap_or_default();
            let Some(text) = call.text("style", 200, &mut problems) else {
                problems.add("style", "give the named style id or name to apply");
                return Err(problems);
            };
            let Some(id) = style_id(&draft.document, &text) else {
                return Err(Problems::one(
                    "style",
                    format!("no named style called {text:?}"),
                ));
            };
            editable(draft, &ids, "ids", &mut problems, "apply a named style");
            problems.check()?;
            let count = components::apply_named_style(&mut next, &ids, &id)
                .map_err(|e| Problems::one("style", e))?;
            touched = changed_ids(&draft.document, &next);
            extra.insert("style_id".into(), json!(id));
            extra.insert("elements".into(), json!(count));
        }
        "remove_style" => {
            let Some(text) = call
                .text(target, 200, &mut problems)
                .or_else(|| call.text("style", 200, &mut problems))
            else {
                problems.add(target, "give the style id or name to remove");
                return Err(problems);
            };
            let Some(id) = style_id(&draft.document, &text) else {
                return Err(Problems::one(
                    target,
                    format!("no named style called {text:?}"),
                ));
            };
            problems.check()?;
            let count = components::remove_named_style(&mut next, &id)
                .map_err(|e| Problems::one(target, e))?;
            touched = changed_ids(&draft.document, &next);
            extra.insert("style_id".into(), json!(id));
            extra.insert("elements".into(), json!(count));
        }
        "clear_style" => {
            let ids = many_elements(draft, &call, "ids", &mut problems).unwrap_or_default();
            editable(
                draft,
                &ids,
                "ids",
                &mut problems,
                "clear a named style reference",
            );
            problems.check()?;
            let count = components::clear_style_ref(&mut next, &ids);
            touched = changed_ids(&draft.document, &next);
            extra.insert("elements".into(), json!(count));
        }
        "propagate" => {
            problems.check()?;
            let changed =
                components::propagate_styles(&mut next).map_err(|e| Problems::one("op", e))?;
            touched = changed_ids(&draft.document, &next);
            extra.insert("re_resolved".into(), json!(changed));
        }
        "import_library" => {
            let text = if call.has("library") {
                match call.get("library") {
                    Some(value) => serde_json::to_string(value).unwrap_or_default(),
                    None => String::new(),
                }
            } else {
                call.text("text", 17_000_000, &mut problems)
                    .unwrap_or_default()
            };
            if text.is_empty() {
                problems.add(
                    "library",
                    "give the library JSON (as returned by export_library) or its text",
                );
            }
            if text.len() as u64 > components::MAX_LIBRARY_BYTES {
                problems.add("library", "that library is too large (16 MiB at most)");
            }
            let conflict = match call.text("conflict", 20, &mut problems) {
                Some(text) => match text.trim().to_lowercase().as_str() {
                    "rename" => ImportConflict::Rename,
                    "replace" => ImportConflict::Replace,
                    "skip" => ImportConflict::Skip,
                    _ => {
                        problems.add(
                            "conflict",
                            format!("{text:?} is not a conflict rule; use rename, replace or skip"),
                        );
                        ImportConflict::Rename
                    }
                },
                None => ImportConflict::Rename,
            };
            problems.check()?;
            let report = components::import_library(&mut next, &text, conflict)
                .map_err(|e| Problems::one("library", e))?;
            touched = changed_ids(&draft.document, &next);
            extra.insert(
                "report".into(),
                json!({
                    "masters_added": report.masters_added,
                    "masters_skipped": report.masters_skipped,
                    "tokens_added": report.tokens_added,
                    "tokens_skipped": report.tokens_skipped,
                    "styles_added": report.styles_added,
                    "styles_skipped": report.styles_skipped,
                }),
            );
        }
        _ => unreachable!("op checked above"),
    }

    problems.check()?;
    finish(draft, next, host, touched, extra)
}

fn master_ref(draft: &Draft, call: &Object, problems: &mut Problems) -> Option<String> {
    let Some(text) = call.text("master", 200, problems) else {
        problems.add("master", "give the master id or name");
        return None;
    };
    match master_id(&draft.document, &text) {
        Some(id) => Some(id),
        None => {
            problems.add("master", format!("no component master called {text:?}"));
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::Recorder;
    use super::super::{Draft, Edit, Mode, Profile, Scope};
    use crate::scene::{Document, Element};
    use serde_json::json;
    use std::collections::HashSet;

    fn rect(id: &str, x: f32, y: f32, w: f32, h: f32, label: &str) -> Element {
        let mut e = Element::new("rect", x, y);
        e.id = id.into();
        (e.w, e.h) = (w, h);
        if !label.is_empty() {
            e.label = Some(label.into());
        }
        e
    }

    fn text_el(id: &str, x: f32, y: f32, label: &str) -> Element {
        let mut e = Element::new("text", x, y);
        e.id = id.into();
        (e.w, e.h) = (160.0, 36.0);
        e.label = Some(label.into());
        e
    }

    fn button_draft() -> Draft {
        let doc = Document {
            elements: vec![
                rect("bg", 100.0, 100.0, 160.0, 48.0, ""),
                text_el("cap", 110.0, 106.0, "Save"),
            ],
            ..Document::default()
        };
        Draft::new(doc, 0, Profile::Headless, Mode::Diagram)
    }

    fn tool(d: &mut Draft, name: &str, args: &serde_json::Value) -> super::super::ToolResult {
        let mut host = Recorder::default();
        super::super::call(d, name, args, &mut host)
    }

    fn call(d: &mut Draft, args: serde_json::Value) -> serde_json::Value {
        tool(d, "components", &args).value
    }

    fn ok(d: &mut Draft, args: serde_json::Value) -> serde_json::Value {
        let r = tool(d, "components", &args);
        assert!(!r.error, "components {args} failed: {}", r.value);
        r.value
    }

    #[test]
    fn create_list_insert_and_set_param_round_trip() {
        let mut d = button_draft();
        let created = ok(
            &mut d,
            json!({"op":"create","name":"Button","ids":["bg","cap"],
            "parameters":[{"name":"label","default":"Save"}]}),
        );
        let master_id = created["master_id"].as_str().unwrap().to_owned();
        assert_eq!(created["master"]["name"], "Button");
        assert!(d.element("bg").is_some() && d.element("cap").is_some());
        let listed = ok(&mut d, json!({"op":"list"}));
        assert_eq!(listed["masters"].as_array().unwrap().len(), 1);
        assert_eq!(listed["masters"][0]["id"], master_id.as_str());
        assert!(
            listed["masters"][0]["ports"]
                .as_array()
                .unwrap()
                .iter()
                .any(|p| p["name"] == "right")
        );

        let inserted = ok(
            &mut d,
            json!({"op":"insert","master":"Button","at":[400,300],
            "params":{"label":"Delete"}}),
        );
        let ids = inserted["ids"].as_array().unwrap();
        assert_eq!(ids.len(), 2, "{inserted}");
        let root = inserted["root_id"].as_str().unwrap().to_owned();
        let labels: Vec<Option<String>> = ids
            .iter()
            .map(|i| d.element(i.as_str().unwrap()).unwrap().label.clone())
            .collect();
        assert!(
            labels.iter().any(|l| l.as_deref() == Some("Delete")),
            "{labels:?}"
        );

        let changed = ok(
            &mut d,
            json!({"op":"set_param","element_id":root,"name":"label","value":"Cancel"}),
        );
        assert!(changed["elements"].is_object(), "{changed}");
        // Updating re-derives the instance; find its elements again through list/get.
        let listed = ok(&mut d, json!({"op":"list"}));
        let fresh_root = listed["instances"][0]["root_id"]
            .as_str()
            .unwrap()
            .to_owned();
        let got = ok(&mut d, json!({"op":"get","element_id":fresh_root}));
        let labels: Vec<&serde_json::Value> = got["elements"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| &e["label"])
            .collect();
        assert!(labels.iter().any(|l| *l == "Cancel"), "{labels:?}");
        assert_eq!(d.element("cap").unwrap().label.as_deref(), Some("Save"));
    }

    #[test]
    fn create_and_replace_then_detach_keeps_concrete_elements() {
        let mut d = button_draft();
        let made = ok(
            &mut d,
            json!({"op":"create","name":"Chip","ids":["bg","cap"],"replace":true}),
        );
        let root = made["root_id"].as_str().unwrap().to_owned();
        assert!(d.element("bg").is_none(), "replace consumed the sources");
        assert!(d.element(&root).is_some());
        let before: Vec<String> = d
            .document
            .elements
            .iter()
            .filter(|e| e.component.is_some())
            .map(|e| e.id.clone())
            .collect();
        assert_eq!(before.len(), 2);
        let done = ok(&mut d, json!({"op":"detach","ids":[root]}));
        assert_eq!(done["elements"], 2);
        assert!(d.document.elements.iter().all(|e| e.component.is_none()));
        assert_eq!(d.document.elements.len(), 2, "content kept");
    }

    #[test]
    fn token_change_propagates_to_instances_and_manual_edit_becomes_an_override() {
        let mut d = button_draft();
        ok(
            &mut d,
            json!({"op":"define_token","name":"brand","kind":"color","value":"#112233"}),
        );
        let styled = ok(
            &mut d,
            json!({"op":"define_style","name":"Brand box","fill":"$brand","stroke":"#000000"}),
        );
        let style_id = styled["style_id"].as_str().unwrap().to_owned();
        ok(
            &mut d,
            json!({"op":"apply_style","ids":["bg"],"style":style_id}),
        );
        assert_eq!(d.element("bg").unwrap().style.fill, "#112233");
        ok(
            &mut d,
            json!({"op":"create","name":"Button","ids":["bg","cap"]}),
        );
        let inserted = ok(
            &mut d,
            json!({"op":"insert","master":"Button","at":[400,300]}),
        );
        let ids = inserted["ids"].as_array().unwrap();
        let root = inserted["root_id"].as_str().unwrap().to_owned();
        let bg = ids
            .iter()
            .map(|i| d.element(i.as_str().unwrap()).unwrap())
            .find(|e| e.kind == "rect")
            .unwrap();
        assert_eq!(
            bg.style.fill, "#112233",
            "instance inherits the token-resolved style"
        );

        ok(
            &mut d,
            json!({"op":"set_token","name":"brand","value":"#445566"}),
        );
        let bg = ids
            .iter()
            .map(|i| d.element(i.as_str().unwrap()).unwrap())
            .find(|e| e.kind == "rect")
            .unwrap();
        assert_eq!(bg.style.fill, "#445566");

        let bg_id = bg.id.clone();
        let r = tool(
            &mut d,
            "revise",
            &json!({"style":[{"ids":[bg_id],"fill":"#ff0000"}]}),
        );
        assert!(!r.error, "{}", r.value);
        ok(&mut d, json!({"op":"update","ids":[root]}));
        let instance_bg = |d: &mut Draft| -> (String, String) {
            let mut host = Recorder::default();
            let listed =
                super::super::call(d, "components", &json!({"op":"list"}), &mut host).value;
            let fresh_root = listed["instances"][0]["root_id"]
                .as_str()
                .unwrap()
                .to_owned();
            let got = super::super::call(
                d,
                "components",
                &json!({"op":"get","element_id":fresh_root}),
                &mut Recorder::default(),
            )
            .value;
            let rect = got["elements"]
                .as_array()
                .unwrap()
                .iter()
                .find(|e| e["kind"] == "rect")
                .unwrap();
            (rect["id"].as_str().unwrap().to_owned(), fresh_root)
        };
        let (bg_id, fresh_root) = instance_bg(&mut d);
        assert_eq!(
            d.element(&bg_id).unwrap().style.fill,
            "#ff0000",
            "manual edit kept as override"
        );
        ok(
            &mut d,
            json!({"op":"set_token","name":"brand","value":"#778899"}),
        );
        let (bg_id, _) = instance_bg(&mut d);
        assert_eq!(
            d.element(&bg_id).unwrap().style.fill,
            "#ff0000",
            "override still wins over the token"
        );
        let got = ok(&mut d, json!({"op":"get","element_id":fresh_root}));
        let ov = got["elements"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["overrides"]["fill"] == "#ff0000");
        assert!(ov.is_some(), "override visible via get: {got}");
    }

    #[test]
    fn ports_bind_and_follow_a_move() {
        let mut d = button_draft();
        ok(
            &mut d,
            json!({"op":"create","name":"Button","ids":["bg","cap"]}),
        );
        let inserted = ok(
            &mut d,
            json!({"op":"insert","master":"Button","at":[400,300]}),
        );
        let root = inserted["root_id"].as_str().unwrap().to_owned();
        let r = tool(
            &mut d,
            "shapes",
            &json!({"shapes":[{"id":"sink","kind":"rect","at":[700,300],"box":[100,60]}],
            "arrows":[{"id":"arr","from":"sink","to":[0,0]}]}),
        );
        assert!(!r.error, "{}", r.value);
        ok(
            &mut d,
            json!({"op":"bind_port","element_id":"arr","end":"end","target":root,"port":"right"}),
        );
        let arr = d.element("arr").unwrap();
        let b = arr.bindings.as_ref().unwrap();
        assert_eq!(b.end_id.as_deref(), Some(root.as_str()));
        assert_eq!(b.end_port.as_deref(), Some("right"));
        ok(
            &mut d,
            json!({"op":"move_port","master":"Button","name":"right","at":[1.0,0.25]}),
        );
        let arr = d.element("arr").unwrap();
        assert_eq!(
            arr.bindings.as_ref().unwrap().end_anchor,
            Some(crate::scene::Anchor::At([1.0, 0.25]))
        );
        ok(
            &mut d,
            json!({"op":"bind_port","element_id":"arr","end":"end","target":root}),
        );
        let arr = d.element("arr").unwrap();
        let b = arr.bindings.as_ref().unwrap();
        assert_eq!(b.end_id.as_deref(), Some(root.as_str()));
        assert!(b.end_port.is_none());
    }

    #[test]
    fn library_export_import_round_trip_is_data_only_and_atomic_on_error() {
        let mut d = button_draft();
        ok(
            &mut d,
            json!({"op":"define_token","name":"brand","kind":"color","value":"#112233"}),
        );
        let styled = ok(
            &mut d,
            json!({"op":"define_style","name":"Brand box","fill":"$brand"}),
        );
        ok(
            &mut d,
            json!({"op":"apply_style","ids":["bg"],"style":styled["style_id"].clone()}),
        );
        ok(
            &mut d,
            json!({"op":"create","name":"Button","ids":["bg","cap"]}),
        );
        let exported = ok(&mut d, json!({"op":"export_library","masters":["Button"]}));
        let library = exported["library"].clone();
        assert_eq!(library["format"], "crtalo-components");
        assert_eq!(library["masters"].as_array().unwrap().len(), 1);

        let mut other = Draft::new(Document::default(), 0, Profile::Headless, Mode::Diagram);
        let imported = ok(
            &mut other,
            json!({"op":"import_library","library":library,"conflict":"rename"}),
        );
        assert_eq!(
            imported["report"]["masters_added"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        let listed = ok(&mut other, json!({"op":"list"}));
        assert_eq!(listed["masters"][0]["name"], "Button");
        assert_eq!(listed["tokens"][0]["name"], "brand");

        let before = other.document.clone();
        let bad = call(
            &mut other,
            json!({"op":"import_library","library":{"format":"nope","version":9}}),
        );
        assert!(bad["error"].is_string(), "{bad}");
        assert_eq!(other.document, before);
        let bad = call(&mut other, json!({"op":"bogus"}));
        assert!(bad["error"].is_string(), "{bad}");
        let bad = call(&mut other, json!({"op":"list","surprise":1}));
        assert!(bad["error"].is_string(), "{bad}");
    }

    #[test]
    fn denied_scope_and_locked_elements_refuse_atomically() {
        // Two instances already on the canvas (in the draft base), as a live run sees them.
        let mut doc = Document {
            elements: vec![
                rect("bg", 100.0, 100.0, 160.0, 48.0, ""),
                text_el("cap", 110.0, 106.0, "Save"),
            ],
            ..Document::default()
        };
        let mid = crate::components::create_master(
            &mut doc,
            "Button",
            &["bg".into(), "cap".into()],
            Vec::new(),
        )
        .unwrap();
        let one = crate::components::instantiate(
            &mut doc,
            &mid,
            [400.0, 300.0],
            &std::collections::BTreeMap::new(),
        )
        .unwrap();
        let two = crate::components::instantiate(
            &mut doc,
            &mid,
            [700.0, 300.0],
            &std::collections::BTreeMap::new(),
        )
        .unwrap();
        let root_of = |doc: &Document, ids: &[String]| {
            ids.iter()
                .find(|i| {
                    doc.elements
                        .iter()
                        .find(|e| &e.id == *i)
                        .unwrap()
                        .component
                        .as_ref()
                        .unwrap()
                        .root
                })
                .unwrap()
                .clone()
        };
        let root = root_of(&doc, &one);
        let other_root = root_of(&doc, &two);
        let mut d = Draft::new(doc, 0, Profile::Live, Mode::Diagram);
        d.scope = Scope {
            add: true,
            edit: Edit::Only(HashSet::from([root.clone()])),
            region: None,
        };
        let before = d.document.clone();
        let denied = call(
            &mut d,
            json!({"op":"set_param","id":other_root,"name":"label","value":"Nope"}),
        );
        assert!(denied["error"].is_string(), "{denied}");
        assert_eq!(d.document, before, "denied call changed nothing");

        // Locked: even in scope, a locked instance root refuses edits.
        d.scope = Scope::everything();
        if let Some(e) = d.document_mut().elements.iter_mut().find(|e| e.id == root) {
            e.locked = true;
        }
        d.base = d.document.clone();
        let denied = call(
            &mut d,
            json!({"op":"set_param","id":root,"name":"label","value":"Nope"}),
        );
        assert!(denied["error"].is_string(), "{denied}");
        assert_eq!(
            d.element(&root)
                .unwrap()
                .component
                .as_ref()
                .unwrap()
                .params
                .get("label"),
            None,
            "locked instance unchanged"
        );
    }

    #[test]
    fn element_id_names_the_instance_in_editor_and_live_too() {
        // A live draft with an instance already on the canvas, as the scope test builds one.
        use crate::components::{ParamDef, ParamKind, ParamValue};
        let mut doc = Document {
            elements: vec![
                rect("bg", 100.0, 100.0, 160.0, 48.0, ""),
                text_el("cap", 110.0, 106.0, "Save"),
            ],
            ..Document::default()
        };
        let mid = crate::components::create_master(
            &mut doc,
            "Button",
            &["bg".into(), "cap".into()],
            vec![ParamDef {
                name: "label".into(),
                kind: ParamKind::Text,
                default: ParamValue::Text("Save".into()),
                template_id: None,
                property: "label".into(),
            }],
        )
        .unwrap();
        let one = crate::components::instantiate(
            &mut doc,
            &mid,
            [400.0, 300.0],
            &std::collections::BTreeMap::new(),
        )
        .unwrap();
        let two = crate::components::instantiate(
            &mut doc,
            &mid,
            [700.0, 300.0],
            &std::collections::BTreeMap::new(),
        )
        .unwrap();
        let root_of = |doc: &Document, ids: &[String]| {
            ids.iter()
                .find(|i| {
                    doc.elements
                        .iter()
                        .find(|e| &e.id == *i)
                        .unwrap()
                        .component
                        .as_ref()
                        .unwrap()
                        .root
                })
                .unwrap()
                .clone()
        };
        let root = root_of(&doc, &one);
        let other_root = root_of(&doc, &two);
        let label_of = |d: &Draft, root: &str| {
            d.element(root)
                .unwrap()
                .component
                .as_ref()
                .unwrap()
                .params
                .get("label")
                .cloned()
        };

        // Setting a parameter re-derives the instance with fresh element ids, so
        // resolve the root again after every accepted op instead of reusing it.
        let fresh_root = |d: &Draft, master: &str| -> String {
            crate::components::instances(&d.document, None)
                .into_iter()
                .find(|i| i.master_id == master)
                .map(|i| i.root_id)
                .expect("the instance survived")
        };
        for profile in [Profile::Live, Profile::Editor] {
            let mut d = Draft::new(doc.clone(), 0, profile, Mode::Diagram);
            d.scope = Scope::everything();
            // Inside a script the drawing `id` is stripped before the call, so
            // `element_id` is the name that reaches this handler in every profile.
            ok(
                &mut d,
                json!({"op":"set_param","element_id":root,"name":"label","value":"Cancel"}),
            );
            let root = fresh_root(&d, &mid);
            assert_eq!(
                label_of(&d, &root),
                Some(ParamValue::Text("Cancel".into())),
                "{profile:?} element_id set_param"
            );
            // Direct editor/live calls keep naming it `id`, and the same name twice is fine.
            ok(
                &mut d,
                json!({"op":"set_param","id":root,"name":"label","value":"Again"}),
            );
            let root = fresh_root(&d, &mid);
            ok(
                &mut d,
                json!({"op":"set_param","id":root,"element_id":root,"name":"label","value":"Both"}),
            );
            let root = fresh_root(&d, &mid);
            assert_eq!(label_of(&d, &root), Some(ParamValue::Text("Both".into())));
            // The two names with different values are a conflict, never one silently winning.
            let other = crate::components::instances(&d.document, None)
                .into_iter()
                .find(|i| i.root_id != root)
                .map(|i| i.root_id)
                .expect("the second instance survived");
            let before = d.document.clone();
            let denied = call(
                &mut d,
                json!({"op":"set_param","id":root,"element_id":other,"name":"label","value":"Nope"}),
            );
            assert!(
                denied.to_string().contains("given twice"),
                "{profile:?}: {denied}"
            );
            assert_eq!(d.document, before, "{profile:?} conflict changed nothing");
        }

        // `element_id` does not widen what a live/editor draft may touch: out-of-scope
        // and locked instances refuse by that name exactly as by `id`.
        let mut d = Draft::new(doc, 0, Profile::Live, Mode::Diagram);
        d.scope = Scope {
            add: true,
            edit: Edit::Only(HashSet::from([root.clone()])),
            region: None,
        };
        let before = d.document.clone();
        let denied = call(
            &mut d,
            json!({"op":"set_param","element_id":other_root,"name":"label","value":"Nope"}),
        );
        assert!(
            denied
                .to_string()
                .contains("outside what this request may change"),
            "out of scope by element_id: {denied}"
        );
        assert_eq!(d.document, before);
        d.scope = Scope::everything();
        if let Some(e) = d.document_mut().elements.iter_mut().find(|e| e.id == root) {
            e.locked = true;
        }
        d.base = d.document.clone();
        let denied = call(
            &mut d,
            json!({"op":"set_param","element_id":root,"name":"label","value":"Nope"}),
        );
        assert!(
            denied.to_string().contains("locked"),
            "locked by element_id: {denied}"
        );
        assert_eq!(label_of(&d, &root), None, "locked instance unchanged");
    }

    #[test]
    fn revision_moves_only_on_accepted_change() {
        let mut d = button_draft();
        let rev0 = d.revision;
        ok(&mut d, json!({"op":"list"}));
        assert_eq!(d.revision, rev0, "list spends no revision");
        ok(
            &mut d,
            json!({"op":"create","name":"Button","ids":["bg","cap"]}),
        );
        assert_eq!(d.revision, rev0 + 1, "create spends one revision");
        let bad = call(&mut d, json!({"op":"create","name":"Button","ids":["bg"]}));
        assert!(bad["error"].is_string(), "duplicate name refused: {bad}");
        assert_eq!(d.revision, rev0 + 1, "failed create spends none");
    }

    #[test]
    fn styles_define_apply_update_and_remove() {
        let mut d = button_draft();
        let made = ok(
            &mut d,
            json!({"op":"define_style","name":"Alert","stroke":"#e03131","stroke_width":3}),
        );
        let id = made["style_id"].as_str().unwrap().to_owned();
        ok(
            &mut d,
            json!({"op":"apply_style","ids":["bg"],"style":"Alert"}),
        );
        assert_eq!(d.element("bg").unwrap().style.stroke, "#e03131");
        assert_eq!(
            d.element("bg").unwrap().style_ref.as_deref(),
            Some(id.as_str())
        );
        ok(
            &mut d,
            json!({"op":"update_style","element_id":id,"fill":"#fff3bf"}),
        );
        assert_eq!(d.element("bg").unwrap().style.fill, "#fff3bf");
        ok(&mut d, json!({"op":"clear_style","ids":["bg"]}));
        assert!(d.element("bg").unwrap().style_ref.is_none());
        assert_eq!(
            d.element("bg").unwrap().style.stroke,
            "#e03131",
            "look kept after clear"
        );
        ok(&mut d, json!({"op":"remove_style","element_id":id}));
        let listed = ok(&mut d, json!({"op":"list"}));
        assert!(listed["named_styles"].as_array().unwrap().is_empty());
    }

    /// A live draft on the button drawing, under a whole-drawing scope.
    fn live_whole_draft() -> Draft {
        let doc = Document {
            elements: vec![
                rect("bg", 100.0, 100.0, 160.0, 48.0, ""),
                text_el("cap", 110.0, 106.0, "Save"),
            ],
            ..Document::default()
        };
        let mut d = Draft::new(doc, 3, Profile::Live, Mode::Diagram);
        d.scope = Scope::everything();
        d
    }

    fn instance_root(d: &mut Draft) -> String {
        let listed = ok(d, json!({"op":"list"}));
        listed["instances"][0]["root_id"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    #[test]
    fn library_ops_carry_through_a_live_whole_scope_to_one_undo_step() {
        // The ops that used to be refused outright on a live draft now commit:
        // token, style, master creation and adoption all ride the one patch.
        let mut d = live_whole_draft();
        let base = (*d.base).clone();
        ok(
            &mut d,
            json!({"op":"define_token","name":"Brand","value":"#111111"}),
        );
        ok(
            &mut d,
            json!({"op":"define_style","name":"Alert","fill":"$Brand"}),
        );
        ok(
            &mut d,
            json!({"op":"create","name":"Button","ids":["bg","cap"],
            "parameters":[{"name":"label","default":"Save"}]}),
        );
        let inserted = ok(
            &mut d,
            json!({"op":"insert","master":"Button","at":[400,300]}),
        );
        let root = inserted["root_id"].as_str().unwrap().to_owned();
        ok(&mut d, json!({"op":"adopt","element_id":root}));
        // A token change re-resolves the style (and the instance) with it.
        ok(
            &mut d,
            json!({"op":"set_token","name":"Brand","value":"#222222"}),
        );

        let patch = d.patch("library").expect("library changes are not a no-op");
        assert!(patch.tokens.is_some(), "token section rides along");
        assert!(patch.components.is_some(), "master section rides along");
        assert!(patch.named_styles.is_some(), "style section rides along");
        assert_eq!(
            patch.tokens.as_ref().unwrap()[0].value,
            "#222222",
            "the patch carries the final token value"
        );

        // The window lands it as one undoable change.
        let mut store = crate::scene::Store::new(base.clone()).unwrap();
        assert!(d.scope.commit_rebased(&mut store, &base, &patch).unwrap());
        assert_eq!(store.document.tokens.len(), 1);
        assert_eq!(store.document.components.len(), 1);
        assert_eq!(store.document.named_styles.len(), 1);
        assert_eq!(
            store.document.elements.len(),
            base.elements.len() + 2,
            "the inserted instance landed with the library"
        );
        assert!(store.undo());
        assert_eq!(
            store.document, base,
            "one undo step takes the library back too"
        );
        assert!(store.redo());
        assert_eq!(store.document.tokens.len(), 1);
    }

    #[test]
    fn a_scoped_draft_refuses_library_ops_but_still_works_with_instances() {
        // First a whole-scope draft makes the master, then a fresh scoped run
        // on that drawing: defining a token is drawing-global and refused,
        // while inserting and setting an instance inside the scope lands.
        let mut whole = live_whole_draft();
        ok(
            &mut whole,
            json!({"op":"create","name":"Button","ids":["bg","cap"],
            "parameters":[{"name":"label","default":"Save"}]}),
        );
        let inserted = ok(
            &mut whole,
            json!({"op":"insert","master":"Button","at":[400,300]}),
        );
        let root = inserted["root_id"].as_str().unwrap().to_owned();

        let mut d = Draft::new((*whole.document).clone(), 9, Profile::Live, Mode::Diagram);
        // Scope the whole instance, as selecting it in the editor does: the
        // root plus its current members, so re-derivation replacing members
        // stays inside the request.
        let group = crate::components::instances(&d.document, None)
            .into_iter()
            .find(|i| i.root_id == root)
            .map(|i| i.group)
            .expect("the instance is listed");
        let mut ids = HashSet::from([root.clone()]);
        ids.extend(
            d.document
                .elements
                .iter()
                .filter(|e| e.group.as_deref() == Some(group.as_str()))
                .map(|e| e.id.clone()),
        );
        d.scope = Scope {
            add: true,
            edit: Edit::Only(ids),
            region: None,
        };
        let before = (*d.document).clone();
        let denied = call(
            &mut d,
            json!({"op":"define_token","name":"Brand","value":"#112233"}),
        );
        let text = serde_json::to_string(&denied).unwrap();
        assert!(text.contains("whole drawing"), "{denied}");
        assert_eq!(*d.document, before, "the refused op changed nothing");
        assert!(d.document.tokens.is_empty());

        // Element-only instance work inside the scope is unaffected.
        ok(
            &mut d,
            json!({"op":"insert","master":"Button","at":[700,300]}),
        );
        ok(
            &mut d,
            json!({"op":"set_param","element_id":root,"name":"label","value":"Cancel"}),
        );
        let patch = d.patch("scoped").expect("instance edits are a patch");
        assert!(
            patch.components.is_none() && patch.tokens.is_none() && patch.named_styles.is_none(),
            "a scoped run's patch carries no library sections"
        );
    }

    #[test]
    fn a_locked_element_refuses_a_library_op_that_would_take_it() {
        let mut d = live_whole_draft();
        if let Some(e) = d.document_mut().elements.iter_mut().find(|e| e.id == "bg") {
            e.locked = true;
        }
        d.base = d.document.clone();
        // Making a master from a locked element refuses, master and all.
        let denied = call(
            &mut d,
            json!({"op":"create","name":"Button","ids":["bg","cap"]}),
        );
        let text = serde_json::to_string(&denied).unwrap();
        assert!(text.contains("locked"), "{denied}");
        assert!(d.document.components.is_empty());
        // A library-only op that touches no element is not in its blast radius.
        ok(
            &mut d,
            json!({"op":"define_token","name":"Brand","value":"#112233"}),
        );
        assert_eq!(d.document.tokens.len(), 1);
    }

    #[test]
    fn element_id_and_id_both_name_the_target_in_editor_and_live_profiles() {
        for profile in [Profile::Live, Profile::Editor] {
            let doc = Document {
                elements: vec![
                    rect("bg", 100.0, 100.0, 160.0, 48.0, ""),
                    text_el("cap", 110.0, 106.0, "Save"),
                ],
                ..Document::default()
            };
            let mut d = Draft::new(doc, 3, profile, Mode::Diagram);
            d.scope = Scope::everything();
            ok(
                &mut d,
                json!({"op":"create","name":"Button","ids":["bg","cap"],
                "parameters":[{"name":"label","default":"Save"}]}),
            );
            ok(
                &mut d,
                json!({"op":"insert","master":"Button","at":[400,300]}),
            );
            let root = instance_root(&mut d);
            // The headless spelling works here (it is the one a script can
            // send, since engines strip a top-level id)...
            ok(
                &mut d,
                json!({"op":"set_param","element_id":root,"name":"label","value":"One"}),
            );
            // ...and the editor's own spelling still does.
            let root = instance_root(&mut d);
            ok(
                &mut d,
                json!({"op":"set_param","id":root,"name":"label","value":"Two"}),
            );
            // Both at once with different values is a conflict, not a guess.
            let other = instance_root(&mut d);
            let denied = call(
                &mut d,
                json!({"op":"set_param","id":other,"element_id":"bg",
                "name":"label","value":"Three"}),
            );
            let text = serde_json::to_string(&denied).unwrap();
            assert!(text.contains("given twice"), "{denied}");
            let got = ok(&mut d, json!({"op":"get","element_id":other}));
            assert_eq!(got["effective_params"]["label"], "Two");
            // Styles take the alias too, on update and remove.
            let made = ok(
                &mut d,
                json!({"op":"define_style","name":"Alert","stroke":"#e03131"}),
            );
            let style_id = made["style_id"].as_str().unwrap().to_owned();
            ok(
                &mut d,
                json!({"op":"update_style","element_id":style_id,"fill":"#fff3bf"}),
            );
            ok(&mut d, json!({"op":"remove_style","id":style_id}));
        }
    }
}
