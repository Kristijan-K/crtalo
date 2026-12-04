//! Numbered pins on anything: a picture, code card, table, shape, lane or the blank canvas. A pin
//! belongs to what it is on and moves and deletes with it, and its number counts per host. A note
//! is text beside its pin, on the same host and in the same group.
use super::args::{self, Field, Object, Problems};
use super::draw::{receipt, wrap};
use super::{Draft, Host, Outcome, review};
use crate::app::annotate::{can_host, make_pin, next_pin, pin_host, renumber_pins};
use crate::scene::{Align, Author, Element, Font};
use serde_json::{Value, json};

/// Most pins one call may place.
const MAX_PINS: usize = 50;
/// Most hosts one call may renumber.
const MAX_RENUMBER: usize = 50;
/// Colour a pin takes when its call names none.
pub const PIN_COLOUR: &str = "#e03131";
/// Longest note, in characters.
const MAX_NOTE: usize = 500;
/// Size and width of a note's text, and the height of one line as a multiple of the size.
const NOTE_SIZE: f32 = 16.0;
const NOTE_WIDTH: f32 = 240.0;
const LINE_HEIGHT: f32 = 1.4;
/// Where a note's top left corner sits, from its pin's centre.
const NOTE_OFFSET: [f32; 2] = [22.0, -12.0];

const FIELDS: &[Field] = &[("pins", &[]), ("renumber", &[])];
const PIN_FIELDS: &[Field] = &[
    ("at", &["position", "pos", "xy"]),
    ("on", &["parent", "attach_to"]),
    ("note", &["label", "text"]),
    ("color", &["colour", "stroke"]),
];

/// One pin as its call asked for it, after checking.
struct Wanted {
    at: [f32; 2],
    on: Option<String>,
    note: Option<String>,
    colour: String,
}

pub(super) fn pins(draft: &mut Draft, arguments: &Value, host: &mut dyn Host) -> Outcome {
    let mut problems = Problems::default();
    let call = Object::read(arguments, "", FIELDS, &mut problems);
    let items = call.list("pins", MAX_PINS, &mut problems);
    if items.is_empty() && problems.is_empty() {
        problems.add("pins", "give at least one pin");
    }
    let mut wanted = Vec::new();
    for (i, item) in items.iter().enumerate() {
        wanted.extend(read_pin(draft, item, i, &mut problems));
    }
    let renumber = renumber_hosts(draft, &call, &mut problems);
    problems.check()?;

    let mut next = draft.document.clone();
    let mut ids = Vec::new();
    let mut hosts = Vec::new();
    for pin in &wanted {
        let on = match &pin.on {
            Some(id) => Some(id.clone()),
            None => pin_host(&next, pin.at),
        };
        let number = next_pin(&next, on.as_deref());
        let mut e = make_pin(pin.at, number, &pin.colour);
        e.id = draft.new_id();
        e.parent = on.clone();
        e.author = Some(Author::Ai);
        let group = pin.note.is_some().then(|| {
            let name = draft.new_id();
            draft.group(&name)
        });
        e.group = group.clone();
        ids.push(e.id.clone());
        hosts.push((e.id.clone(), on.clone()));
        next.elements.push(e);
        if let (Some(note), Some(group)) = (&pin.note, group) {
            let mut text = note_element(pin, note, on.clone(), group);
            text.id = draft.new_id();
            ids.push(text.id.clone());
            next.elements.push(text);
        }
    }
    for host in &renumber {
        renumber_pins(&mut next, host.as_deref());
    }
    let mut report = Vec::new();
    for (id, on) in hosts {
        let number = next
            .elements
            .iter()
            .find(|e| e.id == id)
            .and_then(|e| e.label.as_deref()?.parse::<u32>().ok());
        report.push(json!({"id": id, "number": number, "host": on}));
    }
    draft.accept(next, None, host)?;

    let warnings = review::off_canvas(draft, &ids);
    let mut result = receipt(draft, &ids, warnings);
    result.value["pins"] = json!(report);
    Ok(result)
}

/// One entry of the pins list, checked. None when it has a problem (already recorded).
fn read_pin(draft: &Draft, item: &Value, i: usize, problems: &mut Problems) -> Option<Wanted> {
    let path = args::at("pins", i);
    let object = Object::read(item, &path, PIN_FIELDS, problems);
    object.require("at", "[x,y] of the pin", problems);
    let at = object.point("at", problems);
    let mut ok = at.is_some();
    let on = object.id("on", problems);
    if let Some(id) = &on {
        match draft.element(id) {
            None => {
                let hint = args::closest(id, draft.document.elements.iter().map(|e| e.id.as_str()))
                    .map_or(String::new(), |k| format!("; did you mean `{k}`?"));
                problems.add(object.path("on"), format!("no element {id:?}{hint}"));
                ok = false;
            }
            Some(e) if !can_host(&draft.document, e) => {
                problems.add(
                    object.path("on"),
                    format!("{id:?} is a {}, which cannot hold a pin", e.kind),
                );
                ok = false;
            }
            Some(_) => {}
        }
    }
    let note = object
        .text("note", 4 * MAX_NOTE, problems)
        .map(|t| t.trim().to_owned());
    if let Some(note) = &note {
        if note.is_empty() {
            problems.add(object.path("note"), "is empty");
            ok = false;
        } else if note.chars().count() > MAX_NOTE {
            problems.add(
                object.path("note"),
                format!("must be at most {MAX_NOTE} characters"),
            );
            ok = false;
        }
    }
    let colour = match object.colour("color", problems) {
        Some(colour) if colour.starts_with('#') => colour,
        Some(_) => {
            problems.add(object.path("color"), "a pin needs a #rrggbb colour");
            ok = false;
            PIN_COLOUR.to_owned()
        }
        None => PIN_COLOUR.to_owned(),
    };
    let at = at?;
    ok.then_some(Wanted {
        at,
        on,
        note,
        colour,
    })
}

/// The hosts named in `renumber`: "canvas" for the blank canvas, or an element id.
fn renumber_hosts(draft: &Draft, call: &Object, problems: &mut Problems) -> Vec<Option<String>> {
    let mut hosts = Vec::new();
    for name in call.strings("renumber", MAX_RENUMBER, problems) {
        if name == "canvas" {
            hosts.push(None);
        } else if draft.element(&name).is_some() {
            hosts.push(Some(name));
        } else {
            let hint = args::closest(&name, draft.document.elements.iter().map(|e| e.id.as_str()))
                .map_or(String::new(), |k| format!("; did you mean `{k}`?"));
            problems.add(call.path("renumber"), format!("no element {name:?}{hint}"));
        }
    }
    hosts
}

/// The note beside a pin: left aligned text in the pin's colour, on the pin's host and group.
fn note_element(pin: &Wanted, note: &str, host: Option<String>, group: String) -> Element {
    let lines = wrap(note, NOTE_WIDTH, NOTE_SIZE, Font::Sans);
    let mut e = Element::new("text", 0.0, 0.0);
    e.label = Some(lines.join("\n"));
    e.x = pin.at[0] + NOTE_OFFSET[0];
    e.y = pin.at[1] + NOTE_OFFSET[1];
    e.w = NOTE_WIDTH;
    e.h = lines.len().max(1) as f32 * NOTE_SIZE * LINE_HEIGHT;
    e.style.font_size = Some(NOTE_SIZE);
    e.style.align = Some(Align::Left);
    e.style.text_color = Some(pin.colour.clone());
    e.parent = host;
    e.group = Some(group);
    e.author = Some(Author::Ai);
    e
}

#[cfg(test)]
mod tests {
    use super::super::testing::{fails, run};
    use super::super::{Draft, Mode, Profile};
    use super::*;
    use crate::scene::Document;

    fn draft(document: Document) -> Draft {
        Draft::new(document, 0, Profile::Headless, Mode::Annotate)
    }

    /// A rectangle with its top left corner at (x, y).
    fn rect(id: &str, x: f32, y: f32) -> Element {
        let mut e = Element::new("rect", 0.0, 0.0);
        (e.id, e.x, e.y, e.w, e.h) = (id.into(), x, y, 160.0, 100.0);
        e
    }

    /// The pins in the draft, as (number, parent) in document order.
    fn pins_of(d: &Draft) -> Vec<(String, Option<String>)> {
        d.document
            .elements
            .iter()
            .filter(|e| e.pin)
            .map(|e| (e.label.clone().unwrap_or_default(), e.parent.clone()))
            .collect()
    }

    #[test]
    fn pins_on_the_canvas_are_numbered_in_order() {
        let mut d = draft(Document::default());
        let value = run(
            &mut d,
            "pins",
            json!({"pins": [{"at": [420, 180]}, {"at": [500, 180]}, {"at": [600, 240]}]}),
        );
        let numbers: Vec<String> = pins_of(&d).into_iter().map(|(n, _)| n).collect();
        assert_eq!(numbers, ["1", "2", "3"]);
        assert!(pins_of(&d).iter().all(|(_, parent)| parent.is_none()));
        let report = value["pins"].as_array().unwrap();
        assert_eq!(report.len(), 3);
        assert_eq!(report[2]["number"], 3);
        assert!(report[0]["host"].is_null());
        let colour = d.document.elements.iter().find(|e| e.pin).unwrap();
        assert_eq!(colour.style.stroke, PIN_COLOUR);
        assert_eq!(colour.style.text_color.as_deref(), Some("#ffffff"));
    }

    #[test]
    fn a_pin_on_a_shape_belongs_to_it_and_numbers_per_host() {
        let mut d = draft(Document {
            elements: vec![rect("box", 400.0, 400.0), rect("other", 100.0, 400.0)],
            ..Document::default()
        });
        run(
            &mut d,
            "pins",
            json!({"pins": [{"at": [420, 420]}, {"at": [480, 450]}, {"at": [120, 420]}]}),
        );
        assert_eq!(
            pins_of(&d),
            [
                ("1".into(), Some("box".into())),
                ("2".into(), Some("box".into())),
                ("1".into(), Some("other".into())),
            ]
        );
        // A pin on a pin belongs to that pin's host.
        run(&mut d, "pins", json!({"pins": [{"at": [421, 421]}]}));
        assert_eq!(pins_of(&d).last().unwrap().1.as_deref(), Some("box"));
    }

    #[test]
    fn a_note_is_grouped_text_beside_its_pin_on_the_same_host() {
        let mut d = draft(Document {
            elements: vec![rect("box", 400.0, 400.0)],
            ..Document::default()
        });
        run(
            &mut d,
            "pins",
            json!({"pins": [{"at": [420, 420], "note": "Login fails here", "color": "#1971c2"}]}),
        );
        let pin = d.document.elements.iter().find(|e| e.pin).unwrap();
        let note = d
            .document
            .elements
            .iter()
            .find(|e| e.kind == "text")
            .unwrap();
        assert_eq!(note.label.as_deref(), Some("Login fails here"));
        assert_eq!(note.parent.as_deref(), Some("box"));
        assert_eq!(note.parent, pin.parent);
        assert_eq!(note.group, pin.group);
        assert!(note.group.is_some());
        assert_eq!(note.style.align, Some(Align::Left));
        assert_eq!(note.style.text_color.as_deref(), Some("#1971c2"));
        assert_eq!((note.x, note.y), (442.0, 408.0));
    }

    #[test]
    fn a_pin_on_a_named_element_goes_there_and_bad_ids_are_reported() {
        let mut d = draft(Document {
            elements: vec![rect("box", 400.0, 400.0)],
            ..Document::default()
        });
        run(
            &mut d,
            "pins",
            json!({"pins": [{"at": [10, 10], "on": "box"}]}),
        );
        assert_eq!(pins_of(&d), [("1".into(), Some("box".into()))]);
        let message = fails(
            &mut d,
            "pins",
            json!({"pins": [{"at": [10, 10], "on": "bxo"}]}),
        );
        assert!(message.contains("pins[0].on"), "{message}");
        assert!(message.contains("did you mean"), "{message}");
        assert_eq!(pins_of(&d).len(), 1, "nothing was added");
    }

    #[test]
    fn renumber_renumbers_the_named_host_after_placing() {
        let mut document = Document {
            elements: vec![rect("box", 400.0, 400.0)],
            ..Document::default()
        };
        for label in ["5", "9"] {
            let mut pin = make_pin([420.0, 420.0], 1, PIN_COLOUR);
            pin.label = Some(label.into());
            pin.parent = Some("box".into());
            document.elements.push(pin);
        }
        let mut d = draft(document);
        let value = run(
            &mut d,
            "pins",
            json!({"pins": [{"at": [470, 450], "on": "box"}], "renumber": ["box"]}),
        );
        assert_eq!(
            pins_of(&d)
                .iter()
                .map(|(n, _)| n.as_str())
                .collect::<Vec<_>>(),
            ["1", "2", "3"]
        );
        assert_eq!(
            value["pins"][0]["number"], 3,
            "the report shows the final number"
        );
    }

    #[test]
    fn bad_pins_are_refused_with_their_paths() {
        let mut d = draft(Document::default());
        assert!(fails(&mut d, "pins", json!({})).contains("at least one pin"));
        let many: Vec<Value> = (0..51).map(|i| json!({"at": [i, i]})).collect();
        assert!(fails(&mut d, "pins", json!({"pins": many})).contains("at most 50"));
        assert!(fails(&mut d, "pins", json!({"pins": [{"at": [2_000_000, 0]}]})).contains("[x,y]"));
        assert!(
            fails(
                &mut d,
                "pins",
                json!({"pins": [{"at": [1, 1], "color": "#zzz"}]})
            )
            .contains("colour")
        );
        assert!(
            fails(
                &mut d,
                "pins",
                json!({"pins": [{"at": [1, 1], "color": "transparent"}]})
            )
            .contains("#rrggbb")
        );
        let long = "x".repeat(MAX_NOTE + 1);
        assert!(
            fails(
                &mut d,
                "pins",
                json!({"pins": [{"at": [1, 1], "note": long}]})
            )
            .contains("500 characters")
        );
        assert!(
            fails(
                &mut d,
                "pins",
                json!({"pins": [{"at": [1, 1], "note": "  "}]})
            )
            .contains("is empty")
        );
        assert!(
            fails(
                &mut d,
                "pins",
                json!({"pins": [{"at": [1, 1]}], "renumber": ["nope"]})
            )
            .contains("renumber")
        );
        assert!(
            d.document.elements.is_empty(),
            "a refused call changes nothing"
        );
    }
}
