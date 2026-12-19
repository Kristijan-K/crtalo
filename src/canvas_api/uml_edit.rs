//! Editing a `uml_class` element: its structured members, kind and name, or its whole editor
//! text. Member marks stay stable through edits, and deleting a member an arrow or pin still
//! uses is refused with that arrow or pin id.
use super::args::{Field, Object, Problems, at};
use super::{Draft, Host, Outcome, draw, review};
use crate::scene::{ClassKind, Element, Member, UmlClassData};
use serde_json::{Map, Value, json};
use std::collections::HashSet;

const FIELDS: &[Field] = &[
    ("id", &["element_id"]),
    ("add_attribute", &[]),
    ("add_operation", &[]),
    ("remove", &[]),
    ("rename", &[]),
    ("kind", &[]),
    ("text", &["source"]),
];

/// The fields of the `uml` object a `uml_class` shape takes in `canvas.shapes`.
pub(super) const UML_FIELDS: &[Field] = &[
    ("name", &[]),
    ("kind", &[]),
    ("stereotypes", &[]),
    ("attributes", &[]),
    ("operations", &[]),
    ("literals", &[]),
    ("hide_empty", &["hideEmpty"]),
];

/// The largest whole-class editor text a single edit may carry.
const MAX_EDITOR_TEXT: usize = 1_000_000;

/// Splits a member's `{static}` / `{abstract}` suffix from its text, as the class editor does.
pub(super) fn parse_member_flags(body: &str) -> (String, bool, bool) {
    let trimmed = body.trim();
    if let Some(start) = trimmed.rfind('{')
        && trimmed.ends_with('}')
    {
        let inner = &trimmed[start + 1..trimmed.len() - 1];
        let tokens: Vec<&str> = inner
            .split(|c: char| c.is_whitespace() || c == ',')
            .filter(|t| !t.is_empty())
            .collect();
        if !tokens.is_empty() && tokens.iter().all(|t| matches!(*t, "static" | "abstract")) {
            let text = trimmed[..start].trim_end().to_owned();
            if !text.is_empty() {
                return (
                    text,
                    tokens.contains(&"static"),
                    tokens.contains(&"abstract"),
                );
            }
        }
    }
    (trimmed.to_owned(), false, false)
}

/// Builds a new member with a fresh stable id from one text line. Flags are stored separately.
pub(super) fn member_from_text(data: &UmlClassData, raw: &str) -> Result<Member, String> {
    let (text, is_static, is_abstract) = parse_member_flags(raw);
    if text.trim().is_empty() {
        return Err("a member needs text".into());
    }
    if text.chars().count() > crate::uml::class::MAX_MEMBER_CHARS {
        return Err(format!(
            "a member may have at most {} characters",
            crate::uml::class::MAX_MEMBER_CHARS
        ));
    }
    let mut member = crate::uml::class::new_member(data, text);
    member.is_static = is_static;
    member.is_abstract = is_abstract;
    Ok(member)
}

/// The short name of a member, used to key the answer's `ids` map (same resolution rule as
/// `canvas.shapes` `field`): an id, or the leading name after a visibility sign, before `(`,
/// `:` or whitespace.
pub(super) fn member_short_name(text: &str) -> &str {
    let trimmed = text.trim();
    let trimmed = trimmed
        .strip_prefix(['+', '-', '#', '~', '/'])
        .unwrap_or(trimmed)
        .trim_start();
    let end = trimmed.find(['(', ':', ' ', '\t']).unwrap_or(trimmed.len());
    &trimmed[..end]
}

/// The answer's `ids` map for one class: `<element id>.<member name>` to the member's stable id.
pub(super) fn member_ids_map(e: &Element) -> Map<String, Value> {
    let mut map = Map::new();
    let Some(data) = e.uml_class.as_ref() else {
        return map;
    };
    for member in data.members() {
        let name = member_short_name(&member.text);
        let key = if name.is_empty() {
            format!("{}.{}", e.id, member.id)
        } else {
            format!("{}.{}", e.id, name)
        };
        if map.contains_key(&key) {
            map.insert(format!("{}.{}", e.id, member.id), json!(member.id));
        } else {
            map.insert(key, json!(member.id));
        }
    }
    map
}

/// A short summary of a class for tool answers.
pub(super) fn class_summary(e: &Element) -> Value {
    let Some(data) = e.uml_class.as_ref() else {
        return Value::Null;
    };
    json!({
        "name": data.name,
        "kind": data.kind.name(),
        "stereotypes": data.stereotypes,
        "attributes": data.attributes.iter().map(|m| m.text.clone()).collect::<Vec<_>>(),
        "operations": data.operations.iter().map(|m| m.text.clone()).collect::<Vec<_>>(),
        "literals": data.literals.iter().map(|m| m.text.clone()).collect::<Vec<_>>(),
        "hide_empty": data.hide_empty,
        "members": data.member_count(),
    })
}

fn strip_guillemets(s: &str) -> &str {
    s.trim().trim_start_matches('«').trim_end_matches('»')
}

fn read_text_chars(object: &Object, name: &str, problems: &mut Problems) -> Option<String> {
    let path = object.path(name);
    let max = crate::uml::class::MAX_MEMBER_CHARS * 4;
    let text = object.text(name, max, problems)?;
    if text.chars().count() > crate::uml::class::MAX_MEMBER_CHARS {
        problems.add(
            path,
            format!(
                "must have at most {} characters",
                crate::uml::class::MAX_MEMBER_CHARS
            ),
        );
        return None;
    }
    Some(text)
}

fn read_text_list(object: &Object, name: &str, max: usize, problems: &mut Problems) -> Vec<String> {
    let path = object.path(name);
    let items = object.list(name, max, problems);
    let mut out = Vec::new();
    for (i, item) in items.iter().enumerate() {
        match item {
            Value::String(s) => out.push(s.clone()),
            other => problems.add(at(&path, i), format!("expected text, got {other}")),
        }
    }
    out
}

/// Reads the `uml` object of a `uml_class` shape into structured class data.
pub(super) fn read_uml_data(
    object: &Object,
    fallback_name: Option<&str>,
    problems: &mut Problems,
) -> Option<UmlClassData> {
    let name = match object.get("name") {
        Some(_) => read_text_chars(object, "name", problems)?,
        None => fallback_name.unwrap_or("").to_owned(),
    };
    let kind = object
        .one_of("kind", ClassKind::NAMES, ClassKind::parse, &[], problems)
        .unwrap_or_default();
    let mut stereotypes = Vec::new();
    for (i, item) in object.list("stereotypes", 50, problems).iter().enumerate() {
        match item {
            Value::String(s) => {
                let word = strip_guillemets(s).trim();
                if word.chars().count() > crate::uml::class::MAX_MEMBER_CHARS {
                    problems.add(
                        at(&object.path("stereotypes"), i),
                        format!(
                            "must have at most {} characters",
                            crate::uml::class::MAX_MEMBER_CHARS
                        ),
                    );
                } else if !word.is_empty() {
                    stereotypes.push(word.to_owned());
                }
            }
            other => problems.add(
                at(&object.path("stereotypes"), i),
                format!("expected text, got {other}"),
            ),
        }
    }
    let hide_empty = object.flag("hide_empty", problems).unwrap_or(true);
    let mut data = UmlClassData {
        name,
        kind,
        stereotypes,
        attributes: Vec::new(),
        operations: Vec::new(),
        literals: Vec::new(),
        hide_empty,
    };
    for (field, target) in [("attributes", 0u8), ("operations", 1u8), ("literals", 2u8)] {
        if !object.has(field) {
            continue;
        }
        let texts = read_text_list(object, field, crate::uml::class::MAX_MEMBERS, problems);
        for (i, raw) in texts.iter().enumerate() {
            if data.member_count() >= crate::uml::class::MAX_MEMBERS {
                problems.add(
                    object.path(field),
                    format!(
                        "a class may have at most {} members",
                        crate::uml::class::MAX_MEMBERS
                    ),
                );
                break;
            }
            match member_from_text(&data, raw) {
                Ok(member) => match target {
                    0 => data.attributes.push(member),
                    1 => data.operations.push(member),
                    _ => data.literals.push(member),
                },
                Err(error) => problems.add(at(&object.path(field), i), error),
            }
        }
    }
    Some(data)
}

fn check_removed_members(
    document: &crate::scene::Document,
    id: &str,
    removed: &[Member],
) -> Result<(), String> {
    let mut arrows = Vec::new();
    let mut pins = Vec::new();
    for member in removed {
        if let Some(crate::timeline::Attachment::Arrow(arrow)) =
            crate::timeline::attached_to(document, id, &member.id)
            && !arrows.contains(&arrow)
        {
            arrows.push(arrow);
        }
        if let Some(crate::timeline::Attachment::Pin(pin)) =
            crate::timeline::attached_to(document, id, &member.id)
            && !pins.contains(&pin)
        {
            pins.push(pin);
        }
    }
    if arrows.is_empty() && pins.is_empty() {
        return Ok(());
    }
    let mut users = Vec::new();
    if !arrows.is_empty() {
        users.push(format!(
            "arrow{} {}",
            if arrows.len() == 1 { "" } else { "s" },
            arrows.join(", ")
        ));
    }
    if !pins.is_empty() {
        users.push(format!(
            "pin{} {}",
            if pins.len() == 1 { "" } else { "s" },
            pins.join(", ")
        ));
    }
    Err(format!(
        "member {} of {} is used by {}; keep that member, or detach it first",
        removed[0].id,
        id,
        users.join(" and ")
    ))
}

pub(super) fn uml_edit(draft: &mut Draft, arguments: &Value, host: &mut dyn Host) -> Outcome {
    let mut problems = Problems::default();
    let call = Object::read(arguments, "", FIELDS, &mut problems);
    let id = call.id("id", &mut problems);
    let text = call.text("text", MAX_EDITOR_TEXT, &mut problems);
    let rename = if call.has("rename") {
        read_text_chars(&call, "rename", &mut problems)
    } else {
        None
    };
    let kind = call.one_of(
        "kind",
        ClassKind::NAMES,
        ClassKind::parse,
        &[],
        &mut problems,
    );
    let add_attribute = if call.has("add_attribute") {
        Some(read_text_list(
            &call,
            "add_attribute",
            crate::uml::class::MAX_MEMBERS,
            &mut problems,
        ))
    } else {
        None
    };
    let add_operation = if call.has("add_operation") {
        Some(read_text_list(
            &call,
            "add_operation",
            crate::uml::class::MAX_MEMBERS,
            &mut problems,
        ))
    } else {
        None
    };
    let remove = if call.has("remove") {
        Some(read_text_list(
            &call,
            "remove",
            crate::uml::class::MAX_MEMBERS,
            &mut problems,
        ))
    } else {
        None
    };
    let has_edits = add_attribute.is_some()
        || add_operation.is_some()
        || remove.is_some()
        || rename.is_some()
        || kind.is_some();
    if text.is_some() && has_edits {
        problems.add(
            "text",
            "edits the whole class; give it alone, or use add_attribute, add_operation, remove, rename and kind",
        );
    } else if text.is_none() && !has_edits {
        problems.add(
            "arguments",
            "give something to edit: add_attribute, add_operation, remove, rename, kind or text",
        );
    }
    let Some(id) = id else {
        problems.add("id", "give the id of the UML class to edit");
        return Err(problems);
    };
    problems.check()?;

    let Some(element) = draft.element(&id).filter(|e| e.kind == "uml_class") else {
        let found = draft.resolve(std::slice::from_ref(&id), "id", &mut problems);
        if found.len() == 1 {
            problems.add("id", format!("{id} is not a UML class"));
        }
        return Err(problems);
    };
    let original = element
        .uml_class
        .clone()
        .ok_or_else(|| Problems::one("id", format!("{id} is not a UML class")))?;

    let mut next = draft.stage();
    if let Some(source) = text {
        crate::uml::class::apply_editor(&mut next, &id, &source)
            .map_err(|error| Problems::one("text", error))?;
    } else {
        let mut data = original.clone();
        if let Some(attributes) = add_attribute {
            for (i, raw) in attributes.iter().enumerate() {
                if data.member_count() >= crate::uml::class::MAX_MEMBERS {
                    problems.add(
                        at("add_attribute", i),
                        format!(
                            "a class may have at most {} members",
                            crate::uml::class::MAX_MEMBERS
                        ),
                    );
                    break;
                }
                match member_from_text(&data, raw) {
                    Ok(member) => data.attributes.push(member),
                    Err(error) => problems.add(at("add_attribute", i), error),
                }
            }
        }
        if let Some(operations) = add_operation {
            for (i, raw) in operations.iter().enumerate() {
                if data.member_count() >= crate::uml::class::MAX_MEMBERS {
                    problems.add(
                        at("add_operation", i),
                        format!(
                            "a class may have at most {} members",
                            crate::uml::class::MAX_MEMBERS
                        ),
                    );
                    break;
                }
                match member_from_text(&data, raw) {
                    Ok(member) => data.operations.push(member),
                    Err(error) => problems.add(at("add_operation", i), error),
                }
            }
        }
        if let Some(names) = remove {
            let mut removed: Vec<Member> = Vec::new();
            let mut seen: HashSet<String> = HashSet::new();
            for (i, raw) in names.iter().enumerate() {
                let wanted = raw.trim();
                if wanted.is_empty() {
                    problems.add(at("remove", i), "expected a member id or name");
                    continue;
                }
                let Some(member) = crate::uml::class::member_by_name(&data, wanted) else {
                    let known: Vec<String> = data
                        .members()
                        .map(|m| member_short_name(&m.text).to_owned())
                        .filter(|n| !n.is_empty())
                        .collect();
                    let hint = if known.is_empty() {
                        String::new()
                    } else {
                        format!("; its members are {}", known.join(", "))
                    };
                    problems.add(
                        at("remove", i),
                        format!("no member {wanted:?} on {id}{hint}"),
                    );
                    continue;
                };
                if seen.insert(member.id.clone()) {
                    removed.push(member.clone());
                }
            }
            if let Err(error) = check_removed_members(&next, &id, &removed) {
                problems.add("remove", error);
            } else {
                let ids: HashSet<&str> = removed.iter().map(|m| m.id.as_str()).collect();
                data.attributes.retain(|m| !ids.contains(m.id.as_str()));
                data.operations.retain(|m| !ids.contains(m.id.as_str()));
                data.literals.retain(|m| !ids.contains(m.id.as_str()));
            }
        }
        if let Some(name) = rename {
            data.name = name.trim().to_owned();
        }
        if let Some(kind) = kind {
            data.kind = kind;
        }
        problems.check()?;
        let index = next
            .elements
            .iter()
            .position(|e| e.id == id)
            .expect("the class is in the document");
        next.elements[index].uml_class = Some(data);
        crate::uml::class::sync_height(&mut next.elements[index]);
    }
    draft.accept(next, None, host)?;
    let mut warnings = review::off_canvas(draft, std::slice::from_ref(&id));
    warnings.extend(review::general(draft));
    let mut result = draw::receipt(draft, std::slice::from_ref(&id), warnings);
    if let Some(e) = draft.element(&id) {
        result.value["ids"] = Value::Object(member_ids_map(e));
        result.value["uml"] = class_summary(e);
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use crate::canvas_api::testing::{fails, run};
    use crate::canvas_api::{Draft, Mode, Profile};
    use crate::scene::{Anchor, Arrowhead, Document};
    use serde_json::json;

    fn diagram() -> Draft {
        Draft::new(Document::default(), 0, Profile::Headless, Mode::Diagram)
    }

    #[test]
    fn shapes_places_a_uml_class_with_member_ids_and_field_bound_arrows() {
        let mut d = diagram();
        let value = run(
            &mut d,
            "shapes",
            json!({
                "shapes": [{
                    "id": "Order",
                    "kind": "uml_class",
                    "at": [80, 80],
                    "uml": {
                        "name": "Order",
                        "kind": "abstract",
                        "stereotypes": ["entity"],
                        "attributes": ["- id: OrderId", "- lines: List<Line> {static}"],
                        "operations": ["+ place(): void {abstract}"]
                    }
                }, { "id": "Client", "kind": "rect", "at": [420, 80], "box": [100, 60] }],
                "arrows": [{
                    "id": "depends",
                    "from": "Client",
                    "to": { "id": "Order", "field": "place" },
                    "relation": "dependency"
                }]
            }),
        );
        let class = d.element("Order").unwrap();
        let data = class.uml_class.as_ref().unwrap();
        assert_eq!(data.name, "Order");
        assert_eq!(data.kind.name(), "abstract");
        assert_eq!(data.stereotypes, vec!["entity"]);
        assert_eq!(data.attributes.len(), 2);
        assert!(data.attributes[1].is_static);
        assert!(data.operations[0].is_abstract);
        let ids = value["ids"].as_object().unwrap();
        let place_id = ids["Order.place"].as_str().unwrap();
        assert!(place_id.starts_with("m_"), "{place_id}");
        assert_eq!(
            ids["Order.id"].as_str(),
            Some(data.attributes[0].id.as_str())
        );
        // The arrow binds to the class member mark by name.
        let arrow = d.element("depends").unwrap();
        let bindings = arrow.bindings.as_ref().unwrap();
        assert_eq!(bindings.start_id.as_deref(), Some("Client"));
        assert_eq!(bindings.end_id.as_deref(), Some("Order"));
        assert_eq!(bindings.end_anchor, Some(Anchor::Mark(place_id.to_owned())));
        assert_eq!(arrow.style.arrow_end, Some(Arrowhead::Arrow));
        assert_eq!(
            arrow.connector.as_ref().and_then(|c| c.relation),
            Some(crate::scene::Relation::Dependency)
        );
    }

    #[test]
    fn uml_edit_adds_removes_renames_and_refuses_removing_a_bound_member() {
        let mut d = diagram();
        run(
            &mut d,
            "shapes",
            json!({
                "shapes": [{ "id": "Order", "kind": "uml_class", "at": [80, 80],
                    "uml": { "name": "Order", "attributes": ["- id: OrderId"], "operations": ["+ place(): void"] } }],
                "arrows": [{ "id": "a1", "from": { "id": "Order", "field": "place" }, "to": [500, 200] }]
            }),
        );
        let value = run(
            &mut d,
            "uml_edit",
            json!({
                "id": "Order",
                "add_attribute": "- total: Money",
                "add_operation": "+ cancel(): void {abstract}",
                "rename": "SalesOrder",
                "kind": "interface"
            }),
        );
        let class = d.element("Order").unwrap();
        let data = class.uml_class.as_ref().unwrap();
        assert_eq!(data.name, "SalesOrder");
        assert_eq!(data.kind.name(), "interface");
        assert_eq!(data.attributes.len(), 2);
        assert_eq!(data.operations.len(), 2);
        assert!(data.operations[1].is_abstract);
        assert!(value["ids"]["Order.cancel"].as_str().is_some());
        // Removing an unbound member works.
        run(
            &mut d,
            "uml_edit",
            json!({"id": "Order", "remove": "total"}),
        );
        assert_eq!(
            d.element("Order")
                .unwrap()
                .uml_class
                .as_ref()
                .unwrap()
                .attributes
                .len(),
            1
        );
        // Removing the bound operation is refused with the arrow id, and changes nothing.
        let error = fails(
            &mut d,
            "uml_edit",
            json!({"id": "Order", "remove": "place"}),
        );
        assert!(error.contains("a1") && error.contains("m_"), "{error}");
        assert_eq!(
            d.element("Order")
                .unwrap()
                .uml_class
                .as_ref()
                .unwrap()
                .operations
                .len(),
            2
        );
    }

    #[test]
    fn uml_edit_text_keeps_member_ids_and_edits_whole_class() {
        let mut d = diagram();
        let ids = run(
            &mut d,
            "shapes",
            json!({"shapes": [{ "id": "C", "kind": "uml_class", "at": [80, 80],
                "uml": { "name": "C", "attributes": ["- a: int"], "operations": ["+ run(): void"] } }]}),
        );
        let attr_id = ids["ids"]["C.a"].as_str().unwrap().to_owned();
        let before = d.element("C").unwrap().clone();
        let value = run(
            &mut d,
            "uml_edit",
            json!({
                "id": "C",
                "text": "«service» C\nkind abstract\n--\n#1 - a: long\n- b: int\n--\n#2 + run(): void {abstract}\n"
            }),
        );
        let after = d.element("C").unwrap();
        let data = after.uml_class.as_ref().unwrap();
        assert_eq!(data.name, "C");
        assert_eq!(data.kind.name(), "abstract");
        assert_eq!(data.attributes[0].id, attr_id);
        assert_eq!(data.attributes[0].text, "- a: long");
        assert_eq!(data.attributes[1].text, "- b: int");
        assert!(data.operations[0].is_abstract);
        assert!(after.h != before.h, "height follows the content");
        assert!(value["ids"].as_object().unwrap().contains_key("C.b"));
        let error = fails(
            &mut d,
            "uml_edit",
            json!({"id": "C", "text": "C\n--\n- a: int\n--\n#9 + gone(): void\n"}),
        );
        assert!(
            error.contains("line 5") && error.contains("marker"),
            "{error}"
        );
        assert!(!fails(&mut d, "uml_edit", json!({"id": "C"})).is_empty());
    }
}
