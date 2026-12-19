//! Class diagrams.
use super::super::graph::{
    Cluster, Direction, Edge, Graph, MAX_DEPTH, MAX_ROWS, Node, Role, Shape,
};
use super::super::text::{plain, unquote};
use super::{Quiet, Sheet, Source, statements};
use crate::scene::{Arrowhead, ClassKind, Dash, Member, Relation, UmlClassData};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Default)]
struct MemberDraft {
    text: String,
    is_static: bool,
    is_abstract: bool,
}

#[derive(Default)]
struct Class {
    label: String,
    stereotype: Option<String>,
    attributes: Vec<MemberDraft>,
    methods: Vec<MemberDraft>,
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

/// Parses a class diagram for the loose shapes reading: no native UML metadata is attached.
pub fn parse_loose(source: &Source) -> Graph {
    let mut g = parse(source);
    for node in &mut g.nodes {
        node.uml = None;
    }
    for edge in &mut g.edges {
        edge.relation = None;
        edge.reversed = false;
    }
    g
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
        let raw = text.trim();
        // Mermaid classifiers: trailing `$` is static, trailing `*` is abstract.
        let mut body = raw;
        let mut is_static = false;
        let mut is_abstract = false;
        while let Some(last) = body.chars().last() {
            match last {
                '$' => {
                    is_static = true;
                    body = body[..body.len() - 1].trim_end();
                }
                '*' => {
                    is_abstract = true;
                    body = body[..body.len() - 1].trim_end();
                }
                _ => break,
            }
        }
        let text = body.trim();
        if text.is_empty() {
            return;
        }
        let class = self.classes.entry(v).or_default();
        if let Some(inner) = text.strip_prefix("<<") {
            class.stereotype = Some(inner.trim_end_matches(">>").trim().to_owned());
            return;
        }
        let text = generic(&plain(text));
        let draft = MemberDraft {
            text,
            is_static,
            is_abstract,
        };
        if draft.text.contains('(') {
            class.methods.push(draft);
        } else {
            class.attributes.push(draft);
        }
    }

    fn relation(&mut self, s: &str) -> Option<()> {
        // The line is `--` or `..`, with heads on either side.
        let (head, label) = split_label(s);
        let at = find_line(head)?;
        let dashed = head[at..].starts_with("..");
        let (left, right) = (head[..at].trim_end(), head[at + 2..].trim_start());
        // The head pattern index: 0 triangle, 1 filled diamond, 2 open diamond, 3 arrow, 4 dot.
        let heads: [(&str, &str, Arrowhead, u8); 5] = [
            ("<|", "|>", Arrowhead::Triangle, 0),
            ("*", "*", Arrowhead::Diamond, 1),
            ("o", "o", Arrowhead::Diamond, 2),
            ("<", ">", Arrowhead::Arrow, 3),
            ("()", "()", Arrowhead::Dot, 4),
        ];
        let (mut start, mut end) = (None, None);
        let (mut start_kind, mut end_kind) = (None, None);
        let (mut left, mut right) = (left, right);
        for (l, _, h, k) in heads {
            if let Some(r) = left.strip_suffix(l) {
                // An `o` is a head only when it stands apart from a name.
                if l == "o" && !r.ends_with([' ', '"', '\t']) {
                    continue;
                }
                (left, start) = (r, Some(h));
                start_kind = Some(k);
                break;
            }
        }
        for (_, r, h, k) in heads {
            if let Some(l) = right.strip_prefix(r) {
                if r == "o" && !l.starts_with([' ', '"', '\t']) {
                    continue;
                }
                (right, end) = (l, Some(h));
                end_kind = Some(k);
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
        // The relation's preset has its tail at the semantic source and head at the semantic
        // target. `reversed` records when the written line runs from target to source.
        let (relation, reversed) = match (start_kind, end_kind) {
            (Some(0), _) => (
                if dashed {
                    Relation::Realization
                } else {
                    Relation::Generalization
                },
                true,
            ),
            (_, Some(0)) => (
                if dashed {
                    Relation::Realization
                } else {
                    Relation::Generalization
                },
                false,
            ),
            (Some(1), _) => (Relation::Composition, false),
            (_, Some(1)) => (Relation::Composition, true),
            (Some(2), _) => (Relation::Aggregation, false),
            (_, Some(2)) => (Relation::Aggregation, true),
            (Some(_), _) => (
                if dashed {
                    Relation::Dependency
                } else {
                    Relation::Directed
                },
                true,
            ),
            (_, Some(_)) => (
                if dashed {
                    Relation::Dependency
                } else {
                    Relation::Directed
                },
                false,
            ),
            _ => (Relation::Association, false),
        };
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
            relation: Some(relation),
            reversed,
            ..Edge::default()
        });
        Some(())
    }

    fn finish(mut self) -> Graph {
        for (id, &v) in &self.ids {
            self.g.nodes[v].paint = self.sheet.get(id);
        }
        for (v, class) in self.classes {
            let (kind, stereotypes) = class_kind_and_stereotypes(class.stereotype.as_deref());
            let mut data = UmlClassData {
                name: class.label.clone(),
                kind,
                stereotypes,
                ..UmlClassData::default()
            };
            let mut taken = HashSet::new();
            for (i, member) in class.attributes.iter().enumerate() {
                let id = member_id(&self.g.nodes[v].id, "a", i, &member.text, &mut taken);
                let made = Member {
                    id,
                    text: member.text.clone(),
                    is_static: member.is_static,
                    is_abstract: member.is_abstract,
                };
                if kind == ClassKind::Enum {
                    data.literals.push(made);
                } else {
                    data.attributes.push(made);
                }
            }
            for (i, member) in class.methods.iter().enumerate() {
                let id = member_id(&self.g.nodes[v].id, "o", i, &member.text, &mut taken);
                data.operations.push(Member {
                    id,
                    text: member.text.clone(),
                    is_static: member.is_static,
                    is_abstract: member.is_abstract,
                });
            }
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
            let members: Vec<&str> = class
                .attributes
                .iter()
                .chain(&class.methods)
                .map(|m| m.text.as_str())
                .collect();
            for m in members.iter().take(MAX_ROWS) {
                rows.push(vec![(*m).to_owned()]);
            }
            if members.len() > MAX_ROWS {
                rows.push(vec![format!("… {} more", members.len() - MAX_ROWS)]);
            }
            node.label = class.label;
            node.rows = rows;
            node.uml = Some(data);
        }
        if self.skipped > 0 {
            let s = if self.skipped == 1 { "" } else { "s" };
            self.g
                .warn(format!("{} line{s} could not be read", self.skipped));
        }
        self.g
    }
}

fn class_kind_and_stereotypes(stereotype: Option<&str>) -> (ClassKind, Vec<String>) {
    let Some(word) = stereotype.map(str::trim).filter(|s| !s.is_empty()) else {
        return (ClassKind::Class, Vec::new());
    };
    let lower = word.to_ascii_lowercase();
    let kind = match lower.as_str() {
        "interface" | "protocol" | "trait" => ClassKind::Interface,
        "abstract" => ClassKind::Abstract,
        "enumeration" | "enum" => ClassKind::Enum,
        "record" => ClassKind::Record,
        _ => ClassKind::Class,
    };
    if kind == ClassKind::Class {
        (kind, vec![word.to_owned()])
    } else {
        (kind, Vec::new())
    }
}

fn stable_hash(text: &str) -> u32 {
    let mut hash = 2_166_136_261u32;
    for byte in text.bytes() {
        hash ^= u32::from(byte);
        hash = hash.wrapping_mul(16_777_619);
    }
    hash
}

/// A deterministic stable member id for an imported class, unique within `taken`.
fn member_id(
    class_id: &str,
    compartment: &str,
    index: usize,
    text: &str,
    taken: &mut HashSet<String>,
) -> String {
    let base = format!(
        "m_{:08x}",
        stable_hash(&format!("{class_id}|{compartment}|{index}|{text}"))
    );
    let mut id = base.clone();
    let mut n = 2;
    while !taken.insert(id.clone()) {
        id = format!("{base}{n}");
        n += 1;
    }
    id
}

/// Splits a displayed class header such as `«interface» Shape` into stereotype words and name.
fn split_header(header: &str) -> (Vec<String>, String) {
    let mut rest = header.trim();
    let mut stereotypes = Vec::new();
    loop {
        if let Some(after) = rest.strip_prefix('«')
            && let Some(end) = after.find('»')
        {
            stereotypes.push(after[..end].trim().to_owned());
            rest = after[end + '»'.len_utf8()..].trim_start();
            continue;
        }
        if let Some(after) = rest.strip_prefix("<<")
            && let Some(end) = after.find(">>")
        {
            stereotypes.push(after[..end].trim().to_owned());
            rest = after[end + 2..].trim_start();
            continue;
        }
        break;
    }
    (stereotypes, rest.trim().to_owned())
}

fn parse_member_flags(raw: &str) -> (String, bool, bool) {
    let mut body = raw.trim();
    let mut is_static = false;
    let mut is_abstract = false;
    while let Some(last) = body.chars().last() {
        match last {
            '$' => {
                is_static = true;
                body = body[..body.len() - 1].trim_end();
            }
            '*' => {
                is_abstract = true;
                body = body[..body.len() - 1].trim_end();
            }
            _ => break,
        }
    }
    (body.trim().to_owned(), is_static, is_abstract)
}

/// Builds native class data from table rows (used for D2 `shape: class` nodes).
pub fn from_rows(class_id: &str, fallback_label: &str, rows: &[Vec<String>]) -> UmlClassData {
    let header = rows
        .first()
        .and_then(|row| row.first())
        .map(String::as_str)
        .unwrap_or(fallback_label);
    let (mut words, mut name) = split_header(header);
    if name.is_empty() {
        name = fallback_label.trim().to_owned();
    }
    let mut kind = ClassKind::Class;
    let mut stereotypes = Vec::new();
    for word in words.drain(..) {
        let lower = word.to_ascii_lowercase();
        match lower.as_str() {
            "interface" | "protocol" | "trait" => kind = ClassKind::Interface,
            "abstract" => kind = ClassKind::Abstract,
            "enumeration" | "enum" => kind = ClassKind::Enum,
            "record" => kind = ClassKind::Record,
            _ => stereotypes.push(word),
        }
    }
    let mut data = UmlClassData {
        name,
        kind,
        stereotypes,
        ..UmlClassData::default()
    };
    let mut taken = HashSet::new();
    for (index, row) in rows.iter().skip(1).enumerate() {
        let raw = row.first().map(String::as_str).unwrap_or("");
        if raw.trim().is_empty() || raw.trim_start().starts_with('…') {
            continue;
        }
        let (text, is_static, is_abstract) = parse_member_flags(raw);
        if text.is_empty() {
            continue;
        }
        let operation = text.contains('(');
        let compartment = if operation {
            "o"
        } else if kind == ClassKind::Enum {
            "l"
        } else {
            "a"
        };
        let id = member_id(class_id, compartment, index, &text, &mut taken);
        let member = Member {
            id,
            text,
            is_static,
            is_abstract,
        };
        if operation {
            data.operations.push(member);
        } else if kind == ClassKind::Enum {
            data.literals.push(member);
        } else {
            data.attributes.push(member);
        }
    }
    data
}

/// Attaches native class data to every plain table node that is not an ERD and has none yet
/// (D2 `shape: class` nodes). Mermaid class diagrams already carry richer data.
pub fn normalize_graph(graph: &mut Graph) {
    for node in &mut graph.nodes {
        if node.shape == Shape::Table && !node.erd && node.uml.is_none() {
            let data = from_rows(&node.id, &node.label, &node.rows);
            node.label = data.name.clone();
            node.uml = Some(data);
        }
    }
}

/// The natural box size of a class at text scale `scale`, used by the graph layout.
pub fn measure(data: &UmlClassData, scale: f32) -> [f32; 2] {
    let mut probe = crate::scene::Element::new("uml_class", 0.0, 0.0);
    probe.uml_class = Some(data.clone());
    probe.style.font = None;
    let width = (crate::uml::class::needed_width(&probe) * scale.max(1.0)).max(60.0);
    let height = crate::uml::class::natural_height(data, width).max(32.0);
    [width, height]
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
        let shape = g.nodes[0].uml.as_ref().expect("native class data");
        assert_eq!(shape.name, "Shape");
        assert_eq!(shape.kind, ClassKind::Interface);
        assert_eq!(
            shape
                .attributes
                .iter()
                .map(|m| m.text.as_str())
                .collect::<Vec<_>>(),
            ["+String name"]
        );
        assert_eq!(
            shape
                .operations
                .iter()
                .map(|m| m.text.as_str())
                .collect::<Vec<_>>(),
            ["+area() double", "+draw()"]
        );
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
        assert_eq!(e[0].relation, Some(Relation::Generalization));
        assert!(e[0].reversed, "Animal <|-- Duck points from Duck to Animal");
        assert_eq!(e[1].relation, Some(Relation::Directed));
        assert_eq!(e[2].relation, Some(Relation::Composition));
        assert!(!e[2].reversed);
        assert_eq!(e[3].relation, Some(Relation::Aggregation));
        assert_eq!(e[4].relation, Some(Relation::Dependency));
        assert_eq!(e[5].relation, Some(Relation::Realization));
        assert_eq!(e[6].relation, Some(Relation::Association));
        assert_eq!(e[7].relation, Some(Relation::Aggregation));
        assert!(e[7].reversed, "Info --o Photo points from Photo to Info");
        assert!(
            g.nodes.iter().any(|n| n.label == "Info"),
            "a name ending in o keeps it"
        );
    }

    #[test]
    fn member_classifiers_become_static_and_abstract_flags() {
        let g = read(
            "classDiagram\nclass Order {\n +id: OrderId\n +next(): OrderId$\n -template(): void*\n}",
        );
        let data = g.nodes[0].uml.as_ref().expect("class data");
        assert_eq!(data.attributes.len(), 1);
        assert_eq!(data.operations.len(), 2);
        assert!(data.operations[0].is_static);
        assert!(!data.operations[0].is_abstract);
        assert_eq!(data.operations[0].text, "+next(): OrderId");
        assert!(data.operations[1].is_abstract);
        assert_eq!(data.operations[1].text, "-template(): void");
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

    #[test]
    fn loose_parse_has_no_native_uml_metadata() {
        let g = parse_loose(&open("classDiagram\nclass A\nclass B\nA <|-- B\n").unwrap());
        assert!(g.nodes.iter().all(|n| n.uml.is_none()));
        assert!(g.edges.iter().all(|e| e.relation.is_none()));
    }
}
