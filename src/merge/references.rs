//! Every field of an element that holds an id: another element's id, or a name in the same space
//! (a group). Merging and pasting rewrite these together, so this list is the one place to extend.
use std::collections::HashMap;

use crate::scene::Element;

/// A field that holds an id.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Field {
    /// The element this one is attached to.
    Parent,
    /// A group name. Group names share the id space with element ids.
    Group,
    BindingStart,
    BindingEnd,
    /// The table a linked chart reads, named by a line of its source.
    ChartTable,
    /// The component master an instance comes from.
    ComponentMaster,
    /// The named style the element's style was resolved from.
    StyleRef,
}

impl Field {
    pub const ALL: [Field; 7] = [
        Field::Parent,
        Field::Group,
        Field::BindingStart,
        Field::BindingEnd,
        Field::ChartTable,
        Field::ComponentMaster,
        Field::StyleRef,
    ];

    /// The JSON path of the field inside an element (arrays and map keys left out).
    pub fn path(self) -> &'static str {
        match self {
            Field::Parent => "parent",
            Field::Group => "group",
            Field::BindingStart => "bindings.start_id",
            Field::BindingEnd => "bindings.end_id",
            Field::ChartTable => "chart.text",
            Field::ComponentMaster => "component.master_id",
            Field::StyleRef => "style_ref",
        }
    }

    /// Whether the target is an element of the same drawing, so a missing target is a dangling reference.
    pub fn targets_element(self) -> bool {
        matches!(
            self,
            Field::Parent | Field::BindingStart | Field::BindingEnd | Field::ChartTable
        )
    }
}

/// The id-bearing fields of an element and the ids they hold.
pub fn references(e: &Element) -> Vec<(Field, String)> {
    let mut out = Vec::new();
    if let Some(p) = &e.parent {
        out.push((Field::Parent, p.clone()));
    }
    if let Some(g) = &e.group {
        out.push((Field::Group, g.clone()));
    }
    if let Some(b) = &e.bindings {
        if let Some(id) = &b.start_id {
            out.push((Field::BindingStart, id.clone()));
        }
        if let Some(id) = &b.end_id {
            out.push((Field::BindingEnd, id.clone()));
        }
    }
    if let Some(table) = crate::chart_source::linked_table(e) {
        out.push((Field::ChartTable, table));
    }
    if let Some(c) = &e.component {
        out.push((Field::ComponentMaster, c.master_id.clone()));
    }
    if let Some(s) = &e.style_ref {
        out.push((Field::StyleRef, s.clone()));
    }
    out
}

/// Old id to new id, per id space.
#[derive(Clone, Debug, Default)]
pub struct IdMap {
    pub elements: HashMap<String, String>,
    pub groups: HashMap<String, String>,
    pub masters: HashMap<String, String>,
    pub styles: HashMap<String, String>,
}

/// Rewrites every id-bearing field of each element that the map names. Ids not in the map are kept.
pub fn remap_ids(elements: &mut [Element], map: &IdMap) {
    for e in elements {
        remap_one(e, map);
    }
}

fn swap(slot: &mut Option<String>, map: &HashMap<String, String>) {
    if let Some(new) = slot.as_ref().and_then(|old| map.get(old)) {
        *slot = Some(new.clone());
    }
}

pub fn remap_one(e: &mut Element, map: &IdMap) {
    swap(&mut e.parent, &map.elements);
    swap(&mut e.group, &map.groups);
    if let Some(b) = e.bindings.as_mut() {
        swap(&mut b.start_id, &map.elements);
        swap(&mut b.end_id, &map.elements);
    }
    if let Some(table) = crate::chart_source::linked_table(e)
        && let Some(new) = map.elements.get(&table)
        && let Some(data) = e.chart.as_mut()
    {
        data.text = crate::chart_source::relink(&data.text, new);
    }
    if let Some(c) = e.component.as_mut()
        && let Some(new) = map.masters.get(&c.master_id)
    {
        c.master_id = new.clone();
    }
    swap(&mut e.style_ref, &map.styles);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::ComponentLink;
    use crate::scene::{Bindings, ChartData};
    use serde_json::Value;
    use std::collections::{BTreeMap, BTreeSet};

    /// Every string leaf of a JSON value, by path: arrays add "[]", the params map keys become "*".
    fn string_leaves(value: &Value, path: &str, out: &mut Vec<(String, String)>) {
        match value {
            Value::String(s) => out.push((path.to_string(), s.clone())),
            Value::Array(items) => {
                for item in items {
                    string_leaves(item, &format!("{path}[]"), out);
                }
            }
            Value::Object(map) => {
                for (key, child) in map {
                    let key = if path == "component.params" {
                        "*"
                    } else {
                        key.as_str()
                    };
                    let next = if path.is_empty() {
                        key.to_string()
                    } else {
                        format!("{path}.{key}")
                    };
                    string_leaves(child, &next, out);
                }
            }
            _ => {}
        }
    }

    /// The string fields of a fully populated element that hold text, not ids. An id-bearing string
    /// field must be a Field above; any other new string field fails the test until it is listed here.
    const TEXT_PATHS: &[&str] = &[
        "kind",
        "label",
        "style.stroke",
        "style.fill",
        "style.fill_style",
        "style.dash",
        "style.route",
        "style.arrow_start",
        "style.arrow_end",
        "style.font",
        "style.align",
        "style.text_color",
        "style.flow.look",
        "style.flow.direction",
        "style.flow.color",
        "style.flow.end_color",
        "style.flow.scenes[]",
        "style.effect.kind",
        "style.effect.trigger",
        "style.effect.color",
        "style.effect.end_color",
        "style.effect.scenes[]",
        "connector.start_label",
        "connector.end_label",
        "connector.relation",
        "bindings.start_anchor.mark",
        "bindings.end_anchor.mark",
        "bindings.start_port",
        "bindings.end_port",
        "id",
        "scene.transition",
        "scene.notes",
        "scene.narration",
        "brush",
        "hand",
        "d",
        "author",
        "stage",
        "image.asset",
        "image.obscure[].kind",
        "image.alt",
        "image.source.format",
        "image.source.text",
        "image.colors[].from",
        "image.colors[].to",
        "image.colors[].name",
        "code.text",
        "code.lang",
        "code.title",
        "code.link",
        "code.theme",
        "table.rows[][]",
        "table.row_ids[]",
        "markdown.text",
        "lane.orientation",
        "source.format",
        "source.text",
        "timeline.text",
        "diagram.lang",
        "diagram.direction",
        "diagram.text",
        "shape.parts[].d",
        "shape.parts[].paint",
        "shape.parts[].dash",
        "shape.parts[].fill_rule",
        "shape.label_at",
        "uml_class.name",
        "uml_class.kind",
        "uml_class.stereotypes[]",
        "uml_class.attributes[].id",
        "uml_class.attributes[].text",
        "uml_class.operations[].id",
        "uml_class.operations[].text",
        "uml_class.literals[].id",
        "uml_class.literals[].text",
        "uml_sequence.text",
        "stencil.pack",
        "stencil.id",
        "stencil.version",
        "ports[].name",
        "component.template_id",
        "component.params.*",
        "component.overrides.label",
        "component.overrides.stroke",
        "component.overrides.fill",
        "component.overrides.text_color",
        "palette.stamp",
        "palette.fill",
        "palette.stroke",
        "link.kind",
        "link.url",
        "link.path",
        "link.label",
        "palette.text",
    ];

    #[test]
    fn every_id_bearing_string_field_of_an_element_is_covered() {
        let populated: Value = serde_json::from_str(
            r##"{
            "id": "e1", "kind": "arrow", "x": 1.0, "y": 2.0, "w": 3.0, "h": 4.0,
            "label": "text", "points": [[0.0, 0.0], [1.0, 1.0]],
            "bindings": {"start_id": "P-start", "end_id": "P-end",
                "start_anchor": {"at": [0.5, 0.5]}, "end_anchor": {"mark": "m1"},
                "start_port": "north", "end_port": "south"},
            "connector": {"relation": "generalization", "start_label": "1", "end_label": "0..*"},
            "rotation": 1.0, "group": "P-group", "parent": "P-parent", "pin": true,
            "locked": true, "hidden": true, "author": "ai", "stage": "colour",
            "scene": {"order": 1, "hold": 1.0, "speed": 1.0, "transition": "cut",
                "show_for": 2.0, "notes": "n", "narration": "spoken"},
            "brush": "pencil", "hand": "sketch", "smooth": true, "closed": true, "d": "M0 0",
            "pressure": [0.5], "time_ms": [1], "tilt": [[0.0, 0.0]],
            "image": {"asset": "sha256-x.png", "natural": [1.0, 1.0], "crop": [0.0, 0.0, 1.0, 1.0],
                "redact": [[0.0, 0.0, 1.0, 1.0]],
                "obscure": [{"rect": [0.0, 0.0, 1.0, 1.0], "kind": "blur", "strength": 0.015}],
                "alt": "a", "source": {"format": "mermaid", "text": "t"},
                "spotlight": [0.0, 0.0, 1.0, 1.0], "trace": {"opacity": 0.5, "locked": true},
                "colors": [{"from": "#000000", "to": "#ffffff", "name": "ink"}]},
            "code": {"text": "x", "lang": "rust", "title": "t", "line_numbers": false,
                "start_line": 2, "highlight": [1], "link": "a.rs:1-2", "theme": "dark"},
            "table": {"rows": [["a"]], "header": false, "row_ids": ["r1"]},
            "markdown": {"text": "m", "plain": true}, "lane": {"orientation": "vertical"},
            "source": {"format": "sql", "text": "s"}, "timeline": {"text": "tl"},
            "chart": {"text": "chart bar\ndata_from P-table\n"},
            "diagram": {"lang": "mermaid", "text": "flowchart LR\n  A --> B",
                "placed": {"A": [0.25, 0.75]}, "direction": "right"},
            "component": {"master_id": "P-master", "template_id": "t1", "root": true,
                "params": {"size": "L"}, "overrides": {"label": "o", "stroke": "#000000",
                "fill": "#ffffff", "text_color": "#111111", "position": [1.0, 1.0]}},
            "style": {"stroke": "#000000", "fill": "#ffffff", "stroke_width": 1.0,
                "corner_radius": 1.0, "roughness": 0.0, "opacity": 0.5, "fill_style": "hatch",
                "fill_angle": 1.0, "dash": "dashed", "route": "elbow", "arrow_start": "dot",
                "arrow_end": "arrow", "arrow_size": 1.0, "font": "hand", "font_size": 12.0,
                "align": "left", "text_color": "#222222",
                "flow": {"look": "comet", "speed": 90.0, "spacing": 36.0,
                    "direction": "both", "color": "#333333", "size": 2.2,
                    "scenes": ["s1"], "delay": 0.5}},
            "style_ref": "P-style",
            "palette": {"stamp": "s", "fill": "f", "stroke": "k", "text": "t"}
}"##,
        )
        .expect("the fixture is JSON");
        let element: Element =
            serde_json::from_value(populated.clone()).expect("the fixture parses");
        let mut leaves = Vec::new();
        string_leaves(&populated, "", &mut leaves);
        let ref_paths: BTreeSet<&str> = Field::ALL.iter().map(|f| f.path()).collect();
        let text: BTreeSet<&str> = TEXT_PATHS.iter().copied().collect();
        let mut seen_refs = BTreeMap::new();
        for (path, value) in &leaves {
            if ref_paths.contains(path.as_str()) {
                seen_refs.insert(path.clone(), value.clone());
            } else {
                assert!(
                    text.contains(path.as_str()),
                    "string field {path} = {value:?} holds no id as far as merge knows: list it in references.rs or in TEXT_PATHS"
                );
            }
        }
        let refs = references(&element);
        for field in Field::ALL {
            let found = refs.iter().find(|(f, _)| *f == field);
            assert!(found.is_some(), "references() misses {}", field.path());
            if field != Field::ChartTable {
                assert_eq!(
                    seen_refs.get(field.path()),
                    found.map(|(_, v)| v),
                    "{}",
                    field.path()
                );
            }
        }
    }

    #[test]
    fn remap_rewrites_every_reference_and_keeps_the_rest() {
        let mut arrow = Element::new("arrow", 0.0, 0.0);
        arrow.id = "arrow-1".into();
        arrow.bindings = Some(Bindings {
            start_id: Some("rect-12".into()),
            end_id: Some("other".into()),
            ..Bindings::default()
        });
        arrow.group = Some("g".into());
        arrow.component = Some(ComponentLink {
            master_id: "m1".into(),
            template_id: "root".into(),
            root: false,
            params: BTreeMap::new(),
            last_derived: None,
            overrides: None,
        });
        arrow.style_ref = Some("s1".into());
        let mut chart = Element::new("chart", 0.0, 0.0);
        chart.id = "chart-1".into();
        chart.chart = Some(ChartData {
            text: "chart bar\ndata_from rect-12\n".into(),
            reveal: None,
        });
        let mut elements = vec![arrow, chart];
        let mut map = IdMap::default();
        map.elements.insert("rect-12".into(), "rect-12-2".into());
        map.groups.insert("g".into(), "g-2".into());
        map.masters.insert("m1".into(), "m1-2".into());
        map.styles.insert("s1".into(), "s1-2".into());
        remap_ids(&mut elements, &map);
        let arrow = &elements[0];
        let bindings = arrow.bindings.as_ref().unwrap();
        assert_eq!(bindings.start_id.as_deref(), Some("rect-12-2"));
        assert_eq!(bindings.end_id.as_deref(), Some("other"));
        assert_eq!(arrow.group.as_deref(), Some("g-2"));
        assert_eq!(arrow.component.as_ref().unwrap().master_id, "m1-2");
        assert_eq!(arrow.style_ref.as_deref(), Some("s1-2"));
        assert!(
            elements[1]
                .chart
                .as_ref()
                .unwrap()
                .text
                .contains("data_from rect-12-2")
        );
    }
}
