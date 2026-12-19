//! State diagrams.
use super::super::graph::{Cluster, Direction, Edge, Graph, MAX_DEPTH, Node, Shape};
use super::super::text::{plain, unquote};
use super::{Cursor, Quiet, Sheet, Source, statements};
use crate::scene::{Arrowhead, Dash, Relation};
use std::collections::HashMap;

struct Parser {
    g: Graph,
    ids: HashMap<String, usize>,
    /// Composite states by name.
    composites: HashMap<String, usize>,
    /// Open composites; a region inside one is its own cluster.
    stack: Vec<(Option<usize>, bool)>,
    /// Start and end points, one pair per scope.
    points: HashMap<(Option<usize>, bool), usize>,
    sheet: Sheet,
    note: Option<(String, Vec<String>)>,
    skipped: usize,
}

pub fn parse(source: &Source) -> Graph {
    let mut p = Parser {
        g: Graph {
            title: source.title.clone(),
            ..Graph::default()
        },
        ids: HashMap::new(),
        composites: HashMap::new(),
        stack: vec![],
        points: HashMap::new(),
        sheet: Sheet::default(),
        note: None,
        skipped: 0,
    };
    let mut quiet = Quiet::new();
    for line in &source.body {
        if let Some((target, lines)) = &mut p.note {
            if line.eq_ignore_ascii_case("end note") {
                let (target, text) = (target.clone(), lines.join("\n"));
                p.note = None;
                p.add_note(&target, &text);
            } else if lines.len() < 40 {
                lines.push(line.clone());
            }
            continue;
        }
        if quiet.skips(line) {
            continue;
        }
        for s in statements(line) {
            p.braced(s);
        }
    }
    if let Some((target, lines)) = p.note.take() {
        p.add_note(&target, &lines.join("\n"));
    }
    p.finish()
}

impl Parser {
    /// Opens and closes braces that share a line with a statement.
    fn braced(&mut self, s: &str) {
        let s = s.trim();
        if s == "}" {
            self.close();
            return;
        }
        if s.starts_with("state ")
            && let Some(open) = s.find('{')
        {
            self.open(s[6..open].trim());
            let rest = s[open + 1..].trim();
            let (inner, closed) = match rest.rfind('}') {
                Some(at) => (rest[..at].trim(), true),
                None => (rest, false),
            };
            for part in statements(inner) {
                self.statement(part);
            }
            if closed {
                self.close();
            }
            return;
        }
        self.statement(s);
    }

    fn scope(&self) -> Option<usize> {
        self.stack.last().and_then(|s| s.0)
    }

    fn open(&mut self, head: &str) {
        let (label, id) = alias(head);
        let parent = self.scope();
        if self.stack.len() >= MAX_DEPTH {
            self.stack.push((parent, false));
            return;
        }
        let c = match self.composites.get(id) {
            Some(&c) => Some(c),
            None => self.g.cluster(Cluster {
                title: plain(&label),
                parent,
                ..Cluster::default()
            }),
        };
        if let Some(c) = c {
            self.composites.insert(id.to_owned(), c);
        }
        self.stack.push((c.or(parent), false));
    }

    fn close(&mut self) {
        if self.stack.pop().is_some_and(|top| top.1) {
            self.stack.pop();
        }
    }

    fn statement(&mut self, s: &str) {
        if s == "--" {
            self.divide();
            return;
        }
        let word = s
            .split(|c: char| c.is_whitespace() || c == ':')
            .next()
            .unwrap_or("");
        let rest = s[word.len()..].trim();
        match word {
            "title" => self.g.title = Some(plain(unquote(rest.trim_start_matches(':')))),
            "direction" => {
                if self.stack.is_empty()
                    && let Some(d) = Direction::parse(rest)
                {
                    self.g.direction = d;
                }
            }
            "note" | "Note" => self.begin_note(rest),
            "classDef" => self.sheet.define(rest),
            "class" if rest.contains(char::is_whitespace) => self.sheet.assign(rest),
            "style" if rest.contains(':') => self.sheet.style(rest),
            "scale" | "skinparam" => {}
            "state" => {
                let (head, kind) = match rest.find("<<").or_else(|| rest.find("[[")) {
                    Some(at) => (
                        rest[..at].trim(),
                        rest[at + 2..].trim_end_matches(['>', ']']).trim(),
                    ),
                    None => (rest, ""),
                };
                let (label, id) = alias(head);
                let Some(v) = self.state(id) else { return };
                let node = &mut self.g.nodes[v];
                if label != id {
                    node.label = plain(&label);
                }
                match kind {
                    "choice" => (node.shape, node.label) = (Shape::Diamond, String::new()),
                    "fork" | "join" => (node.shape, node.label) = (Shape::Bar, String::new()),
                    "start" => node.shape = Shape::Start,
                    "end" => node.shape = Shape::End,
                    _ => {}
                }
            }
            _ => {
                if self.transition(s).is_none() {
                    self.skipped += 1;
                }
            }
        }
    }

    /// Concurrent regions become clusters of their own.
    fn divide(&mut self) {
        let Some(&(Some(top), region)) = self.stack.last() else {
            return;
        };
        if region {
            let parent = self.g.clusters[top].parent;
            self.stack.pop();
            if let Some(c) = self.g.cluster(Cluster {
                parent,
                ..Cluster::default()
            }) {
                self.stack.push((Some(c), true));
            } else {
                self.stack.push((Some(top), true));
            }
            return;
        }
        // What came before the first divider is the first region.
        let Some(first) = self.g.cluster(Cluster {
            parent: Some(top),
            ..Cluster::default()
        }) else {
            return;
        };
        for node in &mut self.g.nodes {
            if node.cluster == Some(top) {
                node.cluster = Some(first);
            }
        }
        for cluster in self.g.clusters.iter_mut().take(first) {
            if cluster.parent == Some(top) {
                cluster.parent = Some(first);
            }
        }
        for is_end in [false, true] {
            if let Some(v) = self.points.remove(&(Some(top), is_end)) {
                self.points.insert((Some(first), is_end), v);
            }
        }
        if let Some(c) = self.g.cluster(Cluster {
            parent: Some(top),
            ..Cluster::default()
        }) {
            self.stack.push((Some(c), true));
        }
    }

    fn transition(&mut self, s: &str) -> Option<()> {
        let Some(at) = s.find("-->") else {
            // `id : description`, or a bare id.
            let (id, text) = s.split_once(':').unwrap_or((s, ""));
            let id = id.trim();
            let (id, class) = class_of(id);
            let mut c = Cursor::new(id);
            c.ident()?;
            if !c.done() {
                return None;
            }
            let v = self.state(id)?;
            if let Some(class) = class {
                self.sheet.add(id, class);
            }
            let text = plain(unquote(text.trim_start_matches(':')));
            if !text.is_empty() {
                let node = &mut self.g.nodes[v];
                node.label = if node.label == id {
                    text
                } else {
                    format!("{}\n{text}", node.label)
                };
            }
            return Some(());
        };
        let (from, rest) = (s[..at].trim(), &s[at + 3..]);
        // The label starts at the first single colon.
        let colon = rest.char_indices().find(|&(i, c)| {
            c == ':' && !rest[i + 1..].starts_with(':') && !rest[..i].ends_with(':')
        });
        let (to, label) = match colon {
            Some((i, _)) => (rest[..i].trim(), plain(&rest[i + 1..])),
            None => (rest.trim(), String::new()),
        };
        let from = self.end(from, false)?;
        let to = self.end(to, true)?;
        self.g.edge(Edge {
            from,
            to,
            label: Some(label).filter(|l| !l.is_empty()),
            end: Some(Arrowhead::Arrow),
            span: 1,
            relation: Some(Relation::Transition),
            ..Edge::default()
        });
        Some(())
    }

    fn end(&mut self, name: &str, target: bool) -> Option<usize> {
        let (name, class) = class_of(name);
        if name == "[*]" {
            let scope = self.scope();
            if let Some(&v) = self.points.get(&(scope, target)) {
                return Some(v);
            }
            let shape = if target { Shape::End } else { Shape::Start };
            let v = self.g.node(Node {
                id: format!(
                    "__{}{}",
                    if target { "end" } else { "start" },
                    self.g.nodes.len()
                ),
                shape,
                cluster: scope,
                ..Node::default()
            })?;
            self.points.insert((scope, target), v);
            return Some(v);
        }
        let name = unquote(name);
        if name.is_empty() || name.contains(char::is_whitespace) {
            return None;
        }
        if let Some(class) = class {
            self.sheet.add(name, class);
        }
        self.state(name)
    }

    fn state(&mut self, id: &str) -> Option<usize> {
        if id.is_empty() {
            return None;
        }
        let scope = self.scope();
        if let Some(&v) = self.ids.get(id) {
            if self.g.nodes[v].cluster.is_none() {
                self.g.nodes[v].cluster = scope;
            }
            return Some(v);
        }
        let v = self.g.node(Node {
            id: id.to_owned(),
            label: id.to_owned(),
            shape: Shape::Round,
            cluster: scope,
            ..Node::default()
        })?;
        self.ids.insert(id.to_owned(), v);
        Some(v)
    }

    fn begin_note(&mut self, rest: &str) {
        let lower = rest.to_ascii_lowercase();
        let target = ["left of ", "right of ", "over "]
            .iter()
            .find_map(|p| lower.strip_prefix(p).map(|_| &rest[p.len()..]));
        let Some(target) = target else {
            // `note "text" as N1`
            if let Some((text, _)) = rest.rsplit_once(" as ") {
                let label = plain(unquote(text));
                self.g.node(Node {
                    id: format!("note{}", self.g.nodes.len()),
                    label,
                    shape: Shape::Note,
                    cluster: self.scope(),
                    ..Node::default()
                });
            }
            return;
        };
        match target.split_once(':') {
            Some((id, text)) => self.add_note(id.trim(), text),
            None => self.note = Some((target.trim().to_owned(), vec![])),
        }
    }

    fn add_note(&mut self, target: &str, text: &str) {
        let label = plain(text);
        let Some(to) = self.state(target).filter(|_| !label.is_empty()) else {
            return;
        };
        let cluster = self.g.nodes[to].cluster;
        if let Some(from) = self.g.node(Node {
            id: format!("note{}", self.g.nodes.len()),
            label,
            shape: Shape::Note,
            cluster,
            ..Node::default()
        }) {
            self.g.edge(Edge {
                from,
                to,
                dash: Dash::Dotted,
                span: 1,
                ..Edge::default()
            });
        }
    }

    fn finish(mut self) -> Graph {
        for (id, &v) in &self.ids {
            self.g.nodes[v].paint = self.sheet.get(id);
        }
        for (id, &c) in &self.composites {
            self.g.clusters[c].paint = self.sheet.get(id);
        }
        // A transition to a composite meets its border.
        let mut stand_ins = vec![];
        for (id, &c) in &self.composites {
            let Some(&v) = self.ids.get(id) else { continue };
            let inside: Vec<usize> = (0..self.g.nodes.len())
                .filter(|&m| m != v && self.g.chain(self.g.nodes[m].cluster).contains(&c))
                .filter(|&m| self.g.nodes[m].shape != Shape::Note)
                .collect();
            let start = inside
                .iter()
                .find(|&&m| self.g.nodes[m].shape == Shape::Start);
            let end = inside
                .iter()
                .find(|&&m| self.g.nodes[m].shape == Shape::End);
            if let (Some(first), Some(last)) = (start.or(inside.first()), end.or(inside.last())) {
                stand_ins.push((v, c, *first, *last));
            }
        }
        // Outer composites first, so one nested in another resolves to its own member.
        stand_ins.sort_by_key(|s| (self.g.chain(Some(s.1)).len(), s.1));
        let real = |v: usize, entry: bool| {
            let mut v = v;
            let mut border = None;
            for _ in 0..=stand_ins.len() {
                let Some(s) = stand_ins.iter().find(|s| s.0 == v) else {
                    break;
                };
                border = border.or(Some(s.1));
                v = if entry { s.2 } else { s.3 };
            }
            (v, border)
        };
        let clusters = self.g.clusters.clone();
        let within = |v: usize, c: usize, nodes: &[Node]| {
            let mut at = nodes[v].cluster;
            for _ in 0..=clusters.len() {
                match at {
                    Some(p) if p == c => return true,
                    Some(p) => at = clusters[p].parent,
                    None => break,
                }
            }
            false
        };
        for e in &mut self.g.edges {
            let (from, to) = (real(e.from, false), real(e.to, true));
            e.from_cluster = from.1.filter(|&c| !within(to.0, c, &self.g.nodes));
            e.to_cluster = to.1.filter(|&c| !within(from.0, c, &self.g.nodes));
            (e.from, e.to) = (from.0, to.0);
        }
        let gone: Vec<usize> = stand_ins.iter().map(|s| s.0).collect();
        let mut kept = vec![usize::MAX; self.g.nodes.len()];
        let mut next = 0;
        for (v, slot) in kept.iter_mut().enumerate() {
            if !gone.contains(&v) {
                *slot = next;
                next += 1;
            }
        }
        let mut v = 0;
        self.g.nodes.retain(|_| {
            v += 1;
            kept[v - 1] != usize::MAX
        });
        self.g.edges.retain_mut(|e| {
            (e.from, e.to) = (kept[e.from], kept[e.to]);
            e.from != usize::MAX && e.to != usize::MAX
        });
        // State notation comes from the bundled UML shape pack: initial/final states, states,
        // choices and fork/join bars.
        for node in &mut self.g.nodes {
            let id = match node.shape {
                Shape::Start => Some("initial"),
                Shape::End => Some("final"),
                Shape::Round => Some("state"),
                Shape::Diamond => Some("choice"),
                Shape::Bar => Some("fork-join"),
                _ => None,
            };
            node.stencil = id.map(|id| ("uml".to_owned(), id.to_owned()));
        }
        if self.skipped > 0 {
            let s = if self.skipped == 1 { "" } else { "s" };
            self.g
                .warn(format!("{} line{s} could not be read", self.skipped));
        }
        self.g
    }
}

/// `"Long name" as id` or `id`.
fn alias(head: &str) -> (String, &str) {
    match head.rsplit_once(" as ") {
        Some((label, id)) => (unquote(label).to_owned(), id.trim()),
        None => {
            let id = unquote(head);
            (id.to_owned(), id)
        }
    }
}

fn class_of(name: &str) -> (&str, Option<&str>) {
    match name.split_once(":::") {
        Some((n, c)) => (n.trim(), Some(c.trim())),
        None => (name, None),
    }
}

#[cfg(test)]
mod tests {
    use super::super::open;
    use super::*;

    fn read(text: &str) -> Graph {
        parse(&open(text).unwrap())
    }

    #[test]
    fn states_transitions_and_points() {
        let g = read(
            "stateDiagram-v2\n[*] --> Still\nStill --> [*]\nStill --> Moving : go now\nMoving --> Still\nMoving --> Crash\nCrash --> [*]",
        );
        assert_eq!(g.nodes.len(), 5);
        assert_eq!(g.nodes.iter().filter(|n| n.shape == Shape::End).count(), 1);
        assert_eq!(g.edges[2].label.as_deref(), Some("go now"));
    }

    #[test]
    fn composites_become_clusters_and_meet_their_border() {
        let g = read(
            "stateDiagram-v2\n[*] --> First\nstate First {\n [*] --> second\n second --> [*]\n}\nFirst --> Done",
        );
        assert_eq!(g.clusters.len(), 1);
        assert!(g.nodes.iter().all(|n| n.label != "First"));
        assert_eq!(g.edges[0].to_cluster, Some(0));
        assert_eq!(g.edges[3].from_cluster, Some(0));
        assert_eq!(g.nodes[g.edges[0].to].shape, Shape::Start);
    }

    #[test]
    fn choices_forks_notes_descriptions_and_regions() {
        let g = read(
            "stateDiagram-v2\nstate if_state <<choice>>\nstate fork1 <<fork>>\nstate \"Long name\" as s2\ns3 : About three\nif_state --> s2: yes\nif_state --> s3: no\nnote right of s2 : short\nnote left of s3\n several\n lines\nend note\nstate Par {\n a --> b\n --\n c --> d\n}",
        );
        let shape = |s: Shape| g.nodes.iter().filter(|n| n.shape == s).count();
        assert_eq!(
            (shape(Shape::Diamond), shape(Shape::Bar), shape(Shape::Note)),
            (1, 1, 2)
        );
        assert!(g.nodes.iter().any(|n| n.label == "Long name"));
        assert!(g.nodes.iter().any(|n| n.label == "About three"));
        assert!(g.nodes.iter().any(|n| n.label == "several\nlines"));
        assert_eq!(g.clusters.len(), 3);
    }
}
