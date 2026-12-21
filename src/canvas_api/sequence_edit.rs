//! Editing a `uml_sequence` element or a Mermaid sequence `diagram` block in place: its whole
//! Mermaid `sequenceDiagram` source, or one appended message. The element keeps its id, style and
//! attached arrows/pins; source edits keep the marks of participants and messages that remain and
//! refuse removing a bound one.
use super::args::{Field, Object, Problems};
use super::{Draft, Host, Outcome, draw, review};
use crate::import::mermaid::sequence::Event;
use crate::scene::DiagramLang;
use crate::uml::sequence;
use serde_json::{Value, json};

const FIELDS: &[Field] = &[
    ("id", &["element_id"]),
    ("text", &["source"]),
    ("add_message", &[]),
];

const MESSAGE_FIELDS: &[Field] = &[
    ("from", &["sender"]),
    ("to", &["recipient", "target"]),
    ("label", &["text"]),
    ("kind", &["type"]),
];

const MESSAGE_KINDS: &[&str] = &["sync", "reply", "async", "lost"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MessageKind {
    Sync,
    Reply,
    Async,
    Lost,
}

fn parse_kind(name: &str) -> Option<MessageKind> {
    match name {
        "sync" => Some(MessageKind::Sync),
        "reply" => Some(MessageKind::Reply),
        "async" => Some(MessageKind::Async),
        "lost" => Some(MessageKind::Lost),
        _ => None,
    }
}

fn quote_id(id: &str) -> String {
    if !id.is_empty()
        && !id.contains(char::is_whitespace)
        && !id.contains(['"', ':', ';'])
        && !id.contains("->")
    {
        id.to_owned()
    } else {
        format!("\"{}\"", id.replace('"', ""))
    }
}

fn append_message_kind(text: &str, from: &str, to: &str, label: &str, kind: MessageKind) -> String {
    let arrow = match kind {
        MessageKind::Sync => "->>",
        MessageKind::Reply => "-->>",
        MessageKind::Async => "-)",
        MessageKind::Lost => "-x",
    };
    let mut out = text.to_owned();
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    let label = label.replace(['\r', '\n'], " ");
    let label = label.trim();
    if label.is_empty() {
        out.push_str(&format!("{}{}{}:\n", quote_id(from), arrow, quote_id(to)));
    } else {
        out.push_str(&format!(
            "{}{}{}: {}\n",
            quote_id(from),
            arrow,
            quote_id(to),
            label
        ));
    }
    out
}

fn message_count(sequence: &crate::import::mermaid::sequence::Sequence) -> usize {
    sequence
        .events
        .iter()
        .filter(|event| matches!(event, Event::Message(_)))
        .count()
}

fn summary(text: &str) -> Option<Value> {
    let (parsed, warnings) = sequence::parse_text(text).ok()?;
    let messages = message_count(&parsed);
    let mut marks: Vec<String> = parsed
        .people
        .iter()
        .map(|person| sequence::participant_mark(&person.id))
        .collect();
    marks.extend((1..=messages).map(sequence::message_mark));
    Some(json!({
        "source": text,
        "participants": parsed.people.iter().map(|p| p.id.clone()).collect::<Vec<_>>(),
        "messages": messages,
        "marks": marks,
        "warnings": warnings,
    }))
}

pub(super) fn sequence_edit(draft: &mut Draft, arguments: &Value, host: &mut dyn Host) -> Outcome {
    let mut problems = Problems::default();
    let call = Object::read(arguments, "", FIELDS, &mut problems);
    let id = call.id("id", &mut problems);
    let text = call.text("text", sequence::MAX_CHARS, &mut problems);
    let add_message_present = call.get("add_message").is_some();
    let message = call.get("add_message").map(|value| {
        let message = Object::read(
            value,
            &call.path("add_message"),
            MESSAGE_FIELDS,
            &mut problems,
        );
        let from = message.text("from", 200, &mut problems);
        let to = message.text("to", 200, &mut problems);
        message.require("from", "the sender participant id", &mut problems);
        message.require("to", "the recipient participant id", &mut problems);
        let label = message
            .text("label", sequence::MAX_CHARS, &mut problems)
            .unwrap_or_default();
        let kind = message
            .one_of("kind", MESSAGE_KINDS, parse_kind, &[], &mut problems)
            .unwrap_or(MessageKind::Sync);
        (
            from.unwrap_or_default(),
            to.unwrap_or_default(),
            label,
            kind,
        )
    });
    if text.is_some() && add_message_present {
        problems.add(
            "arguments",
            "give either text (the whole new source) or add_message (one appended message), not both",
        );
    } else if text.is_none() && !add_message_present {
        problems.add(
            "arguments",
            "give text (the whole new source) or add_message (one appended message)",
        );
    }
    let Some(id) = id else {
        problems.add("id", "give the id of the UML sequence to edit");
        return Err(problems);
    };
    problems.check()?;

    let (current, is_diagram_block) = match draft.element(&id) {
        Some(e) if e.kind == "uml_sequence" => match e.uml_sequence.as_ref() {
            Some(data) => (data.text.clone(), false),
            None => {
                problems.add("id", format!("{id} is not a UML sequence"));
                return Err(problems);
            }
        },
        Some(e) if e.kind == "diagram" => match e.diagram.as_ref() {
            Some(data)
                if data.lang == DiagramLang::Mermaid
                    && sequence::parse_text(&data.text).is_ok() =>
            {
                (data.text.clone(), true)
            }
            _ => {
                problems.add("id", format!("{id} is not a UML sequence"));
                return Err(problems);
            }
        },
        Some(_) => {
            problems.add("id", format!("{id} is not a UML sequence"));
            return Err(problems);
        }
        None => {
            let _ = draft.resolve(std::slice::from_ref(&id), "id", &mut problems);
            return Err(problems);
        }
    };
    let edit_path = if text.is_some() {
        "text"
    } else {
        "add_message"
    };
    let next_text = match (text, message) {
        (Some(text), _) => text,
        (None, Some((from, to, label, kind))) => {
            if from.trim().is_empty() {
                problems.add("add_message.from", "must not be empty");
            }
            if to.trim().is_empty() {
                problems.add("add_message.to", "must not be empty");
            }
            problems.check()?;
            append_message_kind(&current, from.trim(), to.trim(), &label, kind)
        }
        _ => unreachable!("the argument check requires one edit"),
    };
    if next_text.chars().count() > sequence::MAX_CHARS {
        let message = format!(
            "the sequence source is longer than {} characters",
            sequence::MAX_CHARS
        );
        return Err(Problems::one(edit_path, message));
    }
    let parse_warnings = sequence::parse_text(&next_text)
        .map_err(|err| Problems::one(edit_path, err.full()))?
        .1;

    let mut next = draft.stage();
    if is_diagram_block {
        let index = next
            .elements
            .iter()
            .position(|e| e.id == id)
            .ok_or_else(|| Problems::one("id", format!("no element with id {id}")))?;
        let before_ctx = crate::source_element::Ctx::new(Some(&next), draft.dark);
        let before_marks = crate::source_element::of(&next.elements[index])
            .map(|kind| kind.mark_ids(&next.elements[index], &before_ctx))
            .unwrap_or_default();
        let kind = crate::source_element::of(&next.elements[index]).expect("a diagram block");
        kind.set_source(&mut next.elements[index], next_text.clone())
            .map_err(|err| Problems::one(edit_path, err.full()))?;
        let after_ctx = crate::source_element::Ctx::new(Some(&next), draft.dark);
        let after_marks = crate::source_element::of(&next.elements[index])
            .map(|kind| kind.mark_ids(&next.elements[index], &after_ctx))
            .unwrap_or_default();
        crate::diagram::check_removed_marks(&next, &id, &before_marks, &after_marks)
            .map_err(|err| Problems::one(edit_path, err))?;
    } else {
        sequence::apply_text(&mut next, &id, next_text.clone())
            .map_err(|error| Problems::one(edit_path, error))?;
    }
    draft.accept(next, None, host)?;
    let mut warnings = review::off_canvas(draft, std::slice::from_ref(&id));
    warnings.extend(review::general(draft));
    warnings.extend(
        parse_warnings
            .into_iter()
            .take(10)
            .map(|say| json!({"code":"import","say":say})),
    );
    let mut result = draw::receipt(draft, std::slice::from_ref(&id), warnings);
    if let Some(summary) = summary(&next_text) {
        result.value["sequence"] = summary;
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use crate::canvas_api::testing::{fails, run};
    use crate::canvas_api::{Draft, Mode, Profile};
    use crate::scene::{Anchor, Bindings, Document, Element, SequenceData};
    use serde_json::json;

    fn sequence_draft() -> Draft {
        let mut doc = Document::default();
        let mut e = Element::new("uml_sequence", 100.0, 100.0);
        e.id = "seq1".into();
        e.uml_sequence = Some(SequenceData {
            text: "sequenceDiagram\nparticipant A as Alice\nparticipant B as Bob\nA->>B: Hello\n"
                .into(),
            reveal: None,
        });
        crate::uml::sequence::sync_size(&mut e);
        doc.elements.push(e);
        let mut arrow = Element::new("arrow", 0.0, 0.0);
        arrow.id = "a1".into();
        arrow.bindings = Some(Bindings {
            start_id: None,
            end_id: Some("seq1".into()),
            start_anchor: None,
            end_anchor: Some(Anchor::Mark("m:1".into())),
            ..Bindings::default()
        });
        doc.elements.push(arrow);
        Draft::new(doc, 3, Profile::Headless, Mode::Diagram)
    }

    fn source(d: &Draft) -> String {
        d.element("seq1")
            .unwrap()
            .uml_sequence
            .as_ref()
            .unwrap()
            .text
            .clone()
    }

    #[test]
    fn sequence_edit_adds_messages_of_each_kind_and_keeps_source() {
        let mut d = sequence_draft();
        let value = run(
            &mut d,
            "sequence_edit",
            json!({"id": "seq1", "add_message": {"from": "B", "to": "A", "label": "Hi", "kind": "reply"}}),
        );
        assert!(source(&d).contains("B-->>A: Hi"));
        assert_eq!(value["sequence"]["messages"], 2);
        assert_eq!(value["sequence"]["participants"], json!(["A", "B"]));
        assert!(
            value["sequence"]["marks"]
                .as_array()
                .unwrap()
                .contains(&json!("m:2"))
        );
        run(
            &mut d,
            "sequence_edit",
            json!({"id": "seq1", "add_message": {"from": "A", "to": "B", "label": "Job", "kind": "async"}}),
        );
        assert!(source(&d).contains("A-)B: Job"));
        run(
            &mut d,
            "sequence_edit",
            json!({"id": "seq1", "add_message": {"from": "A", "to": "B", "label": "lost", "kind": "lost"}}),
        );
        assert!(source(&d).contains("A-xB: lost"));
        // The box follows the natural layout after edits.
        let natural = d.element("seq1").unwrap();
        assert!(natural.h > 40.0);
    }

    #[test]
    fn sequence_edit_text_edits_in_place_and_refuses_removing_a_bound_mark() {
        let mut d = sequence_draft();
        let before = d.element("seq1").unwrap().clone();
        let error = fails(
            &mut d,
            "sequence_edit",
            json!({"id": "seq1", "text": "sequenceDiagram\nparticipant B as Bob\n"}),
        );
        assert!(error.contains("a1") && error.contains("m:1"), "{error}");
        assert_eq!(source(&d), before.uml_sequence.as_ref().unwrap().text);
        let value = run(
            &mut d,
            "sequence_edit",
            json!({"id": "seq1", "text": "sequenceDiagram\nparticipant A as Alice\nparticipant B as Bob\nA->>B: Hello\nalt ok\nB-->>A: Hi\nend\n"}),
        );
        assert_eq!(value["sequence"]["messages"], 2);
        assert_eq!(d.element("seq1").unwrap().id, "seq1");
    }

    #[test]
    fn sequence_edit_refuses_a_bad_source_and_a_non_sequence() {
        let mut d = sequence_draft();
        let before = d.document.clone();
        let error = fails(
            &mut d,
            "sequence_edit",
            json!({"id": "seq1", "text": "flowchart LR\nA-->B\n"}),
        );
        assert!(error.contains("not a Mermaid sequence"), "{error}");
        assert_eq!(d.document, before);
        let error = fails(
            &mut d,
            "sequence_edit",
            json!({"id": "a1", "text": "sequenceDiagram\nA->>B: x\n"}),
        );
        assert!(error.contains("not a UML sequence"), "{error}");
    }

    #[test]
    fn sequence_edit_supports_mermaid_sequence_diagram_blocks() {
        let mut doc = Document::default();
        let mut e = Element::new("diagram", 100.0, 100.0);
        e.id = "diag_seq".into();
        e.diagram = Some(crate::scene::DiagramData {
            lang: crate::scene::DiagramLang::Mermaid,
            text: "sequenceDiagram\nparticipant A as Alice\nparticipant B as Bob\nA->>B: Hello\n"
                .into(),
            placed: std::collections::BTreeMap::new(),
            direction: None,
            reveal: None,
        });
        doc.elements.push(e);
        let mut d = Draft::new(doc, 3, Profile::Headless, Mode::Diagram);
        let value = run(
            &mut d,
            "sequence_edit",
            json!({"id": "diag_seq", "add_message": {"from": "B", "to": "A", "label": "Ack", "kind": "reply"}}),
        );
        let text = d
            .element("diag_seq")
            .unwrap()
            .diagram
            .as_ref()
            .unwrap()
            .text
            .clone();
        assert!(text.contains("B-->>A: Ack"), "{text}");
        assert_eq!(value["sequence"]["messages"], 2);
        let error = fails(
            &mut d,
            "sequence_edit",
            json!({"id": "diag_seq", "text": "flowchart LR\nA-->B\n"}),
        );
        assert!(error.contains("not a Mermaid sequence"), "{error}");
    }
}
