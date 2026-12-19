//! Flowcharts (`graph` and `flowchart`). The chain reader follows the approach of rune-mermaid's
//! flowchart parser (MIT, Copyright (c) 2026 Anomaly).
use super::super::graph::{Cluster, Direction, Edge, Graph, MAX_DEPTH, Node, Paint, Shape};
use super::super::text::{plain, unquote};
use super::{Cursor, Quiet, Sheet, Source, commas, paint, statements};
use crate::scene::{Arrowhead, Dash};
use std::collections::{HashMap, HashSet};

struct Parser {
    g: Graph,
    ids: HashMap<String, usize>,
    /// Nodes whose shape or label was written out.
    explicit: HashSet<usize>,
    cluster_ids: Vec<Option<String>>,
    stack: Vec<Option<usize>>,
    sheet: Sheet,
    link_default: Paint,
    links: HashMap<usize, Paint>,
    edge_ids: HashSet<String>,
    /// Statements that could not be read.
    skipped: usize,
}

pub fn parse(source: &Source) -> Graph {
    let (word, rest) = source
        .header
        .split_once([' ', ';', '\t'])
        .unwrap_or((&source.header, ""));
    let direction = Direction::parse(word.trim_end_matches(';'));
    let rest = if direction.is_some() {
        rest
    } else {
        source.header.as_str()
    };
    let mut p = Parser {
        g: Graph {
            title: source.title.clone(),
            direction: direction.unwrap_or_default(),
            ..Graph::default()
        },
        ids: HashMap::new(),
        explicit: HashSet::new(),
        cluster_ids: vec![],
        stack: vec![],
        sheet: Sheet::default(),
        link_default: Paint::default(),
        links: HashMap::new(),
        edge_ids: HashSet::new(),
        skipped: 0,
    };
    let mut quiet = Quiet::new();
    for line in std::iter::once(rest).chain(source.body.iter().map(String::as_str)) {
        if quiet.skips(line) {
            continue;
        }
        for s in statements(line) {
            if p.statement(s).is_none() {
                p.skipped += 1;
            }
        }
    }
    p.finish()
}

impl Parser {
    fn finish(mut self) -> Graph {
        for (id, &v) in &self.ids {
            self.g.nodes[v].paint = self.sheet.get(id);
        }
        for (c, id) in self.cluster_ids.iter().enumerate() {
            if let Some(id) = id {
                self.g.clusters[c].paint = self.sheet.get(id);
            }
        }
        for (i, e) in self.g.edges.iter_mut().enumerate() {
            e.paint = self.link_default.clone();
            if let Some(p) = self.links.get(&i) {
                e.paint.merge(p);
            }
        }
        if self.skipped > 0 {
            let s = if self.skipped == 1 { "" } else { "s" };
            self.g
                .warn(format!("{} line{s} could not be read", self.skipped));
        }
        self.clusters_as_ends();
        self.g
    }

    /// An edge that names a subgraph meets its border. Inside the layout it runs to a member.
    fn clusters_as_ends(&mut self) {
        let mut members: HashMap<usize, (usize, usize, usize)> = HashMap::new();
        for c in 0..self.g.clusters.len() {
            let Some(id) = &self.cluster_ids[c] else {
                continue;
            };
            let Some(&v) = self.ids.get(id) else { continue };
            if self.explicit.contains(&v) {
                continue;
            }
            let inside: Vec<usize> = (0..self.g.nodes.len())
                .filter(|&m| m != v && self.g.chain(self.g.nodes[m].cluster).contains(&c))
                .collect();
            match (inside.first(), inside.last()) {
                (Some(&first), Some(&last)) => {
                    members.insert(v, (first, last, c));
                }
                _ => {
                    // An empty subgraph that is linked draws as a box.
                    let label = self.g.clusters[c].title.clone();
                    self.g.nodes[v].label = label;
                }
            }
        }
        if members.is_empty() {
            return;
        }
        let Graph {
            nodes,
            edges,
            clusters,
            ..
        } = &mut self.g;
        let within = |v: usize, c: usize| {
            let mut at = match members.get(&v) {
                Some(m) => Some(m.2),
                None => nodes[v].cluster,
            };
            for _ in 0..=clusters.len() {
                match at {
                    Some(p) if p == c => return true,
                    Some(p) => at = clusters[p].parent,
                    None => break,
                }
            }
            false
        };
        for e in edges.iter_mut() {
            let (from, to) = (e.from, e.to);
            if let Some(&(_, last, c)) = members.get(&from) {
                e.from = last;
                e.from_cluster = (!within(to, c)).then_some(c);
            }
            if let Some(&(first, _, c)) = members.get(&to) {
                e.to = first;
                e.to_cluster = (!within(from, c)).then_some(c);
            }
        }
        // The stand-ins for subgraphs go.
        let mut kept = vec![usize::MAX; nodes.len()];
        let mut next = 0;
        for (v, slot) in kept.iter_mut().enumerate() {
            if !members.contains_key(&v) {
                *slot = next;
                next += 1;
            }
        }
        let mut v = 0;
        nodes.retain(|_| {
            v += 1;
            kept[v - 1] != usize::MAX
        });
        edges.retain_mut(|e| {
            e.from = kept[e.from];
            e.to = kept[e.to];
            e.from != usize::MAX && e.to != usize::MAX
        });
    }

    fn statement(&mut self, s: &str) -> Option<()> {
        let word = s
            .split(|c: char| c.is_whitespace() || c == ':')
            .next()
            .unwrap_or("");
        let rest = s[word.len()..].trim();
        match word {
            "subgraph" => self.subgraph(rest),
            "end" if rest.is_empty() => {
                self.stack.pop();
            }
            "title"
                if !rest.is_empty() && !rest.starts_with(['-', '=', '[', '(', '{', '<', '&']) =>
            {
                self.g.title = Some(plain(unquote(rest)));
            }
            "direction" if Direction::parse(rest).is_some() => {
                if self.stack.is_empty()
                    && self.g.edges.is_empty()
                    && let Some(d) = Direction::parse(rest)
                {
                    self.g.direction = d;
                }
            }
            "classDef" => self.sheet.define(rest),
            "class" if rest.contains(char::is_whitespace) => self.sheet.assign(rest),
            "style" if rest.contains(':') => self.sheet.style(rest),
            "linkStyle" => {
                let (targets, props) = rest.split_once(char::is_whitespace)?;
                let props = props.trim();
                let props = match props.strip_prefix("interpolate") {
                    Some(p) => p
                        .trim_start()
                        .split_once(char::is_whitespace)
                        .map_or("", |p| p.1),
                    None => props,
                };
                let style = paint(props);
                for target in targets.split(',').map(str::trim) {
                    if target == "default" {
                        self.link_default.merge(&style);
                    } else if let Ok(i) = target.parse::<usize>() {
                        self.links.entry(i).or_default().merge(&style);
                    }
                }
            }
            _ => self.chain(s)?,
        }
        Some(())
    }

    fn subgraph(&mut self, rest: &str) {
        let (id, title) = match rest.find('[') {
            Some(i) if rest.ends_with(']') => {
                let id = unquote(&rest[..i]);
                (
                    Some(id).filter(|i| !i.is_empty()),
                    plain(unquote(&rest[i + 1..rest.len() - 1])),
                )
            }
            _ => {
                let bare = !rest.starts_with('"')
                    && !rest.contains(char::is_whitespace)
                    && !rest.is_empty();
                (bare.then_some(rest), plain(unquote(rest)))
            }
        };
        let parent = self.stack.last().copied().flatten();
        if self.stack.len() >= MAX_DEPTH {
            self.stack.push(parent);
            return;
        }
        let c = self.g.cluster(Cluster {
            title,
            parent,
            ..Cluster::default()
        });
        if c.is_some() {
            self.cluster_ids.push(id.map(str::to_owned));
        }
        self.stack.push(c.or(parent));
    }

    /// `A --> B & C -.-> D`, read whole before anything is added.
    fn chain(&mut self, s: &str) -> Option<()> {
        // `e1@{ animate: true }` sets how a named edge moves.
        if let Some((id, _)) = s.split_once("@{")
            && self.edge_ids.contains(id.trim())
        {
            return Some(());
        }
        let mut c = Cursor::new(s);
        let mut groups = vec![group(&mut c)?];
        let mut links = Vec::new();
        loop {
            c.space();
            if c.done() {
                break;
            }
            links.push(link(&mut c)?);
            c.space();
            groups.push(group(&mut c)?);
        }
        let groups: Vec<Vec<usize>> = groups
            .into_iter()
            .map(|g| g.into_iter().filter_map(|n| self.node(n)).collect())
            .collect();
        for (link, pair) in links.into_iter().zip(groups.windows(2)) {
            if let Some(id) = &link.id {
                self.edge_ids.insert(id.clone());
            }
            for &from in &pair[0] {
                for &to in &pair[1] {
                    self.g.edge(Edge {
                        from,
                        to,
                        ..link.edge.clone()
                    });
                }
            }
        }
        Some(())
    }

    fn node(&mut self, n: Ref) -> Option<usize> {
        if let Some(class) = n.class {
            self.sheet.add(n.id, class);
        }
        let cluster = self.stack.last().copied().flatten();
        let v = match self.ids.get(n.id) {
            Some(&v) => v,
            None => {
                let v = self.g.node(Node {
                    id: n.id.to_owned(),
                    label: n.id.to_owned(),
                    cluster,
                    ..Node::default()
                })?;
                self.ids.insert(n.id.to_owned(), v);
                v
            }
        };
        let node = &mut self.g.nodes[v];
        if node.cluster.is_none() {
            node.cluster = cluster;
        }
        if let Some((label, shape)) = n.shape {
            if let Some(l) = label.filter(|l| !l.is_empty()) {
                node.label = l;
            }
            node.shape = shape;
            self.explicit.insert(v);
        }
        Some(v)
    }
}

struct Ref<'a> {
    id: &'a str,
    shape: Option<(Option<String>, Shape)>,
    class: Option<&'a str>,
}

struct Link {
    id: Option<String>,
    edge: Edge,
}

fn group<'a>(c: &mut Cursor<'a>) -> Option<Vec<Ref<'a>>> {
    let mut out = vec![node_ref(c)?];
    loop {
        c.space();
        if !c.eat("&") {
            return Some(out);
        }
        c.space();
        out.push(node_ref(c)?);
    }
}

fn node_ref<'a>(c: &mut Cursor<'a>) -> Option<Ref<'a>> {
    let id = c.ident()?;
    // A space before the bracket is common in hand-written sources.
    let save = c.i;
    c.space();
    if !matches!(c.peek(), Some('[' | '(' | '{')) {
        c.i = save;
    }
    let shape = shape(c);
    let class = if c.eat(":::") { c.ident() } else { None };
    Some(Ref { id, shape, class })
}

const SHAPES: &[(&str, &str, Shape)] = &[
    ("(((", ")))", Shape::DoubleCircle),
    ("([", "])", Shape::Stadium),
    ("[[", "]]", Shape::Subroutine),
    ("[(", ")]", Shape::Cylinder),
    ("((", "))", Shape::Circle),
    ("{{", "}}", Shape::Hexagon),
    (">", "]", Shape::Flag),
    ("[", "]", Shape::Rect),
    ("(-", "-)", Shape::Ellipse),
    ("(", ")", Shape::Round),
    ("{", "}", Shape::Diamond),
];

/// Where a bracket closes, past quotes and nested pairs of the same bracket.
fn find_close(s: &str, open: &str, close: &str) -> Option<usize> {
    let nested = open.len() == 1 && close.len() == 1 && open != ">";
    let (mut depth, mut quoted) = (1usize, false);
    for (i, c) in s.char_indices() {
        if c == '"' {
            quoted = !quoted;
        }
        if quoted {
            continue;
        }
        if s[i..].starts_with(close) {
            depth -= 1;
            if depth == 0 {
                return Some(i);
            }
        } else if nested && s[i..].starts_with(open) {
            depth += 1;
        }
    }
    // A stray quote in the label: take the first closer.
    s.find(close)
}

fn shape(c: &mut Cursor) -> Option<(Option<String>, Shape)> {
    if c.rest().starts_with("@{") {
        return at_shape(c);
    }
    for open in ["[/", "[\\"] {
        if c.rest().starts_with(open)
            && let Some(end) = find_close(&c.rest()[2..], "[", "]")
        {
            let inner = &c.rest()[2..2 + end];
            if let Some(close) = inner.chars().last().filter(|l| matches!(l, '/' | '\\')) {
                let shape = match (open, close) {
                    ("[/", '/') => Shape::LeanRight,
                    ("[/", _) => Shape::Trapezoid,
                    (_, '/') => Shape::TrapezoidAlt,
                    _ => Shape::LeanLeft,
                };
                let label = plain(unquote(&inner[..inner.len() - 1]));
                c.i += 2 + end + 1;
                return Some((Some(label), shape));
            }
        }
    }
    let &(open, close, shape) = SHAPES
        .iter()
        .find(|(open, ..)| c.rest().starts_with(open))?;
    let body = &c.rest()[open.len()..];
    let Some(end) = find_close(body, open, close) else {
        // An opener without its closer: the rest is the label.
        let label = plain(unquote(body.trim_end_matches([']', ')', '}'])));
        c.i = c.s.len();
        return Some((Some(label), Shape::Rect));
    };
    let label = plain(unquote(&body[..end]));
    c.i += open.len() + end + close.len();
    Some((Some(label), shape))
}

/// `@{ shape: cyl, label: "Postgres" }`
fn at_shape(c: &mut Cursor) -> Option<(Option<String>, Shape)> {
    let body = &c.rest()[2..];
    let end = find_close(body, "{", "}")?;
    let (mut label, mut shape) = (None, Shape::Rect);
    for part in commas(&body[..end]) {
        let Some((key, value)) = part.split_once(':') else {
            continue;
        };
        let value = unquote(value);
        match key.trim() {
            "shape" => shape = named(&value.to_ascii_lowercase()),
            "label" => label = Some(plain(value)),
            _ => {}
        }
    }
    c.i += 2 + end + 1;
    Some((label, shape))
}

fn named(name: &str) -> Shape {
    match name {
        "rounded" | "event" => Shape::Round,
        "stadium" | "pill" | "terminal" => Shape::Stadium,
        "subproc" | "fr-rect" | "subprocess" | "subroutine" | "framed-rectangle" | "procs"
        | "st-rect" | "processes" | "stacked-rectangle" => Shape::Subroutine,
        "cyl"
        | "cylinder"
        | "database"
        | "db"
        | "lin-cyl"
        | "disk"
        | "das"
        | "h-cyl"
        | "lined-cylinder"
        | "horizontal-cylinder"
        | "datastore"
        | "bow-rect"
        | "stored-data" => Shape::Cylinder,
        "circle" | "circ" | "sm-circ" | "small-circle" => Shape::Circle,
        "dbl-circ" | "double-circle" => Shape::DoubleCircle,
        "start" => Shape::Start,
        "stop" | "fr-circ" | "framed-circle" | "end" => Shape::End,
        "diam" | "diamond" | "decision" | "question" => Shape::Diamond,
        "hex" | "hexagon" | "prepare" => Shape::Hexagon,
        "lean-r" | "lean-right" | "in-out" => Shape::LeanRight,
        "lean-l" | "lean-left" | "out-in" => Shape::LeanLeft,
        "trap-b" | "trapezoid" | "trapezoid-bottom" | "priority" => Shape::Trapezoid,
        "trap-t" | "trapezoid-top" | "inv-trapezoid" | "manual" => Shape::TrapezoidAlt,
        "odd" | "flag" | "asymmetric" | "paper-tape" => Shape::Flag,
        "fork" | "join" => Shape::Bar,
        "text" => Shape::Bare,
        "notch-rect" | "card" | "comment" | "brace" | "braces" | "note" => Shape::Note,
        "ellipse" | "cloud" => Shape::Ellipse,
        _ => Shape::Rect,
    }
}

fn run<'a>(c: &mut Cursor<'a>) -> &'a str {
    let start = c.i;
    while c
        .peek()
        .is_some_and(|ch| matches!(ch, '-' | '=' | '.' | '~'))
    {
        c.bump();
    }
    &c.s[start..c.i]
}

fn end_head(c: &mut Cursor) -> Option<Arrowhead> {
    match c.peek() {
        Some('>') => {
            c.bump();
            Some(Arrowhead::Arrow)
        }
        Some(ch @ ('o' | 'x')) if c.second().is_none_or(|n| n.is_whitespace() || n == '|') => {
            c.bump();
            Some(if ch == 'o' {
                Arrowhead::Dot
            } else {
                Arrowhead::Bar
            })
        }
        _ => None,
    }
}

fn unquoted(s: &str, needle: &str) -> Option<usize> {
    let mut quoted = false;
    for (i, c) in s.char_indices() {
        if c == '"' {
            quoted = !quoted;
        }
        if !quoted && s[i..].starts_with(needle) {
            return Some(i);
        }
    }
    s.find(needle)
}

fn link(c: &mut Cursor) -> Option<Link> {
    // `A e1@--> B` names the edge.
    let save = c.i;
    let mut id = c.ident().map(str::to_owned);
    if id.is_none() || !c.eat("@") {
        c.i = save;
        id = None;
    }
    let start = if c.eat("<") {
        Some(Arrowhead::Arrow)
    } else if matches!(c.peek(), Some('o' | 'x')) && matches!(c.second(), Some('-' | '=')) {
        let dot = c.peek() == Some('o');
        c.bump();
        Some(if dot { Arrowhead::Dot } else { Arrowhead::Bar })
    } else {
        None
    };
    let first = run(c);
    if first.len() < 2 {
        return None;
    }
    let mut end = end_head(c);
    let mut body = first;
    let mut label = None;
    if end.is_none() && matches!(first, "--" | "==" | "-.") {
        let close = match first {
            "-." => ".-",
            f => f,
        };
        let at = unquoted(c.rest(), close)?;
        let text = plain(unquote(&c.rest()[..at]));
        if text.is_empty() {
            return None;
        }
        label = Some(text);
        c.i += at;
        body = run(c);
        end = end_head(c);
    }
    let (mut dash, mut thick, mut hidden) = (Dash::Solid, false, false);
    if body.contains('~') {
        hidden = true;
    } else if body.contains('=') {
        thick = true;
    } else if body.contains('.') {
        dash = Dash::Dashed;
    }
    let span = if dash == Dash::Dashed {
        body.matches('.').count()
    } else {
        body.len().saturating_sub(if end.is_none() { 2 } else { 1 })
    };
    let save = c.i;
    c.space();
    if c.eat("|") {
        let at = unquoted(c.rest(), "|")?;
        let text = plain(unquote(&c.rest()[..at]));
        c.i += at + 1;
        label = Some(text).filter(|t| !t.is_empty()).or(label);
    } else {
        c.i = save;
    }
    let edge = Edge {
        label,
        start,
        end,
        dash,
        thick,
        hidden,
        span: span.clamp(1, 8),
        ..Edge::default()
    };
    Some(Link { id, edge })
}

#[cfg(test)]
mod tests {
    use super::super::open;
    use super::*;

    fn read(text: &str) -> Graph {
        parse(&open(text).unwrap())
    }
    fn at<'a>(g: &'a Graph, label: &str) -> &'a Node {
        g.nodes
            .iter()
            .find(|n| n.label == label)
            .unwrap_or_else(|| panic!("no node {label}"))
    }
    fn pairs(g: &Graph) -> Vec<(String, String)> {
        g.edges
            .iter()
            .map(|e| (g.nodes[e.from].label.clone(), g.nodes[e.to].label.clone()))
            .collect()
    }

    #[test]
    fn every_node_shape_reads() {
        let cases = [
            ("A[x]", Shape::Rect),
            ("A(x)", Shape::Round),
            ("A([x])", Shape::Stadium),
            ("A[[x]]", Shape::Subroutine),
            ("A[(x)]", Shape::Cylinder),
            ("A((x))", Shape::Circle),
            ("A(((x)))", Shape::DoubleCircle),
            ("A{x}", Shape::Diamond),
            ("A{{x}}", Shape::Hexagon),
            ("A>x]", Shape::Flag),
            ("A[/x/]", Shape::LeanRight),
            ("A[\\x\\]", Shape::LeanLeft),
            ("A[/x\\]", Shape::Trapezoid),
            ("A[\\x/]", Shape::TrapezoidAlt),
            ("A@{ shape: cyl, label: \"x\" }", Shape::Cylinder),
            ("A@{ shape: diam, label: \"x\" }", Shape::Diamond),
        ];
        for (source, shape) in cases {
            let g = read(&format!("flowchart TD\n{source} --> B"));
            assert_eq!(g.nodes[0].label, "x", "{source}");
            assert_eq!(g.nodes[0].shape, shape, "{source}");
            assert_eq!(g.edges.len(), 1, "{source}");
        }
    }

    #[test]
    fn links_read_with_heads_labels_and_lines() {
        let one = |s: &str| {
            let g = read(&format!("graph LR\nA {s} B"));
            assert_eq!(g.edges.len(), 1, "{s}");
            g.edges[0].clone()
        };
        let e = one("-->|yes please|");
        assert_eq!(
            (e.label.as_deref(), e.end),
            (Some("yes please"), Some(Arrowhead::Arrow))
        );
        let e = one("-- text here -->");
        assert_eq!(e.label.as_deref(), Some("text here"));
        let e = one("--no-->");
        assert_eq!(e.label.as_deref(), Some("no"));
        let e = one("-. maybe .->");
        assert_eq!((e.label.as_deref(), e.dash), (Some("maybe"), Dash::Dashed));
        let e = one("== sure ==>");
        assert!(e.thick && e.label.as_deref() == Some("sure"));
        assert_eq!(one("---").end, None);
        assert_eq!(one("-.->").dash, Dash::Dashed);
        let e = one("<-->");
        assert_eq!(
            (e.start, e.end),
            (Some(Arrowhead::Arrow), Some(Arrowhead::Arrow))
        );
        assert_eq!(one("--o").end, Some(Arrowhead::Dot));
        assert_eq!(one("--x").end, Some(Arrowhead::Bar));
        assert!(one("~~~").hidden);
        assert_eq!(one("---->").span, 3);
        assert_eq!(one("e1@-->").end, Some(Arrowhead::Arrow));
        assert_eq!(
            one("-->|\"quoted | pipe\"|").label.as_deref(),
            Some("quoted | pipe")
        );
    }

    #[test]
    fn chains_and_groups_multiply() {
        let g = read("graph TD; A & B --> C & D --> E");
        assert_eq!(g.nodes.len(), 5);
        assert_eq!(g.edges.len(), 6);
        assert!(pairs(&g).contains(&("B".into(), "D".into())));
    }

    #[test]
    fn subgraphs_nest_and_can_be_linked() {
        let g = read(
            "flowchart LR\nsubgraph one [Front end]\n a --> b\n subgraph two\n  c\n end\nend\nsubgraph three\n d\nend\none --> three\nx --> two",
        );
        assert_eq!(g.clusters.len(), 3);
        assert_eq!(g.clusters[0].title, "Front end");
        assert_eq!(g.clusters[1].parent, Some(0));
        assert_eq!(g.nodes.len(), 5, "{:?}", g.nodes);
        let e = &g.edges[1];
        assert_eq!((e.from_cluster, e.to_cluster), (Some(0), Some(2)));
        assert_eq!(g.edges[2].to_cluster, Some(1));
        assert_eq!(at(&g, "c").cluster, Some(1));
    }

    #[test]
    fn labels_lose_quotes_and_breaks() {
        let g = read(
            "graph TD\nA[\"Say #quot;hi#quot;<br/>there\"] --> B[Load (fast) data]\nC[/api/v1]",
        );
        assert_eq!(g.nodes[0].label, "Say \"hi\"\nthere");
        assert_eq!(g.nodes[1].label, "Load (fast) data");
        assert_eq!(g.nodes[2].label, "/api/v1");
    }

    #[test]
    fn styles_and_classes_reach_nodes_and_links() {
        let g = read(
            "graph TD\nA:::hot --> B\nB --> C\nclassDef hot fill:#f96,color:#000\nclass C hot\nstyle B fill:#bbf,stroke:#f66\nlinkStyle 1 stroke:#ff3,stroke-width:4px",
        );
        assert_eq!(g.nodes[0].paint.fill.as_deref(), Some("#ff9966"));
        assert_eq!(g.nodes[2].paint.fill.as_deref(), Some("#ff9966"));
        assert_eq!(g.nodes[1].paint.stroke.as_deref(), Some("#ff6666"));
        assert_eq!(g.edges[1].paint.stroke.as_deref(), Some("#ffff33"));
        assert_eq!(g.edges[0].paint, Paint::default());
    }

    #[test]
    fn unreadable_lines_are_counted_not_fatal() {
        let g = read("graph TD\nA --> B\n??? nonsense\nB --> C\n-->\nend\nend");
        assert_eq!(g.edges.len(), 2);
        assert_eq!(g.warnings.len(), 1);
    }

    #[test]
    fn unicode_and_punctuated_ids() {
        let g = read("graph TD\nСервис-1 --> données.base\nA1[\"日本語\"] --> Сервис-1");
        assert_eq!(g.nodes.len(), 3);
        assert_eq!(g.nodes[1].label, "données.base");
    }
}
