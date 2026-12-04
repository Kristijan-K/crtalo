//! SQL DDL to an editable ER graph. Parsing is deliberately bounded and does not execute SQL.
use super::build::{self, Canvas};
use super::graph::{Direction, Edge, Graph, MAX_NODES};
use super::mermaid::er::{self, Column};
use crate::scene::{Arrowhead, Hand};
use std::collections::HashMap;

#[derive(Default)]
struct Table {
    name: String,
    columns: Vec<Column>,
    keys: Vec<String>,
    foreign: Vec<Foreign>,
}
struct Foreign {
    columns: Vec<String>,
    target: String,
    targets: Vec<String>,
}

/// Lex SQL identifiers, strings, delimiters and comments without assuming a dialect.
fn lex(s: &str) -> Vec<String> {
    let mut chars = s.chars().peekable();
    let mut out = Vec::new();
    while let Some(c) = chars.next() {
        if out.len() >= 120_000 {
            break;
        }
        if c.is_whitespace() {
            continue;
        }
        if c == '-' && chars.peek() == Some(&'-') {
            chars.next();
            for x in chars.by_ref() {
                if x == '\n' {
                    break;
                }
            }
            continue;
        }
        if c == '/' && chars.peek() == Some(&'*') {
            chars.next();
            let mut prev = ' ';
            for x in chars.by_ref() {
                if prev == '*' && x == '/' {
                    break;
                }
                prev = x;
            }
            continue;
        }
        if matches!(c, '\'' | '"' | '`' | '[') {
            let end = if c == '[' { ']' } else { c };
            let mut word = String::new();
            while let Some(x) = chars.next() {
                if x == end {
                    if chars.peek() == Some(&end) {
                        chars.next();
                        word.push(end);
                        continue;
                    }
                    break;
                }
                if word.len() < 4_000 {
                    word.push(x);
                }
            }
            // String literals cannot be identifiers in DDL; keep one harmless token for defaults.
            out.push(if c == '\'' { format!("'{word}'") } else { word });
        } else if "(),.;".contains(c) {
            out.push(c.to_string());
        } else {
            let mut word = String::new();
            word.push(c);
            while let Some(&x) = chars.peek() {
                if x.is_whitespace() || "(),.;'\"`[]".contains(x) || x == '-' && word.is_empty() {
                    break;
                }
                chars.next();
                if word.len() < 4_000 {
                    word.push(x);
                }
            }
            out.push(word);
        }
    }
    out
}
fn eq(s: &str, word: &str) -> bool {
    s.eq_ignore_ascii_case(word)
}
fn at(tokens: &[String], i: usize, word: &str) -> bool {
    tokens.get(i).is_some_and(|s| eq(s, word))
}
fn find(tokens: &[String], word: &str) -> Option<usize> {
    tokens.iter().position(|s| eq(s, word))
}
fn name(tokens: &[String], i: &mut usize) -> Option<String> {
    let mut n = tokens.get(*i)?.clone();
    *i += 1;
    while at(tokens, *i, ".") {
        *i += 1;
        n.push('.');
        n.push_str(tokens.get(*i)?);
        *i += 1;
    }
    (!n.is_empty()).then_some(n)
}
fn list(tokens: &[String], start: usize) -> Vec<String> {
    if !at(tokens, start, "(") {
        return vec![];
    }
    tokens
        .iter()
        .skip(start + 1)
        .take_while(|t| t.as_str() != ")")
        .filter(|t| t.as_str() != ",")
        .take(200)
        .cloned()
        .collect()
}
fn parts(tokens: &[String]) -> Vec<&[String]> {
    let (mut depth, mut start) = (0_i32, 0);
    let mut out = Vec::new();
    for (i, t) in tokens.iter().enumerate() {
        match t.as_str() {
            "(" => depth += 1,
            ")" => depth -= 1,
            "," if depth == 0 => {
                out.push(&tokens[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(&tokens[start..]);
    out
}
fn foreign(tokens: &[String], implicit: Option<&str>) -> Option<Foreign> {
    let r = find(tokens, "references")?;
    let columns = implicit.map(|s| vec![s.to_owned()]).unwrap_or_else(|| {
        find(tokens, "foreign")
            .map(|i| list(tokens, i + 2))
            .unwrap_or_default()
    });
    let mut i = r + 1;
    let target = name(tokens, &mut i)?;
    let targets = list(tokens, i);
    (!columns.is_empty()).then_some(Foreign {
        columns,
        target,
        targets,
    })
}
fn definition(table: &mut Table, mut part: &[String]) {
    if part.is_empty() {
        return;
    }
    if at(part, 0, "constraint") && part.len() >= 3 {
        part = &part[2..];
    }
    if at(part, 0, "primary") && at(part, 1, "key") {
        table.keys.extend(list(part, 2));
        return;
    }
    if at(part, 0, "foreign") {
        if let Some(f) = foreign(part, None) {
            table.foreign.push(f);
        }
        return;
    }
    if ["unique", "check", "index", "key", "exclude"]
        .iter()
        .any(|w| at(part, 0, w))
    {
        return;
    }
    if part.len() < 2 {
        return;
    }
    let col = part[0].clone();
    let end = part
        .iter()
        .enumerate()
        .skip(1)
        .find(|(_, t)| {
            [
                "primary",
                "references",
                "not",
                "null",
                "default",
                "unique",
                "check",
                "constraint",
                "collate",
                "generated",
                "auto_increment",
                "identity",
            ]
            .iter()
            .any(|w| eq(t, w))
        })
        .map_or(part.len(), |(i, _)| i);
    let kind = part[1..end]
        .join(" ")
        .replace(" ( ", "(")
        .replace(" )", ")")
        .replace(" , ", ",");
    let primary = part
        .windows(2)
        .any(|p| eq(&p[0], "primary") && eq(&p[1], "key"));
    let unique = find(part, "unique").is_some();
    let reference = foreign(part, Some(&col));
    table.columns.push(Column {
        name: col,
        kind,
        primary,
        foreign: reference.is_some(),
        unique,
    });
    if let Some(f) = reference {
        table.foreign.push(f);
    }
}
fn parse(s: &str) -> (Vec<Table>, Vec<String>) {
    let tokens = lex(s);
    let mut tables = Vec::<Table>::new();
    let mut alters = Vec::<(String, Foreign)>::new();
    let mut warnings = Vec::new();
    let mut i = 0;
    while i < tokens.len() {
        let create = at(&tokens, i, "create")
            && (at(&tokens, i + 1, "table")
                || at(&tokens, i + 1, "temporary") && at(&tokens, i + 2, "table"));
        if create {
            i += if at(&tokens, i + 1, "temporary") {
                3
            } else {
                2
            };
            if at(&tokens, i, "if") && at(&tokens, i + 1, "not") && at(&tokens, i + 2, "exists") {
                i += 3;
            }
            let Some(n) = name(&tokens, &mut i) else {
                continue;
            };
            if !at(&tokens, i, "(") {
                continue;
            }
            i += 1;
            let begin = i;
            let mut depth = 1_i32;
            while i < tokens.len() && depth > 0 {
                if at(&tokens, i, "(") {
                    depth += 1;
                } else if at(&tokens, i, ")") {
                    depth -= 1;
                }
                i += 1;
            }
            if depth != 0 {
                warnings.push(format!("Unclosed table definition: {n}"));
                break;
            }
            if tables.len() < MAX_NODES {
                let mut table = Table {
                    name: n,
                    ..Table::default()
                };
                for part in parts(&tokens[begin..i - 1]).into_iter().take(400) {
                    definition(&mut table, part);
                }
                tables.push(table);
            } else if !warnings
                .iter()
                .any(|w| w == "Too many tables; some were omitted")
            {
                warnings.push("Too many tables; some were omitted".into());
            }
        } else if at(&tokens, i, "alter") && at(&tokens, i + 1, "table") {
            i += 2;
            let Some(n) = name(&tokens, &mut i) else {
                continue;
            };
            let begin = i;
            while i < tokens.len() && !at(&tokens, i, ";") {
                i += 1;
            }
            if let Some(f) = foreign(&tokens[begin..i], None) {
                alters.push((n, f));
            }
        } else {
            i += 1;
        }
    }
    for (n, f) in alters {
        if let Some(t) = tables.iter_mut().find(|t| t.name.eq_ignore_ascii_case(&n)) {
            t.foreign.push(f);
        } else {
            warnings.push(format!("ALTER TABLE refers to unknown table {n}"));
        }
    }
    for t in &mut tables {
        for c in &mut t.columns {
            c.primary |= t.keys.iter().any(|k| k.eq_ignore_ascii_case(&c.name));
            c.foreign |= t
                .foreign
                .iter()
                .any(|f| f.columns.iter().any(|k| k.eq_ignore_ascii_case(&c.name)));
        }
        if t.columns.len() > super::graph::MAX_ROWS {
            warnings.push(format!("Columns truncated in {}", t.name));
        }
    }
    (tables, warnings)
}

pub fn import(text: &str, hand: Hand) -> Result<Canvas, String> {
    super::preflight::sql(text)?;
    let (tables, warnings) = parse(text);
    if tables.is_empty() {
        return Err("No CREATE TABLE definitions found".into());
    }
    let mut g = Graph {
        direction: Direction::Right,
        undirected: true,
        warnings,
        ..Graph::default()
    };
    let mut ids = HashMap::new();
    for table in &tables {
        if let Some(id) = g.node(er::entity(&table.name, &table.columns)) {
            ids.insert(table.name.to_ascii_lowercase(), id);
        }
    }
    for (i, t) in tables.iter().enumerate() {
        for f in &t.foreign {
            let target = ids
                .get(&f.target.to_ascii_lowercase())
                .copied()
                .or_else(|| {
                    let short = f.target.rsplit('.').next()?;
                    let matches: Vec<_> = tables
                        .iter()
                        .enumerate()
                        .filter(|(_, t)| {
                            t.name
                                .rsplit('.')
                                .next()
                                .is_some_and(|n| n.eq_ignore_ascii_case(short))
                        })
                        .collect();
                    (matches.len() == 1).then(|| matches[0].0)
                });
            let Some(to) = target else {
                g.warn(format!("Foreign key target {} was not found", f.target));
                continue;
            };
            for (n, col) in f.columns.iter().enumerate() {
                let target_col = f.targets.get(n).or_else(|| {
                    tables[to]
                        .columns
                        .iter()
                        .find(|c| c.primary)
                        .map(|c| &c.name)
                });
                g.edge(Edge {
                    from: i,
                    to,
                    from_row: er::row_of(&t.columns, col),
                    to_row: target_col.and_then(|c| er::row_of(&tables[to].columns, c)),
                    start: Some(Arrowhead::Many),
                    end: Some(Arrowhead::One),
                    span: 1,
                    ..Edge::default()
                });
            }
        }
    }
    super::preflight::graph(g.nodes.len(), g.edges.len())?;
    Ok(build::build(&g, hand))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dialects_inline_and_alter_foreign_keys() {
        let sql = r#"CREATE TABLE IF NOT EXISTS `users` (id int PRIMARY KEY, name varchar(100));
CREATE TABLE [orders] ([id] int, [user_id] int REFERENCES users(id), CONSTRAINT pk PRIMARY KEY (id));
ALTER TABLE orders ADD CONSTRAINT fk FOREIGN KEY (user_id) REFERENCES users(id);"#;
        let canvas = import(sql, Hand::Clean).unwrap();
        let arrows: Vec<_> = canvas
            .elements
            .iter()
            .filter(|e| e.kind == "arrow")
            .collect();
        assert_eq!(arrows.len(), 2);
        for a in arrows {
            let b = a.bindings.as_ref().unwrap();
            assert_eq!(b.start_anchor, Some(crate::scene::Anchor::Row(2)));
            assert_eq!(b.end_anchor, Some(crate::scene::Anchor::Row(1)));
        }
        crate::scene::Document {
            elements: canvas.elements,
            ..Default::default()
        }
        .validate()
        .unwrap();
    }

    #[test]
    fn create_table_fields_get_stable_ids_that_relationships_bind_to() {
        use crate::scene::{Anchor, Document};
        let sql = "CREATE TABLE users (id int PRIMARY KEY, name text);\nCREATE TABLE orders (id int PRIMARY KEY, user_id int REFERENCES users(id));";
        let canvas = import(sql, Hand::Clean).unwrap();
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
        let (users, orders) = (table("users"), table("orders"));
        let users_rows = users.table.as_ref().unwrap();
        assert_eq!(users_rows.row_ids.len(), users_rows.rows.len());
        assert_eq!(users_rows.row_ids[0], crate::architecture::TITLE_ROW_ID);
        assert!(
            users_rows.row_ids[1..]
                .iter()
                .all(|id| id.starts_with("field_"))
        );
        assert_eq!(users_rows.rows[1][0], "id");
        assert!(crate::architecture::editor_text(users).is_some());
        let arrow = doc.elements.iter().find(|e| e.kind == "arrow").unwrap();
        let b = arrow.bindings.as_ref().unwrap();
        assert_eq!(b.start_id.as_deref(), Some(orders.id.as_str()));
        assert_eq!(b.end_id.as_deref(), Some(users.id.as_str()));
        let Some(Anchor::Row(child)) = b.start_anchor else {
            panic!("the foreign key binds to its row");
        };
        let Some(Anchor::Row(parent)) = b.end_anchor else {
            panic!("the referenced key binds to its row");
        };
        let order_rows = orders.table.as_ref().unwrap();
        assert_eq!(order_rows.rows[child as usize][0], "user_id");
        assert_eq!(users_rows.rows[parent as usize][0], "id");
        assert!(order_rows.row_ids[child as usize].starts_with("field_"));
    }
}
