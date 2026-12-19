//! Editing an existing diagram block in place: its source text, language, layout direction,
//! dragged node positions, or converting it to the loose shapes a paste of its source would make.
//! A block keeps its id and box; the box keeps its width and top-left and takes the new natural
//! aspect when the source changes. Removing a node an arrow or pin is attached to is refused.
use super::args::{Field, Object, Problems};
use super::{Draft, Host, Outcome, draw, query, review};
use crate::diagram::{self, Direction, Model};
use crate::scene::{DiagramLang, Hand};
use crate::source_element::Ctx;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet};

const FIELDS: &[Field] = &[
    ("id", &["element_id"]),
    ("text", &["source"]),
    ("lang", &["language"]),
    ("direction", &[]),
    ("relayout", &[]),
    ("place", &["placed", "positions"]),
    ("convert", &["to"]),
];

fn parse_direction(text: &str) -> Option<Option<Direction>> {
    match text.trim().to_ascii_lowercase().as_str() {
        "down" | "tb" | "td" => Some(Some(Direction::Down)),
        "up" | "bt" => Some(Some(Direction::Up)),
        "right" | "lr" => Some(Some(Direction::Right)),
        "left" | "rl" => Some(Some(Direction::Left)),
        "auto" | "source" | "default" => Some(None),
        _ => None,
    }
}

fn parse_place(value: &Value, problems: &mut Problems) -> BTreeMap<String, [f32; 2]> {
    let Some(map) = value.as_object() else {
        problems.add(
            "place",
            "expected an object of node id to [x, y] fractions of the block's box",
        );
        return BTreeMap::new();
    };
    if map.is_empty() {
        problems.add("place", "name at least one node");
        return BTreeMap::new();
    }
    let mut places = BTreeMap::new();
    for (node, at_value) in map {
        let path = format!("place.{node}");
        if node.is_empty() || node.len() > 256 || node.chars().any(char::is_control) {
            problems.add(
                path,
                "node id must be 1–256 bytes without control characters",
            );
            continue;
        }
        match super::args::point(at_value) {
            Some([x, y]) if (-1.0..=2.0).contains(&x) && (-1.0..=2.0).contains(&y) => {
                places.insert(node.clone(), [x, y]);
            }
            Some([x, y]) => problems.add(
                path,
                format!("expected fractions from -1 to 2, got [{x}, {y}]"),
            ),
            None => problems.add(path, "expected [x, y] as fractions of the block's box"),
        }
    }
    places
}

pub(super) fn diagram_edit(draft: &mut Draft, arguments: &Value, host: &mut dyn Host) -> Outcome {
    let mut problems = Problems::default();
    let call = Object::read(arguments, "", FIELDS, &mut problems);
    let id = call.id("id", &mut problems);
    let text = call.text("text", crate::diagram::MAX_CHARS * 4, &mut problems);
    let lang = call.one_of(
        "lang",
        DiagramLang::NAMES,
        DiagramLang::parse,
        &[],
        &mut problems,
    );
    let direction = match call.get("direction") {
        None => None,
        Some(Value::String(s)) => match parse_direction(s) {
            Some(d) => Some(d),
            None => {
                problems.add(
                    "direction",
                    format!("{s:?} is not one of down, right, up, left, auto"),
                );
                None
            }
        },
        Some(other) => {
            problems.add(
                "direction",
                format!("expected one of down, right, up, left, auto, got {other}"),
            );
            None
        }
    };
    let relayout = call.flag("relayout", &mut problems).unwrap_or(false);
    let place_given = call.get("place").is_some();
    let places = match call.get("place") {
        Some(value) => parse_place(value, &mut problems),
        None => BTreeMap::new(),
    };
    let convert = call
        .one_of(
            "convert",
            &["shapes"],
            |s| (s == "shapes").then_some(()),
            &[("shape", "shapes")],
            &mut problems,
        )
        .is_some();
    if text.is_none()
        && lang.is_none()
        && direction.is_none()
        && !relayout
        && !place_given
        && !convert
    {
        problems.add(
            "arguments",
            "give something to change: text, lang, direction, relayout, place or convert",
        );
    }
    if convert && (direction.is_some() || relayout || place_given) {
        problems.add(
            "convert",
            "convert to shapes cannot be combined with direction, relayout or place",
        );
    }
    let Some(id) = id else {
        problems.add("id", "give the id of the diagram block to edit");
        return Err(problems);
    };
    problems.check()?;

    let Some(block) = draft.element(&id).filter(|e| e.kind == "diagram") else {
        let found = draft.resolve(std::slice::from_ref(&id), "id", &mut problems);
        if found.len() == 1 {
            problems.add("id", format!("{id} is not a diagram block"));
        }
        return Err(problems);
    };
    let current = block.diagram.clone().unwrap_or_default();

    let original_lang = current.lang;
    let target_lang = lang.unwrap_or(original_lang);
    let lang_changed = lang.is_some() && target_lang != original_lang;
    let parse_path = if text.is_some() { "text" } else { "lang" };
    let final_text = if let Some(new_text) = &text {
        new_text.clone()
    } else if lang_changed {
        let (model, _) = diagram::parse(original_lang, &current.text)
            .map_err(|err| Problems::one("lang", err.full()))?;
        diagram::print::print(&model, target_lang).map_err(|err| Problems::one("lang", err))?
    } else {
        current.text.clone()
    };
    let (final_model, _) = diagram::parse(target_lang, &final_text)
        .map_err(|err| Problems::one(parse_path, err.full()))?;

    let before_ctx = Ctx::new(Some(&draft.document), draft.dark);
    let before_marks = crate::source_element::of(block)
        .map(|kind| kind.mark_ids(block, &before_ctx))
        .unwrap_or_default();

    let mut next = draft.stage();
    let index = next
        .elements
        .iter()
        .position(|e| e.id == id)
        .expect("the block is in the document");
    if let Some(dir) = direction
        && let Some(data) = next.elements[index].diagram.as_mut()
    {
        data.direction = dir;
    }
    if text.is_some() || lang_changed {
        if let Some(data) = next.elements[index].diagram.as_mut() {
            data.lang = target_lang;
        }
        let kind = crate::source_element::of(&next.elements[index]).expect("a diagram block");
        let result = kind.set_source(&mut next.elements[index], final_text.clone());
        if let Err(err) = result {
            return Err(Problems::one(parse_path, err.full()));
        }
    }
    if relayout && let Some(data) = next.elements[index].diagram.as_mut() {
        data.placed.clear();
    }
    if !places.is_empty() {
        if !matches!(final_model, Model::Graph(_)) {
            return Err(Problems::one(
                "place",
                "node positions apply to graph diagrams; this diagram has no nodes to place",
            ));
        }
        let snapshot = next.elements[index].clone();
        let ctx = Ctx::new(Some(&next), draft.dark);
        let node_ids: HashSet<String> = crate::source_element::of(&snapshot)
            .map(|kind| kind.mark_ids(&snapshot, &ctx))
            .unwrap_or_default()
            .into_iter()
            .collect();
        for node in places.keys() {
            if !node_ids.contains(node) {
                let known: Vec<&str> = node_ids.iter().map(String::as_str).collect();
                problems.add(
                    format!("place.{node}"),
                    format!(
                        "no such node; the block's nodes are {}",
                        known
                            .iter()
                            .take(30)
                            .copied()
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                );
            }
        }
        problems.check()?;
        if let Some(data) = next.elements[index].diagram.as_mut() {
            for (node, at) in &places {
                data.placed.insert(node.clone(), *at);
            }
        }
    }

    let after_ctx = Ctx::new(Some(&next), draft.dark);
    let after_marks = crate::source_element::of(&next.elements[index])
        .map(|kind| kind.mark_ids(&next.elements[index], &after_ctx))
        .unwrap_or_default();
    if let Err(err) = diagram::check_removed_marks(&next, &id, &before_marks, &after_marks) {
        return Err(Problems::one(parse_path, err));
    }

    if convert {
        let block = next.elements[index].clone();
        let data = block.diagram.clone().unwrap_or_default();
        let options = crate::import::Options {
            at: [block.x + block.w / 2.0, block.y + block.h / 2.0],
            hand: block.hand.unwrap_or(Hand::Clean),
            dark: draft.dark,
            theme: None,
        };
        let format = match data.lang {
            DiagramLang::Mermaid => crate::import::Format::Mermaid,
            DiagramLang::D2 => crate::import::Format::DiagramShapes(DiagramLang::D2),
        };
        let imported = crate::import::import(format, &data.text, &options)
            .map_err(|err| Problems::one("convert", err))?;
        if imported.elements.is_empty() {
            return Err(Problems::one(
                "convert",
                "the diagram contains nothing to convert",
            ));
        }
        let ids: Vec<String> = imported.elements.iter().map(|e| e.id.clone()).collect();
        let mut warnings: Vec<Value> = imported
            .warnings
            .iter()
            .take(10)
            .map(|say| json!({"code":"import","say":say}))
            .collect();
        let before = next.clone();
        let deleted: HashSet<&str> = std::iter::once(id.as_str()).collect();
        if let Err(err) = crate::chart_source::check_unlinks(&before, &deleted) {
            return Err(Problems::one("convert", err));
        }
        next.elements.remove(index);
        for element in &mut next.elements {
            if let Err(err) = crate::scene::detach_deleted(&before, element, &deleted) {
                return Err(Problems::one("convert", err));
            }
        }
        let inserted_at = index.min(next.elements.len());
        next.elements
            .splice(inserted_at..inserted_at, imported.elements);
        draft.accept(next, None, host)?;
        warnings.extend(review::off_canvas(draft, &ids));
        warnings.extend(review::general(draft));
        let mut result = draw::receipt(draft, &ids, warnings);
        result.value["converted"] = json!("shapes");
        return Ok(result);
    }

    draft.accept(next, None, host)?;
    let mut warnings = review::off_canvas(draft, std::slice::from_ref(&id));
    warnings.extend(review::general(draft));
    let mut result = draw::receipt(draft, std::slice::from_ref(&id), warnings);
    if let Some(element) = draft.element(&id)
        && let Some(summary) = query::diagram_summary(element)
    {
        if let Some(map) = result
            .value
            .get_mut("diagram")
            .and_then(Value::as_object_mut)
            && let Some(extra) = summary.as_object()
        {
            for (key, value) in extra {
                map.insert(key.clone(), value.clone());
            }
        } else {
            result.value["diagram"] = summary;
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::super::testing::{fails, run};
    use super::super::{Draft, Mode, Profile};
    use crate::scene::{
        Anchor, Bindings, DiagramData, DiagramLang, Direction, Document, Element, Hand,
    };
    use serde_json::json;
    use std::collections::HashMap;

    const SRC: &str = "flowchart LR\n  A[Start] --> B[End]\n  B --> C[Done]\n";

    fn block(id: &str, lang: DiagramLang, text: &str) -> Element {
        let mut e = Element::new("diagram", 100.0, 80.0);
        e.id = id.into();
        (e.w, e.h) = (640.0, 300.0);
        e.diagram = Some(DiagramData {
            lang,
            text: text.into(),
            ..DiagramData::default()
        });
        e
    }

    fn draft() -> Draft {
        let mut doc = Document::default();
        doc.elements.push(block("d1", DiagramLang::Mermaid, SRC));
        let mut arrow = Element::new("arrow", 0.0, 0.0);
        arrow.id = "a1".into();
        arrow.bindings = Some(Bindings {
            start_id: None,
            end_id: Some("d1".into()),
            start_anchor: None,
            end_anchor: Some(Anchor::Mark("B".into())),
            ..Bindings::default()
        });
        doc.elements.push(arrow);
        Draft::new(doc, 3, Profile::Headless, Mode::Diagram)
    }

    fn source(d: &Draft) -> String {
        d.element("d1")
            .unwrap()
            .diagram
            .as_ref()
            .unwrap()
            .text
            .clone()
    }

    fn normalized(elements: &[Element]) -> Vec<String> {
        let ids: HashMap<&str, String> = elements
            .iter()
            .enumerate()
            .map(|(i, e)| (e.id.as_str(), format!("#{i}")))
            .collect();
        let remap = |id: &str| ids.get(id).cloned().unwrap_or_else(|| format!("?{id}"));
        elements
            .iter()
            .map(|e| {
                let mut e = e.clone();
                e.id = remap(&e.id);
                e.group = None;
                e.parent = e.parent.as_deref().map(remap);
                if let Some(b) = e.bindings.as_mut() {
                    b.start_id = b.start_id.as_deref().map(remap);
                    b.end_id = b.end_id.as_deref().map(remap);
                }
                serde_json::to_string(&e).unwrap()
            })
            .collect()
    }

    #[test]
    fn editing_text_relays_out_and_keeps_the_box_width_and_placed_nodes() {
        let mut d = draft();
        run(
            &mut d,
            "diagram_edit",
            json!({"id":"d1","revision":3,"place":{"A":[0.2,0.5]}}),
        );
        assert_eq!(
            d.element("d1").unwrap().diagram.as_ref().unwrap().placed["A"],
            [0.2, 0.5]
        );
        let before = d.element("d1").unwrap().clone();
        let value = run(
            &mut d,
            "diagram_edit",
            json!({"id":"d1","revision":4,"text":"flowchart LR\n  A[Start] --> B[End]\n  B --> C[Done]\n  C --> D[More]\n"}),
        );
        assert_eq!(value["revision"], 5);
        let e = d.element("d1").unwrap();
        assert_eq!(
            (e.id.as_str(), e.x, e.y, e.w),
            (before.id.as_str(), before.x, before.y, before.w)
        );
        assert!(e.h > 0.0 && e.h != before.h);
        assert_eq!(e.diagram.as_ref().unwrap().placed["A"], [0.2, 0.5]);
        assert!(source(&d).contains("D[More]"));
        assert_eq!(value["diagram"]["nodes"], 4);
        assert_eq!(value["diagram"]["edges"], 3);
        assert_eq!(value["diagram"]["lang"], "mermaid");
        // The arrow bound to B stays attached.
        assert_eq!(
            d.element("a1")
                .unwrap()
                .bindings
                .as_ref()
                .unwrap()
                .end_anchor,
            Some(Anchor::Mark("B".into()))
        );
    }

    #[test]
    fn a_parse_error_names_the_line_and_a_bound_node_cannot_be_removed() {
        let mut d = draft();
        let before = d.document.clone();
        let error = fails(
            &mut d,
            "diagram_edit",
            json!({"id":"d1","revision":3,"lang":"d2","text":"a: {\n  b\n"}),
        );
        assert!(
            error.contains("line 1") && error.contains("not closed"),
            "{error}"
        );
        assert_eq!(d.document, before);
        let error = fails(
            &mut d,
            "diagram_edit",
            json!({"id":"d1","revision":3,"text":"flowchart LR\n  A[Start]\n  C[Done]\n  A --> C\n"}),
        );
        assert!(error.contains("a1") && error.contains("B"), "{error}");
        assert_eq!(source(&d), SRC);
        assert_eq!(
            d.element("a1")
                .unwrap()
                .bindings
                .as_ref()
                .unwrap()
                .end_anchor,
            Some(Anchor::Mark("B".into()))
        );
    }

    #[test]
    fn direction_language_relayout_and_convert_work_in_one_revision_each() {
        let mut d = draft();
        run(
            &mut d,
            "diagram_edit",
            json!({"id":"d1","revision":3,"direction":"down"}),
        );
        let e = d.element("d1").unwrap();
        assert_eq!(e.diagram.as_ref().unwrap().direction, Some(Direction::Down));
        assert_eq!(d.revision, 4);
        run(
            &mut d,
            "diagram_edit",
            json!({"id":"d1","revision":4,"place":{"A":[0.25,0.5]}}),
        );
        assert_eq!(d.revision, 5);
        let value = run(
            &mut d,
            "diagram_edit",
            json!({"id":"d1","revision":5,"relayout":true}),
        );
        assert!(
            d.element("d1")
                .unwrap()
                .diagram
                .as_ref()
                .unwrap()
                .placed
                .is_empty()
        );
        assert_eq!(value["revision"], 6);
        let value = run(
            &mut d,
            "diagram_edit",
            json!({"id":"d1","revision":6,"lang":"d2"}),
        );
        let e = d.element("d1").unwrap();
        let data = e.diagram.as_ref().unwrap();
        assert_eq!(data.lang, DiagramLang::D2);
        assert!(
            data.text.contains("direction:") || data.text.contains("->"),
            "{}",
            data.text
        );
        assert_eq!(value["diagram"]["lang"], "d2");
        assert_eq!(value["diagram"]["nodes"], 3);
        // Converting reproduces the loose import exactly and replaces the block in place.
        let elem = e.clone();
        let at = [elem.x + elem.w / 2.0, elem.y + elem.h / 2.0];
        let expected = crate::import::import(
            crate::import::Format::DiagramShapes(DiagramLang::D2),
            &data.text,
            &crate::import::Options {
                at,
                hand: elem.hand.unwrap_or(Hand::Clean),
                dark: false,
                theme: None,
            },
        )
        .unwrap();
        let value = run(
            &mut d,
            "diagram_edit",
            json!({"id":"d1","revision":7,"convert":"shapes"}),
        );
        assert_eq!(value["converted"], "shapes");
        assert!(d.element("d1").is_none());
        let converted: Vec<Element> = d
            .document
            .elements
            .iter()
            .filter(|e| e.kind != "arrow" || e.id != "a1")
            .cloned()
            .collect();
        assert_eq!(normalized(&converted), normalized(&expected.elements));
        // The external arrow was detached, not left dangling.
        let arrow = d.element("a1").unwrap();
        assert!(arrow.bindings.as_ref().is_none_or(|b| b.end_id.is_none()));
    }

    #[test]
    fn place_refuses_unknown_nodes_and_is_one_revision() {
        let mut d = draft();
        let error = fails(
            &mut d,
            "diagram_edit",
            json!({"id":"d1","revision":3,"place":{"Nope":[0.5,0.5]}}),
        );
        assert!(error.contains("Nope"), "{error}");
        let value = run(
            &mut d,
            "diagram_edit",
            json!({"id":"d1","revision":3,"place":{"A":[0.25,0.75],"B":[-0.5,1.5]}}),
        );
        assert_eq!(value["revision"], 4);
        let data = d.element("d1").unwrap().diagram.as_ref().unwrap();
        assert_eq!(data.placed["A"], [0.25, 0.75]);
        assert_eq!(data.placed["B"], [-0.5, 1.5]);
        let error = fails(
            &mut d,
            "diagram_edit",
            json!({"id":"d1","revision":4,"place":{"A":[3.0,0.5]}}),
        );
        assert!(error.contains("fractions"), "{error}");
        assert_eq!(d.revision, 4);
    }
}
