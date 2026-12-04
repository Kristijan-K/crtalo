//! Structured edits for architecture diagrams, shared by headless, live and editor MCP.
use super::args::{Object, Problems, at};
use super::draw::receipt;
use super::{Draft, Host, Outcome};
use crate::architecture::{self, Field};
use serde_json::Value;
use std::collections::HashSet;

pub(super) fn diagram(draft: &mut Draft, arguments: &Value, host: &mut dyn Host) -> Outcome {
    let mut p = Problems::default();
    let call = Object::read(arguments, "", &[("tables", &[]), ("parents", &[])], &mut p);
    let tables = call.list("tables", 100, &mut p);
    let parents = call.list("parents", 500, &mut p);
    if tables.is_empty() && parents.is_empty() {
        p.add("arguments", "give tables or parents to update");
    }
    let mut next = draft.document.clone();
    let mut touched = Vec::new();
    let mut seen = HashSet::new();
    for (i, item) in tables.iter().enumerate() {
        let path = at("tables", i);
        let o = Object::read(
            item,
            &path,
            &[("id", &[]), ("title", &[]), ("fields", &[])],
            &mut p,
        );
        o.require("id", "ERD table id", &mut p);
        o.require("title", "table title", &mut p);
        o.require("fields", "ordered field list with stable ids", &mut p);
        let (Some(id), Some(title), Some(value)) = (
            o.id("id", &mut p),
            o.text("title", 2000, &mut p),
            o.get("fields"),
        ) else {
            continue;
        };
        if !seen.insert(id.clone()) {
            p.add(&path, "table occurs twice");
            continue;
        }
        let fields: Vec<Field> = match serde_json::from_value(value.clone()) {
            Ok(fields) => fields,
            Err(err) => {
                p.add(
                    o.path("fields"),
                    format!("expected fields with id, name, type and key: {err}"),
                );
                continue;
            }
        };
        match architecture::update_erd(&mut next, &id, &title, &fields) {
            Ok(ids) => touched.extend(ids),
            Err(err) => p.add(&path, err),
        }
    }
    for (i, item) in parents.iter().enumerate() {
        let path = at("parents", i);
        let o = Object::read(item, &path, &[("id", &[]), ("lane", &[])], &mut p);
        o.require("id", "element id", &mut p);
        if item.get("lane").is_none() {
            p.add(o.path("lane"), "required: lane id, or null to detach");
        }
        let Some(id) = o.id("id", &mut p) else {
            continue;
        };
        let lane = match item.get("lane") {
            Some(Value::Null) => None,
            Some(Value::String(s)) if !s.is_empty() && s.len() <= 128 => Some(s.clone()),
            _ => {
                p.add(o.path("lane"), "expected a lane id or null");
                continue;
            }
        };
        if let Some(lane) = &lane
            && !next
                .elements
                .iter()
                .any(|e| &e.id == lane && e.kind == "lane")
        {
            p.add(o.path("lane"), "no such lane");
            continue;
        }
        let Some(e) = next.elements.iter_mut().find(|e| e.id == id) else {
            p.add(o.path("id"), "no such element");
            continue;
        };
        if e.kind == "lane" || e.kind == "arrow" || e.kind == "line" {
            p.add(o.path("id"), "lanes and connectors cannot belong to a lane");
            continue;
        }
        e.parent = lane;
        touched.push(id);
    }
    p.check()?;
    draft.accept(next, None, host)?;
    touched.sort();
    touched.dedup();
    Ok(receipt(draft, &touched, Vec::new()))
}

#[cfg(test)]
mod tests {
    use super::super::testing::{fails, run};
    use super::super::{Draft, Mode, Profile};
    use crate::scene::{Anchor, Document};
    use serde_json::json;

    #[test]
    fn architecture_is_discoverable_and_works_in_all_profiles() {
        for profile in [Profile::Headless, Profile::Editor, Profile::Live] {
            let tools = super::super::tools(profile);
            assert!(tools.iter().any(|t| t["name"] == "diagram"));
            let shapes = tools.iter().find(|t| t["name"] == "shapes").unwrap();
            assert!(shapes.to_string().contains("erd_table"));
            for mode in [Mode::Diagram, Mode::Tidy] {
                assert!(mode.allowed().contains(&"diagram"));
            }
            let mut d = Draft::new(Document::default(), 0, profile, Mode::Diagram);
            run(
                &mut d,
                "shapes",
                json!({"shapes":[
                {"id":"lane", "kind":"lane", "orientation":"horizontal", "at":[0,0], "box":[900,180], "label":"Sales"},
                {"id":"db", "kind":"database", "at":[150,40], "parent":"lane", "label":"Store"},
                {"id":"users", "kind":"erd_table", "at":[420,30], "label":"Users", "fields":[
                    {"id":"pk", "name":"id", "type":"uuid", "key":"PK"},
                    {"id":"fk", "name":"org_id", "type":"uuid", "key":"FK"}]}
                ],"arrows":[{"id":"rel","from":{"id":"users","field":"fk"},"to":"db","tail":"many","head":"one"}]}),
            );
            assert_eq!(d.element("db").unwrap().parent.as_deref(), Some("lane"));
            assert_eq!(
                d.element("rel")
                    .unwrap()
                    .bindings
                    .as_ref()
                    .unwrap()
                    .start_anchor,
                Some(Anchor::Row(2))
            );
            run(
                &mut d,
                "diagram",
                json!({"tables":[{"id":"users","title":"Users","fields":[
                {"id":"fk","name":"org_id","type":"uuid","key":"FK"}, {"id":"pk","name":"id","type":"uuid","key":"PK"}]}]}),
            );
            assert_eq!(
                d.element("rel")
                    .unwrap()
                    .bindings
                    .as_ref()
                    .unwrap()
                    .start_anchor,
                Some(Anchor::Row(1))
            );
            run(
                &mut d,
                "diagram",
                json!({"parents":[{"id":"db","lane":null}]}),
            );
            assert_eq!(d.element("db").unwrap().parent, None);
            run(
                &mut d,
                "diagram",
                json!({"parents":[{"id":"db","lane":"lane"}]}),
            );
            let x = d.element("db").unwrap().x;
            run(
                &mut d,
                "revise",
                json!({"move":[{"ids":["lane"],"by":[50,0]}]}),
            );
            assert_eq!(d.element("db").unwrap().x, x + 50.0);
            let before = d.document.clone();
            assert!(fails(&mut d, "diagram", json!({"tables":[{"id":"users","title":"Users","fields":[{"id":"pk","name":"id"}]}]})).contains("relationship"));
            assert_eq!(d.document, before);
            assert!(
                fails(
                    &mut d,
                    "shapes",
                    json!({"arrows":[{"from":{"id":"users","field":"missing"},"to":"db"}]})
                )
                .contains("no field")
            );
        }
    }

    #[test]
    fn tidy_selection_scope_refuses_indirect_changes_outside_selection() {
        use super::super::Scope;
        let mut d = Draft::new(Document::default(), 0, Profile::Headless, Mode::Diagram);
        run(
            &mut d,
            "shapes",
            json!({"shapes":[
            {"id":"lane", "kind":"lane", "at":[0,0]},
            {"id":"child", "kind":"rect", "at":[150,30], "parent":"lane"},
            {"id":"table", "kind":"erd_table", "at":[500,0], "label":"T", "fields":[{"id":"a","name":"a"},{"id":"b","name":"b"}]},
            {"id":"other", "kind":"rect", "at":[900,0]}],
            "arrows":[{"id":"rel","from":{"id":"table","field":"b"},"to":"other"}]}),
        );
        let mut edit = Draft::new(d.document.clone(), 0, Profile::Editor, Mode::Tidy);
        edit.selection = vec!["lane".into()];
        edit.scope = Scope {
            add: false,
            edit: super::super::Edit::Only(["lane".to_owned()].into_iter().collect()),
            region: None,
        };
        let before = edit.document.clone();
        assert!(
            fails(
                &mut edit,
                "revise",
                json!({"move":[{"ids":["lane"],"by":[50,0]}]})
            )
            .contains("outside")
        );
        assert_eq!(edit.document, before);
        edit.selection = vec!["table".into()];
        edit.scope = Scope {
            add: false,
            edit: super::super::Edit::Only(["table".to_owned()].into_iter().collect()),
            region: None,
        };
        assert!(fails(&mut edit, "diagram", json!({"tables":[{"id":"table","title":"T","fields":[{"id":"b","name":"b"},{"id":"a","name":"a"}]}]})).contains("outside"));
        assert_eq!(edit.document, before);
    }

    #[test]
    fn mcp_creates_and_restyles_each_optional_cardinality_without_detaching() {
        use crate::scene::Arrowhead;
        for profile in [Profile::Headless, Profile::Editor, Profile::Live] {
            let schema = super::super::tools(profile);
            let shapes = schema
                .iter()
                .find(|t| t["name"] == "shapes")
                .unwrap()
                .to_string();
            let revise = schema
                .iter()
                .find(|t| t["name"] == "revise")
                .unwrap()
                .to_string();
            for name in ["0..1", "1", "0..*", "1..*"] {
                assert!(shapes.contains(name) && revise.contains(name));
            }
            let mut d = Draft::new(Document::default(), 0, profile, Mode::Diagram);
            run(
                &mut d,
                "shapes",
                json!({"shapes":[{"id":"a","kind":"rect","at":[0,0]},{"id":"b","kind":"rect","at":[500,0]}],"arrows":[{"id":"rel","from":"a","to":"b","tail":"0..1","head":"1..*"}]}),
            );
            let rel = d.element("rel").unwrap();
            assert_eq!(
                (rel.style.arrow_start, rel.style.arrow_end),
                (Some(Arrowhead::ZeroOrOne), Some(Arrowhead::OneOrMany))
            );
            let binding = rel.bindings.clone();
            run(
                &mut d,
                "revise",
                json!({"style":[{"ids":["rel"],"tail":"1","head":"0..*"}]}),
            );
            let rel = d.element("rel").unwrap();
            assert_eq!(
                (rel.style.arrow_start, rel.style.arrow_end),
                (Some(Arrowhead::ExactlyOne), Some(Arrowhead::ZeroOrMany))
            );
            assert_eq!(rel.bindings, binding);
            run(
                &mut d,
                "revise",
                json!({"style":[{"ids":["rel"],"tail":"none","head":"one_or_many"}]}),
            );
            assert_eq!(
                d.element("rel").unwrap().style.arrow_end,
                Some(Arrowhead::OneOrMany)
            );
            let before = d.document.clone();
            assert!(
                fails(
                    &mut d,
                    "revise",
                    json!({"style":[{"ids":["a"],"head":"0..1"}]})
                )
                .contains("not a connector")
            );
            assert_eq!(d.document, before);
        }
    }
}
