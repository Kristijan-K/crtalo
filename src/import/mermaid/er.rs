//! Entity relationship diagrams.
use super::super::graph::{Direction, Edge, Graph, MAX_ROWS, Node, Role, Shape};
use super::super::text::{plain, unquote};
use super::{Quiet, Sheet, Source, commas};
use crate::scene::{Arrowhead, Dash};
use std::collections::HashMap;

/// One column of an entity or table.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Column {
    pub name: String,
    pub kind: String,
    pub primary: bool,
    pub foreign: bool,
    pub unique: bool,
}

impl Column {
    fn key(&self) -> String {
        let mut keys = Vec::new();
        for (on, name) in [
            (self.primary, "PK"),
            (self.foreign, "FK"),
            (self.unique && !self.primary, "UQ"),
        ] {
            if on {
                keys.push(name);
            }
        }
        keys.join(" ")
    }
}

/// A table node: its name, then a row per column.
pub fn entity(name: &str, columns: &[Column]) -> Node {
    let keyed = columns.iter().any(|c| !c.key().is_empty());
    let typed = columns.iter().any(|c| !c.kind.is_empty());
    let cells = |name: String, kind: String, key: String| {
        let mut row = vec![name];
        if typed {
            row.push(kind);
        }
        if keyed {
            row.push(key);
        }
        row
    };
    // The title is one cell that spans the whole table, not a row of empty cells.
    let mut rows = vec![vec![name.to_owned()]];
    for c in columns.iter().take(MAX_ROWS) {
        rows.push(cells(c.name.clone(), c.kind.clone(), c.key()));
    }
    if columns.len() > MAX_ROWS {
        rows.push(cells(
            format!("… {} more", columns.len() - MAX_ROWS),
            String::new(),
            String::new(),
        ));
    }
    Node {
        label: name.to_owned(),
        shape: Shape::Table,
        role: Some(Role::Plain),
        rows,
        erd: true,
        ..Node::default()
    }
}

/// The row of a column in its table node.
pub fn row_of(columns: &[Column], name: &str) -> Option<usize> {
    let at = columns
        .iter()
        .position(|c| c.name.eq_ignore_ascii_case(name))?;
    (at < MAX_ROWS).then_some(at + 1)
}

pub fn parse(source: &Source) -> Graph {
    let mut g = Graph {
        title: source.title.clone(),
        direction: Direction::Right,
        undirected: true,
        ..Graph::default()
    };
    let mut ids: HashMap<String, usize> = HashMap::new();
    let mut columns: Vec<Vec<Column>> = Vec::new();
    let mut labels: Vec<String> = Vec::new();
    let mut sheet = Sheet::default();
    let mut open: Option<usize> = None;
    let mut quiet = Quiet::new();
    let mut skipped = 0;
    let mut name =
        |g: &mut Graph, columns: &mut Vec<Vec<Column>>, labels: &mut Vec<String>, text: &str| {
            let (id, class) = match text.split_once(":::") {
                Some((i, c)) => (i.trim(), Some(c.trim().to_owned())),
                None => (text.trim(), None),
            };
            let (id, label) = match id.find('[') {
                Some(at) if at > 0 => (
                    id[..at].trim(),
                    Some(plain(unquote(id[at + 1..].trim_end_matches(']')))),
                ),
                _ => (id, None),
            };
            let id = unquote(id);
            let plain_name = !id.is_empty() && id.len() < 200 && !id.contains(['{', '}', '|']);
            if !plain_name || (id.contains(char::is_whitespace) && !text.contains('"')) {
                return None;
            }
            let v = match ids.get(id) {
                Some(&v) => v,
                None => {
                    let v = g.node(Node::default())?;
                    ids.insert(id.to_owned(), v);
                    columns.push(vec![]);
                    labels.push(id.to_owned());
                    v
                }
            };
            if let Some(l) = label {
                labels[v] = l;
            }
            Some((v, class.map(|c| (id.to_owned(), c))))
        };
    for line in &source.body {
        let mut line = line.trim().trim_end_matches(';').trim();
        if let Some(v) = open {
            let closed = line.ends_with('}');
            line = line.trim_end_matches('}').trim();
            if let Some(c) = attribute(line)
                && columns[v].len() < 400
            {
                columns[v].push(c);
            }
            if closed {
                open = None;
            }
            continue;
        }
        if quiet.skips(line) {
            continue;
        }
        let word = line.split_whitespace().next().unwrap_or("");
        let rest = line[word.len()..].trim();
        match word {
            "title" if !rest.starts_with(['|', '}', 'o', '{']) => {
                g.title = Some(plain(unquote(rest)));
                continue;
            }
            "direction" => {
                if Direction::parse(rest) == Some(Direction::Left) {
                    g.direction = Direction::Left;
                }
                continue;
            }
            "classDef" => {
                sheet.define(rest);
                continue;
            }
            "class" => {
                sheet.assign(rest);
                continue;
            }
            "style" => {
                sheet.style(rest);
                continue;
            }
            _ => {}
        }
        if let Some(r) = relation(line) {
            let a = name(&mut g, &mut columns, &mut labels, r.left);
            let b = name(&mut g, &mut columns, &mut labels, r.right);
            if let (Some((from, _)), Some((to, _))) = (a, b) {
                g.edge(Edge {
                    from,
                    to,
                    label: r.label,
                    start: Some(r.start),
                    end: Some(r.end),
                    dash: r.dash,
                    span: 1,
                    ..Edge::default()
                });
                continue;
            }
            skipped += 1;
            continue;
        }
        let (head, body) = match line.find('{') {
            Some(at) => (line[..at].trim(), Some(line[at + 1..].trim())),
            None => (line, None),
        };
        match name(&mut g, &mut columns, &mut labels, head) {
            Some((v, class)) => {
                if let Some((id, class)) = class {
                    sheet.add(&id, &class);
                }
                match body {
                    Some(b) if b.ends_with('}') => {
                        for part in commas(&b[..b.len() - 1]) {
                            columns[v].extend(attribute(part));
                        }
                    }
                    Some(b) => {
                        columns[v].extend(attribute(b));
                        open = Some(v);
                    }
                    None => {}
                }
            }
            None => skipped += 1,
        }
    }
    for (v, (columns, label)) in columns.iter().zip(&labels).enumerate() {
        g.nodes[v] = entity(label, columns);
    }
    for (id, &v) in &ids {
        g.nodes[v].id = id.clone();
        g.nodes[v].paint = sheet.get(id);
    }
    // A foreign key named after the entity it points at ties its row to that entity's key.
    for e in &mut g.edges {
        let tie = |child: usize, parent: usize| {
            let target = simple(&labels[parent]);
            let target = target.trim_end_matches('s');
            let at = columns[child].iter().position(|c| {
                let n = simple(&c.name);
                c.foreign
                    && !target.is_empty()
                    && (n == target
                        || n.strip_suffix("id")
                            .is_some_and(|n| n == target || n.trim_end_matches('s') == target))
            })?;
            // The parent's key is bound when it has one; the child's foreign key binds regardless.
            let key = columns[parent]
                .iter()
                .position(|c| c.primary)
                .filter(|&key| key < MAX_ROWS)
                .map(|key| key + 1);
            (at < MAX_ROWS).then_some((at + 1, key))
        };
        if e.from == e.to {
            continue;
        }
        if let Some((child, parent)) = tie(e.to, e.from) {
            (e.to_row, e.from_row) = (Some(child), parent);
        } else if let Some((child, parent)) = tie(e.from, e.to) {
            (e.from_row, e.to_row) = (Some(child), parent);
        }
    }
    if skipped > 0 {
        g.warn(format!(
            "{skipped} line{} could not be read",
            if skipped == 1 { "" } else { "s" }
        ));
    }
    g
}

fn simple(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

struct Relation<'a> {
    left: &'a str,
    right: &'a str,
    start: Arrowhead,
    end: Arrowhead,
    dash: Dash,
    label: Option<String>,
}

/// `A ||--o{ B : label`, or the same in words: `A one to zero or more B : label`.
fn relation(line: &str) -> Option<Relation<'_>> {
    let mut quoted = false;
    let mut line_at = None;
    for (i, c) in line.char_indices() {
        match c {
            '"' => quoted = !quoted,
            '-' | '.'
                if !quoted && (line[i..].starts_with("--") || line[i..].starts_with("..")) =>
            {
                let before = line[..i].trim_end();
                let after = line[i + 2..].trim_start();
                if ends_card(before).is_some() && starts_card(after).is_some() {
                    line_at = Some(i);
                    break;
                }
            }
            _ => {}
        }
    }
    if let Some(i) = line_at {
        let before = line[..i].trim_end();
        let after = line[i + 2..].trim_start();
        let start = ends_card(before)?;
        let end = starts_card(after)?;
        let (right, label) = labelled(&after[2..]);
        return Some(Relation {
            left: before[..before.len() - 2].trim(),
            right,
            start,
            end,
            dash: if line[i..].starts_with("..") {
                Dash::Dashed
            } else {
                Dash::Solid
            },
            label,
        });
    }
    let (body, label) = labelled(line);
    let (left, right, dash) = match body.split_once(" optionally to ") {
        Some((l, r)) => (l, r, Dash::Dashed),
        None => {
            let (l, r) = body.split_once(" to ")?;
            (l, r, Dash::Solid)
        }
    };
    let words = [
        ("only one", Arrowhead::ExactlyOne),
        ("one or zero", Arrowhead::ZeroOrOne),
        ("zero or one", Arrowhead::ZeroOrOne),
        ("one or more", Arrowhead::OneOrMany),
        ("one or many", Arrowhead::OneOrMany),
        ("zero or more", Arrowhead::ZeroOrMany),
        ("zero or many", Arrowhead::ZeroOrMany),
        ("many(0)", Arrowhead::ZeroOrMany),
        ("many(1)", Arrowhead::OneOrMany),
        ("many", Arrowhead::Many),
        ("one", Arrowhead::ExactlyOne),
        ("0+", Arrowhead::ZeroOrMany),
        ("1+", Arrowhead::OneOrMany),
        ("1", Arrowhead::ExactlyOne),
    ];
    let (l, start) = words
        .iter()
        .find_map(|(w, h)| Some((left.strip_suffix(w)?.strip_suffix(' ')?, *h)))?;
    let (r, end) = words
        .iter()
        .find_map(|(w, h)| Some((right.strip_prefix(w)?.strip_prefix(' ')?, *h)))?;
    Some(Relation {
        left: l.trim(),
        right: r.trim(),
        start,
        end,
        dash,
        label,
    })
}

fn ends_card(s: &str) -> Option<Arrowhead> {
    if s.len() < 3 || !s.is_char_boundary(s.len() - 2) {
        return None;
    }
    match &s[s.len() - 2..] {
        "||" => Some(Arrowhead::ExactlyOne),
        "|o" => Some(Arrowhead::ZeroOrOne),
        "}o" => Some(Arrowhead::ZeroOrMany),
        "}|" => Some(Arrowhead::OneOrMany),
        _ => None,
    }
}

fn starts_card(s: &str) -> Option<Arrowhead> {
    match s.get(..2)? {
        "||" => Some(Arrowhead::ExactlyOne),
        "o|" => Some(Arrowhead::ZeroOrOne),
        "o{" => Some(Arrowhead::ZeroOrMany),
        "|{" => Some(Arrowhead::OneOrMany),
        _ => None,
    }
}

fn labelled(s: &str) -> (&str, Option<String>) {
    let mut quoted = false;
    for (i, c) in s.char_indices() {
        match c {
            '"' => quoted = !quoted,
            ':' if !quoted && !s[i + 1..].starts_with(':') && !s[..i].ends_with(':') => {
                let label = plain(unquote(&s[i + 1..]));
                return (s[..i].trim(), Some(label).filter(|l| !l.is_empty()));
            }
            _ => {}
        }
    }
    (s.trim(), None)
}

/// `type name PK, FK "comment"`
fn attribute(line: &str) -> Option<Column> {
    let line = line.split('"').next().unwrap_or("").trim();
    let mut words = line.split_whitespace();
    let kind = words.next()?;
    let name = words.next()?;
    let mut c = Column {
        name: name.trim_end_matches(',').to_owned(),
        kind: kind.to_owned(),
        ..Column::default()
    };
    for word in words.flat_map(|w| w.split(',')) {
        match word.trim().to_ascii_uppercase().as_str() {
            "PK" => c.primary = true,
            "FK" => c.foreign = true,
            "UK" | "UQ" => c.unique = true,
            _ => {}
        }
    }
    Some(c)
}

#[cfg(test)]
mod tests {
    use super::super::open;
    use super::*;

    fn read(text: &str) -> Graph {
        parse(&open(text).unwrap())
    }

    #[test]
    fn entity_fields_get_stable_ids_and_relationships_bind_to_their_keys() {
        use crate::scene::{Anchor, Document, Hand};
        let canvas = super::super::import(
            "erDiagram\nCUSTOMER ||--o{ ORDER : places\nCUSTOMER {\n string id PK\n string name\n}\nORDER {\n int id PK\n string customer_id FK\n}",
            Hand::Clean,
        )
        .unwrap();
        let doc = Document {
            elements: canvas.elements,
            ..Document::default()
        };
        doc.validate().unwrap();
        let table = |title: &str| {
            doc.elements
                .iter()
                .find(|e| e.table.as_ref().is_some_and(|t| t.rows[0][0] == title))
                .unwrap()
        };
        let (customer, order) = (table("CUSTOMER"), table("ORDER"));
        let rows = customer.table.as_ref().unwrap();
        assert_eq!(rows.row_ids[0], crate::architecture::TITLE_ROW_ID);
        assert!(rows.row_ids[1..].iter().all(|id| id.starts_with("field_")));
        let arrow = doc.elements.iter().find(|e| e.kind == "arrow").unwrap();
        let b = arrow.bindings.as_ref().unwrap();
        assert_eq!(b.start_id.as_deref(), Some(customer.id.as_str()));
        assert_eq!(b.start_anchor, Some(Anchor::Row(1)), "the parent's key");
        assert_eq!(b.end_id.as_deref(), Some(order.id.as_str()));
        assert_eq!(
            b.end_anchor,
            Some(Anchor::Row(2)),
            "the child's foreign key"
        );
        assert_eq!(rows.rows[1][0], "id");
        assert_eq!(order.table.as_ref().unwrap().rows[2][0], "customer_id");

        // Without a key on the parent, the foreign key still binds to its row.
        let canvas = super::super::import(
            "erDiagram\nA ||--o{ B : has\nB {\n string a_id FK\n}\nA {\n string name\n}",
            Hand::Clean,
        )
        .unwrap();
        let arrow = canvas.elements.iter().find(|e| e.kind == "arrow").unwrap();
        let b = arrow.bindings.as_ref().unwrap();
        assert_eq!(b.end_anchor, Some(Anchor::Row(1)));
    }

    #[test]
    fn entities_attributes_and_cardinalities() {
        let g = read(
            "erDiagram\nCUSTOMER ||--o{ ORDER : places\nORDER ||--|{ LINE-ITEM : contains\nCUSTOMER }|..|{ DELIVERY-ADDRESS : uses\nCUSTOMER {\n string id PK \"the key\"\n string name\n}\nORDER {\n int id PK\n string customer_id FK\n}",
        );
        assert_eq!(g.nodes.len(), 4);
        assert_eq!(g.nodes[0].rows[1], ["id", "string", "PK"]);
        assert_eq!(
            (g.edges[0].start, g.edges[0].end),
            (Some(Arrowhead::ExactlyOne), Some(Arrowhead::ZeroOrMany))
        );
        assert_eq!(g.edges[0].label.as_deref(), Some("places"));
        assert_eq!((g.edges[0].from_row, g.edges[0].to_row), (Some(1), Some(2)));
        assert_eq!(g.edges[2].dash, Dash::Dashed);
        assert_eq!(g.nodes[2].label, "LINE-ITEM");
        assert!(g.warnings.is_empty());
    }

    #[test]
    fn aliases_quotes_and_words() {
        let g = read(
            "erDiagram\np[Person] {\n string name\n}\n\"Order Item\" }o--|| p : \"belongs to\"\nCAR 1 to zero or more DRIVER : allows",
        );
        assert_eq!(g.nodes[0].label, "Person");
        assert_eq!(g.nodes[1].label, "Order Item");
        assert_eq!(
            (g.edges[1].start, g.edges[1].end),
            (Some(Arrowhead::ExactlyOne), Some(Arrowhead::ZeroOrMany))
        );
        assert_eq!(g.nodes.len(), 4);
    }

    #[test]
    fn both_sides_and_word_syntax_keep_all_four_cardinalities() {
        let cases = [
            ("||", "||", Arrowhead::ExactlyOne),
            ("|o", "o|", Arrowhead::ZeroOrOne),
            ("}o", "o{", Arrowhead::ZeroOrMany),
            ("}|", "|{", Arrowhead::OneOrMany),
        ];
        for (left, right, expected) in cases {
            let g = read(&format!("erDiagram\nA {left}--{right} B : relates"));
            assert_eq!(g.edges.len(), 1, "{left} {right}");
            assert_eq!(
                (g.edges[0].start, g.edges[0].end),
                (Some(expected), Some(expected))
            );
        }
        let g = read(
            "erDiagram\nA zero or one to one or more B : has\nC one or zero optionally to many(0) D : has",
        );
        assert_eq!(
            (g.edges[0].start, g.edges[0].end),
            (Some(Arrowhead::ZeroOrOne), Some(Arrowhead::OneOrMany))
        );
        assert_eq!(
            (g.edges[1].start, g.edges[1].end, g.edges[1].dash),
            (
                Some(Arrowhead::ZeroOrOne),
                Some(Arrowhead::ZeroOrMany),
                Dash::Dashed
            )
        );
    }
}
