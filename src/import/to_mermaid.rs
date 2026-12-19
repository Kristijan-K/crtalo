//! Serialization of editable shapes and diagram graphs as Mermaid source.
//!
//! `convert` prints a loose selection (shapes and bound arrows); `print_graph` prints a parsed
//! [`Graph`] back to Mermaid, choosing the diagram family that can carry it (flowchart, ER,
//! class or state).
use crate::import::graph::{Direction, Edge, Graph, Node, Paint, Shape};
use crate::scene::{Arrowhead, Dash, Element};
use std::collections::{HashMap, HashSet};

fn label(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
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

/// A Graph extracted from loose elements, with the source element of each graph node (same order
/// as `graph.nodes`) and any warnings for elements that could not be carried.
pub(crate) struct Extracted {
    pub graph: Graph,
    pub element_ids: Vec<String>,
    pub warnings: Vec<String>,
}

fn style_paint(style: &crate::scene::Style) -> Paint {
    Paint {
        stroke: (style.stroke != "auto").then(|| style.stroke.clone()),
        fill: (style.fill != "auto").then(|| style.fill.clone()),
        text: style.text_color.clone(),
        bold: style.bold.then_some(true),
        width: ((style.stroke_width - 2.0).abs() > 0.001).then_some(style.stroke_width),
        dash: (style.dash != Dash::Solid).then_some(style.dash),
    }
}

/// Extracts nodes and bound edges from loose elements for both Mermaid and D2 output.
pub(crate) fn extract(elements: &[Element]) -> Extracted {
    let mut graph = Graph {
        direction: Direction::Down,
        ..Graph::default()
    };
    let mut element_ids = Vec::new();
    let mut ids: HashMap<String, usize> = HashMap::new();
    let mut warnings = Vec::new();
    let mut used: HashSet<String> = HashSet::new();
    for element in elements {
        let kind = element.kind.as_str();
        let (label_text, shape, rows, erd) = match kind {
            "rect" | "ellipse" | "diamond" | "sticky" | "table" => {
                let name = element.label.clone().filter(|l| !l.is_empty()).or_else(|| {
                    element
                        .table
                        .as_ref()
                        .and_then(|t| t.rows.first()?.first().cloned())
                        .filter(|l| !l.is_empty())
                });
                let Some(label_text) = name else {
                    continue;
                };
                match kind {
                    "ellipse" => (label_text, Shape::Ellipse, Vec::new(), false),
                    "diamond" => (label_text, Shape::Diamond, Vec::new(), false),
                    "sticky" => (label_text, Shape::Note, Vec::new(), false),
                    "table" => {
                        let rows = element
                            .table
                            .as_ref()
                            .map(|t| t.rows.clone())
                            .unwrap_or_else(|| vec![vec![label_text.clone()]]);
                        (label_text, Shape::Table, rows, true)
                    }
                    _ => (label_text, Shape::Rect, Vec::new(), false),
                }
            }
            "uml_class" => {
                let Some(data) = element.uml_class.as_ref() else {
                    continue;
                };
                let name = data.name.trim();
                let name = if name.is_empty() {
                    element.id.clone()
                } else {
                    name.to_owned()
                };
                let mut stereo: Option<String> = None;
                if data.kind != crate::scene::ClassKind::Class {
                    stereo = Some(data.kind.name().to_owned());
                } else if let Some(first) = data.stereotypes.first() {
                    let word = first.trim().trim_start_matches('«').trim_end_matches('»');
                    if !word.is_empty() {
                        stereo = Some(word.to_owned());
                    }
                }
                let header = match stereo {
                    Some(word) => format!("«{word}» {name}"),
                    None => name.clone(),
                };
                let mut rows = vec![vec![header]];
                let mut push_member = |m: &crate::scene::Member| {
                    let mut suffix = String::new();
                    if m.is_static {
                        suffix.push('$');
                    }
                    if m.is_abstract {
                        suffix.push('*');
                    }
                    rows.push(vec![format!("{}{suffix}", m.text)]);
                };
                for member in data.members() {
                    push_member(member);
                }
                let _ = &mut push_member;
                let label = data.name.trim();
                let label = if label.is_empty() {
                    name.clone()
                } else {
                    label.to_owned()
                };
                (label, Shape::Table, rows, false)
            }
            _ => continue,
        };
        let index = graph.nodes.len();
        ids.insert(element.id.clone(), index);
        let id = if kind == "uml_class" {
            unique_id(&label_text, &mut used)
        } else {
            format!("n{index}")
        };
        graph.nodes.push(Node {
            id,
            label: label_text,
            shape,
            role: None,
            cluster: None,
            paint: style_paint(&element.style),
            rows,
            erd,
            ..Node::default()
        });
        element_ids.push(element.id.clone());
    }
    for element in elements {
        if !matches!(element.kind.as_str(), "arrow" | "line") {
            continue;
        }
        let Some(bindings) = &element.bindings else {
            if element.kind == "arrow" {
                warnings.push(format!(
                    "arrow {} has no bound ends; it was not printed",
                    element.id
                ));
            }
            continue;
        };
        let from = bindings
            .start_id
            .as_ref()
            .and_then(|id| ids.get(id).copied());
        let to = bindings.end_id.as_ref().and_then(|id| ids.get(id).copied());
        let (Some(from), Some(to)) = (from, to) else {
            if element.kind == "arrow" {
                warnings.push(format!(
                    "arrow {} binds an element outside the selection; it was not printed",
                    element.id
                ));
            }
            continue;
        };
        let style = &element.style;
        let extras = element.connector.as_ref();
        let relation = extras.and_then(|c| c.relation);
        let start = style.arrow_start.filter(|h| *h != Arrowhead::None);
        let end = match style.arrow_end {
            None => Some(Arrowhead::Arrow),
            Some(Arrowhead::None) => None,
            Some(head) => Some(head),
        };
        let (edge_start, edge_end, edge_dash) = match relation {
            Some(relation) => {
                let (dash, tail, head, _) = crate::uml::relation::preset(relation);
                (tail, head, dash)
            }
            None => (start, end, style.dash),
        };
        graph.edges.push(Edge {
            from,
            to,
            label: element.label.clone().filter(|l| !l.is_empty()),
            start: edge_start,
            end: edge_end,
            dash: edge_dash,
            thick: false,
            paint: Paint {
                stroke: (style.stroke != "auto").then(|| style.stroke.clone()),
                fill: None,
                text: style.text_color.clone(),
                bold: style.bold.then_some(true),
                width: ((style.stroke_width - 2.0).abs() > 0.001).then_some(style.stroke_width),
                dash: None,
            },
            span: 1,
            relation,
            reversed: false,
            from_text: extras.and_then(|c| c.start_label.clone()),
            to_text: extras.and_then(|c| c.end_label.clone()),
            ..Edge::default()
        });
    }
    Extracted {
        graph,
        element_ids,
        warnings,
    }
}

pub fn convert(elements: &[Element]) -> String {
    if elements.len() == 1
        && let Some(data) = elements[0].uml_sequence.as_ref()
    {
        return data.text.clone();
    }
    print_graph(&extract(elements).graph)
}

/// A node id valid for a Mermaid flowchart, or a unique sanitized one.
fn unique_id(base: &str, used: &mut HashSet<String>) -> String {
    let mut candidate: String = base
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '_' || c == '-' || c == '.' || c == '/' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if candidate.is_empty() {
        candidate = "n".into();
    }
    if used.insert(candidate.clone()) {
        return candidate;
    }
    let mut n = 2;
    loop {
        let id = format!("{candidate}_{n}");
        if used.insert(id.clone()) {
            return id;
        }
        n += 1;
    }
}

/// A Mermaid node id usable in plain statements, or None when it needs sanitizing.
fn clean_id(id: &str) -> bool {
    if id.is_empty() {
        return false;
    }
    let mut chars = id.chars();
    let first = chars.next().unwrap();
    if !(first.is_alphanumeric() || first == '_') {
        return false;
    }
    id.chars()
        .all(|c| c.is_alphanumeric() || c == '_' || c == '-' || c == '.' || c == '/')
}

fn label_quote(text: &str) -> String {
    format!("\"{}\"", label(text))
}

/// The shape and label part of a Mermaid flowchart node declaration.
fn flow_shape(node: &Node) -> String {
    let q = label_quote(&node.label);
    match node.shape {
        Shape::Rect => format!("[{q}]"),
        Shape::Round => format!("({q})"),
        Shape::Stadium => format!("([{q}])"),
        Shape::Subroutine => format!("[[{q}]]"),
        Shape::Cylinder => format!("[({q})]"),
        Shape::Circle => format!("(({q}))"),
        Shape::DoubleCircle => format!("((({q})))"),
        Shape::Ellipse => format!("(-{q}-)"),
        Shape::Diamond => format!("{{{q}}}"),
        Shape::Hexagon => format!("{{{{{q}}}}}"),
        Shape::Flag => format!(">{q}]"),
        Shape::LeanRight => format!("[/{q}/]"),
        Shape::LeanLeft => format!("[\\{q}\\]"),
        Shape::Trapezoid => format!("[/{q}\\]"),
        Shape::TrapezoidAlt => format!("[\\{q}/]"),
        Shape::Start => at_shape("start", &node.label),
        Shape::End => at_shape("end", &node.label),
        Shape::Bar => at_shape("join", &node.label),
        Shape::Note => at_shape("note", &node.label),
        Shape::Bare => at_shape("text", &node.label),
        Shape::Square
        | Shape::Queue
        | Shape::Page
        | Shape::Document
        | Shape::Cloud
        | Shape::Person
        | Shape::Package
        | Shape::Step
        | Shape::Callout
        | Shape::Table => format!("[{q}]"),
    }
}

fn at_shape(name: &str, text: &str) -> String {
    if text.is_empty() {
        format!("@{{ shape: {name} }}")
    } else {
        format!("@{{ shape: {name}, label: {} }}", label_quote(text))
    }
}

fn mermaid_dash(dash: Dash) -> &'static str {
    match dash {
        Dash::Solid => "0",
        Dash::Dashed => "6 4",
        Dash::Dotted => "2 2",
    }
}

/// CSS-like properties for a `style` or `linkStyle` line.
fn style_props(paint: &Paint, with_fill: bool) -> Vec<String> {
    let mut out = Vec::new();
    if with_fill
        && let Some(fill) = &paint.fill
        && fill != "auto"
    {
        out.push(format!("fill:{fill}"));
    }
    if let Some(stroke) = &paint.stroke
        && stroke != "auto"
    {
        out.push(format!("stroke:{stroke}"));
    }
    if let Some(text) = &paint.text
        && text != "auto"
        && text != "transparent"
    {
        out.push(format!("color:{text}"));
    }
    if let Some(width) = paint.width {
        out.push(format!("stroke-width:{width}"));
    }
    if let Some(dash) = paint.dash {
        out.push(format!("stroke-dasharray:{}", mermaid_dash(dash)));
    }
    out
}

fn flow_header(graph: &Graph) -> &'static str {
    match graph.direction {
        Direction::Down => "TD",
        Direction::Up => "BT",
        Direction::Right => "LR",
        Direction::Left => "RL",
    }
}

fn mermaid_start_head(head: Option<Arrowhead>) -> &'static str {
    match head {
        None | Some(Arrowhead::None) => "",
        Some(Arrowhead::Dot) => "o",
        Some(Arrowhead::Bar) => "x",
        Some(_) => "<",
    }
}

fn mermaid_end_head(head: Option<Arrowhead>) -> &'static str {
    match head {
        None | Some(Arrowhead::None) => "",
        Some(Arrowhead::Dot) => "o",
        Some(Arrowhead::Bar) => "x",
        Some(_) => ">",
    }
}

#[allow(clippy::too_many_arguments)]
fn print_flow_cluster(
    out: &mut String,
    graph: &Graph,
    node_refs: &[String],
    cluster_refs: &[String],
    children: &[Vec<usize>],
    placed: &mut [bool],
    c: usize,
    depth: usize,
) {
    let pad = "  ".repeat(depth + 1);
    let title = &graph.clusters[c].title;
    out.push_str(&format!(
        "{pad}subgraph {}[{}]\n",
        cluster_refs[c],
        label_quote(title)
    ));
    for (i, node) in graph.nodes.iter().enumerate() {
        if node.cluster == Some(c) {
            placed[i] = true;
            let pad2 = "  ".repeat(depth + 2);
            out.push_str(&format!("{pad2}{}{}\n", node_refs[i], flow_shape(node)));
        }
    }
    for &child in &children[c] {
        print_flow_cluster(
            out,
            graph,
            node_refs,
            cluster_refs,
            children,
            placed,
            child,
            depth + 1,
        );
    }
    out.push_str(&format!("{pad}end\n"));
}

fn print_flow(graph: &Graph) -> String {
    let mut out = format!("flowchart {}\n", flow_header(graph));
    if let Some(title) = &graph.title
        && !title.is_empty()
    {
        out.push_str(&format!("  title {}\n", label_quote(title)));
    }
    let mut used: HashSet<String> = HashSet::new();
    let mut node_refs: Vec<String> = Vec::with_capacity(graph.nodes.len());
    for (i, node) in graph.nodes.iter().enumerate() {
        let base = if clean_id(&node.id) {
            node.id.clone()
        } else {
            format!("n{i}")
        };
        node_refs.push(unique_id(&base, &mut used));
    }
    let mut cluster_refs: Vec<String> = Vec::with_capacity(graph.clusters.len());
    for i in 0..graph.clusters.len() {
        cluster_refs.push(unique_id(&format!("sg{i}"), &mut used));
    }
    // Print the cluster tree (roots first, then children inside their parents), placing each
    // node inside its own subgraph so the parser restores cluster membership.
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); graph.clusters.len()];
    let mut roots = Vec::new();
    for (i, cluster) in graph.clusters.iter().enumerate() {
        match cluster
            .parent
            .filter(|&p| p < graph.clusters.len() && p != i)
        {
            Some(parent) => children[parent].push(i),
            None => roots.push(i),
        }
    }
    let mut placed = vec![false; graph.nodes.len()];
    for &root in &roots {
        print_flow_cluster(
            &mut out,
            graph,
            &node_refs,
            &cluster_refs,
            &children,
            &mut placed,
            root,
            0,
        );
    }
    for (i, node) in graph.nodes.iter().enumerate() {
        if !placed[i] && node.cluster.is_none() {
            out.push_str(&format!("  {}{}\n", node_refs[i], flow_shape(node)));
            placed[i] = true;
        }
    }
    // A node in an invalid/cyclic cluster is still drawn.
    for (i, node) in graph.nodes.iter().enumerate() {
        if !placed[i] {
            out.push_str(&format!("  {}{}\n", node_refs[i], flow_shape(node)));
        }
    }
    let mut link_styles: Vec<(usize, Vec<String>)> = Vec::new();
    for (edge_index, edge) in graph.edges.iter().enumerate() {
        if edge.from >= graph.nodes.len() || edge.to >= graph.nodes.len() {
            continue;
        }
        let endpoint = |node: usize, cluster: Option<usize>| -> String {
            match cluster.filter(|&c| c < cluster_refs.len()) {
                Some(c) => cluster_refs[c].clone(),
                None => node_refs[node].clone(),
            }
        };
        let from_ref = endpoint(edge.from, edge.from_cluster);
        let to_ref = endpoint(edge.to, edge.to_cluster);
        let effective_dash = edge.paint.dash.unwrap_or(edge.dash);
        let mut style = style_props(&edge.paint, false);
        if effective_dash == Dash::Dotted {
            style.retain(|p| !p.starts_with("stroke-dasharray:"));
            style.push(format!("stroke-dasharray:{}", mermaid_dash(Dash::Dotted)));
        }
        let dashed = effective_dash == Dash::Dashed;
        let start = mermaid_start_head(edge.start);
        let end = mermaid_end_head(edge.end);
        let arrow = if edge.hidden {
            format!("{start}~~~{end}")
        } else if edge.thick {
            format!("{start}=={end}")
        } else if dashed {
            format!("{start}-.-{end}")
        } else {
            format!("{start}--{end}")
        };
        let label_part = match &edge.label {
            Some(text) if !text.is_empty() => format!("|{}|", label_quote(text)),
            _ => String::new(),
        };
        out.push_str(&format!("  {from_ref} {arrow}{label_part} {to_ref}\n"));
        if !style.is_empty() {
            link_styles.push((edge_index, style));
        }
    }
    for (i, node) in graph.nodes.iter().enumerate() {
        let props = style_props(&node.paint, true);
        if !props.is_empty() {
            out.push_str(&format!("  style {} {}\n", node_refs[i], props.join(",")));
        }
    }
    for (c, cluster) in graph.clusters.iter().enumerate() {
        let props = style_props(&cluster.paint, true);
        if !props.is_empty() {
            out.push_str(&format!(
                "  style {} {}\n",
                cluster_refs[c],
                props.join(",")
            ));
        }
    }
    for (index, props) in link_styles {
        out.push_str(&format!("  linkStyle {index} {}\n", props.join(",")));
    }
    out
}

fn er_id(id: &str) -> String {
    let safe = !id.is_empty()
        && id.len() < 190
        && !id.contains(['{', '}', '|', '"', '[', ']'])
        && !id.contains(char::is_whitespace);
    if safe {
        id.to_owned()
    } else {
        let cleaned: String = id
            .chars()
            .map(|c| {
                if c.is_alphanumeric() || c == '_' || c == '-' || c == '.' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        if cleaned.is_empty() {
            "entity".into()
        } else {
            cleaned
        }
    }
}

fn keys_cell(cell: &str) -> bool {
    let tokens: Vec<&str> = cell
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|t| !t.is_empty())
        .collect();
    !tokens.is_empty()
        && tokens
            .iter()
            .all(|t| matches!(t.to_ascii_uppercase().as_str(), "PK" | "FK" | "UQ" | "UK"))
}

/// Splits an ERD table row into (name, kind, keys) for Mermaid ER source.
fn er_row(row: &[String], typed: bool) -> (String, String, String) {
    let name = row.first().cloned().unwrap_or_default();
    if typed {
        let kind = row.get(1).cloned().unwrap_or_default();
        let keys = row.get(2).cloned().unwrap_or_default();
        (name, kind, keys)
    } else if row.len() >= 2 {
        (name, String::new(), row[1].clone())
    } else {
        (name, String::new(), String::new())
    }
}

fn er_typed(rows: &[Vec<String>]) -> bool {
    rows.iter()
        .skip(1)
        .any(|row| row.len() >= 3 || (row.len() == 2 && !keys_cell(&row[1])))
}

fn normalize_keys(keys: &str) -> String {
    keys.split(|c: char| c.is_whitespace() || c == ',')
        .filter(|t| !t.is_empty())
        .map(|t| match t.to_ascii_uppercase().as_str() {
            "UK" => "UQ".to_owned(),
            "PK" => "PK".to_owned(),
            "FK" => "FK".to_owned(),
            "UQ" => "UQ".to_owned(),
            _ => t.to_owned(),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn field_token(text: &str) -> String {
    let token: String = text
        .chars()
        .map(|c| if c.is_whitespace() { '_' } else { c })
        .collect();
    if token.is_empty() {
        "field".into()
    } else {
        token
    }
}

fn print_er(graph: &Graph) -> String {
    let mut out = String::from("erDiagram\n");
    if let Some(title) = &graph.title
        && !title.is_empty()
    {
        out.push_str(&format!("  title {}\n", label_quote(title)));
    }
    if graph.direction == Direction::Left {
        out.push_str("  direction RL\n");
    }
    let ids: Vec<String> = graph.nodes.iter().map(|n| er_id(&n.id)).collect();
    for (i, node) in graph.nodes.iter().enumerate() {
        let id = &ids[i];
        let mut line = id.clone();
        if !node.label.is_empty() && node.label != node.id {
            line.push_str(&format!("[{}]", label(&node.label)));
        }
        out.push_str(&format!("  {line} {{\n"));
        let typed = er_typed(&node.rows);
        for row in node.rows.iter().skip(1) {
            let (name, kind, keys) = er_row(row, typed);
            if name.is_empty() && kind.is_empty() && keys.is_empty() {
                continue;
            }
            let kind = if kind.trim().is_empty() {
                "string".to_owned()
            } else {
                field_token(&kind)
            };
            let keys = normalize_keys(&keys);
            if keys.is_empty() {
                out.push_str(&format!("    {kind} {}\n", field_token(&name)));
            } else {
                out.push_str(&format!("    {kind} {} {keys}\n", field_token(&name)));
            }
        }
        out.push_str("  }\n");
    }
    let card_start = |head: Option<Arrowhead>| match head {
        Some(Arrowhead::ZeroOrOne) => "|o",
        Some(Arrowhead::ZeroOrMany) => "}o",
        Some(Arrowhead::OneOrMany) => "}|",
        _ => "||",
    };
    let card_end = |head: Option<Arrowhead>| match head {
        Some(Arrowhead::ZeroOrOne) => "o|",
        Some(Arrowhead::ZeroOrMany) => "o{",
        Some(Arrowhead::OneOrMany) => "|{",
        _ => "||",
    };
    for edge in &graph.edges {
        if edge.from >= ids.len() || edge.to >= ids.len() {
            continue;
        }
        let dash = if edge.dash == Dash::Solid { "--" } else { ".." };
        let label_part = match &edge.label {
            Some(text) if !text.is_empty() => format!(" : {}", label(text)),
            _ => String::new(),
        };
        out.push_str(&format!(
            "  {} {}{}{} {}{}\n",
            ids[edge.from],
            card_start(edge.start),
            dash,
            card_end(edge.end),
            ids[edge.to],
            label_part
        ));
    }
    for (i, node) in graph.nodes.iter().enumerate() {
        let props = style_props(&node.paint, true);
        if !props.is_empty() && er_id(&node.id) == node.id {
            out.push_str(&format!(
                "  style {ids} {}\n",
                props.join(","),
                ids = ids[i]
            ));
        }
    }
    out
}

fn class_start_head(head: Option<Arrowhead>) -> &'static str {
    match head {
        Some(Arrowhead::Triangle | Arrowhead::TriangleOpen) => "<|",
        Some(Arrowhead::Diamond) => "*",
        Some(Arrowhead::DiamondOpen) => "o",
        Some(Arrowhead::Arrow) => "<",
        Some(Arrowhead::Dot) => "()",
        _ => "",
    }
}

fn class_end_head(head: Option<Arrowhead>) -> &'static str {
    match head {
        Some(Arrowhead::Triangle | Arrowhead::TriangleOpen) => "|>",
        Some(Arrowhead::Diamond) => "*",
        Some(Arrowhead::DiamondOpen) => "o",
        Some(Arrowhead::Arrow) => ">",
        Some(Arrowhead::Dot) => "()",
        _ => "",
    }
}

fn class_id(id: &str) -> String {
    let trimmed = id.trim().trim_matches('`');
    if trimmed.is_empty() {
        "Class".into()
    } else {
        trimmed
            .chars()
            .map(|c| {
                if c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | '$') {
                    c
                } else {
                    '_'
                }
            })
            .collect()
    }
}

fn print_class_node(
    out: &mut String,
    graph: &Graph,
    ids: &[String],
    note_for: &[Option<(usize, usize)>],
    i: usize,
) {
    let node = &graph.nodes[i];
    if node.shape == Shape::Note {
        match note_for[i] {
            Some((_, target)) => out.push_str(&format!(
                "  note for {} {}\n",
                ids[target],
                label_quote(&node.label)
            )),
            None => out.push_str(&format!("  note {}\n", label_quote(&node.label))),
        }
        return;
    }
    let id = &ids[i];
    let title_cell = node
        .rows
        .first()
        .and_then(|r| r.first())
        .cloned()
        .unwrap_or_default();
    let mut stereotype = None;
    if let Some(rest) = title_cell.strip_prefix('\u{ab}')
        && let Some((stereo, _)) = rest.split_once("\u{bb} ")
    {
        stereotype = Some(stereo.to_owned());
    }
    let members: Vec<String> = node
        .rows
        .iter()
        .skip(1)
        .filter_map(|row| row.first().cloned())
        .filter(|m| !m.is_empty())
        .collect();
    out.push_str(&format!("  class {id}[{}]", label_quote(&node.label)));
    if stereotype.is_some() || !members.is_empty() {
        out.push_str(" {\n");
        if let Some(stereo) = stereotype {
            out.push_str(&format!("    <<{stereo}>>\n"));
        }
        for member in members {
            out.push_str(&format!("    {member}\n"));
        }
        out.push_str("  }\n");
    } else {
        out.push('\n');
    }
}

fn print_class_cluster(
    out: &mut String,
    graph: &Graph,
    ids: &[String],
    note_for: &[Option<(usize, usize)>],
    children: &[Vec<usize>],
    placed: &mut [bool],
    c: usize,
) {
    let title = &graph.clusters[c].title;
    out.push_str(&format!(
        "  namespace {} {{\n",
        if title.is_empty() {
            "\"\"".to_owned()
        } else {
            title.clone()
        }
    ));
    for (i, node) in graph.nodes.iter().enumerate() {
        if node.cluster == Some(c) {
            placed[i] = true;
            print_class_node(out, graph, ids, note_for, i);
        }
    }
    for &child in &children[c] {
        print_class_cluster(out, graph, ids, note_for, children, placed, child);
    }
    out.push_str("  }\n");
}

fn print_class(graph: &Graph) -> String {
    let mut out = String::from("classDiagram\n");
    if let Some(title) = &graph.title
        && !title.is_empty()
    {
        out.push_str(&format!("  title {}\n", label_quote(title)));
    }
    if graph.direction != Direction::Down {
        out.push_str(&format!("  direction {}\n", flow_header(graph)));
    }
    let ids: Vec<String> = graph.nodes.iter().map(|n| class_id(&n.id)).collect();
    // Notes referenced by one dotted edge become `note for target` and consume that edge.
    let mut note_for: Vec<Option<(usize, usize)>> = vec![None; graph.nodes.len()];
    let mut consumed_edge = vec![false; graph.edges.len()];
    for (i, node) in graph.nodes.iter().enumerate() {
        if node.shape != Shape::Note {
            continue;
        }
        let mut candidate = None;
        let mut count = 0;
        for (edge_index, edge) in graph.edges.iter().enumerate() {
            if edge.from != i && edge.to != i {
                continue;
            }
            count += 1;
            let other = if edge.from == i { edge.to } else { edge.from };
            let dotted = edge.dash == Dash::Dotted;
            let plain = edge.label.is_none() && edge.start.is_none() && edge.end.is_none();
            if edge.from == i && other < graph.nodes.len() && dotted && plain {
                candidate = Some((edge_index, other));
            }
        }
        if count == 1
            && let Some((edge_index, other)) = candidate
        {
            note_for[i] = Some((edge_index, other));
            consumed_edge[edge_index] = true;
        }
    }
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); graph.clusters.len()];
    let mut roots = Vec::new();
    for (i, cluster) in graph.clusters.iter().enumerate() {
        match cluster
            .parent
            .filter(|&p| p < graph.clusters.len() && p != i)
        {
            Some(parent) => children[parent].push(i),
            None => roots.push(i),
        }
    }
    let mut placed = vec![false; graph.nodes.len()];
    for &root in &roots {
        print_class_cluster(
            &mut out,
            graph,
            &ids,
            &note_for,
            &children,
            &mut placed,
            root,
        );
    }
    for (i, node) in graph.nodes.iter().enumerate() {
        if !placed[i] && node.cluster.is_none() {
            placed[i] = true;
            print_class_node(&mut out, graph, &ids, &note_for, i);
        }
    }
    for (i, node) in graph.nodes.iter().enumerate() {
        if !placed[i] && node.cluster.is_some() {
            print_class_node(&mut out, graph, &ids, &note_for, i);
        }
    }
    for (edge_index, edge) in graph.edges.iter().enumerate() {
        if consumed_edge[edge_index]
            || edge.from >= graph.nodes.len()
            || edge.to >= graph.nodes.len()
        {
            continue;
        }
        if graph.nodes[edge.from].shape == Shape::Note || graph.nodes[edge.to].shape == Shape::Note
        {
            continue;
        }
        let left_text = match &edge.from_text {
            Some(count) => format!("{} {}", ids[edge.from], label_quote(count)),
            None => ids[edge.from].clone(),
        };
        let right_text = match &edge.to_text {
            Some(count) => format!("{} {}", label_quote(count), ids[edge.to]),
            None => ids[edge.to].clone(),
        };
        let (line, start_head, end_head) = match edge.relation {
            Some(relation) => {
                let (dash, tail, head, _) = crate::uml::relation::preset(relation);
                let (tail, head) = if edge.reversed {
                    (head, tail)
                } else {
                    (tail, head)
                };
                (
                    if dash == Dash::Solid { "--" } else { ".." },
                    class_start_head(tail),
                    class_end_head(head),
                )
            }
            None => (
                if edge.dash == Dash::Solid { "--" } else { ".." },
                class_start_head(edge.start),
                class_end_head(edge.end),
            ),
        };
        let label_part = match &edge.label {
            Some(text) if !text.is_empty() => format!(" : {}", label(text)),
            _ => String::new(),
        };
        out.push_str(&format!(
            "  {} {}{}{} {}{}\n",
            left_text, start_head, line, end_head, right_text, label_part
        ));
    }
    for (i, node) in graph.nodes.iter().enumerate() {
        let props = style_props(&node.paint, true);
        if !props.is_empty() {
            out.push_str(&format!("  style {} {}\n", ids[i], props.join(",")));
        }
    }
    for (c, cluster) in graph.clusters.iter().enumerate() {
        let props = style_props(&cluster.paint, true);
        if !props.is_empty() {
            out.push_str(&format!("  style ns{c} {}\n", props.join(",")));
        }
    }
    out
}

fn print_state_node(out: &mut String, node: &Node, id: &str, pad: &str) {
    match node.shape {
        Shape::Note => {}
        Shape::Start | Shape::End => {
            let kind = if node.shape == Shape::Start {
                "start"
            } else {
                "end"
            };
            out.push_str(&format!(
                "{pad}state {} as {id} <<{kind}>>\n",
                label_quote(&node.label)
            ));
        }
        Shape::Bar => out.push_str(&format!("{pad}state {id} <<fork>>\n")),
        Shape::Diamond => out.push_str(&format!("{pad}state {id} <<choice>>\n")),
        _ => {
            if node.label == node.id || node.label.is_empty() {
                out.push_str(&format!("{pad}{id}\n"));
            } else {
                out.push_str(&format!(
                    "{pad}state {} as {id}\n",
                    label_quote(&node.label)
                ));
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn print_state_cluster(
    out: &mut String,
    graph: &Graph,
    refs: &[String],
    cluster_refs: &[String],
    note_for: &[Option<(usize, usize)>],
    children: &[Vec<usize>],
    placed: &mut [bool],
    c: usize,
    pad: &str,
) {
    let title = &graph.clusters[c].title;
    out.push_str(&format!(
        "{pad}state {} as {} {{\n",
        label_quote(title),
        cluster_refs[c]
    ));
    let inner = format!("{pad}  ");
    for (i, node) in graph.nodes.iter().enumerate() {
        if node.cluster == Some(c) && note_for[i].is_none() {
            placed[i] = true;
            if node.shape == Shape::Note {
                out.push_str(&format!("{inner}note {}\n", label_quote(&node.label)));
            } else {
                print_state_node(out, node, &refs[i], &inner);
            }
        }
    }
    for &child in &children[c] {
        print_state_cluster(
            out,
            graph,
            refs,
            cluster_refs,
            note_for,
            children,
            placed,
            child,
            &inner,
        );
    }
    out.push_str(&format!("{pad}}}\n"));
}

fn print_state(graph: &Graph) -> String {
    let mut out = String::from("stateDiagram-v2\n");
    if let Some(title) = &graph.title
        && !title.is_empty()
    {
        out.push_str(&format!("  title {}\n", label_quote(title)));
    }
    if graph.direction != Direction::Down {
        out.push_str(&format!("  direction {}\n", flow_header(graph)));
    }
    let mut used: HashSet<String> = HashSet::new();
    let mut refs: Vec<String> = Vec::with_capacity(graph.nodes.len());
    for (i, node) in graph.nodes.iter().enumerate() {
        let base = if clean_id(&node.id) {
            node.id.clone()
        } else {
            format!("s{i}")
        };
        refs.push(unique_id(&base, &mut used));
    }
    let mut cluster_refs: Vec<String> = Vec::new();
    for i in 0..graph.clusters.len() {
        cluster_refs.push(unique_id(&format!("sg{i}"), &mut used));
    }
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); graph.clusters.len()];
    let mut roots = Vec::new();
    for (i, cluster) in graph.clusters.iter().enumerate() {
        match cluster
            .parent
            .filter(|&p| p < graph.clusters.len() && p != i)
        {
            Some(parent) => children[parent].push(i),
            None => roots.push(i),
        }
    }
    let mut note_for: Vec<Option<(usize, usize)>> = vec![None; graph.nodes.len()];
    let mut consumed_edge = vec![false; graph.edges.len()];
    for (i, node) in graph.nodes.iter().enumerate() {
        if node.shape != Shape::Note {
            continue;
        }
        let mut candidates = Vec::new();
        for (edge_index, edge) in graph.edges.iter().enumerate() {
            if edge.from != i && edge.to != i {
                continue;
            }
            let other = if edge.from == i { edge.to } else { edge.from };
            if edge.from == i
                && other < graph.nodes.len()
                && edge.dash == Dash::Dotted
                && edge.label.is_none()
                && edge.start.is_none()
                && edge.end.is_none()
            {
                candidates.push((edge_index, other));
            }
        }
        if candidates.len() == 1 {
            note_for[i] = Some(candidates[0]);
            consumed_edge[candidates[0].0] = true;
        }
    }
    let mut placed = vec![false; graph.nodes.len()];
    for &root in &roots {
        print_state_cluster(
            &mut out,
            graph,
            &refs,
            &cluster_refs,
            &note_for,
            &children,
            &mut placed,
            root,
            "  ",
        );
    }
    for (i, node) in graph.nodes.iter().enumerate() {
        if node.cluster.is_none() && note_for[i].is_none() {
            placed[i] = true;
            if node.shape == Shape::Note {
                out.push_str(&format!("  note {}\n", label_quote(&node.label)));
            } else {
                print_state_node(&mut out, node, &refs[i], "  ");
            }
        }
    }
    for (i, node) in graph.nodes.iter().enumerate() {
        if !placed[i] && note_for[i].is_none() {
            print_state_node(&mut out, node, &refs[i], "  ");
        }
    }
    for (i, node) in graph.nodes.iter().enumerate() {
        if let Some((_, target)) = note_for[i] {
            out.push_str(&format!(
                "  note right of {} : {}\n",
                refs[target],
                label(&node.label)
            ));
        }
    }
    for (edge_index, edge) in graph.edges.iter().enumerate() {
        if consumed_edge[edge_index]
            || edge.from >= graph.nodes.len()
            || edge.to >= graph.nodes.len()
        {
            continue;
        }
        if note_for[edge.from].is_some() || note_for[edge.to].is_some() {
            continue;
        }
        let from = &refs[edge.from];
        let to = &refs[edge.to];
        let label_part = match &edge.label {
            Some(text) if !text.is_empty() => format!(" : {}", label(text)),
            _ => String::new(),
        };
        out.push_str(&format!("  {from} --> {to}{label_part}\n"));
    }
    for (i, node) in graph.nodes.iter().enumerate() {
        let props = style_props(&node.paint, true);
        if !props.is_empty() {
            out.push_str(&format!("  style {} {}\n", refs[i], props.join(",")));
        }
    }
    for (c, cluster) in graph.clusters.iter().enumerate() {
        let props = style_props(&cluster.paint, true);
        if !props.is_empty() {
            out.push_str(&format!(
                "  style {} {}\n",
                cluster_refs[c],
                props.join(",")
            ));
        }
    }
    out
}

/// Prints a parsed graph as Mermaid source, choosing the family that preserves its shapes.
pub(crate) fn print_graph(graph: &Graph) -> String {
    let all_tables =
        !graph.nodes.is_empty() && graph.nodes.iter().all(|n| n.shape == Shape::Table && n.erd);
    if all_tables {
        return print_er(graph);
    }
    let class_like = !graph.nodes.is_empty()
        && graph
            .nodes
            .iter()
            .all(|n| n.shape == Shape::Table || n.shape == Shape::Note)
        && graph
            .nodes
            .iter()
            .any(|n| n.shape == Shape::Table && !n.erd);
    if class_like {
        return print_class(graph);
    }
    let state_like = !graph.nodes.is_empty()
        && graph
            .nodes
            .iter()
            .any(|n| matches!(n.shape, Shape::Start | Shape::End))
        && graph.nodes.iter().all(|n| {
            matches!(
                n.shape,
                Shape::Round
                    | Shape::Start
                    | Shape::End
                    | Shape::Bar
                    | Shape::Diamond
                    | Shape::Note
            )
        });
    if state_like {
        return print_state(graph);
    }
    print_flow(graph)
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
    fn uml_classes_and_relations_round_trip_through_class_diagram() {
        let source = "classDiagram\n  class Shape {\n    <<interface>>\n    +String name\n    +area() double\n  }\n  class Box {\n    -List~int~ items\n    +draw()$\n  }\n  Shape <|-- Box\n  Whole *-- Part\n  Group o-- Member\n  Customer \"1\" --> \"*\" Ticket : buys\n";
        let first = import::import(Format::UmlClasses, source, &Options::default()).unwrap();
        let printed = convert(&first.elements);
        assert!(printed.starts_with("classDiagram"), "{printed}");
        assert!(printed.contains("<<interface>>"), "{printed}");
        assert!(printed.contains("*--"), "{printed}");
        assert!(printed.contains("o--"), "{printed}");
        assert!(
            printed.contains("\"1\"") && printed.contains("\"*\""),
            "{printed}"
        );
        let second = import::import(Format::UmlClasses, &printed, &Options::default())
            .unwrap_or_else(|e| panic!("{e}\n{printed}"));
        let classes = |els: &[Element]| {
            let mut v: Vec<String> = els
                .iter()
                .filter_map(|e| e.uml_class.as_ref())
                .map(|d| {
                    let mut members: Vec<String> = d
                        .members()
                        .map(|m| format!("{}{}{}", m.text, m.is_static, m.is_abstract))
                        .collect();
                    members.sort();
                    format!("{}|{:?}|{}", d.name, d.kind, members.join(","))
                })
                .collect();
            v.sort();
            v
        };
        assert_eq!(
            classes(&second.elements),
            classes(&first.elements),
            "{printed}"
        );
        let relations = |els: &[Element]| {
            let mut v: Vec<String> = els
                .iter()
                .filter_map(|e| e.connector.as_ref()?.relation.map(|r| (e, r)))
                .map(|(e, r)| {
                    format!(
                        "{:?}|{}|{}|{}",
                        r,
                        e.connector
                            .as_ref()
                            .unwrap()
                            .start_label
                            .clone()
                            .unwrap_or_default(),
                        e.connector
                            .as_ref()
                            .unwrap()
                            .end_label
                            .clone()
                            .unwrap_or_default(),
                        e.label.clone().unwrap_or_default()
                    )
                })
                .collect();
            v.sort();
            v
        };
        assert_eq!(
            relations(&second.elements),
            relations(&first.elements),
            "{printed}"
        );
    }

    #[test]
    fn uml_sequence_prints_its_own_source() {
        let source = "sequenceDiagram\n  participant U as User\n  participant A as API\n  U->>A: GET /x\n  A-->>U: 200\n";
        let imported = import::import(Format::UmlSequence, source, &Options::default()).unwrap();
        assert_eq!(convert(&imported.elements), source.trim());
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
