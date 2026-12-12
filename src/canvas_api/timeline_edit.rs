//! Editing an existing timeline's source in place: its lanes, tracks and events, or its whole source.
//! The timeline keeps its id, box, style and the arrows attached to its milestones; only its source
//! text changes, and only when the new source parses and no attached milestone would be lost.
use super::args::{Field, Object, Problems, at};
use super::{Draft, Host, Outcome, draw, review};
use crate::timeline::{self, Action};
use crate::timeline_source::{self, Op};
use serde_json::{Value, json};

const FIELDS: &[Field] = &[
    ("id", &["element_id", "timeline"]),
    ("source", &["text"]),
    ("ops", &["steps", "edits"]),
];
const STEP: &[Field] = &[
    ("op", &["action", "step"]),
    ("id", &[]),
    ("label", &["text", "name"]),
    ("colour", &["color"]),
    ("statement", &["event"]),
    ("line", &[]),
];

fn missing(problems: &mut Problems, path: &str, op: &str, what: &str) -> Option<Op> {
    problems.add(path, format!("{op} needs {what}"));
    None
}

/// One step of the ops list, read and named. Missing parts are reported with their path.
fn read_op(item: &Value, path: &str, problems: &mut Problems) -> Option<Op> {
    let object = Object::read(item, path, STEP, problems);
    if !object.require("op", "an op: add_lane, set_lane, remove_lane, add_track, set_track, remove_track, add_event, set_event or remove_event", problems) {
        return None;
    }
    let name = object.text("op", 40, problems)?;
    let id = object.id("id", problems);
    let label = object.text("label", 200, problems);
    let colour = object.colour("colour", problems);
    let statement = object.text("statement", timeline::MAX_CHARS, problems);
    let line = object
        .integer("line", 1..=1_000_000, problems)
        .map(|n| n as usize);
    match name.as_str() {
        "add_lane" => match id {
            Some(id) => Some(Op::AddLane {
                id,
                label: label.unwrap_or_default(),
            }),
            None => missing(problems, path, &name, "an id"),
        },
        "set_lane" => match id {
            Some(id) => Some(Op::SetLane { id, label }),
            None => missing(problems, path, &name, "an id"),
        },
        "remove_lane" => match id {
            Some(id) => Some(Op::RemoveLane { id }),
            None => missing(problems, path, &name, "an id"),
        },
        "add_track" => match id {
            Some(id) => Some(Op::AddTrack {
                id,
                colour,
                label: label.unwrap_or_default(),
            }),
            None => missing(problems, path, &name, "an id"),
        },
        "set_track" => match id {
            Some(id) => Some(Op::SetTrack { id, colour, label }),
            None => missing(problems, path, &name, "an id"),
        },
        "remove_track" => match id {
            Some(id) => Some(Op::RemoveTrack { id }),
            None => missing(problems, path, &name, "an id"),
        },
        "add_event" => match statement {
            Some(statement) => Some(Op::AddEvent { statement }),
            None => missing(
                problems,
                path,
                &name,
                "a statement, such as \"1990 start ana home Born\"",
            ),
        },
        "set_event" => match (line, statement) {
            (Some(line), Some(statement)) => Some(Op::SetEvent { line, statement }),
            _ => missing(
                problems,
                path,
                &name,
                "a line (its 1-based number in the source) and a statement",
            ),
        },
        "remove_event" => match line {
            Some(line) => Some(Op::RemoveEvent { line }),
            None => missing(
                problems,
                path,
                &name,
                "a line (its 1-based number in the source)",
            ),
        },
        other => {
            problems.add(path, format!("unknown op {other}; use add_lane, set_lane, remove_lane, add_track, set_track, remove_track, add_event, set_event or remove_event"));
            None
        }
    }
}

pub(super) fn timeline_edit(draft: &mut Draft, arguments: &Value, host: &mut dyn Host) -> Outcome {
    let mut problems = Problems::default();
    let call = Object::read(arguments, "", FIELDS, &mut problems);
    let id = call.id("id", &mut problems);
    let source = call.text("source", timeline::MAX_CHARS, &mut problems);
    let steps = call.list("ops", timeline_source::MAX_OPS, &mut problems);
    let ops: Vec<Op> = steps
        .iter()
        .enumerate()
        .filter_map(|(i, item)| read_op(item, &at("ops", i), &mut problems))
        .collect();
    if source.is_some() == !steps.is_empty() {
        problems.add(
            "arguments",
            "give either source (the whole new source) or ops (steps), not both and not neither",
        );
    }
    let Some(id) = id else {
        problems.add("id", "give the id of the timeline to edit");
        return Err(problems);
    };
    problems.check()?;

    let current = match draft
        .element(&id)
        .filter(|e| e.kind == "timeline")
        .and_then(|e| e.timeline.as_ref())
    {
        Some(data) => data.text.clone(),
        None => {
            let found = draft.resolve(std::slice::from_ref(&id), "id", &mut problems);
            if found.len() == 1 {
                problems.add("id", format!("{id} is not a timeline"));
            }
            return Err(problems);
        }
    };
    let next_text = match source {
        Some(text) => {
            timeline_source::check(&text).map_err(|e| Problems::one("source", e))?;
            text
        }
        None => timeline_source::apply(&current, &ops).map_err(|e| Problems::one("ops", e))?,
    };

    // A milestone that an arrow is attached to, or a pin sits on, must stay, or that mark would
    // stop being drawn where it was.
    let before = timeline::mark_ids(&current);
    let after = timeline::mark_ids(&next_text);
    for mark in before.difference(&after) {
        match timeline::attached_to(&draft.document, &id, mark) {
            Some(timeline::Attachment::Arrow(arrow)) => problems.add(
                "ops",
                format!("milestone @{mark} is the end of arrow {arrow}; keep that milestone, or detach the arrow first"),
            ),
            Some(timeline::Attachment::Pin(pin)) => problems.add(
                "ops",
                format!("milestone @{mark} has pin {pin} on it; keep that milestone, or move the pin first"),
            ),
            None => {}
        }
    }
    problems.check()?;

    let mut next = draft.stage();
    if let Some(e) = next.elements.iter_mut().find(|e| e.id == id) {
        e.timeline.get_or_insert_with(Default::default).text = next_text.clone();
    }
    draft.accept(next, None, host)?;
    let mut warnings = review::off_canvas(draft, std::slice::from_ref(&id));
    warnings.extend(review::general(draft));
    let mut result = draw::receipt(draft, std::slice::from_ref(&id), warnings);
    if let Ok(tl) = timeline::parse(&next_text) {
        result.value["timeline"] = json!({
            "source": next_text,
            "lanes": tl.lanes.iter().map(|l| l.id.clone()).collect::<Vec<_>>(),
            "tracks": tl.tracks.iter().map(|t| t.id.clone()).collect::<Vec<_>>(),
            "events": tl.events.len(),
            "moves": tl.events.iter().filter(|e| matches!(e.action, Action::Move { .. })).count(),
            "milestones": after.iter().cloned().collect::<Vec<_>>(),
        });
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use crate::canvas_api::testing::{fails, run};
    use crate::canvas_api::{Draft, Mode, Profile};
    use crate::scene::{Anchor, Bindings, Document, Element, TimelineData};
    use crate::timeline;
    use serde_json::json;

    const SRC: &str = "timeline\nlane home Home\nlane work Work\ntrack ana #e03131 Ana\n1990 start ana home Born\n1996 milestone ana @job Job\n";

    fn draft() -> Draft {
        let mut doc = Document::default();
        let mut tl = Element::new("timeline", 100.0, 50.0);
        tl.id = "tl1".into();
        (tl.w, tl.h) = (760.0, 520.0);
        tl.timeline = Some(TimelineData {
            text: SRC.into(),
            until: None,
        });
        doc.elements.push(tl);
        let mut arrow = Element::new("arrow", 0.0, 0.0);
        arrow.id = "a1".into();
        arrow.bindings = Some(Bindings {
            start_id: None,
            end_id: Some("tl1".into()),
            start_anchor: None,
            end_anchor: Some(Anchor::Mark("job".into())),
            ..Bindings::default()
        });
        doc.elements.push(arrow);
        Draft::new(doc, 3, Profile::Headless, Mode::Diagram)
    }

    fn source(d: &Draft) -> String {
        d.element("tl1")
            .unwrap()
            .timeline
            .as_ref()
            .unwrap()
            .text
            .clone()
    }

    #[test]
    fn ops_edit_the_source_and_keep_id_box_and_bindings() {
        let mut d = draft();
        let before = d.element("tl1").unwrap().clone();
        let value = run(
            &mut d,
            "timeline_edit",
            json!({
                "id": "tl1", "revision": 3,
                "ops": [{"op":"add_lane","id":"club","label":"Club"}, {"op":"add_event","statement":"2001 move ana club Joins"}]
            }),
        );
        assert_eq!(value["revision"], 4);
        let e = d.element("tl1").unwrap();
        assert_eq!(
            (e.id.as_str(), e.x, e.y, e.w, e.h),
            (before.id.as_str(), before.x, before.y, before.w, before.h)
        );
        assert!(source(&d).contains("lane club Club"));
        assert_eq!(value["timeline"]["lanes"], json!(["home", "work", "club"]));
        let arrow = d.element("a1").unwrap();
        assert_eq!(
            arrow.bindings.as_ref().unwrap().end_anchor,
            Some(Anchor::Mark("job".into()))
        );
    }

    #[test]
    fn a_malformed_edit_changes_nothing_and_says_where() {
        let mut d = draft();
        let before = d.document.clone();
        let error = fails(
            &mut d,
            "timeline_edit",
            json!({
                "id": "tl1", "revision": 3,
                "ops": [{"op":"add_lane","id":"club","label":"Club"}, {"op":"remove_lane","id":"home"}]
            }),
        );
        assert!(error.contains("step 2"), "{error}");
        assert_eq!(d.document, before);
        assert_eq!(d.revision, 3);
        let error = fails(
            &mut d,
            "timeline_edit",
            json!({"id":"tl1","revision":3,"source":"lane a A\ntrack x X\n1990 start x zz"}),
        );
        assert!(error.contains("line 3"), "{error}");
        assert_eq!(d.document, before);
    }

    #[test]
    fn a_stale_revision_or_a_non_timeline_is_refused() {
        let mut d = draft();
        let error = fails(
            &mut d,
            "timeline_edit",
            json!({"id":"tl1","revision":2,"ops":[{"op":"add_lane","id":"z"}]}),
        );
        assert!(error.contains("revision"), "{error}");
        let error = fails(
            &mut d,
            "timeline_edit",
            json!({"id":"a1","revision":3,"ops":[{"op":"add_lane","id":"z"}]}),
        );
        assert!(error.contains("not a timeline"), "{error}");
    }

    #[test]
    fn a_milestone_with_an_arrow_attached_cannot_be_removed() {
        let mut d = draft();
        let before = d.document.clone();
        let error = fails(
            &mut d,
            "timeline_edit",
            json!({
                "id":"tl1","revision":3,
                "source":"lane home Home\ntrack ana Ana\n1990 start ana home Born\n"
            }),
        );
        assert!(error.contains("@job") && error.contains("a1"), "{error}");
        assert_eq!(d.document, before);
    }

    #[test]
    fn a_milestone_with_a_pin_on_it_cannot_be_removed() {
        let mut d = draft();
        d.document_mut().elements.retain(|e| e.id != "a1");
        let mut pin = Element::new("ellipse", 0.0, 0.0);
        pin.id = "p1".into();
        pin.pin = true;
        (pin.w, pin.h) = (32.0, 32.0);
        pin.parent = Some("tl1".into());
        pin.bindings = Some(Bindings {
            start_id: Some("tl1".into()),
            start_anchor: Some(Anchor::Mark("job".into())),
            end_id: None,
            end_anchor: None,
            ..Bindings::default()
        });
        d.document_mut().elements.push(pin);
        let before = d.document.clone();
        let error = fails(
            &mut d,
            "timeline_edit",
            json!({
                "id":"tl1","revision":3,
                "source":"lane home Home\ntrack ana Ana\n1990 start ana home Born\n"
            }),
        );
        assert!(error.contains("@job") && error.contains("p1"), "{error}");
        assert_eq!(d.document, before);
    }

    #[test]
    fn the_replay_clock_follows_the_edited_events() {
        let mut d = draft();
        run(
            &mut d,
            "timeline_edit",
            json!({
                "id":"tl1","revision":3,
                "ops":[{"op":"add_event","statement":"2030 end ana Retires"}]
            }),
        );
        let e = d.element("tl1").unwrap();
        let clock = timeline::clock(e).expect("a clock");
        assert_eq!(clock.t_max, 2030.0);
        assert!(clock.times >= 3);
    }
}
