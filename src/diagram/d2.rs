//! The D2 subset: a line-based parser that lands in the same graph and sequence models Mermaid
//! uses, so layout, marks, replay and export need no D2-specific code.
use super::Model;
use crate::import::colour;
use crate::import::graph::{Cluster, Direction, Edge, Graph, MAX_DEPTH, Node, Paint, Shape};
use crate::import::mermaid::er::{self, Column};
use crate::import::mermaid::sequence::{Event, Message, Person, Sequence};
use crate::import::text::plain;
use crate::scene::{Arrowhead, Dash};
use crate::source_element::SourceError;
use std::collections::HashMap;

/// The marker prefix block strings are replaced with before line splitting.
const BLOCK: char = '\u{1}';

#[derive(Clone, Debug)]
struct Statement {
    line: u32,
    text: String,
}

#[derive(Clone, Debug)]
struct Block {
    line: u32,
    head: String,
    body: Vec<Item>,
}

#[derive(Clone, Debug)]
enum Item {
    Stmt(Statement),
    Block(Block),
}

#[derive(Clone, Debug)]
struct LogicalLine {
    line: u32,
    text: String,
}

/// Replaces block strings with placeholders and strips comments, keeping source line numbers.
fn preprocess(text: &str) -> Result<(Vec<LogicalLine>, HashMap<String, String>), SourceError> {
    let mut out = Vec::new();
    let mut blocks = HashMap::new();
    let raw_lines: Vec<&str> = text.trim_start_matches('\u{feff}').lines().collect();
    let mut i = 0usize;
    while i < raw_lines.len() {
        let line_no = i as u32 + 1;
        let raw = raw_lines[i];
        let clean = strip_comment(raw);
        let trimmed = clean.trim();
        if trimmed.is_empty() {
            i += 1;
            continue;
        }
        // A block string value: `key: |md` or `key: |...|`.
        if let Some((prefix, value_part)) = split_colon(&clean) {
            let v = value_part.trim();
            if let Some(after) = v.strip_prefix('|') {
                let (_tag, rest) = split_tag(after);
                let single = rest.find('|');
                if let Some(close) = single {
                    let body = &rest[..close];
                    let id = blocks.len();
                    let marker = format!("{BLOCK}b{id}{BLOCK}");
                    blocks.insert(marker.clone(), markdown_text(body));
                    out.push(LogicalLine {
                        line: line_no,
                        text: format!("{prefix}: {marker}"),
                    });
                    let tail = rest[close + 1..].trim();
                    if !tail.is_empty() {
                        // Anything after the closing delimiter is ignored.
                    }
                    i += 1;
                    continue;
                }
                let id = blocks.len();
                let marker = format!("{BLOCK}b{id}{BLOCK}");
                let mut content: Vec<String> = Vec::new();
                if !rest.trim().is_empty() {
                    content.push(rest.trim().to_owned());
                }
                i += 1;
                let mut closed = false;
                while i < raw_lines.len() {
                    let line = raw_lines[i];
                    if line.trim() == "|" {
                        closed = true;
                        i += 1;
                        break;
                    }
                    content.push(line.to_owned());
                    i += 1;
                }
                if !closed {
                    return Err(line_error(line_no, "block string is not closed"));
                }
                blocks.insert(marker.clone(), markdown_text(&content.join("\n")));
                out.push(LogicalLine {
                    line: line_no,
                    text: format!("{prefix}: {marker}"),
                });
                continue;
            }
        }
        out.push(LogicalLine {
            line: line_no,
            text: clean.trim_end().to_owned(),
        });
        i += 1;
    }
    Ok((out, blocks))
}

/// Splits the optional tag after an opening `|`: `md`, `latex`, `code` or empty.
fn split_tag(s: &str) -> (&str, &str) {
    for tag in ["md", "latex", "code", "text"] {
        if let Some(rest) = s.strip_prefix(tag)
            && (rest.is_empty() || rest.starts_with(char::is_whitespace) || rest.starts_with('|'))
        {
            return (tag, rest.trim_start());
        }
    }
    ("", s)
}

/// Strips `#` comments outside quotes, leaving unquoted hex colours alone.
fn strip_comment(line: &str) -> String {
    let mut out = String::new();
    let mut quoted = false;
    let mut escaped = false;
    let chars: Vec<char> = line.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        if quoted {
            out.push(c);
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                quoted = false;
            }
            continue;
        }
        if c == '"' {
            quoted = true;
            out.push(c);
            continue;
        }
        if c == '#' {
            let at_start = out.trim().is_empty();
            let rest: String = chars[i + 1..].iter().collect();
            let hex_len = rest.chars().take_while(|ch| ch.is_ascii_hexdigit()).count();
            let hex_colour = matches!(hex_len, 3 | 4 | 6 | 8)
                && rest.chars().nth(hex_len).is_none_or(char::is_whitespace);
            if at_start || !hex_colour {
                break;
            }
        }
        out.push(c);
    }
    out
}

/// Markdown block strings become plain text labels.
fn markdown_text(text: &str) -> String {
    let mut out = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            continue;
        }
        let mut content = trimmed;
        if let Some(rest) = content.strip_prefix('#') {
            content = rest.trim_start_matches('#').trim_start();
        }
        if let Some(rest) = content
            .strip_prefix("- ")
            .or_else(|| content.strip_prefix("* "))
            .or_else(|| content.strip_prefix("+ "))
        {
            content = rest;
        }
        out.push(clean_inline_markdown(content));
    }
    let joined = out.join("\n");
    plain(&joined)
}

fn clean_inline_markdown(text: &str) -> String {
    let mut out = String::new();
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        let c = chars[i];
        if c == '`' {
            i += 1;
            continue;
        }
        if (c == '*' || c == '_') && i + 1 < chars.len() && chars[i + 1] == c {
            i += 2;
            continue;
        }
        if c == '[' {
            // [text](url) -> text
            if let Some(close) = chars[i + 1..].iter().position(|&ch| ch == ']') {
                let mid = i + 1 + close;
                if mid + 1 < chars.len() && chars[mid + 1] == '(' {
                    let rest = &chars[mid + 1..];
                    if let Some(end) = rest.iter().position(|&ch| ch == ')') {
                        for &ch in &chars[i + 1..mid] {
                            out.push(ch);
                        }
                        i = mid + 1 + end + 1;
                        continue;
                    }
                }
            }
        }
        out.push(c);
        i += 1;
    }
    out
}

fn line_error(line: u32, message: impl Into<String>) -> SourceError {
    SourceError {
        line: Some(line),
        message: message.into(),
    }
}

/// Splits at the first colon outside quotes.
fn split_colon(s: &str) -> Option<(&str, &str)> {
    let mut quoted = false;
    let mut escaped = false;
    for (i, c) in s.char_indices() {
        if quoted {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                quoted = false;
            }
            continue;
        }
        match c {
            '"' => quoted = true,
            ':' => return Some((&s[..i], &s[i + 1..])),
            _ => {}
        }
    }
    None
}

fn find_outside(s: &str, needle: &str) -> Option<usize> {
    let mut quoted = false;
    let mut escaped = false;
    for (i, c) in s.char_indices() {
        if quoted {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                quoted = false;
            }
            continue;
        }
        if c == '"' {
            quoted = true;
            continue;
        }
        if s[i..].starts_with(needle) {
            return Some(i);
        }
    }
    None
}

fn find_arrow(s: &str) -> Option<(usize, &'static str)> {
    let mut quoted = false;
    let mut escaped = false;
    for (i, c) in s.char_indices() {
        if quoted {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                quoted = false;
            }
            continue;
        }
        if c == '"' {
            quoted = true;
            continue;
        }
        for op in ["<->", "->", "<-", "--"] {
            if s[i..].starts_with(op) {
                return Some((i, op));
            }
        }
    }
    None
}

fn unquote_d2(s: &str) -> String {
    let t = s.trim();
    if t.len() >= 2 && t.starts_with('"') && t.ends_with('"') {
        let inner = &t[1..t.len() - 1];
        let mut out = String::new();
        let mut chars = inner.chars();
        while let Some(c) = chars.next() {
            if c == '\\' {
                match chars.next() {
                    Some('n') => out.push('\n'),
                    Some('t') => out.push('\t'),
                    Some('"') => out.push('"'),
                    Some('\\') => out.push('\\'),
                    Some(other) => {
                        out.push('\\');
                        out.push(other);
                    }
                    None => out.push('\\'),
                }
            } else {
                out.push(c);
            }
        }
        out
    } else if t.len() >= 2
        && ((t.starts_with('\'') && t.ends_with('\'')) || (t.starts_with('`') && t.ends_with('`')))
    {
        t[1..t.len() - 1].to_owned()
    } else {
        t.to_owned()
    }
}

fn is_marker(s: &str) -> bool {
    let t = s.trim();
    t.len() >= 3 && t.starts_with(BLOCK) && t.ends_with(BLOCK)
}

fn value_text(raw: &str, blocks: &HashMap<String, String>) -> String {
    let t = raw.trim();
    if is_marker(t) {
        return blocks.get(t).cloned().unwrap_or_default();
    }
    unquote_d2(t)
}

fn label_text(raw: &str, blocks: &HashMap<String, String>) -> String {
    let value = value_text(raw, blocks);
    plain(&value)
}

fn parse_path(s: &str) -> Result<Vec<String>, String> {
    let mut parts = Vec::new();
    let mut start = 0usize;
    let mut quoted = false;
    let mut escaped = false;
    for (i, c) in s.char_indices() {
        if quoted {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                quoted = false;
            }
            continue;
        }
        match c {
            '"' => quoted = true,
            '.' => {
                let piece = s[start..i].trim();
                if piece.is_empty() {
                    return Err("empty name around '.'".into());
                }
                parts.push(unquote_d2(piece));
                start = i + 1;
            }
            _ => {}
        }
    }
    let piece = s[start..].trim();
    if piece.is_empty() {
        return Err("missing name".into());
    }
    parts.push(unquote_d2(piece));
    if parts.iter().any(|p| p.is_empty()) {
        return Err("empty name".into());
    }
    Ok(parts)
}

fn full_id(path: &[String]) -> String {
    path.join(".")
}

fn join(prefix: &[String], rest: &[String]) -> Vec<String> {
    let mut out = prefix.to_vec();
    out.extend_from_slice(rest);
    out
}

/// Turns logical lines into a tree of statements and `{}` blocks.
type Frame = (Vec<Item>, Option<(u32, String)>);

fn build_tree(lines: &[LogicalLine]) -> Result<Vec<Item>, SourceError> {
    let mut stack: Vec<Frame> = vec![(Vec::new(), None)];
    let mut buffer = String::new();
    let mut buf_line: Option<u32> = None;
    let mut quoted = false;
    let mut escaped = false;
    for logical in lines {
        for c in logical.text.chars() {
            if quoted {
                buffer.push(c);
                if escaped {
                    escaped = false;
                } else if c == '\\' {
                    escaped = true;
                } else if c == '"' {
                    quoted = false;
                }
                continue;
            }
            match c {
                '"' => {
                    if buf_line.is_none() {
                        buf_line = Some(logical.line);
                    }
                    quoted = true;
                    buffer.push(c);
                }
                '{' => {
                    let line = buf_line.unwrap_or(logical.line);
                    let head = buffer.trim().to_owned();
                    if head.is_empty() {
                        return Err(line_error(line, "a block needs a name before '{'"));
                    }
                    if stack.len() > MAX_DEPTH {
                        return Err(line_error(line, "blocks are nested too deeply"));
                    }
                    buffer.clear();
                    buf_line = None;
                    stack.push((Vec::new(), Some((line, head))));
                }
                '}' => {
                    flush_stmt(&mut stack, &mut buffer, &mut buf_line);
                    if stack.len() <= 1 {
                        return Err(line_error(logical.line, "unexpected '}'"));
                    }
                    let (body, head) = stack.pop().expect("block frame");
                    let (line, head) = head.expect("block head");
                    let parent = stack.last_mut().expect("root frame");
                    parent.0.push(Item::Block(Block { line, head, body }));
                }
                ';' => {
                    flush_stmt(&mut stack, &mut buffer, &mut buf_line);
                }
                _ => {
                    if !c.is_whitespace() && buf_line.is_none() {
                        buf_line = Some(logical.line);
                    }
                    buffer.push(c);
                }
            }
        }
        if quoted {
            return Err(line_error(logical.line, "quoted text is not closed"));
        }
        flush_stmt(&mut stack, &mut buffer, &mut buf_line);
    }
    if stack.len() > 1 {
        let (_, head) = stack.last().expect("open block");
        let line = head.as_ref().map_or(1, |(line, _)| *line);
        return Err(line_error(line, "block is not closed; missing '}'"));
    }
    Ok(stack.pop().expect("root").0)
}

fn flush_stmt(stack: &mut [Frame], buffer: &mut String, buf_line: &mut Option<u32>) {
    let text = buffer.trim().to_owned();
    if !text.is_empty() {
        let line = buf_line.unwrap_or(1);
        if let Some(frame) = stack.last_mut() {
            frame.0.push(Item::Stmt(Statement { line, text }));
        }
    }
    buffer.clear();
    *buf_line = None;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Op {
    Forward,
    Backward,
    Both,
    Plain,
}

#[derive(Clone, Debug)]
struct EdgeParts {
    keys: Vec<String>,
    ops: Vec<Op>,
    label: Option<String>,
}

fn parse_edge_parts(text: &str) -> Result<Option<EdgeParts>, String> {
    let text = text.trim();
    let Some((arrow_at, _)) = find_arrow(text) else {
        return Ok(None);
    };
    if let Some(colon_at) = find_outside(text, ":")
        && colon_at < arrow_at
    {
        return Ok(None);
    }
    let (chain_part, label_part) = match split_colon(text) {
        Some((before, after)) => (before.trim(), Some(after.trim())),
        None => (text, None),
    };
    let mut keys = Vec::new();
    let mut ops = Vec::new();
    let mut start = 0usize;
    let mut quoted = false;
    let mut escaped = false;
    let mut i = 0usize;
    while i < chain_part.len() {
        let c = chain_part[i..].chars().next().unwrap_or('\0');
        if quoted {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                quoted = false;
            }
            i += c.len_utf8();
            continue;
        }
        if c == '"' {
            quoted = true;
            i += c.len_utf8();
            continue;
        }
        let op = if chain_part[i..].starts_with("<->") {
            Some((3usize, Op::Both))
        } else if chain_part[i..].starts_with("->") {
            Some((2usize, Op::Forward))
        } else if chain_part[i..].starts_with("<-") {
            Some((2usize, Op::Backward))
        } else if chain_part[i..].starts_with("--") {
            Some((2usize, Op::Plain))
        } else {
            None
        };
        if let Some((len, op)) = op {
            let piece = chain_part[start..i].trim();
            if piece.is_empty() {
                return Err("an edge is missing a node before an arrow".into());
            }
            keys.push(unquote_d2(piece));
            ops.push(op);
            i += len;
            start = i;
            continue;
        }
        i += c.len_utf8();
    }
    let piece = chain_part[start..].trim();
    if piece.is_empty() {
        return Err("an edge is missing a node after an arrow".into());
    }
    keys.push(unquote_d2(piece));
    if keys.len() < 2 || ops.len() + 1 != keys.len() {
        return Err("could not read this edge".into());
    }
    Ok(Some(EdgeParts {
        keys,
        ops,
        label: label_part.map(|l| l.to_owned()),
    }))
}

#[derive(Clone, Debug, Default)]
struct D2Style {
    fill: Option<String>,
    stroke: Option<String>,
    text: Option<String>,
    bold: Option<bool>,
    width: Option<f32>,
    dash: Option<Dash>,
    opacity: Option<f32>,
}

impl D2Style {
    fn merge(&mut self, other: &D2Style) {
        self.fill = other.fill.clone().or(self.fill.take());
        self.stroke = other.stroke.clone().or(self.stroke.take());
        self.text = other.text.clone().or(self.text.take());
        self.bold = other.bold.or(self.bold);
        self.width = other.width.or(self.width);
        self.dash = other.dash.or(self.dash);
        self.opacity = other.opacity.or(self.opacity);
    }

    fn set(&mut self, prop: &str, raw: &str) {
        let value = unquote_d2(raw.trim());
        match prop.trim().to_ascii_lowercase().as_str() {
            "fill" => {
                if let Some(c) = colour::css(&value) {
                    self.fill = Some(c);
                }
            }
            "stroke" => {
                if let Some(c) = colour::css(&value) {
                    self.stroke = Some(c);
                }
            }
            "font-color" | "color" => {
                if let Some(c) = colour::css(&value).filter(|c| c != "transparent") {
                    self.text = Some(c);
                }
            }
            "bold" => {
                let lower = value.trim().to_ascii_lowercase();
                match lower.as_str() {
                    "true" | "yes" | "1" | "on" => self.bold = Some(true),
                    "false" | "no" | "0" | "off" => self.bold = Some(false),
                    _ => {}
                }
            }
            "stroke-width" => {
                if let Ok(w) = value.parse::<f32>() {
                    self.width = Some(w.clamp(0.0, 12.0));
                }
            }
            "stroke-dash" => {
                let lower = value.to_ascii_lowercase();
                self.dash = Some(match lower.as_str() {
                    "solid" | "0" | "none" => Dash::Solid,
                    "dashed" | "dash" => Dash::Dashed,
                    "dotted" | "dot" => Dash::Dotted,
                    _ => {
                        let first = value
                            .split([' ', ','])
                            .find_map(|p| p.parse::<f32>().ok())
                            .unwrap_or(5.0);
                        if first <= 0.0 {
                            Dash::Solid
                        } else if first <= 3.0 {
                            Dash::Dotted
                        } else {
                            Dash::Dashed
                        }
                    }
                });
            }
            "opacity" => {
                let parsed = if let Some(percent) = value.strip_suffix('%') {
                    percent.parse::<f32>().ok().map(|v| v / 100.0)
                } else {
                    value.parse::<f32>().ok()
                };
                if let Some(opacity) = parsed {
                    self.opacity = Some(opacity.clamp(0.0, 1.0));
                }
            }
            _ => {}
        }
    }

    fn paint(&self) -> Paint {
        let opacity = self.opacity.unwrap_or(1.0);
        let fade = |c: &Option<String>| c.as_deref().map(|colour| colour::fade(colour, opacity));
        let text = if self.text.is_some() {
            fade(&self.text)
        } else {
            // An opaque D2 fill decides its own ink, so a light style stays readable on dark paper.
            self.fill
                .as_deref()
                .filter(|fill| colour::rgba(fill).is_some_and(|[_, _, _, a]| a == 255))
                .map(|fill| colour::fade(colour::ink_on(fill), opacity))
        };
        Paint {
            stroke: fade(&self.stroke),
            fill: fade(&self.fill),
            text,
            bold: self.bold,
            width: self.width,
            dash: self.dash,
        }
    }
}

#[derive(Clone, Debug, Default)]
struct ClassDef {
    style: D2Style,
    shape: Option<Shape>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Special {
    None,
    SqlTable,
    Class,
}

#[derive(Clone, Copy, Debug)]
enum Target {
    Root,
    Cluster(usize),
    Node(usize),
}

#[derive(Clone, Debug)]
enum End {
    Node { idx: usize, column: Option<String> },
    Cluster(usize),
}

#[derive(Clone, Debug)]
struct RawEdge {
    line: u32,
    from: End,
    to: End,
    label: Option<String>,
    start: Option<Arrowhead>,
    end: Option<Arrowhead>,
    dash: Dash,
    style: D2Style,
    classes: Vec<String>,
}

struct Builder {
    g: Graph,
    ids: HashMap<String, usize>,
    clusters: HashMap<Vec<String>, usize>,
    node_styles: Vec<D2Style>,
    node_classes: Vec<Vec<String>>,
    node_explicit_shape: Vec<bool>,
    columns: Vec<Vec<Column>>,
    class_members: Vec<Vec<String>>,
    special: Vec<Special>,
    cluster_styles: Vec<D2Style>,
    cluster_classes: Vec<Vec<String>>,
    raw_edges: Vec<RawEdge>,
    classes: HashMap<String, ClassDef>,
    root_direction: Option<Direction>,
    blocks: HashMap<String, String>,
}

impl Builder {
    fn new(blocks: HashMap<String, String>) -> Self {
        Builder {
            g: Graph::default(),
            ids: HashMap::new(),
            clusters: HashMap::new(),
            node_styles: Vec::new(),
            node_classes: Vec::new(),
            node_explicit_shape: Vec::new(),
            columns: Vec::new(),
            class_members: Vec::new(),
            special: Vec::new(),
            cluster_styles: Vec::new(),
            cluster_classes: Vec::new(),
            raw_edges: Vec::new(),
            classes: HashMap::new(),
            root_direction: None,
            blocks,
        }
    }

    fn warn(&mut self, message: String) {
        self.g.warn(message);
    }

    fn ensure_node(&mut self, path: &[String]) -> Option<usize> {
        if let Some(&v) = self.ids.get(&full_id(path)) {
            return Some(v);
        }
        if path.is_empty() {
            return None;
        }
        let cluster = if path.len() > 1 {
            let parents = &path[..path.len() - 1];
            self.ensure_cluster_path(parents)
        } else {
            None
        };
        let label = path.last().cloned().unwrap_or_default();
        let node = Node {
            id: full_id(path),
            label: plain(&label),
            cluster,
            ..Node::default()
        };
        let v = self.g.node(node)?;
        self.ids.insert(full_id(path), v);
        self.node_styles.push(D2Style::default());
        self.node_classes.push(Vec::new());
        self.node_explicit_shape.push(false);
        self.columns.push(Vec::new());
        self.class_members.push(Vec::new());
        self.special.push(Special::None);
        Some(v)
    }

    fn ensure_cluster_path(&mut self, path: &[String]) -> Option<usize> {
        let mut parent = None;
        let mut last = None;
        for i in 1..=path.len() {
            let sub = &path[..i];
            if let Some(&c) = self.clusters.get(sub) {
                parent = Some(c);
                last = Some(c);
                continue;
            }
            let title = path[i - 1].clone();
            let c = self.g.cluster(Cluster {
                title: plain(&title),
                parent,
                ..Cluster::default()
            })?;
            self.cluster_styles.push(D2Style::default());
            self.cluster_classes.push(Vec::new());
            self.clusters.insert(sub.to_vec(), c);
            parent = Some(c);
            last = Some(c);
        }
        last
    }

    fn cluster_for(&mut self, path: &[String]) -> Option<usize> {
        if let Some(&c) = self.clusters.get(path) {
            return Some(c);
        }
        self.ensure_cluster_path(path)
    }

    fn target_for(
        &mut self,
        rel: &[String],
        prefix: &[String],
        cluster: Option<usize>,
    ) -> Option<Target> {
        let full = join(prefix, rel);
        if let Some(&v) = self.ids.get(&full_id(&full)) {
            return Some(Target::Node(v));
        }
        if let Some(&c) = self.clusters.get(&full) {
            return Some(Target::Cluster(c));
        }
        if let Some(c) = cluster
            && rel.len() == 1
        {
            let mut with_parent = prefix.to_vec();
            with_parent.extend_from_slice(rel);
            if let Some(&existing) = self.clusters.get(&with_parent) {
                return Some(Target::Cluster(existing));
            }
            let parent = Some(c);
            let title = rel[0].clone();
            let new_c = self.g.cluster(Cluster {
                title: plain(&title),
                parent,
                ..Cluster::default()
            })?;
            self.cluster_styles.push(D2Style::default());
            self.cluster_classes.push(Vec::new());
            self.clusters.insert(with_parent, new_c);
            return Some(Target::Cluster(new_c));
        }
        self.ensure_node(&full).map(Target::Node)
    }

    fn set_node_shape(&mut self, v: usize, name: &str, line: u32) {
        let lower = name.trim().to_ascii_lowercase();
        let shape = match lower.as_str() {
            "rectangle" | "rect" | "rounded" => Shape::Rect,
            "square" => Shape::Square,
            "circle" => Shape::Circle,
            "oval" => Shape::Ellipse,
            "diamond" => Shape::Diamond,
            "hexagon" => Shape::Hexagon,
            "cylinder" => Shape::Cylinder,
            "queue" => Shape::Queue,
            "page" => Shape::Page,
            "document" => Shape::Document,
            "parallelogram" => Shape::LeanRight,
            "cloud" => Shape::Cloud,
            "person" => Shape::Person,
            "package" => Shape::Package,
            "step" => Shape::Step,
            "callout" => Shape::Callout,
            "stored_data" | "stored-data" => Shape::Cylinder,
            "text" => Shape::Bare,
            "sql_table" | "sql-table" => {
                self.special[v] = Special::SqlTable;
                self.g.nodes[v].erd = true;
                Shape::Table
            }
            "class" => {
                self.special[v] = Special::Class;
                self.g.nodes[v].erd = false;
                Shape::Table
            }
            "sequence_diagram" | "sequence-diagram" => {
                // Sequence handling happens before graph building; a stray one is a warning.
                self.warn(format!(
                    "line {line}: sequence_diagram needs a block of messages"
                ));
                return;
            }
            other => {
                self.warn(format!(
                    "line {line}: unknown shape {other:?}; using rectangle"
                ));
                Shape::Rect
            }
        };
        self.g.nodes[v].shape = shape;
        self.node_explicit_shape[v] = true;
        if shape == Shape::Table {
            let label = self.g.nodes[v].label.clone();
            let rows = self.rows_for(v, &label);
            self.g.nodes[v].rows = rows;
        }
    }

    fn rows_for(&self, v: usize, label: &str) -> Vec<Vec<String>> {
        match self.special[v] {
            Special::SqlTable => er::entity(label, &self.columns[v]).rows,
            Special::Class => self.class_rows(v, label),
            Special::None => vec![vec![label.to_owned()]],
        }
    }

    fn class_rows(&self, v: usize, label: &str) -> Vec<Vec<String>> {
        let members = &self.class_members[v];
        let mut rows = vec![vec![label.to_owned()]];
        for member in members.iter().take(60) {
            rows.push(vec![member.clone()]);
        }
        if members.len() > 60 {
            rows.push(vec![format!("… {} more", members.len() - 60)]);
        }
        rows
    }

    fn direction(&mut self, raw: &str, line: u32, target: Target) {
        let value = unquote_d2(raw);
        let parsed = match value.trim().to_ascii_lowercase().as_str() {
            "right" | "lr" => Some(Direction::Right),
            "down" | "tb" | "td" => Some(Direction::Down),
            "left" | "rl" => Some(Direction::Left),
            "up" | "bt" => Some(Direction::Up),
            _ => None,
        };
        let Some(parsed) = parsed else {
            self.warn(format!("line {line}: unknown direction {value:?}"));
            return;
        };
        match target {
            Target::Root => self.root_direction = Some(parsed),
            Target::Cluster(c) => self.g.clusters[c].direction = Some(parsed),
            Target::Node(_) => {
                self.warn(format!(
                    "line {line}: direction applies to the diagram or a container"
                ));
            }
        }
    }

    fn apply_class(&mut self, target: Target, raw: &str) {
        let names = class_names(raw);
        if names.is_empty() {
            return;
        }
        match target {
            Target::Node(v) => self.node_classes[v].extend(names),
            Target::Cluster(c) => self.cluster_classes[c].extend(names),
            Target::Root => {}
        }
    }

    fn apply_style(&mut self, target: Target, prop: &str, raw: &str) {
        let value = value_text(raw, &self.blocks);
        match target {
            Target::Node(v) => self.node_styles[v].set(prop, &value),
            Target::Cluster(c) => self.cluster_styles[c].set(prop, &value),
            Target::Root => {}
        }
    }

    fn style_block(
        &mut self,
        target: Target,
        items: &[Item],
        line: u32,
    ) -> Result<(), SourceError> {
        for item in items {
            match item {
                Item::Stmt(stmt) => {
                    if let Some((k, v)) = split_colon(&stmt.text) {
                        let key = k.trim();
                        let prop = key.strip_prefix("style.").unwrap_or(key);
                        self.apply_style(target, prop, v.trim());
                    }
                }
                Item::Block(block) => {
                    let head = block.head.trim();
                    let key = head.trim_end_matches(':').trim();
                    if key == "style" || key.is_empty() {
                        self.style_block(target, &block.body, block.line)?;
                    } else {
                        self.warn(format!(
                            "line {}: style block property {key:?} was ignored",
                            block.line
                        ));
                    }
                    let _ = line;
                }
            }
        }
        Ok(())
    }

    fn add_raw_edges(
        &mut self,
        parts: &EdgeParts,
        line: u32,
        prefix: &[String],
        cluster: Option<usize>,
    ) -> Result<Vec<usize>, SourceError> {
        let mut out = Vec::new();
        let keys: Vec<Vec<String>> = parts
            .keys
            .iter()
            .map(|k| parse_path(k).unwrap_or_else(|_| vec![k.clone()]))
            .collect();
        // Resolve every key first so implicit containers are created in order.
        let mut ends = Vec::with_capacity(keys.len());
        for key in &keys {
            let end = self.resolve_end(key, prefix, cluster, line)?;
            ends.push(end);
        }
        let label = parts
            .label
            .as_deref()
            .map(|l| label_text(l, &self.blocks))
            .filter(|l| !l.is_empty());
        for (i, op) in parts.ops.iter().enumerate() {
            let (from_idx, to_idx, start, end) = match op {
                Op::Forward => (i, i + 1, None, Some(Arrowhead::Arrow)),
                Op::Backward => (i + 1, i, None, Some(Arrowhead::Arrow)),
                Op::Both => (i, i + 1, Some(Arrowhead::Arrow), Some(Arrowhead::Arrow)),
                Op::Plain => (i, i + 1, None, None),
            };
            let edge_label = if i + 1 == parts.ops.len() {
                label.clone()
            } else {
                None
            };
            let index = self.raw_edges.len();
            self.raw_edges.push(RawEdge {
                line,
                from: ends[from_idx].clone(),
                to: ends[to_idx].clone(),
                label: edge_label,
                start,
                end,
                dash: Dash::Solid,
                style: D2Style::default(),
                classes: Vec::new(),
            });
            out.push(index);
        }
        Ok(out)
    }

    fn resolve_end(
        &mut self,
        rel: &[String],
        prefix: &[String],
        cluster: Option<usize>,
        line: u32,
    ) -> Result<End, SourceError> {
        let full = join(prefix, rel);
        let id = full_id(&full);
        if let Some(&v) = self.ids.get(&id) {
            return Ok(End::Node {
                idx: v,
                column: None,
            });
        }
        // A field of an existing table: `users.id`.
        if full.len() >= 2 {
            let parent_path = &full[..full.len() - 1];
            if let Some(&v) = self.ids.get(&full_id(parent_path))
                && self.g.nodes[v].shape == Shape::Table
                && self.special[v] == Special::SqlTable
            {
                return Ok(End::Node {
                    idx: v,
                    column: full.last().cloned(),
                });
            }
        }
        if let Some(&c) = self.clusters.get(&full) {
            return Ok(End::Cluster(c));
        }
        // If an ancestor is a container, a new node lives inside it.
        let parent_cluster = if full.len() > 1 {
            let parents = &full[..full.len() - 1];
            self.cluster_for(parents).or(cluster)
        } else {
            cluster
        };
        let _ = line;
        let Some(v) = self.ensure_node_in(&full, parent_cluster) else {
            return Err(line_error(line, "too many nodes to draw"));
        };
        Ok(End::Node {
            idx: v,
            column: None,
        })
    }

    fn ensure_node_in(&mut self, path: &[String], cluster: Option<usize>) -> Option<usize> {
        if let Some(&v) = self.ids.get(&full_id(path)) {
            return Some(v);
        }
        if let Some(c) = cluster
            && path.len() == 1
        {
            let label = path[0].clone();
            let node = Node {
                id: full_id(path),
                label: plain(&label),
                cluster: Some(c),
                ..Node::default()
            };
            let v = self.g.node(node)?;
            self.ids.insert(full_id(path), v);
            self.node_styles.push(D2Style::default());
            self.node_classes.push(Vec::new());
            self.node_explicit_shape.push(false);
            self.columns.push(Vec::new());
            self.class_members.push(Vec::new());
            self.special.push(Special::None);
            return Some(v);
        }
        self.ensure_node(path)
    }

    fn apply_key_value(
        &mut self,
        segs: &[String],
        value: &str,
        line: u32,
        prefix: &[String],
        cluster: Option<usize>,
        target: Target,
    ) -> Result<(), SourceError> {
        if segs.is_empty() {
            return Err(line_error(line, "missing name before ':'"));
        }
        // Metadata or property on the current scope.
        if segs.len() == 1 {
            match segs[0].as_str() {
                "direction" => {
                    self.direction(value, line, target);
                    return Ok(());
                }
                "shape" => {
                    match target {
                        Target::Node(v) => {
                            self.set_node_shape(v, &value_text(value, &self.blocks), line)
                        }
                        Target::Cluster(_) => {
                            self.warn(format!(
                                "line {line}: container shapes are not supported; drawn as a box"
                            ));
                        }
                        Target::Root => {}
                    }
                    return Ok(());
                }
                "label" => {
                    let label = label_text(value, &self.blocks);
                    match target {
                        Target::Root => {
                            if !label.is_empty() {
                                self.g.title = Some(label);
                            }
                        }
                        Target::Cluster(c) => {
                            if !label.is_empty() {
                                self.g.clusters[c].title = label;
                            }
                        }
                        Target::Node(v) => {
                            self.g.nodes[v].label = label;
                        }
                    }
                    return Ok(());
                }
                "class" | "classes" => {
                    self.apply_class(target, value);
                    return Ok(());
                }
                "style" => {
                    let value = value_text(value, &self.blocks);
                    self.apply_style(target, &value, "");
                    return Ok(());
                }
                "link" => {
                    self.warn(format!("line {line}: links are ignored"));
                    return Ok(());
                }
                "tooltip" | "icon" | "near" => return Ok(()),
                "vars" => return Ok(()),
                "layers" | "scenarios" | "steps" => {
                    self.warn(format!("line {line}: {} is ignored; use scenes", segs[0]));
                    return Ok(());
                }
                _ => {}
            }
        }
        if segs[0] == "style" {
            if segs.len() >= 2 {
                let prop = segs[1..].join(".");
                self.apply_style(target, &prop, value);
            }
            return Ok(());
        }
        // `a.shape`, `a.style.fill`, `a.class`, `a.b.label`, ...
        const NODE_PROPS: &[&str] = &[
            "shape", "style", "class", "classes", "label", "tooltip", "link", "icon", "near",
        ];
        if let Some(k) = segs
            .iter()
            .skip(1)
            .position(|s| NODE_PROPS.contains(&s.as_str()))
            .map(|p| p + 1)
        {
            let prop = segs[k].as_str();
            let rest = &segs[k + 1..];
            let Some(node_target) = self.target_for(&segs[..k], prefix, cluster) else {
                return Ok(());
            };
            match prop {
                "shape" => {
                    if let Target::Node(v) = node_target {
                        self.set_node_shape(v, &value_text(value, &self.blocks), line);
                    } else if matches!(node_target, Target::Cluster(_)) {
                        self.warn(format!(
                            "line {line}: container shapes are not supported; drawn as a box"
                        ));
                    }
                }
                "style" => {
                    if rest.is_empty() {
                        let value = value_text(value, &self.blocks);
                        self.apply_style(node_target, &value, "");
                    } else {
                        let prop = rest.join(".");
                        self.apply_style(node_target, &prop, value);
                    }
                }
                "class" | "classes" => self.apply_class(node_target, value),
                "label" => {
                    let label = label_text(value, &self.blocks);
                    match node_target {
                        Target::Node(v) => self.g.nodes[v].label = label,
                        Target::Cluster(c) if !label.is_empty() => {
                            self.g.clusters[c].title = label;
                        }
                        _ => {}
                    }
                }
                "link" => {
                    self.warn(format!("line {line}: links are ignored"));
                }
                "tooltip" | "icon" | "near" => {}
                _ => {}
            }
            return Ok(());
        }
        // A node/container label declaration: `a: Label`, `a.b: Label`.
        let full = join(prefix, segs);
        let label = label_text(value, &self.blocks);
        if let Some(&c) = self.clusters.get(&full)
            && !self.ids.contains_key(&full_id(&full))
        {
            if !label.is_empty() {
                self.g.clusters[c].title = label;
            }
            return Ok(());
        }
        let Some(v) = self.ensure_node_in(&full, cluster) else {
            return Ok(());
        };
        if !label.is_empty() {
            self.g.nodes[v].label = label;
        }
        Ok(())
    }

    fn process_statement(
        &mut self,
        text: &str,
        line: u32,
        prefix: &[String],
        cluster: Option<usize>,
        target: Target,
    ) -> Result<(), SourceError> {
        let text = text.trim();
        if text.is_empty() {
            return Ok(());
        }
        if let Some(parts) = parse_edge_parts(text).map_err(|e| line_error(line, e))? {
            self.add_raw_edges(&parts, line, prefix, cluster)?;
            return Ok(());
        }
        if let Some((key, value)) = split_colon(text) {
            let segs = parse_path(key.trim()).map_err(|e| line_error(line, e))?;
            self.apply_key_value(&segs, value.trim(), line, prefix, cluster, target)
        } else {
            let segs = parse_path(text).map_err(|e| line_error(line, e))?;
            self.apply_key_value(&segs, "", line, prefix, cluster, target)
        }
    }

    fn process_items(
        &mut self,
        items: &[Item],
        prefix: &[String],
        cluster: Option<usize>,
        target: Target,
    ) -> Result<(), SourceError> {
        for item in items {
            match item {
                Item::Stmt(stmt) => {
                    self.process_statement(&stmt.text, stmt.line, prefix, cluster, target)?;
                }
                Item::Block(block) => {
                    self.process_block(block, prefix, cluster, target)?;
                }
            }
        }
        Ok(())
    }

    fn process_block(
        &mut self,
        block: &Block,
        prefix: &[String],
        cluster: Option<usize>,
        target: Target,
    ) -> Result<(), SourceError> {
        let head = block.head.trim();
        if head.is_empty() {
            return Err(line_error(block.line, "a block needs a name"));
        }
        // An edge with properties: `a -> b: label { style... }`.
        if let Some(parts) = parse_edge_parts(head).map_err(|e| line_error(block.line, e))? {
            let indices = self.add_raw_edges(&parts, block.line, prefix, cluster)?;
            for index in indices {
                self.edge_block(index, &block.body, block.line)?;
            }
            return Ok(());
        }
        let (key_raw, label_raw) = match split_colon(head) {
            Some((k, v)) => (k.trim(), Some(v.trim())),
            None => (head.trim_end_matches(':').trim(), None),
        };
        let segs = parse_path(key_raw).map_err(|e| line_error(block.line, e))?;
        if segs.len() == 1 {
            match segs[0].as_str() {
                "classes" => {
                    self.parse_classes(&block.body)?;
                    return Ok(());
                }
                "vars" => return Ok(()),
                "layers" | "scenarios" | "steps" => {
                    self.warn(format!(
                        "line {}: {} is ignored; use scenes",
                        block.line, segs[0]
                    ));
                    return Ok(());
                }
                "style" => {
                    return self.style_block(target, &block.body, block.line);
                }
                _ => {}
            }
        }
        if segs.last().is_some_and(|s| s == "style") {
            let prefix_segs = &segs[..segs.len() - 1];
            let Some(t) = self.target_for(prefix_segs, prefix, cluster) else {
                return Ok(());
            };
            return self.style_block(t, &block.body, block.line);
        }
        // A `classes:` or metadata key nested in a container? Those are root-level by nature.
        let full = join(prefix, &segs);
        let existing = self.ids.get(&full_id(&full)).copied();
        let special = existing.map(|v| self.special[v]).unwrap_or(Special::None);
        let direct_shape = direct_shape(&block.body, &self.blocks);
        let is_table = direct_shape
            .as_deref()
            .is_some_and(|s| matches!(s, "sql_table" | "sql-table"))
            || special == Special::SqlTable;
        let is_class = direct_shape.as_deref() == Some("class") || special == Special::Class;
        if is_table {
            let Some(v) = self.ensure_node_in(&full, cluster) else {
                return Ok(());
            };
            if let Some(label) = label_raw {
                let label = label_text(label, &self.blocks);
                if !label.is_empty() {
                    self.g.nodes[v].label = label;
                }
            }
            self.g.nodes[v].shape = Shape::Table;
            self.special[v] = Special::SqlTable;
            self.g.nodes[v].erd = true;
            self.node_explicit_shape[v] = true;
            self.table_block(v, &block.body)?;
            return Ok(());
        }
        if is_class {
            let Some(v) = self.ensure_node_in(&full, cluster) else {
                return Ok(());
            };
            if let Some(label) = label_raw {
                let label = label_text(label, &self.blocks);
                if !label.is_empty() {
                    self.g.nodes[v].label = label;
                }
            }
            self.g.nodes[v].shape = Shape::Table;
            self.special[v] = Special::Class;
            self.g.nodes[v].erd = false;
            self.node_explicit_shape[v] = true;
            self.node_styles[v].merge(&D2Style::default());
            self.class_block(v, &block.body)?;
            return Ok(());
        }
        // `a: { shape: circle; style.fill: red }` is a node with properties; a block that adds
        // children or edges is a container.
        let property_only = !block_has_children(&block.body, &self.blocks);
        if property_only {
            let Some(v) = self.ensure_node_in(&full, cluster) else {
                return Ok(());
            };
            if let Some(label) = label_raw {
                let label = label_text(label, &self.blocks);
                if !label.is_empty() {
                    self.g.nodes[v].label = label;
                }
            }
            self.process_items(&block.body, &full, self.g.nodes[v].cluster, Target::Node(v))?;
            return Ok(());
        }
        // Otherwise it is a container.
        let Some(c) = self.cluster_for(&full) else {
            return Ok(());
        };
        if let Some(label) = label_raw {
            let label = label_text(label, &self.blocks);
            if !label.is_empty() {
                self.g.clusters[c].title = label;
            }
        }
        if direct_shape.is_some() {
            self.warn(format!(
                "line {}: container shapes are not supported; drawn as a box",
                block.line
            ));
        }
        self.process_items(&block.body, &full, Some(c), Target::Cluster(c))
    }

    fn edge_block(&mut self, index: usize, items: &[Item], line: u32) -> Result<(), SourceError> {
        for item in items {
            match item {
                Item::Stmt(stmt) => {
                    if let Some((key, value)) = split_colon(&stmt.text) {
                        let segs = parse_path(key.trim()).map_err(|e| line_error(stmt.line, e))?;
                        if segs.is_empty() {
                            continue;
                        }
                        if segs[0] == "style" && segs.len() >= 2 {
                            let prop = segs[1..].join(".");
                            let v = value_text(value, &self.blocks);
                            self.raw_edges[index].style.set(&prop, &v);
                        } else if segs.len() == 1 {
                            match segs[0].as_str() {
                                "label" => {
                                    let label = label_text(value, &self.blocks);
                                    if !label.is_empty() {
                                        self.raw_edges[index].label = Some(label);
                                    }
                                }
                                "class" | "classes" => {
                                    self.raw_edges[index].classes.extend(class_names(value));
                                }
                                "link" => {
                                    self.warn(format!("line {}: links are ignored", stmt.line));
                                }
                                "tooltip" | "icon" | "near" => {}
                                _ => {}
                            }
                        }
                    }
                }
                Item::Block(block) => {
                    let head = block.head.trim();
                    let key = head.trim_end_matches(':').trim();
                    if key == "style" || key.is_empty() {
                        for sub in &block.body {
                            if let Item::Stmt(stmt) = sub
                                && let Some((k, v)) = split_colon(&stmt.text)
                            {
                                let prop = k.trim().strip_prefix("style.").unwrap_or(k.trim());
                                let value = value_text(v, &self.blocks);
                                self.raw_edges[index].style.set(prop, &value);
                            }
                        }
                    }
                    let _ = line;
                }
            }
        }
        Ok(())
    }

    fn parse_classes(&mut self, items: &[Item]) -> Result<(), SourceError> {
        for item in items {
            match item {
                Item::Block(block) => {
                    let head = block.head.trim();
                    let name_raw = split_colon(head)
                        .map(|(k, _)| k.trim())
                        .unwrap_or_else(|| head.trim_end_matches(':').trim());
                    let name = unquote_d2(name_raw);
                    if name.is_empty() {
                        continue;
                    }
                    let mut def = ClassDef::default();
                    self.class_definition(&block.body, &mut def)?;
                    self.classes.insert(name, def);
                }
                Item::Stmt(stmt) => {
                    // `classes.foo.style.fill: red` is not part of the subset; treat a statement
                    // as a class with no properties.
                    let _ = stmt;
                }
            }
        }
        Ok(())
    }

    fn class_definition(&mut self, items: &[Item], def: &mut ClassDef) -> Result<(), SourceError> {
        for item in items {
            match item {
                Item::Stmt(stmt) => {
                    if let Some((key, value)) = split_colon(&stmt.text) {
                        let key = key.trim();
                        let value = value_text(value, &self.blocks);
                        if let Some(prop) = key.strip_prefix("style.") {
                            def.style.set(prop, &value);
                        } else if key == "shape" {
                            def.shape = Some(match value.trim().to_ascii_lowercase().as_str() {
                                "rectangle" | "rect" => Shape::Rect,
                                "square" => Shape::Square,
                                "circle" => Shape::Circle,
                                "oval" => Shape::Ellipse,
                                "diamond" => Shape::Diamond,
                                "hexagon" => Shape::Hexagon,
                                "cylinder" => Shape::Cylinder,
                                "queue" => Shape::Queue,
                                "page" => Shape::Page,
                                "document" => Shape::Document,
                                "parallelogram" => Shape::LeanRight,
                                "cloud" => Shape::Cloud,
                                "person" => Shape::Person,
                                "package" => Shape::Package,
                                "step" => Shape::Step,
                                "callout" => Shape::Callout,
                                "stored_data" | "stored-data" => Shape::Cylinder,
                                "text" => Shape::Bare,
                                _ => Shape::Rect,
                            });
                        }
                    }
                }
                Item::Block(block) => {
                    let head = block.head.trim();
                    let key = head.trim_end_matches(':').trim();
                    if key == "style" || key.is_empty() {
                        self.class_style_items(&block.body, def);
                    }
                }
            }
        }
        Ok(())
    }

    fn class_style_items(&mut self, items: &[Item], def: &mut ClassDef) {
        for item in items {
            match item {
                Item::Stmt(stmt) => {
                    if let Some((key, value)) = split_colon(&stmt.text) {
                        let key = key.trim();
                        let prop = key.strip_prefix("style.").unwrap_or(key);
                        let value = value_text(value, &self.blocks);
                        def.style.set(prop, &value);
                    }
                }
                Item::Block(block) => {
                    let head = block.head.trim();
                    let key = head.trim_end_matches(':').trim();
                    if key == "style" || key.is_empty() {
                        self.class_style_items(&block.body, def);
                    }
                }
            }
        }
    }

    fn table_block(&mut self, v: usize, items: &[Item]) -> Result<(), SourceError> {
        let mut columns: Vec<Column> = Vec::new();
        for item in items {
            match item {
                Item::Stmt(stmt) => {
                    if let Some((key, value)) = split_colon(&stmt.text) {
                        let key = key.trim();
                        if is_property_key(key) {
                            self.node_property_line(v, key, value.trim(), stmt.line)?;
                            continue;
                        }
                        let name = parse_path(key)
                            .ok()
                            .and_then(|p| p.last().cloned())
                            .unwrap_or_else(|| unquote_d2(key));
                        let kind = value_text(value, &self.blocks);
                        columns.push(Column {
                            name,
                            kind: kind.trim().to_owned(),
                            ..Column::default()
                        });
                    } else {
                        let name = unquote_d2(stmt.text.trim());
                        columns.push(Column {
                            name,
                            ..Column::default()
                        });
                    }
                }
                Item::Block(block) => {
                    let head = block.head.trim();
                    let (key, type_part) = match split_colon(head) {
                        Some((k, v)) => (k.trim(), v.trim()),
                        None => (head.trim_end_matches(':').trim(), ""),
                    };
                    if is_property_key(key) {
                        // A property block on the table (style etc.).
                        let mut fake = block.clone();
                        fake.body = block.body.clone();
                        let segs = parse_path(key).unwrap_or_else(|_| vec![key.to_owned()]);
                        if segs.len() == 1 && segs[0] == "style" {
                            self.style_block(Target::Node(v), &block.body, block.line)?;
                        }
                        continue;
                    }
                    let name = parse_path(key)
                        .ok()
                        .and_then(|p| p.last().cloned())
                        .unwrap_or_else(|| unquote_d2(key));
                    let mut column = Column {
                        name,
                        kind: value_text(type_part, &self.blocks).trim().to_owned(),
                        ..Column::default()
                    };
                    for sub in &block.body {
                        if let Item::Stmt(stmt) = sub
                            && let Some((k, val)) = split_colon(&stmt.text)
                            && k.trim() == "constraint"
                        {
                            // `constraint: primary_key` or a bracketed list.
                            let raw = value_text(val, &self.blocks);
                            let list = raw
                                .trim()
                                .trim_start_matches(['[', '('])
                                .trim_end_matches([']', ')']);
                            for constraint in list.split([';', ',']) {
                                match unquote_d2(constraint.trim()).to_ascii_lowercase().as_str() {
                                    "primary_key" => column.primary = true,
                                    "foreign_key" => column.foreign = true,
                                    "unique" => column.unique = true,
                                    _ => {}
                                }
                            }
                        }
                    }
                    columns.push(column);
                }
            }
        }
        if columns.len() > 400 {
            self.warn("only the first 400 columns were drawn".into());
            columns.truncate(400);
        }
        self.columns[v] = columns;
        let label = self.g.nodes[v].label.clone();
        let entity_node = er::entity(&label, &self.columns[v]);
        self.g.nodes[v].rows = entity_node.rows;
        self.g.nodes[v].shape = Shape::Table;
        self.g.nodes[v].erd = true;
        Ok(())
    }

    fn class_block(&mut self, v: usize, items: &[Item]) -> Result<(), SourceError> {
        let mut fields = Vec::new();
        let mut methods = Vec::new();
        for item in items {
            match item {
                Item::Stmt(stmt) => {
                    if let Some((key, value)) = split_colon(&stmt.text) {
                        let key = key.trim();
                        if is_property_key(key) {
                            self.node_property_line(v, key, value.trim(), stmt.line)?;
                            continue;
                        }
                        let member = format!(
                            "{}: {}",
                            unquote_d2(key),
                            value_text(value, &self.blocks).trim()
                        );
                        if member.contains('(') {
                            methods.push(member);
                        } else {
                            fields.push(member);
                        }
                    } else {
                        let member = unquote_d2(stmt.text.trim());
                        if member.contains('(') {
                            methods.push(member);
                        } else {
                            fields.push(member);
                        }
                    }
                }
                Item::Block(block) => {
                    let head = block.head.trim();
                    let (key, value) = match split_colon(head) {
                        Some((k, v)) => (k.trim(), v.trim()),
                        None => (head.trim_end_matches(':').trim(), ""),
                    };
                    if key == "style" {
                        self.style_block(Target::Node(v), &block.body, block.line)?;
                        continue;
                    }
                    if is_property_key(key) {
                        continue;
                    }
                    let member = if value.is_empty() {
                        unquote_d2(key)
                    } else {
                        format!(
                            "{}: {}",
                            unquote_d2(key),
                            value_text(value, &self.blocks).trim()
                        )
                    };
                    if member.contains('(') {
                        methods.push(member);
                    } else {
                        fields.push(member);
                    }
                }
            }
        }
        let mut members = fields;
        members.extend(methods);
        if members.len() > 60 {
            self.warn("only the first 60 class members were drawn".into());
            members.truncate(60);
        }
        self.class_members[v] = members;
        let label = self.g.nodes[v].label.clone();
        let rows = self.class_rows(v, &label);
        self.g.nodes[v].rows = rows;
        self.g.nodes[v].shape = Shape::Table;
        self.g.nodes[v].erd = false;
        Ok(())
    }

    fn node_property_line(
        &mut self,
        v: usize,
        key: &str,
        value: &str,
        line: u32,
    ) -> Result<(), SourceError> {
        self.apply_key_value(
            &[key.to_owned()],
            value,
            line,
            &[],
            self.g.nodes[v].cluster,
            Target::Node(v),
        )
    }

    fn finish(mut self) -> Result<(Model, Vec<String>), SourceError> {
        // Resolve edges now that every container has its members and every table its columns.
        let raw_edges = std::mem::take(&mut self.raw_edges);
        for raw in raw_edges {
            let Some(from_end) = self.resolve_end_final(&raw.from, raw.line, true) else {
                self.warn(format!(
                    "line {}: container has no nodes to connect",
                    raw.line
                ));
                continue;
            };
            let Some(to_end) = self.resolve_end_final(&raw.to, raw.line, false) else {
                self.warn(format!(
                    "line {}: container has no nodes to connect",
                    raw.line
                ));
                continue;
            };
            let from_inside = |c: usize, node: usize| {
                if node < self.g.nodes.len() {
                    node_in_cluster(&self.g, self.g.nodes[node].cluster, c)
                } else {
                    false
                }
            };
            let from_cluster = from_end.cluster.filter(|c| !from_inside(*c, to_end.node));
            let to_cluster = to_end.cluster.filter(|c| !from_inside(*c, from_end.node));
            let edge = Edge {
                from: from_end.node,
                to: to_end.node,
                from_row: from_end.row,
                to_row: to_end.row,
                from_cluster,
                to_cluster,
                label: raw.label,
                start: raw.start,
                end: raw.end,
                dash: raw.dash,
                span: 1,
                ..Edge::default()
            };
            let before = self.g.edges.len();
            self.g.edge(edge);
            if self.g.edges.len() > before {
                let idx = self.g.edges.len() - 1;
                let mut style = D2Style::default();
                for class in &raw.classes {
                    if let Some(def) = self.classes.get(class) {
                        style.merge(&def.style);
                    }
                }
                style.merge(&raw.style);
                let mut paint = style.paint();
                if let Some(dash) = paint.dash.take() {
                    self.g.edges[idx].dash = dash;
                }
                self.g.edges[idx].paint = paint;
            }
        }
        // Apply class styles and shapes to nodes.
        for v in 0..self.g.nodes.len() {
            let mut style = D2Style::default();
            let mut class_shape = None;
            for class in &self.node_classes[v] {
                if let Some(def) = self.classes.get(class) {
                    style.merge(&def.style);
                    if def.shape.is_some() {
                        class_shape = def.shape;
                    }
                }
            }
            if !self.node_explicit_shape[v]
                && let Some(shape) = class_shape
            {
                self.g.nodes[v].shape = shape;
            }
            style.merge(&self.node_styles[v]);
            self.g.nodes[v].paint = style.paint();
            if self.special[v] == Special::SqlTable || self.special[v] == Special::Class {
                let label = self.g.nodes[v].label.clone();
                let rows = self.rows_for(v, &label);
                self.g.nodes[v].rows = rows;
            }
        }
        for c in 0..self.g.clusters.len() {
            let mut style = D2Style::default();
            for class in &self.cluster_classes[c] {
                if let Some(def) = self.classes.get(class) {
                    style.merge(&def.style);
                }
            }
            style.merge(&self.cluster_styles[c]);
            self.g.clusters[c].paint = style.paint();
        }
        if let Some(direction) = self.root_direction {
            self.g.direction = direction;
        }
        if self.g.nodes.is_empty() {
            return Err(line_error(1, "This D2 diagram has nothing to draw"));
        }
        crate::import::preflight::graph(self.g.nodes.len(), self.g.edges.len())
            .map_err(SourceError::new)?;
        let warnings = self.g.warnings.clone();
        Ok((Model::Graph(self.g), warnings))
    }

    fn resolve_end_final(&self, end: &End, _line: u32, from: bool) -> Option<ResolvedEnd> {
        match end {
            End::Node { idx, column } => {
                let mut row = None;
                if let Some(name) = column
                    && *idx < self.columns.len()
                    && let Some(r) = er::row_of(&self.columns[*idx], name)
                {
                    row = Some(r);
                }
                Some(ResolvedEnd {
                    node: *idx,
                    row,
                    cluster: None,
                })
            }
            End::Cluster(c) => {
                let members: Vec<usize> = self
                    .g
                    .nodes
                    .iter()
                    .enumerate()
                    .filter(|(_, node)| node_in_cluster(&self.g, node.cluster, *c))
                    .map(|(v, _)| v)
                    .collect();
                let node = if from {
                    *members.last()?
                } else {
                    *members.first()?
                };
                Some(ResolvedEnd {
                    node,
                    row: None,
                    cluster: Some(*c),
                })
            }
        }
    }
}

struct ResolvedEnd {
    node: usize,
    row: Option<usize>,
    cluster: Option<usize>,
}

fn node_in_cluster(g: &Graph, mut at: Option<usize>, c: usize) -> bool {
    let mut guard = 0;
    while let Some(p) = at {
        if p == c {
            return true;
        }
        if guard > g.clusters.len() || p >= g.clusters.len() {
            break;
        }
        at = g.clusters[p].parent;
        guard += 1;
    }
    false
}

fn class_names(raw: &str) -> Vec<String> {
    let v = raw.trim();
    let inner = v
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .or_else(|| v.strip_prefix('(').and_then(|s| s.strip_suffix(')')))
        .unwrap_or(v);
    inner
        .split([';', ','])
        .map(|s| unquote_d2(s.trim()))
        .filter(|s| !s.is_empty())
        .collect()
}

fn is_property_key(key: &str) -> bool {
    let first = key.split('.').next().unwrap_or(key);
    matches!(
        first,
        "shape"
            | "style"
            | "class"
            | "classes"
            | "label"
            | "tooltip"
            | "link"
            | "icon"
            | "near"
            | "direction"
    )
}

fn direct_shape(items: &[Item], blocks: &HashMap<String, String>) -> Option<String> {
    for item in items {
        if let Item::Stmt(stmt) = item
            && let Some((key, value)) = split_colon(&stmt.text)
        {
            let key = key.trim();
            let segs = parse_path(key).unwrap_or_default();
            if segs.len() == 1 && segs[0] == "shape" {
                return Some(value_text(value, blocks).trim().to_ascii_lowercase());
            }
        }
    }
    None
}

fn block_has_children(items: &[Item], blocks: &HashMap<String, String>) -> bool {
    for item in items {
        match item {
            Item::Stmt(stmt) => {
                let text = stmt.text.trim();
                if parse_edge_parts(text).ok().flatten().is_some() {
                    return true;
                }
                if let Some((key, _)) = split_colon(text) {
                    let key = key.trim();
                    if is_property_key(key) {
                        continue;
                    }
                    let segs = parse_path(key).unwrap_or_default();
                    if segs.len() == 1
                        && matches!(segs[0].as_str(), "vars" | "layers" | "scenarios" | "steps")
                    {
                        continue;
                    }
                    if !segs.is_empty() {
                        return true;
                    }
                    let _ = blocks;
                } else if !text.is_empty() {
                    return true;
                }
            }
            Item::Block(block) => {
                let head = block.head.trim();
                let key = split_colon(head)
                    .map(|(k, _)| k.trim())
                    .unwrap_or_else(|| head.trim_end_matches(':').trim());
                let segs = parse_path(key).unwrap_or_default();
                if segs.len() == 1
                    && matches!(
                        segs[0].as_str(),
                        "style" | "classes" | "vars" | "layers" | "scenarios" | "steps"
                    )
                {
                    continue;
                }
                return true;
            }
        }
    }
    false
}

/// Checks a root or nested block for a `shape: sequence_diagram` or an earlier
/// `x.shape: sequence_diagram` declaration and returns its body.
fn detect_sequence(items: &[Item], blocks: &HashMap<String, String>) -> Option<Vec<Item>> {
    // Root-level shape.
    if direct_shape(items, blocks).as_deref() == Some("sequence_diagram") {
        return Some(items.to_vec());
    }
    let mut declared: HashMap<String, (u32, Vec<String>)> = HashMap::new();
    for item in items {
        if let Item::Stmt(stmt) = item
            && let Some((key, value)) = split_colon(&stmt.text)
        {
            let segs = parse_path(key.trim()).unwrap_or_default();
            if segs.len() >= 2
                && segs.last().is_some_and(|s| s == "shape")
                && value_text(value, blocks)
                    .trim()
                    .eq_ignore_ascii_case("sequence_diagram")
            {
                let path = segs[..segs.len() - 1].to_vec();
                declared.insert(full_id(&path), (stmt.line, path));
            }
        }
    }
    fn scan(
        items: &[Item],
        prefix: &[String],
        declared: &HashMap<String, (u32, Vec<String>)>,
        blocks: &HashMap<String, String>,
    ) -> Option<Vec<Item>> {
        for item in items {
            let Item::Block(block) = item else {
                continue;
            };
            let head = block.head.trim();
            if parse_edge_parts(head).ok().flatten().is_some() {
                continue;
            }
            let key_raw = split_colon(head)
                .map(|(k, _)| k.trim())
                .unwrap_or_else(|| head.trim_end_matches(':').trim());
            let segs = parse_path(key_raw).unwrap_or_default();
            if segs.len() == 1
                && matches!(
                    segs[0].as_str(),
                    "classes" | "vars" | "layers" | "scenarios" | "steps" | "style"
                )
            {
                continue;
            }
            let full = join(prefix, &segs);
            let direct = direct_shape(&block.body, blocks);
            let is_seq = direct.as_deref() == Some("sequence_diagram")
                || declared.contains_key(&full_id(&full));
            if is_seq {
                return Some(block.body.clone());
            }
            if let Some(found) = scan(&block.body, &full, declared, blocks) {
                return Some(found);
            }
        }
        None
    }
    if let Some(found) = scan(items, &[], &declared, blocks) {
        return Some(found);
    }
    if !declared.is_empty() {
        return Some(items.to_vec());
    }
    None
}

fn parse_sequence(
    items: &[Item],
    blocks: &HashMap<String, String>,
) -> Result<Sequence, SourceError> {
    let mut seq = Sequence::default();
    let mut ids: HashMap<String, usize> = HashMap::new();
    fn person(seq: &mut Sequence, ids: &mut HashMap<String, usize>, id: &str) -> usize {
        if let Some(&v) = ids.get(id) {
            return v;
        }
        let v = seq.people.len();
        seq.people.push(Person {
            id: id.to_owned(),
            label: plain(id),
            actor: false,
            group: None,
        });
        ids.insert(id.to_owned(), v);
        v
    }
    fn warn(seq: &mut Sequence, message: &str) {
        if !seq.warnings.iter().any(|w| w == message) {
            seq.warnings.push(message.to_owned());
        }
    }
    fn walk(
        items: &[Item],
        seq: &mut Sequence,
        ids: &mut HashMap<String, usize>,
        blocks: &HashMap<String, String>,
        spanned: &mut bool,
    ) -> Result<(), SourceError> {
        for item in items {
            match item {
                Item::Stmt(stmt) => {
                    let text = stmt.text.trim();
                    if text.is_empty() {
                        continue;
                    }
                    if let Some(parts) =
                        parse_edge_parts(text).map_err(|e| line_error(stmt.line, e))?
                    {
                        let mut ends = Vec::new();
                        for key in &parts.keys {
                            ends.push(person(seq, ids, key.trim()));
                        }
                        let label = parts
                            .label
                            .as_deref()
                            .map(|l| label_text(l, blocks))
                            .filter(|l| !l.is_empty());
                        for (i, op) in parts.ops.iter().enumerate() {
                            let (from, to, head, both) = match op {
                                Op::Forward => (ends[i], ends[i + 1], Arrowhead::Arrow, false),
                                Op::Backward => (ends[i + 1], ends[i], Arrowhead::Arrow, false),
                                Op::Both => (ends[i], ends[i + 1], Arrowhead::Arrow, true),
                                Op::Plain => (ends[i], ends[i + 1], Arrowhead::None, false),
                            };
                            let text = if i + 1 == parts.ops.len() {
                                label.clone().unwrap_or_default()
                            } else {
                                String::new()
                            };
                            seq.events.push(Event::Message(Message {
                                from,
                                to,
                                text,
                                dashed: false,
                                head,
                                both,
                                activate: false,
                                deactivate: false,
                            }));
                        }
                        continue;
                    }
                    if let Some((key, value)) = split_colon(text) {
                        let key_trim = key.trim();
                        let segs =
                            parse_path(key_trim).unwrap_or_else(|_| vec![key_trim.to_owned()]);
                        if segs.len() == 1 && segs[0] == "title" {
                            seq.title = Some(label_text(value, blocks));
                            continue;
                        }
                        if segs.first().is_some_and(|s| {
                            matches!(
                                s.as_str(),
                                "shape"
                                    | "style"
                                    | "class"
                                    | "classes"
                                    | "label"
                                    | "direction"
                                    | "link"
                                    | "icon"
                                    | "tooltip"
                                    | "near"
                                    | "vars"
                            )
                        }) {
                            if segs.first().is_some_and(|s| s == "link") {
                                warn(seq, "links are ignored");
                            }
                            continue;
                        }
                        let id = unquote_d2(key_trim);
                        let v = person(seq, ids, &id);
                        let label = label_text(value, blocks);
                        if !label.is_empty() {
                            seq.people[v].label = label;
                        }
                    } else {
                        let segs = parse_path(text).unwrap_or_default();
                        if segs.len() == 1
                            && matches!(segs[0].as_str(), "shape" | "style" | "direction" | "vars")
                        {
                            continue;
                        }
                        let id = unquote_d2(text);
                        person(seq, ids, &id);
                    }
                }
                Item::Block(block) => {
                    if let Some(parts) =
                        parse_edge_parts(&block.head).map_err(|e| line_error(block.line, e))?
                    {
                        *spanned = true;
                        let mut ends = Vec::new();
                        for key in &parts.keys {
                            ends.push(person(seq, ids, key.trim()));
                        }
                        let label = parts
                            .label
                            .as_deref()
                            .map(|l| label_text(l, blocks))
                            .filter(|l| !l.is_empty());
                        for (i, op) in parts.ops.iter().enumerate() {
                            let (from, to, head, both) = match op {
                                Op::Forward => (ends[i], ends[i + 1], Arrowhead::Arrow, false),
                                Op::Backward => (ends[i + 1], ends[i], Arrowhead::Arrow, false),
                                Op::Both => (ends[i], ends[i + 1], Arrowhead::Arrow, true),
                                Op::Plain => (ends[i], ends[i + 1], Arrowhead::None, false),
                            };
                            let text = if i + 1 == parts.ops.len() {
                                label.clone().unwrap_or_default()
                            } else {
                                String::new()
                            };
                            seq.events.push(Event::Message(Message {
                                from,
                                to,
                                text,
                                dashed: false,
                                head,
                                both,
                                activate: false,
                                deactivate: false,
                            }));
                        }
                        let _ = parts;
                        walk(&block.body, seq, ids, blocks, spanned)?;
                        continue;
                    }
                    let head = block.head.trim();
                    let key_raw = split_colon(head)
                        .map(|(k, _)| k.trim())
                        .unwrap_or_else(|| head.trim_end_matches(':').trim());
                    let segs = parse_path(key_raw).unwrap_or_default();
                    if segs.first().is_some_and(|s| {
                        matches!(
                            s.as_str(),
                            "style" | "classes" | "vars" | "layers" | "scenarios" | "steps"
                        )
                    }) {
                        continue;
                    }
                    walk(&block.body, seq, ids, blocks, spanned)?;
                }
            }
        }
        Ok(())
    }
    let mut spanned = false;
    walk(items, &mut seq, &mut ids, blocks, &mut spanned)?;
    if spanned {
        warn(
            &mut seq,
            "sequence diagram spans are ignored; messages are drawn in order",
        );
    }
    if seq.people.is_empty() {
        return Err(line_error(
            1,
            "This D2 sequence diagram has nothing to draw",
        ));
    }
    Ok(seq)
}

/// Parses D2 source into the neutral diagram model and its warnings.
pub fn parse(text: &str) -> Result<(Model, Vec<String>), SourceError> {
    let (lines, blocks) = preprocess(text)?;
    let items = build_tree(&lines)?;
    if let Some(seq_items) = detect_sequence(&items, &blocks) {
        let seq = parse_sequence(&seq_items, &blocks)?;
        let warnings = seq.warnings.clone();
        return Ok((Model::Sequence(seq), warnings));
    }
    let mut builder = Builder::new(blocks);
    builder.process_items(&items, &[], None, Target::Root)?;
    builder.finish()
}
