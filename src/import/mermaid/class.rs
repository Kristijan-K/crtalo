//! Class diagrams.
use super::super::graph::{
    Cluster, Direction, Edge, Graph, MAX_DEPTH, MAX_ROWS, Node, Role, Shape,
};
use super::super::text::{plain, unquote};
use super::{Quiet, Sheet, Source, statements};
use crate::scene::{Arrowhead, Dash};
use std::collections::HashMap;

#[derive(Default)]
struct Class {
    label: String,
    stereotype: Option<String>,
    attributes: Vec<String>,
    methods: Vec<String>,
}

struct Parser {
    g: Graph,
    ids: HashMap<String, usize>,
    classes: HashMap<usize, Class>,
    /// The class whose body is open.
    body: Option<usize>,
    spaces: Vec<Option<usize>>,
    sheet: Sheet,
    skipped: usize,
}

pub fn parse(source: &Source) -> Graph {
    let mut p = Parser {
        g: Graph {
            title: source.title.clone(),
            ..Graph::default()
        },
        ids: HashMap::new(),
        classes: HashMap::new(),
        body: None,
        spaces: vec![],
        sheet: Sheet::default(),
        skipped: 0,
    };
    let mut quiet = Quiet::new();
    for line in &source.body {
        if p.body.is_none() && quiet.skips(line) {
            continue;
        }
        p.line(line);
    }
    p.finish()
}

impl Parser {
    fn line(&mut self, line: &str) {
        if let Some(v) = self.body {
            let (inner, closed) = match line.rfind('}') {
                // `}` closes unless it belongs to the member.
                Some(at) if line[at + 1..].trim().is_empty() && !line[..at].contains('{') => {
                    (&line[..at], true)
                }
                _ => (line, false),
            };
            for part in inner.split(';') {
                self.member(v, part);
            }
            if closed {
                self.body = None;
            }
            return;
        }
        if line.trim() == "}" {
            self.spaces.pop();
            return;
        }
        for s in statements(line) {
            if self.statement(s).is_none() {
                self.skipped += 1;
            }
        }
    }

    fn statement(&mut self, s: &str) -> Option<()> {
        let word = s
            .split(|c: char| c.is_whitespace() || c == ':')
            .next()
            .unwrap_or("");
        let rest = s[word.len()..].trim();
        match word {
            "title" => self.g.title = Some(plain(unquote(rest))),
            "direction" => self.g.direction = Direction::parse(rest)?,
            "classDef" => self.sheet.define(rest),
            "style" if rest.contains(':') => self.sheet.style(rest),
            "namespace" => {
                let title = plain(unquote(rest.trim_end_matches('{')));
                let parent = self.spaces.last().copied().flatten();
                let c = if self.spaces.len() < MAX_DEPTH {
                    self.g.cluster(Cluster {
                        title,
                        parent,
                        ..Cluster::default()
                    })
                } else {
                    parent
                };
                self.spaces.push(c);
            }
            "class" => {
                let (head, body) = match rest.find('{') {
                    Some(at) => (rest[..at].trim(), Some(&rest[at + 1..])),
                    None => (rest, None),
                };
                let (head, class) = match head.split_once(":::") {
                    Some((h, c)) => (h.trim(), Some(c.trim())),
                    None => (head, None),
                };
                let (id, label) = match head.find('[') {
                    Some(at) => (
                        head[..at].trim(),
                        Some(plain(unquote(head[at + 1..].trim_end_matches(']')))),
                    ),
                    None => (head, None),
                };
                let v = self.class(id)?;
                if let Some(class) = class {
                    self.sheet.add(strip(id), class);
                }
                if let Some(label) = label {
                    self.classes.entry(v).or_default().label = label;
                }
                if let Some(body) = body {
                    match body.rfind('}') {
                        Some(at) => {
                            for part in body[..at].split(';') {
                                self.member(v, part);
                            }
                        }
                        None => {
                            self.member(v, body);
                            self.body = Some(v);
                        }
                    }
                }
            }
            "note" => {
                let (target, text) = match rest.strip_prefix("for ") {
                    Some(r) => {
                        let r = r.trim();
                        let at = r.find('"')?;
                        (Some(r[..at].trim()), &r[at..])
                    }
                    None => (None, rest),
                };
                let label = plain(unquote(text));
                let cluster = self.spaces.last().copied().flatten();
                let note = self.g.node(Node {
                    id: format!("note{}", self.g.nodes.len()),
                    label,
                    shape: Shape::Note,
                    cluster,
                    ..Node::default()
                })?;
                if let Some(target) = target {
                    let to = self.class(target)?;
                    self.g.edge(Edge {
                        from: note,
                        to,
                        dash: Dash::Dotted,
                        span: 1,
                        ..Edge::default()
                    });
                }
            }
            _ if s.starts_with("<<") => {
                let end = s.find(">>")?;
                let v = self.class(s[end + 2..].trim())?;
                self.classes.entry(v).or_default().stereotype = Some(s[2..end].trim().to_owned());
            }
            _ => {
                if self.relation(s).is_some() {
                    return Some(());
                }
                // `Class : member`, or a class on its own.
                let (id, member) = s.split_once(':').unwrap_or((s, ""));
                let id = id.trim();
                if id.is_empty() || id.contains(char::is_whitespace) {
                    return None;
                }
                let v = self.class(id)?;
                self.member(v, member);
            }
        }
        Some(())
    }

    fn class(&mut self, id: &str) -> Option<usize> {
        let written = id.trim();
        let id = strip(id);
        if id.is_empty() || id.len() > 200 {
            return None;
        }
        let cluster = self.spaces.last().copied().flatten();
        if let Some(&v) = self.ids.get(id) {
            if self.g.nodes[v].cluster.is_none() {
                self.g.nodes[v].cluster = cluster;
            }
            return Some(v);
        }
        let v = self.g.node(Node {
            id: id.to_owned(),
            shape: Shape::Table,
            cluster,
            ..Node::default()
        })?;
        self.ids.insert(id.to_owned(), v);
        self.classes.insert(
            v,
            Class {
                label: generic(written),
                ..Class::default()
            },
        );
        Some(v)
    }

    fn member(&mut self, v: usize, text: &str) {
        let text = text.trim().trim_end_matches(['$', '*']).trim();
        if text.is_empty() {
            return;
        }
        let class = self.classes.entry(v).or_default();
        if let Some(inner) = text.strip_prefix("<<") {
            class.stereotype = Some(inner.trim_end_matches(">>").trim().to_owned());
            return;
        }
        let text = generic(&plain(text));
        let list = if text.contains('(') {
            &mut class.methods
        } else {
            &mut class.attributes
        };
        list.push(text);
    }

    fn relation(&mut self, s: &str) -> Option<()> {
        // The line is `--` or `..`, with heads on either side.
        let (head, label) = split_label(s);
        let at = find_line(head)?;
        let dashed = head[at..].starts_with("..");
        let (left, right) = (head[..at].trim_end(), head[at + 2..].trim_start());
        let heads: [(&str, &str, Arrowhead); 5] = [
            ("<|", "|>", Arrowhead::Triangle),
            ("*", "*", Arrowhead::Diamond),
            ("o", "o", Arrowhead::Diamond),
            ("<", ">", Arrowhead::Arrow),
            ("()", "()", Arrowhead::Dot),
        ];
        let (mut start, mut end) = (None, None);
        let (mut left, mut right) = (left, right);
        for (l, _, h) in heads {
            if let Some(r) = left.strip_suffix(l) {
                // An `o` is a head only when it stands apart from a name.
                if l == "o" && !r.ends_with([' ', '"', '\t']) {
                    continue;
                }
                (left, start) = (r, Some(h));
                break;
            }
        }
        for (_, r, h) in heads {
            if let Some(l) = right.strip_prefix(r) {
                if r == "o" && !l.starts_with([' ', '"', '\t']) {
                    continue;
                }
                (right, end) = (l, Some(h));
                break;
            }
        }
        let (left, from_text) = counted(left, true);
        let (right, to_text) = counted(right, false);
        if left.contains(char::is_whitespace) || right.contains(char::is_whitespace) {
            return None;
        }
        let from = self.class(left)?;
        let to = self.class(right)?;
        self.g.edge(Edge {
            from,
            to,
            from_text,
            to_text,
            label,
            start,
            end,
            dash: if dashed { Dash::Dashed } else { Dash::Solid },
            span: 1,
            ..Edge::default()
        });
        Some(())
    }

    fn finish(mut self) -> Graph {
        for (id, &v) in &self.ids {
            self.g.nodes[v].paint = self.sheet.get(id);
        }
        for (v, class) in self.classes {
            let node = &mut self.g.nodes[v];
            let title = match &class.stereotype {
                Some(s) => format!("«{s}» {}", class.label),
                None => class.label.clone(),
            };
            node.role = Some(
                match class
                    .stereotype
                    .as_deref()
                    .map(str::to_ascii_lowercase)
                    .as_deref()
                {
                    Some("interface" | "abstract" | "protocol" | "trait") => Role::Worker,
                    Some("enumeration" | "enum") => Role::Queue,
                    Some("service" | "controller") => Role::Service,
                    _ => Role::Plain,
                },
            );
            let mut rows = vec![vec![title]];
            let members: Vec<&String> = class.attributes.iter().chain(&class.methods).collect();
            for m in members.iter().take(MAX_ROWS) {
                rows.push(vec![(*m).clone()]);
            }
            if members.len() > MAX_ROWS {
                rows.push(vec![format!("… {} more", members.len() - MAX_ROWS)]);
            }
            node.label = class.label;
            node.rows = rows;
        }
        if self.skipped > 0 {
            let s = if self.skipped == 1 { "" } else { "s" };
            self.g
                .warn(format!("{} line{s} could not be read", self.skipped));
        }
        self.g
    }
}

/// A class name without backticks or its generic parameter.
fn strip(id: &str) -> &str {
    let id = id.trim().trim_matches('\x60');
    match id.find('~') {
        Some(at) if at > 0 => &id[..at],
        _ => id,
    }
}

/// `List~int~` is `List<int>`.
fn generic(text: &str) -> String {
    let count = text.matches('~').count();
    if count < 2 {
        return text.trim_matches('\x60').to_owned();
    }
    let mut out = String::new();
    let mut seen = 0;
    for c in text.trim_matches('\x60').chars() {
        if c == '~' && !(count % 2 == 1 && seen == count - 1 && out.is_empty()) {
            // Package visibility is a leading tilde.
            if out.is_empty() {
                out.push('~');
            } else {
                seen += 1;
                out.push(if seen <= count.div_ceil(2) - usize::from(count % 2 == 1) {
                    '<'
                } else {
                    '>'
                });
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// The label after the last colon that is not part of `::`.
fn split_label(s: &str) -> (&str, Option<String>) {
    let mut quoted = false;
    for (i, c) in s.char_indices() {
        match c {
            '"' => quoted = !quoted,
            ':' if !quoted => {
                let label = plain(s[i + 1..].trim());
                return (&s[..i], Some(label).filter(|l| !l.is_empty()));
            }
            _ => {}
        }
    }
    (s, None)
}

fn find_line(s: &str) -> Option<usize> {
    let mut quoted = false;
    for (i, c) in s.char_indices() {
        match c {
            '"' => quoted = !quoted,
            '-' | '.' if !quoted && (s[i..].starts_with("--") || s[i..].starts_with("..")) => {
                return Some(i);
            }
            _ => {}
        }
    }
    None
}

/// Takes the quoted multiplicity nearest the line.
fn counted(side: &str, left: bool) -> (&str, Option<String>) {
    let side = side.trim();
    if left && side.ends_with('"') {
        let body = &side[..side.len() - 1];
        if let Some(at) = body.rfind('"') {
            return (side[..at].trim(), Some(plain(&body[at + 1..])));
        }
    }
    if !left
        && let Some(body) = side.strip_prefix('"')
        && let Some(at) = body.find('"')
    {
        return (body[at + 1..].trim(), Some(plain(&body[..at])));
    }
    (side, None)
}

#[cfg(test)]
mod tests {
    use super::super::open;
    use super::*;

    fn read(text: &str) -> Graph {
        parse(&open(text).unwrap())
    }

    #[test]
    fn members_stereotypes_and_generics() {
        let g = read(
            "classDiagram\nclass Shape {\n <<interface>>\n +String name\n +area() double\n}\nShape : +draw()\nclass Box~T~ { -List~int~ items }\nclass Duck[\"A duck\"]",
        );
        assert_eq!(g.nodes[0].rows[0], ["«interface» Shape"]);
        assert_eq!(g.nodes[0].rows[1], ["+String name"]);
        assert_eq!(g.nodes[0].rows.len(), 4);
        assert_eq!(g.nodes[1].rows, [["Box<T>"], ["-List<int> items"]]);
        assert_eq!(g.nodes[2].rows[0], ["A duck"]);
    }

    #[test]
    fn relations_have_heads_lines_and_counts() {
        let g = read(
            "classDiagram\nAnimal <|-- Duck : is a\nCustomer \"1\" --> \"*\" Ticket\nCar *-- Wheel\nPond o-- Duck\nA ..> B\nC ..|> D\nE -- F\nInfo --o Photo",
        );
        let e = &g.edges;
        assert_eq!(
            (e[0].start, e[0].end, e[0].label.as_deref()),
            (Some(Arrowhead::Triangle), None, Some("is a"))
        );
        assert_eq!(
            (e[1].from_text.as_deref(), e[1].to_text.as_deref()),
            (Some("1"), Some("*"))
        );
        assert_eq!(e[2].start, Some(Arrowhead::Diamond));
        assert_eq!(e[3].start, Some(Arrowhead::Diamond));
        assert_eq!(
            (e[4].dash, e[4].end),
            (Dash::Dashed, Some(Arrowhead::Arrow))
        );
        assert_eq!(e[5].end, Some(Arrowhead::Triangle));
        assert_eq!((e[6].start, e[6].end), (None, None));
        assert_eq!(e[7].end, Some(Arrowhead::Diamond));
        assert!(
            g.nodes.iter().any(|n| n.label == "Info"),
            "a name ending in o keeps it"
        );
    }

    #[test]
    fn namespaces_and_notes() {
        let g = read(
            "classDiagram\nnamespace Core {\n class A\n class B {\n  +x int\n }\n}\nnote for A \"careful\"\nB --> A",
        );
        assert_eq!(g.clusters.len(), 1);
        assert_eq!(g.nodes[1].cluster, Some(0));
        assert_eq!(g.nodes[2].shape, Shape::Note);
        assert_eq!(g.edges.len(), 2);
    }
}
