//! Best-effort serialization of selected editable nodes and bound edges.
use crate::scene::{Arrowhead, Dash, Element};
use std::collections::HashMap;

fn label(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('|', "&#124;")
        .replace('\n', "<br/>")
}
fn ident(s: &str) -> String {
    let v: String = s
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if v.is_empty() { "field".into() } else { v }
}
pub fn convert(elements: &[Element]) -> String {
    let tables = elements
        .iter()
        .filter(|e| e.kind == "table" && e.table.is_some())
        .count();
    let shapes = elements
        .iter()
        .filter(|e| {
            matches!(
                e.kind.as_str(),
                "rect" | "ellipse" | "diamond" | "sticky" | "table"
            ) && e.label.is_some()
        })
        .count();
    if tables > 0 && tables >= shapes {
        er(elements)
    } else {
        flow(elements)
    }
}
fn flow(elements: &[Element]) -> String {
    let mut out = String::from("flowchart TD\n");
    let mut ids = HashMap::new();
    for e in elements {
        if !matches!(
            e.kind.as_str(),
            "rect" | "ellipse" | "diamond" | "sticky" | "table"
        ) {
            continue;
        }
        let name = e.label.as_deref().or_else(|| {
            e.table
                .as_ref()
                .and_then(|t| t.rows.first()?.first().map(String::as_str))
        });
        let Some(name) = name else {
            continue;
        };
        let id = format!("n{}", ids.len());
        let shape = match e.kind.as_str() {
            "ellipse" => format!("([\"{}\"])", label(name)),
            "diamond" => format!("{{\"{}\"}}", label(name)),
            _ => format!("[\"{}\"]", label(name)),
        };
        out.push_str(&format!("    {id}{shape}\n"));
        ids.insert(e.id.as_str(), id);
    }
    for e in elements.iter().filter(|e| e.kind == "arrow") {
        let Some(b) = &e.bindings else {
            continue;
        };
        let (Some(a), Some(z)) = (
            b.start_id.as_deref().and_then(|id| ids.get(id)),
            b.end_id.as_deref().and_then(|id| ids.get(id)),
        ) else {
            continue;
        };
        let end = e.style.arrow_end.unwrap_or(Arrowhead::Arrow);
        let arrow = match (e.style.dash, end) {
            (Dash::Solid, Arrowhead::None) => "---",
            (Dash::Solid, _) => "-->",
            (_, Arrowhead::None) => "-.-",
            (_, _) => "-.->",
        };
        if let Some(l) = e.label.as_deref().filter(|l| !l.is_empty()) {
            out.push_str(&format!("    {a} {arrow}|\"{}\"| {z}\n", label(l)));
        } else {
            out.push_str(&format!("    {a} {arrow} {z}\n"));
        }
    }
    out
}
fn er(elements: &[Element]) -> String {
    let mut out = String::from("erDiagram\n");
    let mut ids = HashMap::new();
    for e in elements.iter().filter(|e| e.kind == "table") {
        let Some(t) = &e.table else {
            continue;
        };
        let Some(name) = t.rows.first().and_then(|r| r.first()) else {
            continue;
        };
        let id = format!("n{}", ids.len());
        ids.insert(e.id.as_str(), id.clone());
        out.push_str(&format!("    {id}[\"{}\"] {{\n", label(name)));
        for row in t.rows.iter().skip(1) {
            let Some(name) = row.first() else {
                continue;
            };
            let second = row.get(1).map(String::as_str).unwrap_or("");
            let second_is_keys = !second.is_empty()
                && second
                    .split_whitespace()
                    .all(|k| matches!(k, "PK" | "FK" | "UQ"));
            let kind = if second.is_empty() || second_is_keys {
                "string"
            } else {
                second
            };
            let keys =
                row.get(2)
                    .map(String::as_str)
                    .unwrap_or(if second_is_keys { second } else { "" });
            let keys: Vec<_> = keys
                .split_whitespace()
                .filter(|k| matches!(*k, "PK" | "FK" | "UQ"))
                .collect();
            out.push_str(&format!(
                "        {} {} {}\n",
                ident(kind),
                ident(name),
                keys.join(",")
            ));
        }
        out.push_str("    }\n");
    }
    for e in elements.iter().filter(|e| e.kind == "arrow") {
        let Some(b) = &e.bindings else {
            continue;
        };
        let (Some(a), Some(z)) = (
            b.start_id.as_deref().and_then(|id| ids.get(id)),
            b.end_id.as_deref().and_then(|id| ids.get(id)),
        ) else {
            continue;
        };
        let start = match e.style.arrow_start {
            Some(Arrowhead::ZeroOrOne) => "|o",
            Some(Arrowhead::ZeroOrMany | Arrowhead::Many) => "}o",
            Some(Arrowhead::OneOrMany) => "}|",
            _ => "||",
        };
        let end = match e.style.arrow_end {
            Some(Arrowhead::ZeroOrOne) => "o|",
            Some(Arrowhead::ZeroOrMany | Arrowhead::Many) => "o{",
            Some(Arrowhead::OneOrMany) => "|{",
            _ => "||",
        };
        let dash = if e.style.dash == Dash::Solid {
            "--"
        } else {
            ".."
        };
        out.push_str(&format!(
            "    {a} {start}{dash}{end} {z} : \"{}\"\n",
            label(e.label.as_deref().unwrap_or("relates"))
        ));
    }
    out
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::import::{self, Format, Options};
    #[test]
    fn roundtrip_flow_and_er() {
        for source in [
            "flowchart LR\nA[\"Client\"] -->|\"calls\"| B{\"Ready?\"}",
            "erDiagram\nCUSTOMER ||--o{ ORDER : places\nCUSTOMER {\n string id PK\n}\nORDER {\n string customer_id FK\n}",
        ] {
            let first = import::import(Format::Mermaid, source, &Options::default()).unwrap();
            let converted = convert(&first.elements);
            let second = import::import(Format::Mermaid, &converted, &Options::default())
                .unwrap_or_else(|e| panic!("{e}: {converted}"));
            assert!(
                second.elements.iter().any(|e| e.kind == "arrow"),
                "{converted}"
            );
            assert!(
                second.elements.iter().any(|e| e
                    .label
                    .as_deref()
                    .is_some_and(|l| l.contains("calls") || l.contains("places"))),
                "{converted}"
            );
        }
    }

    #[test]
    fn er_round_trip_preserves_cardinality_at_both_ends() {
        let first = import::import(
            Format::Mermaid,
            "erDiagram\nA |o--|{ B : has\nB }o..o| C : maybe\nC ||--|| D : only",
            &Options::default(),
        )
        .unwrap();
        let ends = |elements: &[Element]| {
            elements
                .iter()
                .filter(|e| e.kind == "arrow")
                .map(|e| (e.style.arrow_start, e.style.arrow_end, e.style.dash))
                .collect::<Vec<_>>()
        };
        let converted = convert(&first.elements);
        let second = import::import(Format::Mermaid, &converted, &Options::default()).unwrap();
        assert_eq!(ends(&first.elements), ends(&second.elements), "{converted}");
    }
}
