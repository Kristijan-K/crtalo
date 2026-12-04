//! Shared architecture-diagram semantics for the editor and every canvas API host.
use crate::scene::{Anchor, Document, Element, LaneData, LaneOrientation, TableData};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Field {
    /// Stable within the table; generated for a new field if omitted.
    #[serde(default)]
    pub id: String,
    pub name: String,
    #[serde(default, rename = "type")]
    pub field_type: String,
    #[serde(default)]
    pub key: String,
}

fn new_field_id() -> String {
    format!("field_{}", Uuid::new_v4().simple())
}

pub fn erd(title: &str, fields: &[Field], x: f32, y: f32) -> Result<Element, String> {
    let mut e = Element::new("table", x, y);
    e.table = Some(make_table(title, fields)?);
    e.h = ((fields.len() + 1) as f32 * 34.0).max(102.0);
    e.y = y - e.h / 2.0;
    Ok(e)
}

fn make_table(title: &str, fields: &[Field]) -> Result<TableData, String> {
    if title.trim().is_empty() || title.len() > 2_000 || fields.len() > 199 {
        return Err("An ERD needs a title and at most 199 fields".into());
    }
    let mut rows = vec![vec![title.to_owned()]];
    let mut ids = vec!["__title".to_owned()];
    let mut used = HashSet::new();
    used.insert("__title".to_owned());
    for field in fields {
        if field.name.trim().is_empty()
            || [&field.name, &field.field_type, &field.key]
                .iter()
                .any(|s| s.len() > 2_000 || s.contains('\n'))
        {
            return Err(
                "Each field needs a name; field cells must be single lines under 2000 characters"
                    .into(),
            );
        }
        let id = if field.id.is_empty() {
            new_field_id()
        } else {
            field.id.clone()
        };
        if id.len() > 128 || !used.insert(id.clone()) {
            return Err(format!("Duplicate or invalid field id: {id}"));
        }
        rows.push(vec![
            field.name.clone(),
            field.field_type.clone(),
            field.key.clone(),
        ]);
        ids.push(id);
    }
    Ok(TableData {
        rows,
        header: true,
        row_ids: ids,
    })
}

/// Edit as one transaction, reindexing all row anchors by stable ID. A referenced field cannot
/// be deleted implicitly: this avoids silently attaching a relationship to a different field.
pub fn update_erd(
    document: &mut Document,
    id: &str,
    title: &str,
    fields: &[Field],
) -> Result<Vec<String>, String> {
    let mut next = document.clone();
    let changed = update_erd_inner(&mut next, id, title, fields)?;
    *document = next;
    Ok(changed)
}

fn update_erd_inner(
    document: &mut Document,
    id: &str,
    title: &str,
    fields: &[Field],
) -> Result<Vec<String>, String> {
    let new = make_table(title, fields)?;
    let table = document
        .elements
        .iter()
        .find(|e| e.id == id)
        .and_then(|e| e.table.as_ref())
        .filter(|t| !t.row_ids.is_empty())
        .ok_or("Not an ERD table")?;
    let old_ids = table.row_ids.clone();
    let by_id: HashMap<&str, usize> = new
        .row_ids
        .iter()
        .enumerate()
        .map(|(i, s)| (s.as_str(), i))
        .collect();
    let mut changes = Vec::new();
    for e in &mut document.elements {
        let Some(b) = e.bindings.as_mut() else {
            continue;
        };
        let mut changed = false;
        for (target, anchor) in [
            (&b.start_id, &mut b.start_anchor),
            (&b.end_id, &mut b.end_anchor),
        ] {
            if target.as_deref() != Some(id) {
                continue;
            }
            let Some(Anchor::Row(row)) = *anchor else {
                continue;
            };
            let Some(old_id) = old_ids.get(row as usize) else {
                return Err("A relationship references an invalid row".into());
            };
            let Some(&next_row) = by_id.get(old_id.as_str()) else {
                return Err(format!(
                    "Field {old_id} is used by relationship {}; detach or delete the relationship first",
                    e.id
                ));
            };
            if row as usize != next_row {
                *anchor = Some(Anchor::Row(next_row as u32));
                changed = true;
            }
        }
        if changed {
            changes.push(e.id.clone());
        }
    }
    let e = document
        .elements
        .iter_mut()
        .find(|e| e.id == id)
        .ok_or("Table not found")?;
    e.h = e.h.max(new.rows.len() as f32 * 30.0);
    e.table = Some(new);
    changes.push(id.to_owned());
    Ok(changes)
}

pub fn editor_text(e: &Element) -> Option<String> {
    let t = e.table.as_ref().filter(|t| !t.row_ids.is_empty())?;
    let title = t.rows.first()?.first()?;
    // Keep multiline titles on one editor line, so they cannot become accidental fields.
    let title = if title.contains(['\n', '\r']) {
        serde_json::to_string(title).ok()?
    } else {
        title.clone()
    };
    let mut lines = vec![title];
    lines.extend(
        t.rows
            .iter()
            .enumerate()
            .skip(1)
            .map(|(i, row)| format!("#{i} {}", row.join(" | "))),
    );
    Some(lines.join("\n"))
}

/// Each existing row carries a visible edit-local marker. It identifies the original row,
/// regardless of its position or new name. New rows must explicitly start with `+`.
pub fn parse_editor(e: &Element, text: &str) -> Result<(String, Vec<Field>), String> {
    let t = e
        .table
        .as_ref()
        .filter(|t| !t.row_ids.is_empty())
        .ok_or("Not an ERD table")?;
    let mut lines = text.lines();
    let title_line = lines.next().unwrap_or("").trim();
    let title = if t
        .rows
        .first()
        .and_then(|row| row.first())
        .is_some_and(|title| title.contains(['\n', '\r']))
    {
        serde_json::from_str::<String>(title_line).map_err(|_| {
            "A multiline title is JSON-quoted; keep it quoted or edit the title via MCP".to_owned()
        })?
    } else {
        title_line.to_owned()
    };
    let mut used = HashSet::new();
    let mut fields = Vec::new();
    for (line_no, line) in lines.enumerate().filter(|(_, s)| !s.trim().is_empty()) {
        let line = line.trim();
        let Some((marker, cells)) = line.split_once(char::is_whitespace) else {
            return Err(format!(
                "Line {}: keep #number for an existing field, or use + for a new field",
                line_no + 2
            ));
        };
        let id = if marker == "+" {
            String::new()
        } else {
            let Some(number) = marker
                .strip_prefix('#')
                .and_then(|n| n.parse::<usize>().ok())
            else {
                return Err(format!(
                    "Line {}: keep #number for an existing field, or use + for a new field",
                    line_no + 2
                ));
            };
            if number == 0 || number >= t.row_ids.len() || !used.insert(number) {
                return Err(format!(
                    "Line {}: unknown or repeated field marker {marker}; reopen the editor and keep each #number once",
                    line_no + 2
                ));
            }
            t.row_ids[number].clone()
        };
        let row: Vec<String> = cells.split('|').map(|s| s.trim().to_owned()).collect();
        if row.len() > 3 {
            return Err(format!(
                "Line {}: use #number name | type | PK/FK, or + for a new field",
                line_no + 2
            ));
        }
        fields.push(Field {
            id,
            name: row.first().cloned().unwrap_or_default(),
            field_type: row.get(1).cloned().unwrap_or_default(),
            key: row.get(2).cloned().unwrap_or_default(),
        });
    }
    Ok((title, fields))
}

pub fn lane(x: f32, y: f32, orientation: LaneOrientation, name: &str) -> Element {
    let mut e = Element::new("lane", x, y);
    if orientation == LaneOrientation::Vertical {
        (e.w, e.h) = (200.0, 480.0);
        e.x = x - e.w / 2.0;
        e.y = y - e.h / 2.0;
    }
    e.lane = Some(LaneData { orientation });
    e.label = Some(name.to_owned());
    e
}

/// Adopt a moved or newly created object by centre, or release it when moved out. Existing
/// image/code parents and connectors are not disturbed. Moving a lane never reparents its children.
pub fn adopt(document: &mut Document, ids: &[String]) {
    let mut changes = Vec::new();
    for id in ids {
        let Some(e) = document.elements.iter().find(|e| &e.id == id) else {
            continue;
        };
        if matches!(e.kind.as_str(), "lane" | "frame" | "arrow" | "line") {
            continue;
        }
        if e.parent.as_ref().is_some_and(|p| ids.contains(p)) {
            continue;
        }
        let old_lane = e.parent.as_ref().is_some_and(|p| {
            document
                .elements
                .iter()
                .any(|l| l.id == *p && l.kind == "lane")
        });
        if e.parent.is_some() && !old_lane {
            continue;
        }
        let c = [e.x + e.w / 2.0, e.y + e.h / 2.0];
        let parent = document
            .elements
            .iter()
            .rev()
            .find(|lane| {
                lane.kind == "lane"
                    && !lane.hidden
                    && !lane.locked
                    && lane.rotation == 0.0
                    && c[0] >= lane.x
                    && c[0] <= lane.x + lane.w
                    && c[1] >= lane.y
                    && c[1] <= lane.y + lane.h
            })
            .map(|l| l.id.clone());
        if parent != e.parent {
            changes.push((id.clone(), parent));
        }
    }
    for (id, parent) in changes {
        if let Some(e) = document.elements.iter_mut().find(|e| e.id == id) {
            e.parent = parent;
        }
    }
}

/// Carry descendants when a layout operation changes a lane's position. Reject an ambiguous
/// request that independently lays out both a lane and one of its descendants.
pub fn carry_moved_lanes(
    before: &Document,
    after: &mut Document,
    selected: &[String],
) -> Result<Vec<String>, String> {
    let deltas: HashMap<&str, [f32; 2]> = before
        .elements
        .iter()
        .filter(|e| e.kind == "lane" && selected.contains(&e.id))
        .filter_map(|old| {
            after
                .elements
                .iter()
                .find(|e| e.id == old.id)
                .map(|new| (old.id.as_str(), [new.x - old.x, new.y - old.y]))
        })
        .collect();
    let mut changes = Vec::new();
    for e in &before.elements {
        let mut parent = e.parent.as_deref();
        let mut seen = HashSet::new();
        while let Some(id) = parent {
            if !seen.insert(id) {
                break;
            }
            if let Some(delta) = deltas.get(id) {
                if selected.contains(&e.id) {
                    return Err(
                        "Lay out a lane or its contents, not both in the same operation".into(),
                    );
                }
                if *delta != [0.0, 0.0] {
                    changes.push((e.id.clone(), *delta));
                }
                break;
            }
            parent = before
                .elements
                .iter()
                .find(|p| p.id == id)
                .and_then(|p| p.parent.as_deref());
        }
    }
    for (id, [dx, dy]) in &changes {
        if let Some(e) = after.elements.iter_mut().find(|e| &e.id == id) {
            e.x += dx;
            e.y += dy;
        }
    }
    Ok(changes.into_iter().map(|(id, _)| id).collect())
}

/// Two ordinary paths generated from the database element's live bounds, so resizing remains editable.
pub fn database_paths(e: &Element) -> (Element, Element) {
    let cap = (e.h / 5.0).min(18.0).max(1.0);
    let (w, h) = (e.w, e.h);
    let mut body = e.clone();
    body.kind = "freehand".into();
    body.hand = None;
    body.closed = true;
    body.d = Some(format!(
        "M 0 {cap} C 0 0 {w} 0 {w} {cap} L {w} {} C {w} {h} 0 {h} 0 {} Z",
        h - cap,
        h - cap
    ));
    let mut rim = body.clone();
    rim.closed = false;
    rim.style.fill = "transparent".into();
    rim.d = Some(format!(
        "M 0 {cap} C 0 {} {w} {} {w} {cap}",
        cap * 2.0,
        cap * 2.0
    ));
    (body, rim)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{Bindings, LaneOrientation};

    fn field(id: &str, name: &str) -> Field {
        Field {
            id: id.into(),
            name: name.into(),
            field_type: "uuid".into(),
            key: "PK".into(),
        }
    }

    #[test]
    fn erd_reorder_follows_identity_and_referenced_deletion_is_atomic() {
        let mut table = erd(
            "Users",
            &[field("id", "id"), field("org", "org_id")],
            200.0,
            100.0,
        )
        .unwrap();
        table.id = "users".into();
        let mut target = Element::new("database", 700.0, 100.0);
        target.id = "db".into();
        let mut arrow = Element::new("arrow", 0.0, 0.0);
        arrow.id = "rel".into();
        arrow.bindings = Some(Bindings {
            start_id: Some("users".into()),
            start_anchor: Some(Anchor::Row(2)),
            end_id: Some("db".into()),
            ..Default::default()
        });
        let mut doc = Document {
            elements: vec![table, target, arrow],
            ..Document::default()
        };
        doc.validate().unwrap();
        update_erd(
            &mut doc,
            "users",
            "Accounts",
            &[field("org", "organization"), field("id", "id")],
        )
        .unwrap();
        assert_eq!(
            doc.elements[2].bindings.as_ref().unwrap().start_anchor,
            Some(Anchor::Row(1))
        );
        assert_eq!(
            doc.elements[0].table.as_ref().unwrap().rows[0],
            ["Accounts"]
        );
        let before = doc.clone();
        assert!(
            update_erd(&mut doc, "users", "Accounts", &[field("id", "id")])
                .unwrap_err()
                .contains("relationship")
        );
        assert_eq!(
            before, doc,
            "a failed edit must not change any connector or table"
        );
        assert!(erd("Bad", &[field("x", "one"), field("x", "two")], 0.0, 0.0).is_err());
    }

    #[test]
    fn lane_adoption_release_and_carry_preserve_existing_relationships() {
        let mut a = lane(320.0, 75.0, LaneOrientation::Horizontal, "Sales");
        a.id = "a".into();
        let mut b = lane(320.0, 225.0, LaneOrientation::Horizontal, "Ops");
        b.id = "b".into();
        let mut node = Element::new("database", 300.0, 70.0);
        node.id = "node".into();
        let mut link = Element::new("arrow", 300.0, 75.0);
        link.id = "link".into();
        let mut doc = Document {
            elements: vec![a, b, node, link],
            ..Document::default()
        };
        adopt(&mut doc, &["node".into(), "link".into()]);
        assert_eq!(doc.elements[2].parent.as_deref(), Some("a"));
        assert_eq!(doc.elements[3].parent, None);
        doc.elements[2].y += 150.0;
        adopt(&mut doc, &["node".into()]);
        assert_eq!(doc.elements[2].parent.as_deref(), Some("b"));
        let before = doc.clone();
        doc.elements[1].x += 50.0;
        carry_moved_lanes(&before, &mut doc, &["b".into()]).unwrap();
        assert_eq!(doc.elements[2].x, before.elements[2].x + 50.0);
        doc.elements[2].x = 2000.0;
        adopt(&mut doc, &["node".into()]);
        assert_eq!(doc.elements[2].parent, None);
        let vertical = lane(0.0, 0.0, LaneOrientation::Vertical, "Team");
        assert_eq!([vertical.w, vertical.h], [200.0, 480.0]);
    }

    #[test]
    fn human_editor_preserves_row_ids_on_reorder_and_rename() {
        let e = erd(
            "Users",
            &[field("one", "one"), field("two", "two")],
            0.0,
            0.0,
        )
        .unwrap();
        assert!(editor_text(&e).unwrap().contains("#1 one | uuid | PK"));
        let (_, fields) =
            parse_editor(&e, "Users\n#2 two | uuid | FK\n#1 one | text | PK").unwrap();
        assert_eq!(
            fields.iter().map(|f| f.id.as_str()).collect::<Vec<_>>(),
            ["two", "one"]
        );
        let (_, fields) =
            parse_editor(&e, "Users\n#1 renamed | text | PK\n#2 two | uuid | FK").unwrap();
        assert_eq!(
            fields.iter().map(|f| f.id.as_str()).collect::<Vec<_>>(),
            ["one", "two"]
        );
        let e = erd(
            "T",
            &[
                Field {
                    id: "a".into(),
                    name: "value".into(),
                    field_type: "text".into(),
                    key: "".into(),
                },
                Field {
                    id: "b".into(),
                    name: "value".into(),
                    field_type: "uuid".into(),
                    key: "FK".into(),
                },
            ],
            0.0,
            0.0,
        )
        .unwrap();
        let (_, fields) = parse_editor(&e, "T\n#2 value | uuid | FK\n#1 value | text | ").unwrap();
        assert_eq!(
            fields.iter().map(|f| f.id.as_str()).collect::<Vec<_>>(),
            ["b", "a"]
        );
        let (_, fields) =
            parse_editor(&e, "T\n#2 value | uuid | FK\n#1 value | integer | ").unwrap();
        assert_eq!(
            fields.iter().map(|f| f.id.as_str()).collect::<Vec<_>>(),
            ["b", "a"]
        );
    }

    #[test]
    fn human_editor_markers_prevent_bulk_rename_guessing_and_retarget_on_replacement() {
        let mut table = erd(
            "Users",
            &[field("old_a", "alpha"), field("old_b", "beta")],
            0.0,
            0.0,
        )
        .unwrap();
        table.id = "users".into();
        let (title, fields) = parse_editor(
            &table,
            "Users\n#2 new_beta | text | FK\n#1 new_alpha | text | PK",
        )
        .unwrap();
        assert_eq!(
            fields.iter().map(|f| f.id.as_str()).collect::<Vec<_>>(),
            ["old_b", "old_a"]
        );
        assert_eq!(title, "Users");
        assert!(
            parse_editor(&table, "Users\nnew_beta | text | FK\nnew_alpha | text | PK")
                .unwrap_err()
                .contains("#number")
        );
        assert!(
            parse_editor(&table, "Users\n#1 a | text\n#1 b | text")
                .unwrap_err()
                .contains("repeated")
        );
        assert!(
            parse_editor(&table, "Users\n#3 a | text")
                .unwrap_err()
                .contains("unknown")
        );
        let mut other = Element::new("rect", 500.0, 0.0);
        other.id = "other".into();
        let mut arrow = Element::new("arrow", 0.0, 0.0);
        arrow.id = "rel".into();
        arrow.bindings = Some(Bindings {
            start_id: Some("users".into()),
            start_anchor: Some(Anchor::Row(1)),
            end_id: Some("other".into()),
            ..Default::default()
        });
        let mut doc = Document {
            elements: vec![table.clone(), other, arrow],
            ..Document::default()
        };
        let before = doc.clone();
        // A replacement is a *new* field, never an implicit rename of the deleted row.
        let (title, fields) = parse_editor(
            &table,
            "Users\n+ unrelated | text | FK\n#2 beta | uuid | PK",
        )
        .unwrap();
        assert!(fields[0].id.is_empty());
        assert!(
            update_erd(&mut doc, "users", &title, &fields)
                .unwrap_err()
                .contains("relationship")
        );
        assert_eq!(doc, before);
        let (title, fields) = parse_editor(
            &table,
            "Users\n#2 renamed_beta | text | FK\n#1 renamed_alpha | text | PK\n+ created | text |",
        )
        .unwrap();
        update_erd(&mut doc, "users", &title, &fields).unwrap();
        assert_eq!(
            doc.elements[2].bindings.as_ref().unwrap().start_anchor,
            Some(Anchor::Row(2))
        );
        assert_ne!(doc.elements[0].table.as_ref().unwrap().row_ids[3], "old_a");
    }

    #[test]
    fn multiline_title_cannot_be_interpreted_as_a_field() {
        let table = erd(
            "Users\n+ not_a_field | text",
            &[field("id", "id")],
            0.0,
            0.0,
        )
        .unwrap();
        let text = editor_text(&table).unwrap();
        let (title, fields) = parse_editor(&table, &text).unwrap();
        assert_eq!(title, "Users\n+ not_a_field | text");
        assert_eq!(fields.len(), 1);
        assert_eq!(fields[0].id, "id");
    }
}
