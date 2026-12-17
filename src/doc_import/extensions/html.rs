//! X47: an HTML document adapter. Parses a bounded, sanitized tree with the tolerant tokenizer:
//! scripts, styles, embedded media and comments are skipped whole; external CSS, URLs and active
//! content are never loaded. Headings, paragraphs, lists, code, tables and local data-URI images
//! become native elements, split into heading sections.

use super::build::{self, Flow, Out};
use super::markup::{self, Token};
use super::{MAX_ASSET_BYTES, MAX_DEPTH, MAX_LABEL_BYTES, Options, ReadError, ReadUnit, UnitKind};
use base64::Engine;

const WIDTH: f32 = 960.0;
const MAX_NODES: usize = 200_000;
const MAX_TABLE_ROWS: usize = 2_000;
const MAX_TABLE_COLS: usize = 500;

const VOID: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];
const RAW: &[&str] = &[
    "script", "style", "template", "noscript", "iframe", "object", "embed", "svg", "math",
    "textarea", "head",
];
const BLOCK: &[&str] = &[
    "address",
    "article",
    "aside",
    "blockquote",
    "body",
    "div",
    "footer",
    "form",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "hr",
    "html",
    "main",
    "nav",
    "ol",
    "p",
    "pre",
    "section",
    "table",
    "ul",
];

#[derive(Clone, Debug)]
struct Node {
    name: String,
    attrs: Vec<(String, String)>,
    children: Vec<Item>,
}

impl Node {
    fn new(name: impl Into<String>, attrs: Vec<(String, String)>) -> Self {
        Node {
            name: name.into(),
            attrs,
            children: Vec::new(),
        }
    }

    fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }
}

#[derive(Clone, Debug)]
enum Item {
    Node(Node),
    Text(String),
}

#[derive(Clone, Debug)]
enum Inline {
    Text(String),
    Image { alt: String, src: String },
}

pub fn read(text: &str, _options: &Options) -> Result<Vec<ReadUnit>, ReadError> {
    let tokens = markup::tokenize(text)?;
    let root = parse_tree(tokens)?;
    let split_level = if has_tag(&root, "h1") {
        Some(1)
    } else if has_tag(&root, "h2") {
        Some(2)
    } else {
        None
    };
    let mut builder = Builder {
        units: Vec::new(),
        current: None,
        ordinal: 0,
        split_level,
    };
    builder.walk_blocks(&root.children)?;
    if builder.current.is_some() {
        builder.flush();
    }
    if builder.units.is_empty() {
        let out = Out::new("x47", "section-1");
        builder
            .units
            .push(out.unit("section-1", 1, "Document", UnitKind::Section, None));
    }
    Ok(builder.units)
}

fn parse_tree(tokens: Vec<Token>) -> Result<Node, ReadError> {
    let mut root = Node::new("#root", Vec::new());
    let mut stack: Vec<Node> = Vec::new();
    let mut nodes = 0usize;
    for token in tokens {
        match token {
            Token::Text(text) => {
                if !text.is_empty() {
                    if let Some(top) = stack.last_mut() {
                        top.children.push(Item::Text(text));
                    } else {
                        root.children.push(Item::Text(text));
                    }
                }
            }
            Token::Open { name, attrs, empty } => {
                if RAW.contains(&name.as_str()) {
                    continue;
                }
                if nodes >= MAX_NODES {
                    return Err(ReadError::new(
                        "too_many_nodes",
                        "the HTML document has too many elements",
                    ));
                }
                nodes += 1;
                // Close an implicitly ended paragraph or list item.
                if BLOCK.contains(&name.as_str()) {
                    while stack.last().is_some_and(|n| n.name == "p") {
                        attach(&mut stack, &mut root);
                    }
                }
                if name == "li" && stack.last().is_some_and(|n| n.name == "li") {
                    attach(&mut stack, &mut root);
                }
                let node = Node::new(name.clone(), attrs);
                if empty || VOID.contains(&name.as_str()) {
                    if let Some(top) = stack.last_mut() {
                        top.children.push(Item::Node(node));
                    } else {
                        root.children.push(Item::Node(node));
                    }
                } else if stack.len() >= MAX_DEPTH {
                    // Drop nested content past the depth cap without recursing.
                } else {
                    stack.push(node);
                }
            }
            Token::Close(name) => {
                if let Some(pos) = stack.iter().rposition(|n| n.name == name) {
                    while stack.len() > pos {
                        attach(&mut stack, &mut root);
                    }
                }
            }
        }
    }
    while !stack.is_empty() {
        attach(&mut stack, &mut root);
    }
    Ok(root)
}

fn attach(stack: &mut Vec<Node>, root: &mut Node) {
    let Some(node) = stack.pop() else {
        return;
    };
    if let Some(parent) = stack.last_mut() {
        parent.children.push(Item::Node(node));
    } else {
        root.children.push(Item::Node(node));
    }
}

fn has_tag(node: &Node, name: &str) -> bool {
    if node.name == name {
        return true;
    }
    node.children.iter().any(|item| match item {
        Item::Node(n) => has_tag(n, name),
        Item::Text(_) => false,
    })
}

struct Builder {
    units: Vec<ReadUnit>,
    current: Option<(String, String, Out, Flow, bool)>,
    ordinal: u32,
    split_level: Option<u8>,
}

impl Builder {
    fn start(&mut self, name: &str) {
        self.ordinal += 1;
        let key = format!("section-{}", self.ordinal);
        let out = Out::new("x47", &key);
        let flow = Flow::new(0.0, 0.0, WIDTH);
        self.current = Some((key, name.to_owned(), out, flow, false));
    }

    fn ensure(&mut self) {
        if self.current.is_none() {
            self.start("Document");
        }
    }

    fn flush(&mut self) {
        if let Some((key, name, out, _flow, _)) = self.current.take() {
            let ordinal = self.ordinal;
            self.units
                .push(out.unit(&key, ordinal, &name, UnitKind::Section, None));
        }
    }

    fn current(&mut self) -> &mut (String, String, Out, Flow, bool) {
        self.ensure();
        self.current.as_mut().expect("started")
    }

    fn walk_blocks(&mut self, items: &[Item]) -> Result<(), ReadError> {
        let mut inline: Vec<Inline> = Vec::new();
        for item in items {
            match item {
                Item::Text(text) => inline.push(Inline::Text(text.clone())),
                Item::Node(node) => {
                    if is_block(node) {
                        self.flush_inline(&mut inline)?;
                        self.block(node)?;
                    } else {
                        collect_inline_node(node, &mut inline);
                    }
                }
            }
        }
        self.flush_inline(&mut inline)
    }

    fn block(&mut self, node: &Node) -> Result<(), ReadError> {
        match node.name.as_str() {
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                let level = node.name[1..].parse::<u8>().unwrap_or(6);
                let text = collapse_inline(&inline_text(&node.children));
                if text.trim().is_empty() {
                    return Ok(());
                }
                if self.split_level == Some(level)
                    && self
                        .current
                        .as_ref()
                        .is_some_and(|(_, _, out, _, _)| !out.elements.is_empty())
                {
                    self.flush();
                }
                self.ensure();
                if let Some((_, name, _, _, has)) = &mut self.current
                    && !*has
                {
                    *name = build::clip(&text, 200);
                    *has = true;
                }
                let (_, _, out, flow, _) = self.current.as_mut().expect("started");
                flow.heading(out, &text, level)?;
                Ok(())
            }
            "ul" | "ol" => {
                let ordered = node.name == "ol";
                let items = list_items(node);
                if items.is_empty() {
                    return Ok(());
                }
                let mut text = String::new();
                for (i, item) in items.iter().enumerate() {
                    if !text.is_empty() {
                        text.push('\n');
                    }
                    if ordered {
                        text.push_str(&format!("{}. ", i + 1));
                    } else {
                        text.push_str("- ");
                    }
                    text.push_str(&item.replace('\n', " "));
                }
                self.ensure();
                let (_, _, out, flow, _) = self.current.as_mut().expect("started");
                flow.markdown(out, &text, false)?;
                Ok(())
            }
            "pre" => {
                let raw = raw_text(node);
                let lang = language_of(node);
                self.ensure();
                let (_, _, out, flow, _) = self.current.as_mut().expect("started");
                flow.code(out, raw.trim_matches('\n'), lang.as_deref())?;
                Ok(())
            }
            "table" => {
                let (rows, header) = parse_table(node);
                if rows.is_empty() {
                    return Ok(());
                }
                self.ensure();
                let (_, _, out, flow, _) = self.current.as_mut().expect("started");
                flow.table(out, &rows, header)?;
                Ok(())
            }
            "p" | "blockquote" | "figcaption" | "dt" | "dd" | "summary" | "label" => {
                let mut segs = Vec::new();
                collect_inline_children(&node.children, &mut segs);
                self.flush_inline(&mut segs)
            }
            "img" => self.image(node),
            "hr" => Ok(()),
            _ => self.walk_blocks(&node.children),
        }
    }

    fn flush_inline(&mut self, segs: &mut Vec<Inline>) -> Result<(), ReadError> {
        if segs.is_empty() {
            return Ok(());
        }
        let mut text = String::new();
        let items = std::mem::take(segs);
        let mut chunks: Vec<Inline> = Vec::new();
        for seg in items {
            match seg {
                Inline::Text(t) => text.push_str(&t),
                Inline::Image { alt, src } => {
                    if !text.is_empty() {
                        chunks.push(Inline::Text(std::mem::take(&mut text)));
                    }
                    chunks.push(Inline::Image { alt, src });
                }
            }
        }
        if !text.is_empty() {
            chunks.push(Inline::Text(text));
        }
        let any = chunks.iter().any(|c| match c {
            Inline::Text(t) => !collapse_inline(t).is_empty(),
            Inline::Image { .. } => true,
        });
        if !any {
            return Ok(());
        }
        self.ensure();
        for chunk in chunks {
            match chunk {
                Inline::Text(t) => {
                    let t = collapse_inline(&t);
                    if t.trim().is_empty() {
                        continue;
                    }
                    let (_, _, out, flow, _) = self.current.as_mut().expect("started");
                    flow.paragraph(out, &t)?;
                }
                Inline::Image { alt, src } => {
                    let (_, _, out, flow, _) = self.current.as_mut().expect("started");
                    if let Some((asset, natural)) = data_image(out, &src) {
                        flow.image(out, &asset, natural, Some(&alt))?;
                    }
                }
            }
        }
        Ok(())
    }

    fn image(&mut self, node: &Node) -> Result<(), ReadError> {
        let src = node.attr("src").unwrap_or("");
        let alt = node.attr("alt").unwrap_or("");
        self.ensure();
        let (_, _, out, flow, _) = self.current.as_mut().expect("started");
        if let Some((asset, natural)) = data_image(out, src) {
            flow.image(out, &asset, natural, Some(alt))?;
        }
        Ok(())
    }
}

fn is_block(node: &Node) -> bool {
    BLOCK.contains(&node.name.as_str()) || node.name == "img"
}

fn collect_inline_children(children: &[Item], out: &mut Vec<Inline>) {
    for item in children {
        match item {
            Item::Text(t) => out.push(Inline::Text(normalise_text(t))),
            Item::Node(n) => collect_inline_node(n, out),
        }
    }
}

fn normalise_text(t: &str) -> String {
    t.chars()
        .map(|c| {
            if c == '\n' || c == '\r' || c == '\t' {
                ' '
            } else {
                c
            }
        })
        .collect()
}

fn collect_inline_node(node: &Node, out: &mut Vec<Inline>) {
    match node.name.as_str() {
        "br" => out.push(Inline::Text("\n".into())),
        "img" => out.push(Inline::Image {
            alt: node.attr("alt").unwrap_or("").to_owned(),
            src: node.attr("src").unwrap_or("").to_owned(),
        }),
        "script" | "style" | "template" | "noscript" | "svg" | "math" | "iframe" | "object" => {}
        _ => collect_inline_children(&node.children, out),
    }
}

fn inline_text(children: &[Item]) -> String {
    let mut segs = Vec::new();
    collect_inline_children(children, &mut segs);
    segs.into_iter()
        .map(|s| match s {
            Inline::Text(t) => t,
            Inline::Image { alt, .. } => alt,
        })
        .collect()
}

fn collapse_inline(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut space = false;
    for ch in s.chars() {
        if ch == '\n' {
            out.push('\n');
            space = false;
        } else if ch.is_whitespace() {
            if !space && !out.ends_with([' ', '\n']) && !out.is_empty() {
                out.push(' ');
                space = true;
            }
        } else {
            out.push(ch);
            space = false;
        }
    }
    build::clean(out.trim(), MAX_LABEL_BYTES)
}

fn raw_text(node: &Node) -> String {
    let mut out = String::new();
    fn walk(node: &Node, out: &mut String) {
        for child in &node.children {
            match child {
                Item::Text(t) => out.push_str(t),
                Item::Node(n) => {
                    if n.name == "br" {
                        out.push('\n');
                    } else {
                        walk(n, out);
                    }
                }
            }
        }
    }
    walk(node, &mut out);
    out
}

fn language_of(node: &Node) -> Option<String> {
    let matcher = |n: &Node| {
        n.attr("class").and_then(|class| {
            class
                .split_whitespace()
                .find_map(|c| c.strip_prefix("language-").map(str::to_owned))
        })
    };
    matcher(node).or_else(|| {
        node.children.iter().find_map(|item| match item {
            Item::Node(n) => matcher(n),
            Item::Text(_) => None,
        })
    })
}

fn list_items(node: &Node) -> Vec<String> {
    let mut items = Vec::new();
    for child in &node.children {
        if let Item::Node(n) = child {
            if n.name == "li" {
                let text = collapse_inline(&inline_text(&n.children));
                if !text.trim().is_empty() {
                    items.push(text);
                }
            } else if n.name == "ul" || n.name == "ol" {
                // Nested lists stay in their parent; collect flat items bounded.
                items.extend(list_items(n));
            }
        }
    }
    items
}

fn parse_table(node: &Node) -> (Vec<Vec<String>>, bool) {
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut header = false;
    fn collect(node: &Node, rows: &mut Vec<Vec<String>>, header: &mut bool, in_head: bool) {
        for child in &node.children {
            let Item::Node(n) = child else {
                continue;
            };
            if rows.len() >= MAX_TABLE_ROWS {
                break;
            }
            match n.name.as_str() {
                "tr" => {
                    let mut row = Vec::new();
                    let mut has_th = false;
                    for cell in &n.children {
                        let Item::Node(c) = cell else {
                            continue;
                        };
                        if c.name != "td" && c.name != "th" {
                            continue;
                        }
                        if row.len() >= MAX_TABLE_COLS {
                            break;
                        }
                        if c.name == "th" {
                            has_th = true;
                        }
                        let text = collapse_inline(&inline_text(&c.children));
                        let span = c
                            .attr("colspan")
                            .and_then(|v| v.parse::<usize>().ok())
                            .unwrap_or(1)
                            .clamp(1, 64);
                        row.push(text);
                        for _ in 1..span {
                            if row.len() >= MAX_TABLE_COLS {
                                break;
                            }
                            row.push(String::new());
                        }
                    }
                    if rows.is_empty() && (in_head || has_th) {
                        *header = true;
                    }
                    if !row.is_empty() {
                        rows.push(row);
                    }
                }
                "thead" => collect(n, rows, header, true),
                "tbody" | "tfoot" => collect(n, rows, header, false),
                _ => {}
            }
        }
    }
    collect(node, &mut rows, &mut header, false);
    if rows.len() > MAX_TABLE_ROWS {
        rows.truncate(MAX_TABLE_ROWS);
    }
    let width = rows.iter().map(Vec::len).max().unwrap_or(0);
    for row in &mut rows {
        row.resize(width, String::new());
    }
    (rows, header)
}

/// Decodes a local `data:image/...;base64` URI. Any URL is refused without a request.
fn data_image(out: &mut Out, src: &str) -> Option<(String, [f32; 2])> {
    let src = src.trim();
    if src.is_empty() {
        return None;
    }
    let Some(rest) = src.strip_prefix("data:") else {
        out.warn("external_image_skipped", "an image URL was not loaded");
        return None;
    };
    let Some((meta, data)) = rest.split_once(',') else {
        out.warn("unsupported_image", "a data image URI is malformed");
        return None;
    };
    if !meta
        .split(';')
        .skip(1)
        .any(|part| part.trim().eq_ignore_ascii_case("base64"))
    {
        out.warn("unsupported_image", "only base64 data images are decoded");
        return None;
    }
    let mime = meta
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if !matches!(
        mime.as_str(),
        "image/png" | "image/jpeg" | "image/jpg" | "image/webp"
    ) {
        out.warn(
            "unsupported_image",
            "only PNG, JPEG and WebP data images are supported",
        );
        return None;
    }
    if data.len() > MAX_ASSET_BYTES * 2 {
        out.warn("asset_too_large", "a data image exceeds the asset limit");
        return None;
    }
    let encoded: String = data.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(encoded.as_bytes()) else {
        out.warn("image_unreadable", "a data image is not valid base64");
        return None;
    };
    out.asset(&bytes)
}
