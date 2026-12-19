//! Mermaid sources: finding them, reading what every kind shares, and choosing the parser.
pub mod class;
pub mod er;
pub mod flowchart;
pub mod sequence;
pub mod state;

use super::build::{self, Canvas};
use super::colour;
use super::graph::Paint;
use super::text::{plain, unquote};
use crate::scene::{Dash, Hand};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Flowchart,
    Sequence,
    State,
    Class,
    Er,
    /// A kind with no shapes of ours, by the name people use for it.
    Other(&'static str),
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Flowchart => "flowchart",
            Kind::Sequence => "sequence diagram",
            Kind::State => "state diagram",
            Kind::Class => "class diagram",
            Kind::Er => "ER diagram",
            Kind::Other(name) => name,
        }
    }
}

const OTHERS: &[(&str, &str)] = &[
    ("pie", "pie chart"),
    ("gantt", "Gantt chart"),
    ("journey", "user journey"),
    ("gitGraph", "Git graph"),
    ("mindmap", "mindmap"),
    ("timeline", "timeline"),
    ("quadrantChart", "quadrant chart"),
    ("requirementDiagram", "requirement diagram"),
    ("C4Context", "C4 diagram"),
    ("C4Container", "C4 diagram"),
    ("C4Component", "C4 diagram"),
    ("C4Dynamic", "C4 diagram"),
    ("C4Deployment", "C4 diagram"),
    ("sankey-beta", "Sankey diagram"),
    ("sankey", "Sankey diagram"),
    ("xychart-beta", "XY chart"),
    ("xychart", "XY chart"),
    ("block-beta", "block diagram"),
    ("block", "block diagram"),
    ("packet-beta", "packet diagram"),
    ("packet", "packet diagram"),
    ("architecture-beta", "architecture diagram"),
    ("kanban", "kanban board"),
    ("radar-beta", "radar chart"),
    ("treemap-beta", "treemap"),
    ("zenuml", "ZenUML diagram"),
    ("info", "info diagram"),
];

pub struct Source {
    pub kind: Kind,
    pub title: Option<String>,
    /// What follows the keyword on its line.
    pub header: String,
    pub body: Vec<String>,
}

/// The longest source read.
const MAX_LINES: usize = 20_000;

/// Reads the part every kind shares. `None` when this is not Mermaid.
pub fn open(text: &str) -> Option<Source> {
    let mut title = None;
    let mut lines = text.trim_start_matches('\u{feff}').lines().peekable();
    while lines.peek().is_some_and(|l| l.trim().is_empty()) {
        lines.next();
    }
    // Front matter.
    if lines.peek().is_some_and(|l| l.trim() == "---") {
        lines.next();
        for line in lines.by_ref() {
            let line = line.trim();
            if line == "---" {
                break;
            }
            if let Some(t) = line.strip_prefix("title:") {
                title = Some(plain(unquote(t))).filter(|t| !t.is_empty());
            }
        }
    }
    let mut clean: Vec<String> = Vec::new();
    let mut directive = false;
    for line in lines.take(MAX_LINES) {
        let line = line.trim();
        if directive || line.starts_with("%%{") {
            directive = !line.contains("}%%");
            continue;
        }
        if line.is_empty() || line.starts_with("%%") {
            continue;
        }
        let line = match line.find(" %%") {
            Some(at) if line[..at].matches('"').count() % 2 == 0 => line[..at].trim_end(),
            _ => line,
        };
        // A quoted label may run over several lines.
        if let Some(last) = clean.last_mut()
            && clean_open(last)
            && last.len() < 4_000
        {
            last.push_str("<br/>");
            last.push_str(line);
            continue;
        }
        clean.push(line.to_owned());
    }
    let mut body = clean.into_iter();
    let first = body.next()?;
    let first = first.trim_end_matches(';').trim();
    let (word, header) = match first.find(|c: char| c.is_whitespace() || c == ';') {
        Some(at) => (&first[..at], first[at + 1..].trim()),
        None => (first, ""),
    };
    let kind = kind_of(word.trim_end_matches(':'))?;
    Some(Source {
        kind,
        title,
        header: header.to_owned(),
        body: body.collect(),
    })
}

fn clean_open(line: &str) -> bool {
    line.matches('"').count() % 2 == 1 && ["[\"", "(\"", "{\""].iter().any(|t| line.contains(t))
}

pub fn kind_of(word: &str) -> Option<Kind> {
    Some(match word {
        "graph" | "flowchart" | "flowchart-elk" | "flowchart-v2" => Kind::Flowchart,
        "sequenceDiagram" => Kind::Sequence,
        "stateDiagram" | "stateDiagram-v2" => Kind::State,
        "classDiagram" | "classDiagram-v2" => Kind::Class,
        "erDiagram" => Kind::Er,
        _ => Kind::Other(OTHERS.iter().find(|(k, _)| *k == word)?.1),
    })
}

/// Whether text reads as Mermaid and not as a sentence that happens to begin with one of its words.
pub fn looks_like(text: &str) -> Option<Kind> {
    let source = open(text)?;
    let body = || source.body.iter().take(400);
    let header = source.header.as_str();
    let sure = match source.kind {
        Kind::Flowchart => {
            let mut words = header.split(|c: char| c.is_whitespace() || c == ';');
            let direction = super::graph::Direction::parse(words.next().unwrap_or("")).is_some();
            let links = |l: &str| {
                ["--", "==", "-.", "~~~"].iter().any(|t| l.contains(t))
                    || l.ends_with([']', ')', '}'])
                    || l.starts_with("subgraph ")
            };
            let linked = links(header) || body().any(|l| links(l));
            (direction && (linked || body().next().is_none() || source.body.len() < 400))
                || (header.is_empty() && linked)
        }
        Kind::Sequence => {
            header.is_empty()
                || header.contains("->")
                || body().any(|l| l.contains("->") || l.starts_with("participant"))
        }
        Kind::State | Kind::Class | Kind::Er => {
            header.is_empty()
                || header == "{"
                || header.starts_with("direction")
                || header.contains("--")
        }
        Kind::Other("pie chart") => {
            let rest_ok =
                header.is_empty() || header.starts_with("title") || header.starts_with("showData");
            rest_ok && body().any(|l| l.contains(':') && l.ends_with(|c: char| c.is_ascii_digit()))
        }
        Kind::Other(_) => {
            let camel = text
                .trim_start()
                .chars()
                .take(24)
                .any(|c| c == '-' || c.is_ascii_uppercase());
            source.body.len() >= 2 && (header.is_empty() || camel && header.len() < 60)
        }
    };
    sure.then_some(source.kind)
}

/// Draws a Mermaid source, or says why it cannot.
pub fn import(text: &str, hand: Hand) -> Result<Canvas, String> {
    super::preflight::mermaid(text)?;
    let source = open(text).ok_or("This is not a Mermaid diagram")?;
    let empty = || format!("This Mermaid {} has nothing to draw", source.kind.name());
    match source.kind {
        Kind::Flowchart => {
            let graph = flowchart::parse(&source);
            if graph.nodes.is_empty() {
                Err(empty())
            } else {
                super::preflight::graph(graph.nodes.len(), graph.edges.len())?;
                Ok(build::build(&graph, hand))
            }
        }
        Kind::State => {
            let graph = state::parse(&source);
            if graph.nodes.is_empty() {
                Err(empty())
            } else {
                super::preflight::graph(graph.nodes.len(), graph.edges.len())?;
                Ok(build::build(&graph, hand))
            }
        }
        Kind::Class => {
            // The loose shapes reading keeps plain tables; the diagram block and the native UML
            // reading carry the class metadata.
            let graph = class::parse_loose(&source);
            if graph.nodes.is_empty() {
                Err(empty())
            } else {
                super::preflight::graph(graph.nodes.len(), graph.edges.len())?;
                Ok(build::build(&graph, hand))
            }
        }
        Kind::Er => {
            let graph = er::parse(&source);
            if graph.nodes.is_empty() {
                Err(empty())
            } else {
                super::preflight::graph(graph.nodes.len(), graph.edges.len())?;
                Ok(build::build(&graph, hand))
            }
        }
        Kind::Sequence => {
            let sequence = sequence::parse(&source);
            if sequence.people.is_empty() {
                Err(empty())
            } else {
                Ok(sequence::draw(&sequence, hand))
            }
        }
        Kind::Other(name) => Err(format!(
            "A Mermaid {name} cannot become shapes. Paste it as a picture or as code."
        )),
    }
}

/// Statements of a line, split at semicolons outside quotes, brackets and entities.
pub fn statements(line: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let (mut start, mut quoted, mut depth) = (0, false, 0i32);
    for (i, c) in line.char_indices() {
        match c {
            '"' => quoted = !quoted,
            '[' | '(' | '{' if !quoted => depth += 1,
            ']' | ')' | '}' if !quoted => depth -= 1,
            ';' if !quoted && depth <= 0 => {
                let entity = line[start..i].rfind(['#', '&']).is_some_and(|h| {
                    let name = &line[start + h + 1..i];
                    !name.is_empty()
                        && name.len() < 8
                        && name.bytes().all(|b| b.is_ascii_alphanumeric())
                });
                if !entity {
                    out.push(line[start..i].trim());
                    start = i + 1;
                }
            }
            _ => {}
        }
    }
    out.push(line[start..].trim());
    out.retain(|s| !s.is_empty());
    out
}

/// A place in a statement.
pub struct Cursor<'a> {
    pub s: &'a str,
    pub i: usize,
}

impl<'a> Cursor<'a> {
    pub fn new(s: &'a str) -> Self {
        Cursor { s, i: 0 }
    }
    pub fn rest(&self) -> &'a str {
        &self.s[self.i..]
    }
    pub fn done(&self) -> bool {
        self.i >= self.s.len()
    }
    pub fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }
    pub fn second(&self) -> Option<char> {
        self.rest().chars().nth(1)
    }
    pub fn bump(&mut self) {
        self.i += self.peek().map_or(0, char::len_utf8);
    }
    pub fn eat(&mut self, token: &str) -> bool {
        let found = self.rest().starts_with(token);
        if found {
            self.i += token.len();
        }
        found
    }
    pub fn space(&mut self) {
        while self.peek().is_some_and(char::is_whitespace) {
            self.bump();
        }
    }
    /// An identifier: letters, digits, `_`, and `-`, `.` or `/` inside it.
    pub fn ident(&mut self) -> Option<&'a str> {
        let start = self.i;
        let word = |c: char| c.is_alphanumeric() || c == '_';
        while let Some(c) = self.peek() {
            let joins =
                matches!(c, '-' | '.' | '/') && self.i > start && self.second().is_some_and(word);
            if word(c) || joins {
                self.bump();
            } else {
                break;
            }
        }
        (self.i > start).then(|| &self.s[start..self.i])
    }
}

/// Parts split at commas outside quotes and parentheses.
pub fn commas(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let (mut start, mut quoted, mut depth) = (0, false, 0);
    for (i, c) in s.char_indices() {
        match c {
            '"' => quoted = !quoted,
            '(' if !quoted => depth += 1,
            ')' if !quoted => depth -= 1,
            ',' if !quoted && depth <= 0 => {
                out.push(s[start..i].trim());
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(s[start..].trim());
    out.retain(|p| !p.is_empty());
    out
}

/// CSS-like properties of `style` and `classDef`.
pub fn paint(props: &str) -> Paint {
    let mut out = Paint::default();
    for part in commas(props).into_iter().flat_map(|p| p.split(';')) {
        let Some((key, value)) = part.split_once(':') else {
            continue;
        };
        let value = value
            .trim()
            .trim_end_matches(';')
            .trim_end_matches("!important")
            .trim();
        match key.trim() {
            "fill" | "background" | "background-color" => {
                out.fill = colour::css(value).or(out.fill)
            }
            "stroke" | "border-color" => out.stroke = colour::css(value).or(out.stroke),
            "color" => {
                out.text = colour::css(value)
                    .filter(|c| c != "transparent")
                    .or(out.text)
            }
            "stroke-width" | "border-width" => {
                let number: String = value
                    .chars()
                    .take_while(|c| c.is_ascii_digit() || *c == '.')
                    .collect();
                out.width = number
                    .parse::<f32>()
                    .ok()
                    .map(|w| w.clamp(0.0, 12.0))
                    .or(out.width);
            }
            "stroke-dasharray" => {
                let first = value
                    .split([' ', ','])
                    .find_map(|v| v.parse::<f32>().ok())
                    .unwrap_or(5.0);
                out.dash = Some(if value == "0" || value == "none" {
                    Dash::Solid
                } else if first <= 3.0 {
                    Dash::Dotted
                } else {
                    Dash::Dashed
                });
            }
            _ => {}
        }
    }
    out
}

/// Classes and styles a diagram defines, by name.
#[derive(Default)]
pub struct Sheet {
    classes: std::collections::HashMap<String, Paint>,
    uses: std::collections::HashMap<String, Vec<String>>,
    direct: std::collections::HashMap<String, Paint>,
}

impl Sheet {
    /// `classDef a,b fill:#fff`
    pub fn define(&mut self, rest: &str) {
        let Some((names, props)) = rest.trim().split_once(char::is_whitespace) else {
            return;
        };
        let style = paint(props);
        for name in names
            .split(',')
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .take(50)
        {
            if self.classes.len() < 500 {
                self.classes
                    .entry(name.to_owned())
                    .or_default()
                    .merge(&style);
            }
        }
    }
    /// `class a,b name`
    pub fn assign(&mut self, rest: &str) {
        let Some((ids, class)) = rest.trim().rsplit_once(char::is_whitespace) else {
            return;
        };
        for id in ids
            .split(',')
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .take(500)
        {
            self.add(id, class.trim().trim_end_matches(';'));
        }
    }
    pub fn add(&mut self, id: &str, class: &str) {
        self.uses
            .entry(id.to_owned())
            .or_default()
            .push(class.to_owned());
    }
    /// `style a,b fill:#fff`
    pub fn style(&mut self, rest: &str) {
        let Some((ids, props)) = rest.trim().split_once(char::is_whitespace) else {
            return;
        };
        let style = paint(props);
        for id in ids
            .split(',')
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .take(500)
        {
            self.direct.entry(id.to_owned()).or_default().merge(&style);
        }
    }
    pub fn get(&self, id: &str) -> Paint {
        let mut out = self.classes.get("default").cloned().unwrap_or_default();
        for class in self.uses.get(id).into_iter().flatten() {
            if let Some(p) = self.classes.get(class) {
                out.merge(p);
            }
        }
        if let Some(p) = self.direct.get(id) {
            out.merge(p);
        }
        out
    }
}

/// Skips `accTitle`, `accDescr` and their blocks, and similar lines that draw nothing.
pub struct Quiet {
    block: bool,
}

impl Quiet {
    pub fn new() -> Self {
        Quiet { block: false }
    }
    pub fn skips(&mut self, line: &str) -> bool {
        if self.block {
            self.block = !line.contains('}');
            return true;
        }
        let word = line
            .split(|c: char| c.is_whitespace() || c == ':' || c == '{')
            .next()
            .unwrap_or("");
        match word {
            "accTitle" | "accDescr" => {
                self.block = line.contains('{') && !line.contains('}');
                true
            }
            "click" | "callback" | "link" | "links" | "href" | "cssClass" | "hide"
            | "properties" | "details" => true,
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn front_matter_comments_and_directives_are_read_past() {
        let s = open("---\ntitle: \"My flow\"\nconfig:\n  theme: dark\n---\n%%{init: {\n 'theme':'base'\n}}%%\n%% hi\nflowchart LR\n  A --> B %% trailing\n").unwrap();
        assert_eq!(s.kind, Kind::Flowchart);
        assert_eq!(s.title.as_deref(), Some("My flow"));
        assert_eq!(s.header, "LR");
        assert_eq!(s.body, ["A --> B"]);
    }

    #[test]
    fn sentences_are_not_mermaid() {
        for text in [
            "graph theory is the study of graphs",
            "Graph the results -- then send them",
            "block the sender",
            "info about the meeting",
            "journey to the west",
            "pie is good\nwith cream",
            "timeline: we ship on Friday",
            "packet loss is high",
            "state of the art",
            "graph\nof the function",
        ] {
            assert_eq!(looks_like(text), None, "{text}");
        }
        for text in [
            "graph TD\nA-->B",
            "graph LR; A-->B;",
            "flowchart\n A --> B",
            "sequenceDiagram\nA->>B: hi",
            "erDiagram\nA ||--o{ B : has",
            "pie title Pets\n \"Dogs\" : 386\n \"Cats\" : 85",
            "gantt\n title A\n section S\n Task :a1, 2024-01-01, 30d",
            "mindmap\n root\n  A\n  B",
        ] {
            assert!(looks_like(text).is_some(), "{text}");
        }
    }

    #[test]
    fn semicolons_split_but_entities_do_not() {
        assert_eq!(statements("A-->B; B-->C;"), ["A-->B", "B-->C"]);
        assert_eq!(
            statements("A[#quot;x#quot;] --> B"),
            ["A[#quot;x#quot;] --> B"]
        );
        assert_eq!(statements("A[\"a; b\"] --> B"), ["A[\"a; b\"] --> B"]);
    }

    #[test]
    fn styles_merge_in_order() {
        let mut s = Sheet::default();
        s.define("hot fill:#f96,stroke:rgb(1,2,3),stroke-width:4px,stroke-dasharray: 5 5");
        s.assign("a,b hot");
        s.style("a color:white");
        let p = s.get("a");
        assert_eq!(p.fill.as_deref(), Some("#ff9966"));
        assert_eq!(p.stroke.as_deref(), Some("#010203"));
        assert_eq!(p.text.as_deref(), Some("#ffffff"));
        assert_eq!(p.dash, Some(Dash::Dashed));
        assert_eq!(s.get("c"), Paint::default());
    }
}
