//! Editing an existing chart in place: its type, data, series and options, or its whole source. The
//! chart keeps its id, box, style and the arrows attached to its data points; only its source text
//! changes, and only when the new source parses and no attached data point would be lost.
use super::args::{Field, Object, Problems, at};
use super::{Draft, Host, Outcome, draw, review};
use crate::chart;
use crate::chart_source::{self, MAX_OPS, Op};
use crate::scene::{ChartData, Document};
use crate::timeline;
use serde_json::{Value, json};
use std::collections::BTreeSet;

const FIELDS: &[Field] = &[
    ("id", &["element_id"]),
    ("source", &["text"]),
    ("ops", &["steps", "edits"]),
];
const STEP: &[Field] = &[
    ("op", &["action", "step"]),
    ("type", &["kind"]),
    ("series", &[]),
    ("name", &[]),
    ("category", &["row"]),
    ("value", &[]),
    ("values", &[]),
    ("colour", &["color"]),
    ("fill", &[]),
    ("trace", &[]),
    ("dash", &[]),
    ("axis", &[]),
    ("hidden", &[]),
    ("key", &["option"]),
    ("csv", &["data"]),
];

/// Reads a list of numbers where a cell may be null (an empty cell).
fn cells(item: &Value, key: &str, path: &str, problems: &mut Problems) -> Vec<Option<f64>> {
    let Some(list) = item.get(key).and_then(Value::as_array) else {
        return Vec::new();
    };
    list.iter()
        .enumerate()
        .map(|(i, cell)| match cell {
            Value::Null => None,
            other => {
                let number = other.as_f64();
                if number.is_none() {
                    problems.add(format!("{path}.{key}[{i}]"), "expected a number or null");
                }
                number
            }
        })
        .collect()
}

/// The value of an op as a number or null: `set_value` takes one, and an empty cell is null.
fn number_or_null(item: &Value, path: &str, problems: &mut Problems) -> Option<Option<f64>> {
    match item.get("value") {
        None => None,
        Some(Value::Null) => Some(None),
        Some(other) => match other.as_f64() {
            Some(n) => Some(Some(n)),
            None => {
                problems.add(format!("{path}.value"), "expected a number or null");
                None
            }
        },
    }
}

fn missing(problems: &mut Problems, path: &str, op: &str, what: &str) -> Option<Op> {
    problems.add(path, format!("{op} needs {what}"));
    None
}

/// One step of the ops list, read and named. Missing parts are reported with their path.
fn read_op(item: &Value, path: &str, problems: &mut Problems) -> Option<Op> {
    let object = Object::read(item, path, STEP, problems);
    if !object.require("op", "an op: set_type, set_value, add_category, remove_category, add_series, set_series, remove_series, set_option or set_data", problems) {
        return None;
    }
    let name = object.text("op", 40, problems)?;
    let series = object.text("series", 200, problems);
    let series_name = object.text("name", 200, problems);
    let category = object.text("category", 200, problems);
    let colour = object.colour("colour", problems);
    let fill = object.text("fill", 20, problems);
    let trace = object.text("trace", 20, problems);
    let dash = object.text("dash", 20, problems);
    let axis = object.text("axis", 10, problems);
    let hidden = object.flag("hidden", problems);
    let key = object.text("key", 40, problems);
    let csv = object.text("csv", chart::MAX_CHARS, problems);
    let kind = object.text("type", 40, problems);
    let values = cells(item, "values", path, problems);
    match name.as_str() {
        "set_type" => match kind {
            Some(kind) => Some(Op::SetType(kind)),
            None => missing(
                problems,
                path,
                &name,
                "a type: bar, line, area, pie, donut, scatter or plot",
            ),
        },
        "set_value" => match (
            series.or(series_name.clone()),
            category,
            number_or_null(item, path, problems),
        ) {
            (Some(series), Some(category), Some(value)) => Some(Op::SetValue {
                series,
                category,
                value,
            }),
            _ => missing(problems, path, &name, "a series, a category and a value"),
        },
        "add_category" => match category {
            Some(category) => Some(Op::AddCategory { category, values }),
            None => missing(problems, path, &name, "a category"),
        },
        "remove_category" => match category {
            Some(category) => Some(Op::RemoveCategory { category }),
            None => missing(problems, path, &name, "a category"),
        },
        "add_series" => match series_name {
            Some(name) => Some(Op::AddSeries {
                name,
                values,
                colour,
            }),
            None => missing(problems, path, &name, "a name"),
        },
        "set_series" => match series_name {
            Some(name) => Some(Op::SetSeries {
                name,
                colour,
                fill,
                trace,
                dash,
                axis_right: match axis.as_deref() {
                    None => None,
                    Some("right") => Some(true),
                    Some("left") => Some(false),
                    Some(_) => return missing(problems, path, "set_series", "axis right or left"),
                },
                hidden,
            }),
            None => missing(problems, path, &name, "a name"),
        },
        "remove_series" => match series_name {
            Some(name) => Some(Op::RemoveSeries { name }),
            None => missing(problems, path, &name, "a name"),
        },
        "set_option" => match key {
            Some(key) => Some(Op::SetOption {
                key,
                value: match item.get("value") {
                    Some(Value::String(s)) => s.clone(),
                    Some(Value::Null) | None => String::new(),
                    Some(other) => other.to_string(),
                },
            }),
            None => missing(problems, path, &name, "a key, such as title or grid"),
        },
        "set_data" => match csv {
            Some(csv) => Some(Op::SetData { csv }),
            None => missing(problems, path, &name, "csv, the whole data block"),
        },
        other => {
            problems.add(path, format!("unknown op {other}; use set_type, set_value, add_category, remove_category, add_series, set_series, remove_series, set_option or set_data"));
            None
        }
    }
}

pub(super) fn chart_edit(draft: &mut Draft, arguments: &Value, host: &mut dyn Host) -> Outcome {
    let mut problems = Problems::default();
    let call = Object::read(arguments, "", FIELDS, &mut problems);
    let id = call.id("id", &mut problems);
    // A whole new source may come as text, or as the JSON object `place` takes (or that object
    // encoded as a string, which clients send). Either way it is checked as source text.
    let source_given = call.get("source").is_some_and(|v| !v.is_null());
    let source = match call.get("source") {
        Some(value)
            if value.is_object()
                || value
                    .as_str()
                    .is_some_and(|s| s.trim_start().starts_with('{')) =>
        {
            match chart::from_value(value) {
                Ok(text) if text.len() <= chart::MAX_CHARS => Some(text),
                Ok(_) => {
                    problems.add(
                        "source",
                        format!("must be at most {} bytes", chart::MAX_CHARS),
                    );
                    None
                }
                Err(e) => {
                    problems.add("source", e);
                    None
                }
            }
        }
        _ => call.text("source", chart::MAX_CHARS, &mut problems),
    };
    let steps = call.list("ops", MAX_OPS, &mut problems);
    let ops: Vec<Op> = steps
        .iter()
        .enumerate()
        .filter_map(|(i, item)| read_op(item, &at("ops", i), &mut problems))
        .collect();
    if source_given == !steps.is_empty() {
        problems.add(
            "arguments",
            "give either source (the whole new source) or ops (steps), not both and not neither",
        );
    }
    let Some(id) = id else {
        problems.add("id", "give the id of the chart to edit");
        return Err(problems);
    };
    problems.check()?;

    let current = match draft
        .element(&id)
        .filter(|e| e.kind == "chart")
        .and_then(|e| e.chart.as_ref().map(|data| data.text.clone()))
    {
        Some(found) => found,
        None => {
            let found = draft.resolve(std::slice::from_ref(&id), "id", &mut problems);
            if found.len() == 1 {
                problems.add("id", format!("{id} is not a chart"));
            }
            return Err(problems);
        }
    };
    let next_text = match source {
        Some(text) => {
            chart_source::check(&text).map_err(|e| Problems::one("source", e))?;
            text
        }
        None => chart_source::apply(&current, &ops).map_err(|e| Problems::one("ops", e))?,
    };

    // A data point that an arrow is attached to, or a pin sits on, must stay, or that mark would
    // stop being drawn where it was.
    let before = shown_datums(&draft.document, &id, &current);
    let after = shown_datums(&draft.document, &id, &next_text);
    for datum in before.difference(&after) {
        match timeline::attached_to(&draft.document, &id, datum) {
            Some(timeline::Attachment::Arrow(arrow)) => problems.add(
                "ops",
                format!("data point {datum} is the end of arrow {arrow}; keep that data, or detach the arrow first"),
            ),
            Some(timeline::Attachment::Pin(pin)) => problems.add(
                "ops",
                format!("data point {datum} has pin {pin} on it; keep that data, or move the pin first"),
            ),
            None => {}
        }
    }
    problems.check()?;

    let mut next = draft.document.clone();
    if let Some(e) = next.elements.iter_mut().find(|e| e.id == id) {
        e.chart.get_or_insert_with(Default::default).text = next_text.clone();
    }
    draft.accept(next, None, host)?;
    let mut warnings = review::off_canvas(draft, std::slice::from_ref(&id));
    warnings.extend(review::general(draft));
    let mut result = draw::receipt(draft, std::slice::from_ref(&id), warnings);
    if let (Ok(parsed), Some(e)) = (chart::parse(&next_text), draft.element(&id)) {
        result.value["chart"] = chart::summary(&parsed, e);
        result.value["chart"]["source"] = json!(next_text);
    }
    Ok(result)
}

/// The data points a chart shows once `text` is its source. A chart linked to a table is read with
/// the table's rows, so its points are the ones drawn; a link that does not resolve shows none.
fn shown_datums(document: &Document, id: &str, text: &str) -> BTreeSet<String> {
    let Some(stored) = document.elements.iter().find(|e| e.id == id) else {
        return BTreeSet::new();
    };
    let mut edited = stored.clone();
    edited.chart = Some(ChartData {
        text: text.to_owned(),
        reveal: None,
    });
    let find = |other: &str| document.elements.iter().find(|x| x.id == other);
    let shown = chart::linked(&edited, &find)
        .ok()
        .flatten()
        .unwrap_or(edited);
    let source = shown.chart.as_ref().map_or("", |c| c.text.as_str());
    chart::datum_ids(source, shown.w, shown.h)
}

#[cfg(test)]
mod tests {
    use crate::canvas_api::testing::{fails, run};
    use crate::canvas_api::{Draft, Mode, Profile};
    use crate::scene::{Anchor, Bindings, ChartData, Document, Element};
    use serde_json::json;

    const SRC: &str = "chart bar\ntitle Sales\ndata\nQuarter,Sales\nQ1,120\nQ2,135\n";

    fn draft() -> Draft {
        let mut doc = Document::default();
        let mut c = Element::new("chart", 100.0, 50.0);
        c.id = "c1".into();
        (c.w, c.h) = (640.0, 420.0);
        c.chart = Some(ChartData {
            text: SRC.into(),
            reveal: None,
        });
        doc.elements.push(c);
        let mut arrow = Element::new("arrow", 0.0, 0.0);
        arrow.id = "a1".into();
        arrow.bindings = Some(Bindings {
            start_id: None,
            end_id: Some("c1".into()),
            start_anchor: None,
            end_anchor: Some(Anchor::Mark("Q1".into())),
            ..Bindings::default()
        });
        doc.elements.push(arrow);
        Draft::new(doc, 3, Profile::Headless, Mode::Diagram)
    }

    fn source(d: &Draft) -> String {
        d.element("c1")
            .unwrap()
            .chart
            .as_ref()
            .unwrap()
            .text
            .clone()
    }

    #[test]
    fn ops_edit_the_source_and_keep_id_box_and_bindings() {
        let mut d = draft();
        let before = d.element("c1").unwrap().clone();
        let value = run(
            &mut d,
            "chart_edit",
            json!({"id": "c1", "revision": 3, "ops": [{"op":"set_value","series":"Sales","category":"Q2","value":150}, {"op":"set_type","type":"line"}]}),
        );
        assert_eq!(value["revision"], 4);
        let e = d.element("c1").unwrap();
        assert_eq!(
            (e.id.as_str(), e.x, e.y, e.w, e.h),
            (before.id.as_str(), before.x, before.y, before.w, before.h)
        );
        assert!(source(&d).starts_with("chart line"));
        assert!(source(&d).contains("Q2,150"));
        assert_eq!(value["chart"]["type"], "line");
        let arrow = d.element("a1").unwrap();
        assert_eq!(
            arrow.bindings.as_ref().unwrap().end_anchor,
            Some(Anchor::Mark("Q1".into()))
        );
    }

    #[test]
    fn a_failing_step_changes_nothing_and_says_which() {
        let mut d = draft();
        let before = d.document.clone();
        let error = fails(
            &mut d,
            "chart_edit",
            json!({"id": "c1", "revision": 3, "ops": [{"op":"set_type","type":"line"}, {"op":"remove_series","name":"Nope"}]}),
        );
        assert!(error.contains("step 2"), "{error}");
        assert_eq!(d.document, before);
        let error = fails(
            &mut d,
            "chart_edit",
            json!({"id": "c1", "revision": 3, "source": "chart bar\ntitle x\nseries\n"}),
        );
        assert!(error.contains("line 3"), "{error}");
        assert_eq!(d.document, before);
    }

    #[test]
    fn a_data_point_with_an_arrow_cannot_be_removed() {
        let mut d = draft();
        let error = fails(
            &mut d,
            "chart_edit",
            json!({"id": "c1", "revision": 3, "ops": [{"op":"remove_category","category":"Q1"}]}),
        );
        assert!(error.contains("a1") && error.contains("Q1"), "{error}");
    }

    /// A chart linked to a table, with an arrow bound to its Q1 point.
    fn linked_draft() -> Draft {
        let mut doc = Document::default();
        let mut table = Element::new("table", 0.0, 0.0);
        table.id = "t3".into();
        table.table = Some(crate::scene::TableData {
            rows: vec![
                vec!["Quarter".into(), "Sales".into()],
                vec!["Q1".into(), "120".into()],
                vec!["Q2".into(), "135".into()],
            ],
            header: true,
            row_ids: Vec::new(),
        });
        doc.elements.push(table);
        let mut c = Element::new("chart", 100.0, 50.0);
        c.id = "c1".into();
        (c.w, c.h) = (640.0, 420.0);
        c.chart = Some(ChartData {
            text: "chart bar\ndata_from t3\n".into(),
            reveal: None,
        });
        doc.elements.push(c);
        let mut arrow = Element::new("arrow", 0.0, 0.0);
        arrow.id = "a1".into();
        arrow.bindings = Some(Bindings {
            start_id: None,
            end_id: Some("c1".into()),
            start_anchor: None,
            end_anchor: Some(Anchor::Mark("Q1".into())),
            ..Bindings::default()
        });
        doc.elements.push(arrow);
        Draft::new(doc, 3, Profile::Headless, Mode::Diagram)
    }

    #[test]
    fn a_linked_chart_keeps_the_points_its_arrows_name() {
        let mut d = linked_draft();
        let index = crate::geometry::Index::new(&d.document);
        let arrow = d.element("a1").unwrap();
        assert!(
            !crate::geometry::paths(&index, arrow).is_empty(),
            "the arrow reaches Q1 of the linked chart"
        );
        let error = fails(
            &mut d,
            "chart_edit",
            json!({"id": "c1", "revision": 3, "source": "chart bar\ndata\nQuarter,Sales\nQ2,135\n"}),
        );
        assert!(error.contains("a1") && error.contains("Q1"), "{error}");
        assert_eq!(source(&d), "chart bar\ndata_from t3\n");
        run(
            &mut d,
            "chart_edit",
            json!({"id": "c1", "revision": 3, "source": "chart bar\ndata\nQuarter,Sales\nQ1,9\n"}),
        );
        assert!(source(&d).contains("Q1,9"));
    }

    #[test]
    fn set_series_takes_only_right_or_left_for_its_axis() {
        let mut d = draft();
        let error = fails(
            &mut d,
            "chart_edit",
            json!({"id": "c1", "revision": 3, "ops": [{"op":"set_series","name":"Sales","axis":"up"}]}),
        );
        assert!(error.contains("axis right or left"), "{error}");
        assert_eq!(source(&d), SRC);
    }

    #[test]
    fn chart_is_not_a_name_for_the_id() {
        let mut d = draft();
        let error = fails(
            &mut d,
            "chart_edit",
            json!({"chart": "c1", "revision": 3, "ops": [{"op":"set_option","key":"grid","value":true}]}),
        );
        assert!(error.contains("unknown field"), "{error}");
        assert_eq!(source(&d), SRC);
    }

    #[test]
    fn a_stale_revision_or_a_non_chart_is_refused() {
        let mut d = draft();
        let error = fails(
            &mut d,
            "chart_edit",
            json!({"id": "c1", "revision": 2, "ops": [{"op":"set_option","key":"grid","value":true}]}),
        );
        assert!(error.contains("revision"), "{error}");
        let error = fails(
            &mut d,
            "chart_edit",
            json!({"id": "a1", "revision": 3, "ops": [{"op":"set_option","key":"grid","value":true}]}),
        );
        assert!(error.contains("not a chart"), "{error}");
    }

    #[test]
    fn a_whole_new_source_may_be_the_json_object_or_that_object_as_a_string() {
        let mut d = draft();
        let encoded = r#"{"type":"bar","title":"Costs","categories":["Q1"],"series":[{"name":"Cost","values":[7]}]}"#;
        run(
            &mut d,
            "chart_edit",
            json!({"id": "c1", "revision": 3, "source": encoded}),
        );
        assert!(
            source(&d).starts_with("chart bar") && source(&d).contains("Cost"),
            "{}",
            source(&d)
        );
        let object = json!({"type": "line", "categories": ["Q1"], "series": [{"name": "Rate", "values": [2]}]});
        run(
            &mut d,
            "chart_edit",
            json!({"id": "c1", "revision": 4, "source": object}),
        );
        assert!(source(&d).starts_with("chart line") && source(&d).contains("Rate"));
        let error = fails(
            &mut d,
            "chart_edit",
            json!({"id": "c1", "revision": 5, "source": r#"{"type": "bar""#}),
        );
        assert!(error.contains("not valid JSON"), "{error}");
    }
}
