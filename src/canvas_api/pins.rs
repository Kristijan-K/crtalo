//! Numbered pins on anything: a picture, code card, table, shape, lane or the blank canvas. A pin
//! belongs to what it is on and moves and deletes with it. A pin placed on a mark of a timeline or
//! chart keeps that mark as its own anchor, so it follows the mark the same way a bound arrow does.
//! Pins on a picture count on their own series; every other pin counts in the drawing series. A note
//! is text beside its pin, on the same host and in the same group.
use super::args::{self, Field, Object, Problems};
use super::draw::{receipt, wrap};
use super::{Draft, Host, Outcome, marks, review};
use crate::app::annotate::{
    LINE_HEIGHT, NOTE_OFFSET, NOTE_SIZE, NOTE_WIDTH, can_host, is_image, make_pin, next_pin,
    pin_host, renumber_pins, series_for_host,
};
use crate::scene::{Align, Anchor, Author, Bindings, Element, Font};
use serde_json::{Value, json};

/// Most pins one call may place.
const MAX_PINS: usize = 50;
/// Most series one call may renumber.
const MAX_RENUMBER: usize = 50;
/// Colour a pin takes when its call names none.
pub const PIN_COLOUR: &str = "#e03131";
/// Longest note, in characters.
const MAX_NOTE: usize = 500;

const FIELDS: &[Field] = &[("pins", &[]), ("renumber", &[])];
const PIN_FIELDS: &[Field] = &[
    ("at", &["position", "pos", "xy"]),
    ("on", &["parent", "attach_to"]),
    ("mark", &["milestone"]),
    ("note", &["label", "text"]),
    ("color", &["colour", "stroke"]),
];

/// One pin as its call asked for it, after checking.
struct Wanted {
    at: [f32; 2],
    on: Option<String>,
    /// The data point this pin is bound to, when it was placed with `mark`. The pin keeps this as
    /// its own anchor, so it moves to the mark's place whenever that changes.
    mark: Option<String>,
    note: Option<String>,
    colour: String,
}

pub(super) fn pins(draft: &mut Draft, arguments: &Value, host: &mut dyn Host) -> Outcome {
    let mut problems = Problems::default();
    let call = Object::read(arguments, "", FIELDS, &mut problems);
    let items = call.list("pins", MAX_PINS, &mut problems);
    // A call may only renumber: no pins, and the series to renumber named in `renumber`.
    let renumber = renumber_series(draft, &call, &mut problems);
    if items.is_empty() && renumber.is_empty() && problems.is_empty() {
        problems.add("pins", "give at least one pin, or a series to renumber");
    }
    let mut wanted = Vec::new();
    for (i, item) in items.iter().enumerate() {
        wanted.extend(read_pin(draft, item, i, &mut problems));
    }
    problems.check()?;

    let mut next = draft.stage();
    let mut ids = Vec::new();
    let mut hosts = Vec::new();
    for pin in &wanted {
        let on = match &pin.on {
            Some(id) => Some(id.clone()),
            None => pin_host(&next, pin.at),
        };
        let series = series_for_host(&next, on.as_deref());
        let number = next_pin(&next, series.as_deref());
        let mut e = make_pin(pin.at, number, &pin.colour);
        e.id = draft.new_id();
        e.parent = on.clone();
        if let Some(mark) = &pin.mark {
            e.bindings = Some(Bindings {
                start_id: on.clone(),
                start_anchor: Some(Anchor::Mark(mark.clone())),
                end_id: None,
                end_anchor: None,
                ..Bindings::default()
            });
        }
        e.author = Some(Author::Ai);
        let group = pin.note.is_some().then(|| draft.new_group(""));
        e.group = group.clone();
        ids.push(e.id.clone());
        hosts.push((e.id.clone(), on.clone(), series));
        next.elements.push(e);
        if let (Some(note), Some(group)) = (&pin.note, group) {
            let mut text = note_element(pin, note, on.clone(), group);
            text.id = draft.new_id();
            ids.push(text.id.clone());
            next.elements.push(text);
        }
    }
    for series in &renumber {
        renumber_pins(&mut next, series.as_deref());
    }
    let mut report = Vec::new();
    for (id, on, series) in hosts {
        let number = next
            .elements
            .iter()
            .find(|e| e.id == id)
            .and_then(|e| e.label.as_deref()?.parse::<u32>().ok());
        let series = series.unwrap_or_else(|| "drawing".to_owned());
        report.push(json!({"id": id, "number": number, "host": on, "series": series}));
    }
    draft.accept(next, None, host)?;

    let warnings = review::off_canvas(draft, &ids);
    let mut result = receipt(draft, &ids, warnings);
    result.value["pins"] = json!(report);
    Ok(result)
}

/// One entry of the pins list, checked. None when it has a problem (already recorded). A pin is placed
/// at `at`, or on a mark of `on` where the mark is when the pin is placed.
fn read_pin(draft: &Draft, item: &Value, i: usize, problems: &mut Problems) -> Option<Wanted> {
    let path = args::at("pins", i);
    let object = Object::read(item, &path, PIN_FIELDS, problems);
    let at = object.point("at", problems);
    let mut ok = true;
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
    let mark = object.id("mark", problems);
    let at = match (at, &mark) {
        (Some(at), None) => Some(at),
        (None, Some(id)) => marked_point(draft, &object, on.as_deref(), id, problems),
        (None, None) => {
            // A bad at has already been reported by object.point, so only a missing one is named here.
            if item.get("at").is_none() {
                object.require("at", "[x,y] of the pin, or mark with on", problems);
            }
            None
        }
        (Some(_), Some(_)) => {
            problems.add(object.path("mark"), "give one place: at, or mark with on");
            None
        }
    };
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
        mark,
        note,
        colour,
    })
}

/// Where a pin on a mark goes, right now: the mark's place in its host. The mark must be shown, and the
/// pin's host is `on`. The pin keeps the mark as its own anchor (see `pins()`), so it moves to the
/// mark's new place whenever the data changes, the same way an arrow bound to a mark does.
fn marked_point(
    draft: &Draft,
    object: &Object,
    on: Option<&str>,
    id: &str,
    problems: &mut Problems,
) -> Option<[f32; 2]> {
    let Some(host) = on.and_then(|name| draft.element(name)) else {
        problems.add(object.path("mark"), "mark needs on, a timeline or a chart");
        return None;
    };
    let find = |name: &str| draft.element(name);
    match marks::check(host, &find, id) {
        Ok(point) => Some(point),
        Err(message) => {
            problems.add(object.path("mark"), message);
            None
        }
    }
}

/// The series named in `renumber`. A picture id renumbers that picture's pins; "canvas" and any other
/// element renumber the drawing series, where every pin not on a picture counts.
fn renumber_series(draft: &Draft, call: &Object, problems: &mut Problems) -> Vec<Option<String>> {
    let mut series = Vec::new();
    for name in call.strings("renumber", MAX_RENUMBER, problems) {
        match draft.element(&name) {
            Some(e) if is_image(e) => series.push(Some(name)),
            Some(_) => series.push(None),
            None if name == "canvas" => series.push(None),
            None => {
                let hint =
                    args::closest(&name, draft.document.elements.iter().map(|e| e.id.as_str()))
                        .map_or(String::new(), |k| format!("; did you mean `{k}`?"));
                problems.add(call.path("renumber"), format!("no element {name:?}{hint}"));
            }
        }
    }
    series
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
    use crate::scene::{Document, ImageData};

    fn draft(document: Document) -> Draft {
        Draft::new(document, 0, Profile::Headless, Mode::Annotate)
    }

    /// A rectangle with its top left corner at (x, y).
    fn rect(id: &str, x: f32, y: f32) -> Element {
        let mut e = Element::new("rect", 0.0, 0.0);
        (e.id, e.x, e.y, e.w, e.h) = (id.into(), x, y, 160.0, 100.0);
        e
    }

    /// A 200 by 200 picture with its top left corner at (x, y).
    fn picture(id: &str, x: f32, y: f32) -> Element {
        let mut e = Element::new("image", 0.0, 0.0);
        (e.id, e.x, e.y, e.w, e.h) = (id.into(), x, y, 200.0, 200.0);
        e.image = Some(ImageData {
            asset: format!("sha256-{}.png", "0".repeat(64)),
            natural: [200.0, 200.0],
            ..ImageData::default()
        });
        e
    }

    /// The pins in the draft, as (label, parent) in document order.
    fn pins_of(d: &Draft) -> Vec<(String, Option<String>)> {
        d.document
            .elements
            .iter()
            .filter(|e| e.pin)
            .map(|e| (e.label.clone().unwrap_or_default(), e.parent.clone()))
            .collect()
    }

    /// The picture a pin sits on, if any: its series. None is the drawing series.
    fn picture_series<'a>(d: &Draft, e: &'a Element) -> Option<&'a str> {
        e.parent.as_deref().filter(|p| {
            d.document
                .elements
                .iter()
                .any(|h| h.id == *p && is_image(h))
        })
    }

    /// The labels of the pins in `series` (None is the drawing series), in document order.
    fn labels_in(d: &Draft, series: Option<&str>) -> Vec<String> {
        d.document
            .elements
            .iter()
            .filter(|e| e.pin && picture_series(d, e) == series)
            .filter_map(|e| e.label.clone())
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
        assert_eq!(report[0]["series"], "drawing");
        let colour = d.document.elements.iter().find(|e| e.pin).unwrap();
        assert_eq!(colour.style.stroke, PIN_COLOUR);
        assert_eq!(colour.style.text_color.as_deref(), Some("#ffffff"));
    }

    #[test]
    fn pins_on_shapes_share_the_drawing_series_and_keep_their_hosts() {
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
                ("3".into(), Some("other".into())),
            ]
        );
        // A pin on a pin belongs to that pin's host, and continues the drawing series.
        run(&mut d, "pins", json!({"pins": [{"at": [421, 421]}]}));
        assert_eq!(
            pins_of(&d).last().unwrap(),
            &("4".into(), Some("box".into()))
        );
    }

    #[test]
    fn pins_on_pictures_count_on_their_own_series() {
        let mut d = draft(Document {
            elements: vec![picture("img", 100.0, 100.0), rect("box", 400.0, 400.0)],
            ..Document::default()
        });
        let value = run(
            &mut d,
            "pins",
            json!({"pins": [
                {"at": [600, 600]},
                {"at": [150, 150]},
                {"at": [480, 450]},
                {"at": [160, 160]},
            ]}),
        );
        assert_eq!(
            pins_of(&d),
            [
                ("1".into(), None),
                ("1".into(), Some("img".into())),
                ("2".into(), Some("box".into())),
                ("2".into(), Some("img".into())),
            ]
        );
        assert_eq!(value["pins"][0]["series"], "drawing");
        assert_eq!(value["pins"][1]["series"], "img");
        assert_eq!(value["pins"][1]["host"], "img");
        assert_eq!(value["pins"][2]["series"], "drawing");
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
    fn renumber_takes_a_picture_or_the_drawing_and_accepts_any_element() {
        let mut document = Document {
            elements: vec![picture("img", 100.0, 100.0), rect("box", 400.0, 400.0)],
            ..Document::default()
        };
        for (label, at, parent) in [("5", [420.0, 420.0], "box"), ("9", [430.0, 430.0], "box")] {
            let mut pin = make_pin(at, 1, PIN_COLOUR);
            pin.label = Some(label.into());
            pin.parent = Some(parent.into());
            document.elements.push(pin);
        }
        let mut pin = make_pin([150.0, 150.0], 4, PIN_COLOUR);
        pin.parent = Some("img".into());
        document.elements.push(pin);
        let mut d = draft(document);

        // A non-picture element named in renumber means the drawing series: 5, 9 and the new pin.
        let value = run(
            &mut d,
            "pins",
            json!({"pins": [{"at": [470, 450], "on": "box"}], "renumber": ["box"]}),
        );
        assert_eq!(labels_in(&d, None), ["1", "2", "3"]);
        assert_eq!(
            value["pins"][0]["number"], 3,
            "the report shows the final number"
        );

        // A picture renumbers its own pins only.
        run(
            &mut d,
            "pins",
            json!({"pins": [{"at": [600, 600]}], "renumber": ["img"]}),
        );
        assert_eq!(labels_in(&d, Some("img")), ["1"]);
        assert_eq!(labels_in(&d, None), ["1", "2", "3", "4"]);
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

    fn sales() -> Element {
        let mut e = Element::new("chart", 100.0, 100.0);
        e.id = "sales".into();
        e.w = 640.0;
        e.h = 420.0;
        e.chart = Some(crate::scene::ChartData {
            text: "chart bar\ndata\nQ,A\nq1,50\nq2,80\n".into(),
            reveal: None,
        });
        e
    }

    fn no_links(_: &str) -> Option<&'static Element> {
        None
    }

    #[test]
    fn a_pin_on_a_data_point_sits_on_its_bar_top() {
        let mut d = draft(Document {
            elements: vec![sales()],
            ..Document::default()
        });
        run(
            &mut d,
            "pins",
            json!({"pins": [{"on": "sales", "mark": "q2", "note": "Best quarter"}]}),
        );
        let spot = crate::chart::shown_mark_point(&d.document.elements[0], &no_links, "q2")
            .expect("q2 is shown");
        let pin = d.document.elements.iter().find(|e| e.pin).expect("a pin");
        assert_eq!(pin.parent.as_deref(), Some("sales"));
        let centre = [pin.x + pin.w / 2.0, pin.y + pin.h / 2.0];
        assert!(
            (centre[0] - spot[0]).hypot(centre[1] - spot[1]) < 0.01,
            "{centre:?} is not on {spot:?}"
        );
    }

    #[test]
    fn a_pin_on_a_mark_keeps_a_binding_to_it() {
        let mut d = draft(Document {
            elements: vec![sales()],
            ..Document::default()
        });
        run(
            &mut d,
            "pins",
            json!({"pins": [{"on": "sales", "mark": "q2"}]}),
        );
        let pin = d.document.elements.iter().find(|e| e.pin).expect("a pin");
        let binding = pin
            .bindings
            .as_ref()
            .expect("a pin on a mark keeps a binding");
        assert_eq!(binding.start_id.as_deref(), Some("sales"));
        assert_eq!(
            binding.start_anchor,
            Some(crate::scene::Anchor::Mark("q2".into()))
        );
    }

    #[test]
    fn a_pin_on_a_mark_moves_when_the_chart_moves() {
        let mut d = draft(Document {
            elements: vec![sales()],
            ..Document::default()
        });
        run(
            &mut d,
            "pins",
            json!({"pins": [{"on": "sales", "mark": "q2"}]}),
        );
        if let Some(chart) = d
            .document_mut()
            .elements
            .iter_mut()
            .find(|e| e.id == "sales")
        {
            chart.x += 70.0;
            chart.y += 40.0;
        }
        let index = crate::geometry::Index::new(&d.document);
        let pin = d.document.elements.iter().find(|e| e.pin).expect("a pin");
        let resolved = crate::geometry::resolved_pin(&index, pin);
        let spot = crate::chart::shown_mark_point(&d.document.elements[0], &no_links, "q2")
            .expect("q2 is shown");
        let centre = [resolved.x + resolved.w / 2.0, resolved.y + resolved.h / 2.0];
        assert!(
            (centre[0] - spot[0]).hypot(centre[1] - spot[1]) < 0.01,
            "{centre:?} is not on {spot:?}"
        );
    }

    #[test]
    fn a_pin_on_a_mark_moves_when_the_value_changes() {
        let mut d = draft(Document {
            elements: vec![sales()],
            ..Document::default()
        });
        run(
            &mut d,
            "pins",
            json!({"pins": [{"on": "sales", "mark": "q2"}]}),
        );
        let before = {
            let index = crate::geometry::Index::new(&d.document);
            let pin = d.document.elements.iter().find(|e| e.pin).unwrap();
            let resolved = crate::geometry::resolved_pin(&index, pin);
            [resolved.x, resolved.y]
        };
        let revision = d.revision;
        run(
            &mut d,
            "chart_edit",
            json!({"id": "sales", "revision": revision, "ops": [{"op":"set_value","series":"A","category":"q2","value":200}]}),
        );
        let after = {
            let index = crate::geometry::Index::new(&d.document);
            let pin = d.document.elements.iter().find(|e| e.pin).unwrap();
            let resolved = crate::geometry::resolved_pin(&index, pin);
            [resolved.x, resolved.y]
        };
        assert_ne!(before, after, "the pin follows the bar's new height");
    }

    #[test]
    fn a_pin_with_no_mark_binding_is_unaffected_by_the_chart_changing() {
        let mut d = draft(Document {
            elements: vec![sales(), rect("box", 400.0, 400.0)],
            ..Document::default()
        });
        run(
            &mut d,
            "pins",
            json!({"pins": [{"at": [420.0, 420.0], "on": "box"}]}),
        );
        let pin = d.document.elements.iter().find(|e| e.pin).unwrap();
        assert!(pin.bindings.is_none());
    }

    #[test]
    fn a_pin_on_a_mark_blocks_removing_that_category() {
        let mut d = draft(Document {
            elements: vec![sales()],
            ..Document::default()
        });
        run(
            &mut d,
            "pins",
            json!({"pins": [{"on": "sales", "mark": "q2"}]}),
        );
        let pin_id = d
            .document
            .elements
            .iter()
            .find(|e| e.pin)
            .unwrap()
            .id
            .clone();
        let revision = d.revision;
        let error = fails(
            &mut d,
            "chart_edit",
            json!({"id": "sales", "revision": revision, "ops": [{"op":"remove_category","category":"q2"}]}),
        );
        assert!(error.contains(&pin_id) && error.contains("q2"), "{error}");
        assert!(error.contains("pin"), "{error}");
    }

    #[test]
    fn moving_a_bound_pin_with_revise_detaches_it_from_its_mark() {
        let mut d = draft(Document {
            elements: vec![sales()],
            ..Document::default()
        });
        run(
            &mut d,
            "pins",
            json!({"pins": [{"on": "sales", "mark": "q2"}]}),
        );
        let pin_id = d
            .document
            .elements
            .iter()
            .find(|e| e.pin)
            .unwrap()
            .id
            .clone();
        let spot = {
            let index = crate::geometry::Index::new(&d.document);
            let pin = d.document.elements.iter().find(|e| e.id == pin_id).unwrap();
            let resolved = crate::geometry::resolved_pin(&index, pin);
            [resolved.x, resolved.y]
        };
        let revision = d.revision;
        run(
            &mut d,
            "revise",
            json!({"move":[{"ids":[pin_id.clone()],"by":[30.0,-20.0]}]}),
        );
        assert!(d.revision > revision, "the move is committed");
        let pin = d.document.elements.iter().find(|e| e.id == pin_id).unwrap();
        assert!(pin.bindings.is_none(), "the pin is free of its mark");
        assert_eq!([pin.x, pin.y], [spot[0] + 30.0, spot[1] - 20.0]);
        // The chart moving now leaves the detached pin exactly where it is.
        if let Some(chart) = d
            .document_mut()
            .elements
            .iter_mut()
            .find(|e| e.id == "sales")
        {
            chart.x += 1000.0;
        }
        let pin = d.document.elements.iter().find(|e| e.id == pin_id).unwrap();
        assert_eq!([pin.x, pin.y], [spot[0] + 30.0, spot[1] - 20.0]);
    }

    #[test]
    fn moving_the_chart_with_revise_keeps_a_bound_pin_on_its_mark() {
        let mut d = draft(Document {
            elements: vec![sales()],
            ..Document::default()
        });
        run(
            &mut d,
            "pins",
            json!({"pins": [{"on": "sales", "mark": "q2"}]}),
        );
        run(
            &mut d,
            "revise",
            json!({"move":[{"ids":["sales"],"by":[70.0,40.0]}]}),
        );
        let pin = d.document.elements.iter().find(|e| e.pin).unwrap();
        assert!(
            pin.bindings.is_some(),
            "moving the host does not detach the pin"
        );
        let index = crate::geometry::Index::new(&d.document);
        let resolved = crate::geometry::resolved_pin(&index, pin);
        let chart = d
            .document
            .elements
            .iter()
            .find(|e| e.id == "sales")
            .unwrap();
        let spot = crate::chart::shown_mark_point(chart, &no_links, "q2").expect("q2 is shown");
        let centre = [resolved.x + resolved.w / 2.0, resolved.y + resolved.h / 2.0];
        assert!(
            (centre[0] - spot[0]).hypot(centre[1] - spot[1]) < 0.01,
            "{centre:?} is not on {spot:?}"
        );
    }

    #[test]
    fn a_pin_on_a_mark_needs_its_host_one_place_and_a_known_mark() {
        let mut d = draft(Document {
            elements: vec![sales()],
            ..Document::default()
        });
        let unknown = fails(
            &mut d,
            "pins",
            json!({"pins": [{"on": "sales", "mark": "q9"}]}),
        );
        assert!(
            unknown.contains("q9") && unknown.contains("q1, q2"),
            "{unknown}"
        );
        let no_host = fails(&mut d, "pins", json!({"pins": [{"mark": "q2"}]}));
        assert!(no_host.contains("mark needs on"), "{no_host}");
        let both = fails(
            &mut d,
            "pins",
            json!({"pins": [{"on": "sales", "at": [1, 1], "mark": "q2"}]}),
        );
        assert!(both.contains("one place"), "{both}");
        assert!(
            d.document.elements.iter().all(|e| !e.pin),
            "nothing was placed"
        );
    }
}

#[cfg(test)]
mod renumber_tests {
    use super::super::testing::{fails, run};
    use super::super::{Draft, Mode, Profile};
    use super::*;
    use crate::scene::Document;
    use serde_json::json;

    fn pin_at(id: &str, n: u32, x: f32) -> Element {
        let mut e = make_pin([x, 100.0], n, "#e03131");
        e.id = id.into();
        e
    }

    #[test]
    fn renumber_only_renumbers_existing_pins_keeps_groups_and_adds_none() {
        let mut doc = Document::default();
        let mut p7 = pin_at("p7", 7, 100.0);
        p7.group = Some("g".into());
        doc.elements.push(p7);
        doc.elements.push(pin_at("p3", 3, 200.0));
        let mut note = Element::new("text", 122.0, 88.0);
        note.id = "note".into();
        note.label = Some("hi".into());
        note.group = Some("g".into());
        doc.elements.push(note);
        let mut d = Draft::new(doc, 0, Profile::Headless, Mode::Annotate);
        run(&mut d, "pins", json!({"renumber": ["canvas"]}));
        let labels: Vec<String> = d
            .document
            .elements
            .iter()
            .filter(|e| e.pin)
            .map(|e| e.label.clone().unwrap())
            .collect();
        assert_eq!(labels, ["1", "2"]);
        let p7 = d.document.elements.iter().find(|e| e.id == "p7").unwrap();
        assert_eq!(p7.group.as_deref(), Some("g"));
        assert!(
            d.document
                .elements
                .iter()
                .any(|e| e.id == "note" && e.group.as_deref() == Some("g"))
        );
    }

    #[test]
    fn a_bad_at_is_named_once_and_a_missing_one_is_asked_for() {
        let mut d = Draft::new(Document::default(), 0, Profile::Headless, Mode::Annotate);
        let bad = fails(&mut d, "pins", json!({"pins": [{"at": "here"}]}));
        assert!(bad.contains("[x,y]") && !bad.contains("required"), "{bad}");
        let missing = fails(&mut d, "pins", json!({"pins": [{"note": "hi"}]}));
        assert!(missing.contains("required"), "{missing}");
    }

    #[test]
    fn an_empty_pins_call_still_asks_for_a_pin_or_a_series() {
        let mut d = Draft::new(Document::default(), 0, Profile::Headless, Mode::Annotate);
        let before = d.document.clone();
        assert!(fails(&mut d, "pins", json!({})).contains("give at least one pin"));
        assert_eq!(d.document, before);
    }
}
