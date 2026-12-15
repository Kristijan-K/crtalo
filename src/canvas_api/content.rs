//! Changes the text of existing Markdown, code and ordinary table cards in one revision-checked
//! call. Each element keeps its ID, position, style, parent and bindings: only its content changes.
use super::{Draft, Host, Outcome, ToolResult};
use crate::content::{self, CodeEdit, TableEdit};
use crate::scene::Patch;
use serde_json::{Map, Value, json};
use std::collections::HashSet;

const MAX_EDITS: usize = 200;

pub(super) fn edit_content(draft: &mut Draft, arguments: &Value, host: &mut dyn Host) -> Outcome {
    // The server checks the call's `revision` before a tool runs. `base_revision` is an older
    // spelling of the same guard, still accepted when a caller sends it.
    let base = match arguments.get("base_revision") {
        None | Some(Value::Null) => draft.revision,
        Some(value) => match value.as_u64() {
            Some(base) => base,
            None => {
                return Ok(ToolResult::error(
                    "base_revision must be the whole number from get_state",
                ));
            }
        },
    };
    if base != draft.revision {
        return Ok(ToolResult::error(format!(
            "The drawing is at revision {}, not {base}: it changed since you last saw it. Look again, then repeat the call with the new revision.",
            draft.revision
        )));
    }
    let Some(edits) = arguments.get("edits").and_then(Value::as_array) else {
        return Ok(ToolResult::error(
            "edits is required: a list of {id, markdown} or {id, code} or {id, table}",
        ));
    };
    if edits.is_empty() || edits.len() > MAX_EDITS {
        return Ok(ToolResult::error(format!(
            "send between 1 and {MAX_EDITS} edits"
        )));
    }
    let summary = match arguments.get("summary") {
        None => "Edit content",
        Some(Value::String(summary)) => summary.as_str(),
        Some(_) => return Ok(ToolResult::error("summary must be text")),
    };
    if summary.len() > 2_000 {
        return Ok(ToolResult::error("summary may be at most 2000 characters"));
    }
    let mut seen = HashSet::new();
    let mut upsert = Vec::with_capacity(edits.len());
    for (i, edit) in edits.iter().enumerate() {
        let path = format!("edits[{i}]");
        let object = match fields(edit, &path, &["id", "markdown", "code", "table"]) {
            Ok(object) => object,
            Err(message) => return Ok(ToolResult::error(message)),
        };
        let Some(id) = object.get("id").and_then(Value::as_str) else {
            return Ok(ToolResult::error(format!(
                "{path} needs the id of the element"
            )));
        };
        if !seen.insert(id) {
            return Ok(ToolResult::error(format!(
                "{id:?} is edited twice; put its changes in one entry"
            )));
        }
        let Some(mut element) = draft.document.elements.iter().find(|e| e.id == id).cloned() else {
            return Ok(ToolResult::error(format!(
                "{path}: there is no element {id:?}"
            )));
        };
        let keys: Vec<&str> = ["markdown", "code", "table"]
            .into_iter()
            .filter(|key| object.get(*key).is_some())
            .collect();
        let [key] = keys.as_slice() else {
            return Ok(ToolResult::error(format!(
                "{path} ({id}) needs exactly one of markdown, code or table"
            )));
        };
        let result = match *key {
            "markdown" => match edit["markdown"].as_str() {
                Some(text) => content::set_markdown(&mut element, text),
                None => Err("markdown must be text".to_owned()),
            },
            "code" => code_edit(&edit["code"]).and_then(|c| content::set_code(&mut element, &c)),
            _ => table_steps(&edit["table"]).and_then(|s| content::edit_table(&mut element, &s)),
        };
        if let Err(message) = result {
            return Ok(ToolResult::error(format!("{path} ({id}): {message}")));
        }
        upsert.push(element);
    }
    let patch = Patch {
        base_revision: base,
        operation_id: format!("edit-content-{base}"),
        summary: summary.to_owned(),
        delete_ids: Vec::new(),
        upsert_elements: upsert,
        components: None,
        tokens: None,
        named_styles: None,
        lineage: None,
    };
    if let Err(message) = draft.scope.check(&draft.base, &patch) {
        return Ok(ToolResult::error(message));
    }
    // A chart linked to an edited table must still read after the edit; apply_patch refuses otherwise.
    let next = match crate::scene::apply_patch(&draft.document, &patch, &[], false) {
        Ok(next) => next,
        Err(message) => return Ok(ToolResult::error(message)),
    };
    // A data point that an arrow is attached to, or a pin sits on, must stay, or that mark would
    // stop being drawn where it was: a table edit can drop a category a linked chart still needs.
    for table in patch.upsert_elements.iter().filter(|e| e.kind == "table") {
        for chart in draft.document.elements.iter().filter(|c| {
            c.kind == "chart"
                && crate::chart_source::linked_table(c).as_deref() == Some(table.id.as_str())
        }) {
            let find_before = |id: &str| draft.document.elements.iter().find(|x| x.id == id);
            let before = crate::chart::shown_datum_ids(chart, &find_before);
            let Some(chart_after) = next.elements.iter().find(|e| e.id == chart.id) else {
                continue;
            };
            let find_after = |id: &str| next.elements.iter().find(|x| x.id == id);
            let after = crate::chart::shown_datum_ids(chart_after, &find_after);
            for datum in before.difference(&after) {
                let message = match crate::timeline::attached_to(&draft.document, &chart.id, datum)
                {
                    Some(crate::timeline::Attachment::Arrow(arrow)) => format!(
                        "data point {datum} of chart {} is the end of arrow {arrow}; keep that data, or detach the arrow first",
                        chart.id
                    ),
                    Some(crate::timeline::Attachment::Pin(pin)) => format!(
                        "data point {datum} of chart {} has pin {pin} on it; keep that data, or move the pin first",
                        chart.id
                    ),
                    None => continue,
                };
                return Ok(ToolResult::error(message));
            }
        }
    }
    let edited: Vec<String> = patch.upsert_elements.iter().map(|e| e.id.clone()).collect();
    draft.accept(next, None, host)?;
    Ok(ToolResult::ok(
        json!({"edited": edited, "operation_id": patch.operation_id}),
    ))
}

/// Reads the fields one edit may set. Anything else is refused, so a typo cannot pass silently.
fn fields<'a>(
    value: &'a Value,
    path: &str,
    allowed: &[&str],
) -> Result<&'a Map<String, Value>, String> {
    let object = value
        .as_object()
        .ok_or_else(|| format!("{path} must be an object"))?;
    if let Some(key) = object.keys().find(|k| !allowed.contains(&k.as_str())) {
        return Err(format!(
            "{path} has no field {key:?}; use {}",
            allowed.join(", ")
        ));
    }
    Ok(object)
}

fn text_field(object: &Map<String, Value>, key: &str) -> Result<Option<String>, String> {
    match object.get(key) {
        None => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(_) => Err(format!("{key} must be text")),
    }
}

fn number(value: &Value, path: &str) -> Result<usize, String> {
    value
        .as_u64()
        .and_then(|n| usize::try_from(n).ok())
        .ok_or_else(|| format!("{path} must be a whole number"))
}

fn code_edit(value: &Value) -> Result<CodeEdit, String> {
    let object = fields(
        value,
        "code",
        &["text", "lang", "title", "highlight", "start_line"],
    )?;
    let highlight = match object.get("highlight") {
        None => None,
        Some(Value::Array(lines)) => Some(
            lines
                .iter()
                .map(|n| {
                    u32::try_from(number(n, "highlight")?)
                        .map_err(|_| "highlight lines are too large".to_owned())
                })
                .collect::<Result<Vec<u32>, String>>()?,
        ),
        Some(_) => return Err("highlight must be a list of line numbers".into()),
    };
    let start_line = match object.get("start_line") {
        None => None,
        Some(n) => Some(
            u32::try_from(number(n, "start_line")?)
                .map_err(|_| "start_line is too large".to_owned())?,
        ),
    };
    let edit = CodeEdit {
        text: text_field(object, "text")?,
        lang: text_field(object, "lang")?,
        title: text_field(object, "title")?,
        highlight,
        start_line,
    };
    if edit == CodeEdit::default() {
        return Err("code needs at least one of text, lang, title, highlight or start_line".into());
    }
    Ok(edit)
}

fn table_steps(value: &Value) -> Result<Vec<TableEdit>, String> {
    let object = fields(value, "table", &["ops"])?;
    let ops = object
        .get("ops")
        .and_then(Value::as_array)
        .ok_or("table needs ops: a list of steps")?;
    if ops.is_empty() {
        return Err("table.ops needs at least one step".into());
    }
    ops.iter()
        .enumerate()
        .map(|(i, op)| {
            let path = format!("table.ops[{i}]");
            let object = fields(op, &path, &["cell", "insert_row", "delete_row", "source"])?;
            let [(key, body)] = object.iter().collect::<Vec<_>>()[..] else {
                return Err(format!(
                    "{path} needs exactly one of cell, insert_row, delete_row or source"
                ));
            };
            match key.as_str() {
                "cell" => {
                    let cell = fields(body, &format!("{path}.cell"), &["row", "column", "text"])?;
                    let row = number(cell.get("row").unwrap_or(&Value::Null), "row")?;
                    let column = number(cell.get("column").unwrap_or(&Value::Null), "column")?;
                    let text = text_field(cell, "text")?.ok_or("cell needs text")?;
                    Ok(TableEdit::Cell { row, column, text })
                }
                "insert_row" => {
                    let row = fields(body, &format!("{path}.insert_row"), &["at", "cells"])?;
                    let at = number(row.get("at").unwrap_or(&Value::Null), "at")?;
                    let cells = row
                        .get("cells")
                        .and_then(Value::as_array)
                        .ok_or("insert_row needs cells")?
                        .iter()
                        .map(|c| {
                            c.as_str()
                                .map(str::to_owned)
                                .ok_or_else(|| "cells must be text".to_owned())
                        })
                        .collect::<Result<Vec<String>, String>>()?;
                    Ok(TableEdit::InsertRow { at, cells })
                }
                "delete_row" => {
                    let row = fields(body, &format!("{path}.delete_row"), &["at"])?;
                    Ok(TableEdit::DeleteRow {
                        at: number(row.get("at").unwrap_or(&Value::Null), "at")?,
                    })
                }
                _ => body
                    .as_str()
                    .map(|s| TableEdit::Source(s.to_owned()))
                    .ok_or_else(|| "source must be Markdown table text".to_owned()),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::super::testing::{Recorder, fails, run};
    use super::super::{Draft, Mode, Profile, call};
    use super::*;
    use crate::scene::Element;
    use crate::scene::{Anchor, Bindings, Document};

    fn element(kind: &str, id: &str, x: f32) -> Element {
        let mut e = Element::new(kind, x, 0.0);
        e.id = id.into();
        e
    }

    /// A frame holding a Markdown note, a code card, a table, and an arrow bound to the table.
    fn drawing() -> Draft {
        let mut frame = element("frame", "frame", 0.0);
        (frame.w, frame.h) = (800.0, 600.0);
        let mut note = element("markdown", "note", 20.0);
        note.parent = Some("frame".into());
        note.markdown = Some(crate::scene::MarkdownData {
            text: "# Old".into(),
            plain: false,
        });
        let mut code = element("code", "snip", 300.0);
        code.code = Some(crate::scene::CodeData {
            text: "a\nb\nc".into(),
            lang: Some("text".into()),
            title: Some("old.txt".into()),
            ..Default::default()
        });
        let mut table = element("table", "grid", 500.0);
        table.table = Some(crate::scene::TableData {
            rows: vec![
                vec!["Name".into(), "Qty".into()],
                vec!["pen".into(), "2".into()],
            ],
            header: true,
            row_ids: Vec::new(),
        });
        (table.w, table.h) = (200.0, 80.0);
        let mut arrow = element("arrow", "link", 0.0);
        arrow.bindings = Some(Bindings {
            end_id: Some("grid".into()),
            ..Default::default()
        });
        let mut erd = element("table", "erd", 700.0);
        erd.table = Some(crate::scene::TableData {
            rows: vec![
                vec!["Users".into()],
                vec!["id".into(), "uuid".into(), "PK".into()],
            ],
            header: true,
            row_ids: vec!["__title".into(), "f1".into()],
        });
        (erd.w, erd.h) = (200.0, 80.0);
        let mut field = element("arrow", "fieldrel", 0.0);
        field.bindings = Some(Bindings {
            start_id: Some("erd".into()),
            start_anchor: Some(Anchor::Row(1)),
            end_id: Some("grid".into()),
            ..Default::default()
        });
        let document = Document {
            elements: vec![frame, note, code, table, arrow, erd, field],
            ..Document::default()
        };
        Draft::new(document, 0, Profile::Headless, Mode::Draw)
    }

    #[test]
    fn a_table_edit_that_stops_a_linked_chart_reading_is_refused_and_a_repair_goes_through() {
        use super::super::testing::{linked_chart, reads};
        let mut d = linked_chart();
        assert!(reads(&d, "c1"));
        let before = d.document.clone();
        let refused = fails(
            &mut d,
            "edit_content",
            json!({"base_revision": 0, "summary": "Break the chart", "edits": [
                {"id": "t1", "table": {"ops": [{"cell": {"row": 0, "column": 2, "text": "Sales"}}]}}
            ]}),
        );
        assert!(refused.contains("would not read"), "{refused}");
        assert_eq!(d.document, before, "the refused edit changes nothing");
        assert_eq!(d.revision, 0);

        // A table that already breaks its chart can be repaired by an edit that makes it read again.
        d.document_mut()
            .elements
            .iter_mut()
            .find(|e| e.id == "t1")
            .and_then(|e| e.table.as_mut())
            .unwrap()
            .rows[0][2] = "Sales".into();
        assert!(!reads(&d, "c1"), "the chart is broken before the repair");
        run(
            &mut d,
            "edit_content",
            json!({"base_revision": 0, "summary": "Repair the header", "edits": [
                {"id": "t1", "table": {"ops": [{"cell": {"row": 0, "column": 2, "text": "Refunds"}}]}}
            ]}),
        );
        assert!(reads(&d, "c1"), "the repaired chart reads again");
    }

    #[test]
    fn a_table_edit_that_drops_a_linked_chart_point_a_pin_sits_on_is_refused() {
        use super::super::testing::linked_chart;
        let mut d = linked_chart();
        let mut pin = Element::new("ellipse", 0.0, 0.0);
        pin.id = "p1".into();
        pin.pin = true;
        (pin.w, pin.h) = (32.0, 32.0);
        pin.parent = Some("c1".into());
        pin.bindings = Some(Bindings {
            start_id: Some("c1".into()),
            start_anchor: Some(Anchor::Mark("Sales/Jan".into())),
            end_id: None,
            end_anchor: None,
            ..Bindings::default()
        });
        d.document_mut().elements.push(pin);
        let before = d.document.clone();
        let error = fails(
            &mut d,
            "edit_content",
            json!({"base_revision": 0, "summary": "Drop January", "edits": [
                {"id": "t1", "table": {"ops": [{"delete_row": {"at": 1}}]}}
            ]}),
        );
        assert!(
            error.contains("Sales/Jan") && error.contains("p1"),
            "{error}"
        );
        assert_eq!(d.document, before, "the refused edit changes nothing");
    }

    fn get<'a>(d: &'a Draft, id: &str) -> &'a Element {
        d.document.elements.iter().find(|e| e.id == id).unwrap()
    }

    #[test]
    fn markdown_code_and_table_change_their_content_and_keep_everything_else() {
        let mut d = drawing();
        let before_note = get(&d, "note").clone();
        let before_code = get(&d, "snip").clone();
        let before_table = get(&d, "grid").clone();
        let before_arrow = get(&d, "link").clone();
        let order: Vec<String> = d.document.elements.iter().map(|e| e.id.clone()).collect();
        run(
            &mut d,
            "edit_content",
            json!({
                "base_revision": 0,
                "summary": "Tidy the notes",
                "edits": [
                    {"id":"note","markdown":"# New\n\nBody with **bold**."},
                    {"id":"snip","code":{"text":"fn main() {}\nprintln!(1);\nlet x = 2;","lang":"rust","title":"src/main.rs","highlight":[2,3],"start_line":42}},
                    {"id":"grid","table":{"ops":[
                        {"cell":{"row":1,"column":1,"text":"5 | packed"}},
                        {"insert_row":{"at":2,"cells":["ink","9"]}},
                        {"delete_row":{"at":0}}
                    ]}}
                ]
            }),
        );
        assert_eq!(d.revision, 1, "one call is one revision");
        let mut expected_note = before_note.clone();
        expected_note.markdown.as_mut().unwrap().text = "# New\n\nBody with **bold**.".into();
        assert_eq!(
            get(&d, "note"),
            &expected_note,
            "only the Markdown source changes"
        );
        let mut expected_code = before_code.clone();
        let code = expected_code.code.as_mut().unwrap();
        code.text = "fn main() {}\nprintln!(1);\nlet x = 2;".into();
        code.lang = Some("rust".into());
        code.title = Some("src/main.rs".into());
        code.highlight = vec![2, 3];
        code.start_line = 42;
        assert_eq!(
            get(&d, "snip"),
            &expected_code,
            "only the code fields change"
        );
        let mut expected_table = before_table.clone();
        expected_table.table.as_mut().unwrap().rows = vec![
            vec!["pen".to_owned(), "5 | packed".into()],
            vec!["ink".into(), "9".into()],
        ];
        assert_eq!(
            get(&d, "grid"),
            &expected_table,
            "only the table rows change"
        );
        assert_eq!(
            get(&d, "grid").h,
            before_table.h,
            "one row added and one removed keeps the height"
        );
        assert_eq!(
            get(&d, "link").bindings,
            before_arrow.bindings,
            "bound arrows keep their binding"
        );
        assert_eq!(
            d.document
                .elements
                .iter()
                .map(|e| e.id.clone())
                .collect::<Vec<_>>(),
            order,
            "editing in place keeps element order"
        );
    }

    #[test]
    fn a_stale_revision_or_bad_edit_changes_nothing() {
        let mut d = drawing();
        let before = d.document.clone();
        let stale = fails(
            &mut d,
            "edit_content",
            json!({"base_revision": 7, "edits": [{"id":"note","markdown":"x"}]}),
        );
        assert!(stale.contains("revision 0"), "{stale}");
        let unknown = fails(
            &mut d,
            "edit_content",
            json!({"base_revision": 0, "edits": [{"id":"note","marcdown":"x"}]}),
        );
        assert!(unknown.contains("no field"), "{unknown}");
        let wrong_kind = fails(
            &mut d,
            "edit_content",
            json!({"base_revision": 0, "edits": [{"id":"note","code":{"text":"x"}}]}),
        );
        assert!(wrong_kind.contains("not a code card"), "{wrong_kind}");
        let bad_row = fails(
            &mut d,
            "edit_content",
            json!({"base_revision": 0, "edits": [{"id":"grid","table":{"ops":[{"cell":{"row":9,"column":0,"text":"x"}}]}}]}),
        );
        assert!(bad_row.contains("outside the table"), "{bad_row}");
        let bad_highlight = fails(
            &mut d,
            "edit_content",
            json!({"base_revision": 0, "edits": [{"id":"snip","code":{"highlight":[9]}}]}),
        );
        assert!(
            bad_highlight.contains("outside the code"),
            "{bad_highlight}"
        );
        let typo = fails(
            &mut d,
            "edit_content",
            json!({"base_revision": 0, "edits": [{"id":"snip","code":{"languge":"rust"}}]}),
        );
        assert!(typo.contains("no field"), "{typo}");
        let mixed = fails(
            &mut d,
            "edit_content",
            json!({"base_revision": 0, "edits": [{"id":"note","markdown":"x","code":{"text":"y"}}]}),
        );
        assert!(mixed.contains("exactly one"), "{mixed}");
        let empty_ops = fails(
            &mut d,
            "edit_content",
            json!({"base_revision": 0, "edits": [{"id":"grid","table":{"ops":[]}}]}),
        );
        assert!(empty_ops.contains("at least one step"), "{empty_ops}");
        let empty_code = fails(
            &mut d,
            "edit_content",
            json!({"base_revision": 0, "edits": [{"id":"snip","code":{}}]}),
        );
        assert!(empty_code.contains("at least one"), "{empty_code}");
        let erd = fails(
            &mut d,
            "edit_content",
            json!({"base_revision": 0, "edits": [{"id":"erd","table":{"ops":[{"cell":{"row":1,"column":0,"text":"other"}}]}}]}),
        );
        assert!(erd.contains("ERD"), "{erd}");
        assert_eq!(
            get(&d, "erd").table.as_ref().unwrap().row_ids,
            vec!["__title".to_owned(), "f1".to_owned()]
        );
        assert_eq!(
            get(&d, "fieldrel").bindings.as_ref().unwrap().start_anchor,
            Some(Anchor::Row(1)),
            "a refused ERD edit leaves field references alone"
        );
        assert_eq!(
            d.document, before,
            "every refused call leaves the drawing unchanged"
        );
        assert_eq!(d.revision, 0);
    }

    #[test]
    fn a_standard_mcp_call_checks_the_drawing_revision_before_any_edit() {
        let mut d = drawing();
        d.revision = 3;
        let mut host = Recorder::default();
        let before = d.document.clone();
        let stale = call(
            &mut d,
            "edit_content",
            &json!({"revision": 2, "edits": [{"id":"note","markdown":"x"}]}),
            &mut host,
        );
        assert!(stale.error);
        assert!(
            stale.value.to_string().contains("revision 3"),
            "{}",
            stale.value
        );
        assert_eq!(d.document, before, "a stale call changes nothing");
        assert_eq!(d.revision, 3);

        let ok = call(
            &mut d,
            "edit_content",
            &json!({"revision": 3, "edits": [{"id":"note","markdown":"in place"}]}),
            &mut host,
        );
        assert!(!ok.error, "{}", ok.value);
        assert_eq!(d.revision, 4);
        assert_eq!(get(&d, "note").markdown.as_ref().unwrap().text, "in place");

        let stale_base = call(
            &mut d,
            "edit_content",
            &json!({"revision": 4, "base_revision": 3, "edits": [{"id":"note","markdown":"again"}]}),
            &mut host,
        );
        assert!(stale_base.error);
        assert!(
            stale_base.value.to_string().contains("revision 4"),
            "{}",
            stale_base.value
        );
        assert_eq!(get(&d, "note").markdown.as_ref().unwrap().text, "in place");
        assert_eq!(d.revision, 4);
    }

    #[test]
    fn an_edit_outside_the_scope_of_a_selection_is_refused() {
        let mut d = drawing();
        d.scope = Mode::Draw.scope(&["note".to_owned()], &[]);
        let before = d.document.clone();
        let refused = fails(
            &mut d,
            "edit_content",
            json!({"base_revision": 0, "edits": [{"id":"snip","code":{"text":"z"}}]}),
        );
        assert!(refused.contains("outside"), "{refused}");
        assert_eq!(d.document, before);
        assert_eq!(d.revision, 0, "a refused scope changes no revision");
        run(
            &mut d,
            "edit_content",
            json!({"base_revision": 0, "edits": [{"id":"note","markdown":"in scope"}]}),
        );
        assert_eq!(get(&d, "note").markdown.as_ref().unwrap().text, "in scope");
    }

    #[test]
    fn source_text_round_trips_through_the_table_editor_steps() {
        let mut d = drawing();
        let source = crate::content::table_source(get(&d, "grid").table.as_ref().unwrap());
        run(
            &mut d,
            "edit_content",
            json!({"base_revision": 0, "edits": [{"id":"grid","table":{"ops":[{"source": source}]}}]}),
        );
        assert_eq!(get(&d, "grid").table.as_ref().unwrap().rows[1][0], "pen");
    }
}
