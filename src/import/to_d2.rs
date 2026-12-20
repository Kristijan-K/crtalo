//! Serialization of editable shapes and diagram graphs as D2 source.
//!
//! Uses the same node and edge extraction as the Mermaid printer (`to_mermaid::extract`), so a
//! loose selection or a parsed diagram comes back as a D2 subset the diagram block parser reads.
use super::graph::{Cluster, Graph, Node, Paint, Shape};
use super::to_mermaid;
use crate::scene::{Arrowhead, Dash, Element};
use std::collections::HashSet;

fn d2_quote(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}

fn safe_segment(s: &str) -> bool {
    !s.is_empty()
        && s.chars()
            .all(|c| c.is_alphanumeric() || c == '_' || c == '-')
        && !s.contains("--")
}

fn d2_segment(s: &str) -> String {
    if safe_segment(s) {
        s.to_owned()
    } else {
        d2_quote(s)
    }
}

fn path_ref(segments: &[String]) -> String {
    segments
        .iter()
        .map(|s| d2_segment(s))
        .collect::<Vec<_>>()
        .join(".")
}

fn style_lines(paint: &Paint, indent: &str) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(fill) = &paint.fill
        && fill != "auto"
    {
        out.push(format!("{indent}style.fill: {}", d2_quote(fill)));
    }
    if let Some(stroke) = &paint.stroke
        && stroke != "auto"
    {
        out.push(format!("{indent}style.stroke: {}", d2_quote(stroke)));
    }
    if let Some(text) = &paint.text
        && text != "auto"
        && text != "transparent"
    {
        out.push(format!("{indent}style.font-color: {}", d2_quote(text)));
    }
    if let Some(bold) = paint.bold {
        out.push(format!("{indent}style.bold: {bold}"));
    }
    if let Some(width) = paint.width {
        out.push(format!("{indent}style.stroke-width: {width}"));
    }
    if let Some(dash) = paint.dash {
        let word = match dash {
            Dash::Solid => "solid",
            Dash::Dashed => "dashed",
            Dash::Dotted => "dotted",
        };
        out.push(format!("{indent}style.stroke-dash: {word}"));
    }
    out
}

fn shape_name(shape: Shape) -> &'static str {
    match shape {
        Shape::Rect | Shape::Round | Shape::Stadium | Shape::Subroutine => "rectangle",
        Shape::Square => "square",
        Shape::Circle | Shape::DoubleCircle | Shape::Start | Shape::End => "circle",
        Shape::Ellipse => "oval",
        Shape::Diamond => "diamond",
        Shape::Hexagon => "hexagon",
        Shape::Cylinder => "cylinder",
        Shape::Queue => "queue",
        Shape::Page => "page",
        Shape::Document => "document",
        Shape::LeanRight | Shape::LeanLeft | Shape::Trapezoid | Shape::TrapezoidAlt => {
            "parallelogram"
        }
        Shape::Cloud => "cloud",
        Shape::Person => "person",
        Shape::Package => "package",
        Shape::Step => "step",
        Shape::Callout | Shape::Note => "callout",
        Shape::Flag => "rectangle",
        Shape::Bare => "text",
        Shape::Bar => "rectangle",
        Shape::Table => "rectangle",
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

struct FieldRow {
    name: String,
    kind: String,
    keys: Vec<&'static str>,
}

fn table_fields(node: &Node) -> Vec<FieldRow> {
    let rows = &node.rows;
    let typed = rows
        .iter()
        .skip(1)
        .any(|row| row.len() >= 3 || (row.len() == 2 && !keys_cell(&row[1])));
    let mut out = Vec::new();
    for row in rows.iter().skip(1) {
        let name = row.first().cloned().unwrap_or_default();
        if name.is_empty() {
            continue;
        }
        let (kind, key_text) = if typed {
            (
                row.get(1).cloned().unwrap_or_default(),
                row.get(2).cloned().unwrap_or_default(),
            )
        } else {
            (String::new(), row.get(1).cloned().unwrap_or_default())
        };
        let mut keys = Vec::new();
        for token in key_text
            .split(|c: char| c.is_whitespace() || c == ',')
            .filter(|t| !t.is_empty())
        {
            match token.to_ascii_uppercase().as_str() {
                "PK" => keys.push("primary_key"),
                "FK" => keys.push("foreign_key"),
                "UQ" | "UK" => keys.push("unique"),
                _ => {}
            }
        }
        out.push(FieldRow { name, kind, keys });
    }
    out
}

fn table_block(node: &Node, indent: &str) -> Vec<String> {
    let mut out = Vec::new();
    let fields = table_fields(node);
    for field in fields {
        let name = d2_segment(&field.name);
        let kind = if field.kind.trim().is_empty() {
            String::new()
        } else {
            format!(": {}", d2_quote(field.kind.trim()))
        };
        if field.keys.is_empty() {
            out.push(format!("{indent}{name}{kind}"));
        } else {
            out.push(format!(
                "{indent}{name}{kind} {{ constraint: [{}] }}",
                field.keys.join("; ")
            ));
        }
    }
    out
}

fn class_block(node: &Node, indent: &str) -> Vec<String> {
    let mut out = Vec::new();
    for row in node.rows.iter().skip(1) {
        let Some(member) = row.first().filter(|m| !m.is_empty()) else {
            continue;
        };
        out.push(format!("{indent}{member}"));
    }
    out
}

fn cluster_chain(graph: &Graph, c: usize) -> Vec<usize> {
    let mut out = vec![c];
    let mut at = c;
    for _ in 0..=graph.clusters.len() {
        let Some(parent) = graph.clusters.get(at).and_then(|cluster| cluster.parent) else {
            break;
        };
        if parent >= graph.clusters.len() || out.contains(&parent) {
            break;
        }
        out.push(parent);
        at = parent;
    }
    out.reverse();
    out
}

fn node_in_cluster(graph: &Graph, node: &Node, c: usize) -> bool {
    let mut at = node.cluster;
    for _ in 0..=graph.clusters.len() {
        match at {
            Some(p) if p == c => return true,
            Some(p) if p < graph.clusters.len() => at = graph.clusters[p].parent,
            _ => break,
        }
    }
    false
}

struct Paths {
    clusters: Vec<Vec<String>>,
    nodes: Vec<Vec<String>>,
    leaves: Vec<String>,
}

fn plan_paths(graph: &Graph) -> Paths {
    let n = graph.clusters.len();
    let chains: Vec<Vec<usize>> = (0..n).map(|c| cluster_chain(graph, c)).collect();
    let depths: Vec<usize> = chains.iter().map(Vec::len).collect();
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by_key(|&c| (depths[c], c));
    let mut clusters: Vec<Vec<String>> = vec![Vec::new(); n];
    let mut used: HashSet<String> = HashSet::new();
    for c in order {
        let depth = depths[c];
        let mut picked: Option<Vec<String>> = None;
        for node in &graph.nodes {
            if !node_in_cluster(graph, node, c) {
                continue;
            }
            let parts: Vec<String> = node.id.split('.').map(str::to_owned).collect();
            if parts.len() < depth + 1 || parts[..depth].iter().any(|p| p.is_empty()) {
                continue;
            }
            let candidate = parts[..depth].to_vec();
            let parent_ok = if depth <= 1 {
                true
            } else {
                let parent = chains[c][depth - 2];
                clusters[parent] == candidate[..depth - 1]
            };
            if parent_ok {
                picked = Some(candidate);
                break;
            }
        }
        let mut path = picked.unwrap_or_else(|| {
            let mut path = if depth > 1 {
                clusters[chains[c][depth - 2]].clone()
            } else {
                Vec::new()
            };
            let title = graph.clusters[c].title.trim();
            let seg = if title.is_empty() {
                format!("c{c}")
            } else {
                title.to_owned()
            };
            path.push(seg);
            path
        });
        let mut key = path
            .iter()
            .map(|s| d2_segment(s))
            .collect::<Vec<_>>()
            .join(".");
        if used.contains(&key) {
            let last = path.last_mut().unwrap();
            last.push_str(&format!("_{c}"));
            key = path
                .iter()
                .map(|s| d2_segment(s))
                .collect::<Vec<_>>()
                .join(".");
        }
        used.insert(key);
        clusters[c] = path;
    }
    let mut nodes = Vec::with_capacity(graph.nodes.len());
    let mut leaves = Vec::with_capacity(graph.nodes.len());
    for node in &graph.nodes {
        match node.cluster.filter(|&c| c < n) {
            Some(c) => {
                let prefix = clusters[c]
                    .iter()
                    .map(|s| d2_segment(s))
                    .collect::<Vec<_>>()
                    .join(".");
                let prefix_dot = format!("{prefix}.");
                let leaf = if let Some(rest) = node.id.strip_prefix(&prefix_dot) {
                    rest.to_owned()
                } else if let Some(rest) =
                    node.id.strip_prefix(&format!("{}.", clusters[c].join(".")))
                {
                    rest.to_owned()
                } else {
                    node.id.clone()
                };
                leaves.push(leaf.clone());
                let mut path = clusters[c].clone();
                path.push(leaf);
                nodes.push(path);
            }
            None => {
                leaves.push(node.id.clone());
                nodes.push(vec![node.id.clone()]);
            }
        }
    }
    Paths {
        clusters,
        nodes,
        leaves,
    }
}

fn cluster_style_lines(cluster: &Cluster, indent: &str) -> Vec<String> {
    style_lines(&cluster.paint, indent)
}

fn print_cluster(
    out: &mut String,
    graph: &Graph,
    paths: &Paths,
    node_leaves: &[String],
    children: &[Vec<usize>],
    placed: &mut [bool],
    c: usize,
) {
    let indent = "  ";
    let path = &paths.clusters[c];
    let key = path
        .last()
        .map(|s| d2_segment(s))
        .unwrap_or_else(|| format!("c{c}"));
    let title = graph.clusters[c].title.trim();
    out.push_str(&format!("{indent}{key}: {} {{\n", d2_quote(title)));
    if let Some(direction) = graph.clusters[c].direction {
        out.push_str(&format!("    direction: {}\n", direction.name()));
    }
    for line in cluster_style_lines(&graph.clusters[c], "    ") {
        out.push_str(&line);
        out.push('\n');
    }
    for (i, node) in graph.nodes.iter().enumerate() {
        if node.cluster == Some(c) {
            placed[i] = true;
            print_node(out, node, &node_leaves[i], "    ");
        }
    }
    for &child in &children[c] {
        print_cluster(out, graph, paths, node_leaves, children, placed, child);
    }
    out.push_str(&format!("{indent}}}\n"));
}

fn print_node(out: &mut String, node: &Node, leaf: &str, indent: &str) {
    let key = d2_segment(leaf);
    let is_table = node.shape == Shape::Table && node.erd;
    let is_class = node.shape == Shape::Table && !node.erd;
    // A class's first row may carry a stereotype header (`«interface» Shape`); D2's class
    // block builds its header row from the node label, so keep that header as the label.
    let shown_label = if is_class {
        node.rows
            .first()
            .and_then(|row| row.first())
            .filter(|header| !header.is_empty())
            .map(String::as_str)
            .unwrap_or(node.label.as_str())
    } else {
        node.label.as_str()
    };
    let label = if shown_label.is_empty() {
        String::new()
    } else {
        format!(": {}", d2_quote(shown_label))
    };
    let mut body = Vec::new();
    body.push(format!(
        "{indent}  shape: {}",
        if is_table {
            "sql_table"
        } else if is_class {
            "class"
        } else {
            shape_name(node.shape)
        }
    ));
    if is_table {
        body.extend(table_block(node, &format!("{indent}  ")));
    } else if is_class {
        body.extend(class_block(node, &format!("{indent}  ")));
    }
    out.push_str(&format!("{indent}{key}{label} {{\n"));
    for line in body {
        out.push_str(&line);
        out.push('\n');
    }
    out.push_str(&format!("{indent}}}\n"));
}

fn endpoint_ref(
    graph: &Graph,
    paths: &Paths,
    node: usize,
    cluster: Option<usize>,
    row: Option<usize>,
) -> String {
    if let Some(c) = cluster.filter(|&c| c < graph.clusters.len()) {
        return path_ref(&paths.clusters[c]);
    }
    let mut segments = paths.nodes[node].clone();
    if let Some(row) = row
        && graph.nodes[node].shape == Shape::Table
        && graph.nodes[node].erd
        && let Some(name) = graph.nodes[node]
            .rows
            .get(row)
            .and_then(|cells| cells.first())
            .filter(|name| !name.is_empty())
    {
        segments.push(name.clone());
    }
    path_ref(&segments)
}

fn print_graph_with(graph: &Graph) -> String {
    let mut out = String::new();
    if let Some(title) = &graph.title
        && !title.is_empty()
    {
        out.push_str(&format!("label: {}\n", d2_quote(title)));
    }
    out.push_str(&format!("direction: {}\n", graph.direction.name()));
    let paths = plan_paths(graph);
    let n = graph.clusters.len();
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut roots = Vec::new();
    for (c, cluster) in graph.clusters.iter().enumerate() {
        match cluster.parent.filter(|&p| p < n && p != c) {
            Some(parent) => children[parent].push(c),
            None => roots.push(c),
        }
    }
    let mut placed = vec![false; graph.nodes.len()];
    for &root in &roots {
        print_cluster(
            &mut out,
            graph,
            &paths,
            &paths.leaves,
            &children,
            &mut placed,
            root,
        );
    }
    for (i, node) in graph.nodes.iter().enumerate() {
        if !placed[i] && node.cluster.is_none() {
            placed[i] = true;
            print_node(&mut out, node, &paths.leaves[i], "");
        }
    }
    for (i, node) in graph.nodes.iter().enumerate() {
        if !placed[i] && node.cluster.is_some() {
            print_node(&mut out, node, &paths.leaves[i], "");
        }
    }
    for (i, node) in graph.nodes.iter().enumerate() {
        let props = style_lines(&node.paint, "");
        if !props.is_empty() {
            let target = path_ref(&paths.nodes[i]);
            for line in props {
                out.push_str(&format!("{target}.{line}\n"));
            }
        }
    }
    for edge in &graph.edges {
        if edge.from >= graph.nodes.len() || edge.to >= graph.nodes.len() {
            continue;
        }
        let from_ref = endpoint_ref(graph, &paths, edge.from, edge.from_cluster, edge.from_row);
        let to_ref = endpoint_ref(graph, &paths, edge.to, edge.to_cluster, edge.to_row);
        let has_start = edge.start.is_some_and(|h| h != Arrowhead::None);
        let has_end = edge.end.is_some_and(|h| h != Arrowhead::None);
        // D2's `<-` reverses the parsed ends, so fold a start-only head into a reversed `->`.
        let (left, right, op) = match (has_start, has_end) {
            (true, true) => (from_ref.clone(), to_ref.clone(), "<->"),
            (false, true) => (from_ref.clone(), to_ref.clone(), "->"),
            (false, false) => (from_ref.clone(), to_ref.clone(), "--"),
            (true, false) => (to_ref.clone(), from_ref.clone(), "->"),
        };
        let label = edge
            .label
            .as_deref()
            .filter(|l| !l.is_empty())
            .map(|l| format!(": {}", d2_quote(l)))
            .unwrap_or_default();
        let mut style = style_lines(&edge.paint, "    ");
        if edge.dash != Dash::Solid {
            style.retain(|line| !line.contains("stroke-dash"));
            style.push(format!(
                "    style.stroke-dash: {}",
                match edge.dash {
                    Dash::Solid => "solid",
                    Dash::Dashed => "dashed",
                    Dash::Dotted => "dotted",
                }
            ));
        }
        if edge.thick && edge.paint.width.is_none() {
            style.push("    style.stroke-width: 3.5".into());
        }
        let head = format!("{left} {op} {right}{label}");
        if style.is_empty() {
            out.push_str(&format!("{head}\n"));
        } else {
            out.push_str(&format!("{head} {{\n"));
            for line in style {
                out.push_str(&line);
                out.push('\n');
            }
            out.push_str("}\n");
        }
    }
    out
}

/// Prints a parsed graph as D2 source.
pub(crate) fn print_graph(graph: &Graph) -> String {
    print_graph_with(graph)
}

/// Prints loose elements as D2 source using the shared node/edge extraction.
pub fn convert(elements: &[Element]) -> String {
    if elements.len() == 1
        && let Some(data) = elements[0].uml_sequence.as_ref()
        && let Ok((sequence, _)) = crate::uml::sequence::parse_text(&data.text)
    {
        return sequence_d2(&sequence);
    }
    print_graph(&to_mermaid::extract(elements).graph)
}

/// A native sequence element's messages as the D2 sequence subset.
fn sequence_d2(s: &crate::import::mermaid::sequence::Sequence) -> String {
    use crate::import::mermaid::sequence::Event;
    let mut out = String::from("shape: sequence_diagram\n");
    if let Some(title) = &s.title
        && !title.trim().is_empty()
    {
        out.push_str(&format!("title: {}\n", d2_quote(title)));
    }
    for person in &s.people {
        out.push_str(&format!(
            "{}: {}\n",
            d2_segment(&person.id),
            d2_quote(&person.label)
        ));
    }
    for event in &s.events {
        let Event::Message(m) = event else {
            continue;
        };
        let from = s.people.get(m.from).map_or("", |p| p.id.as_str());
        let to = s.people.get(m.to).map_or("", |p| p.id.as_str());
        let op = if m.both {
            "<->"
        } else if m.head == crate::scene::Arrowhead::None {
            "--"
        } else {
            "->"
        };
        let label = if m.text.is_empty() {
            String::new()
        } else {
            format!(": {}", d2_quote(&m.text))
        };
        out.push_str(&format!(
            "{} {op} {}{label}\n",
            d2_segment(from),
            d2_segment(to)
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diagram::{self, Model};
    use crate::import::graph::Edge;
    use crate::import::{self, Format, Options};
    use crate::scene::DiagramLang;

    fn read_graph(lang: DiagramLang, text: &str) -> Graph {
        let (model, _) = diagram::parse(lang, text).unwrap();
        match model {
            Model::Graph(graph) => graph,
            other => panic!("not a graph: {other:?}"),
        }
    }

    #[test]
    fn loose_shapes_convert_to_d2_and_back_to_a_graph() {
        let first = import::import(
            Format::Mermaid,
            "flowchart LR\nA[\"Client\"] -->|\"calls\"| B{\"Ready?\"}\nB --> C[(Store)]",
            &Options::default(),
        )
        .unwrap();
        let source = convert(&first.elements);
        assert!(source.contains("direction: down"), "{source}");
        assert!(source.contains("Client"), "{source}");
        assert!(source.contains("calls"), "{source}");
        let graph = read_graph(DiagramLang::D2, &source);
        assert_eq!(graph.nodes.len(), 3);
        assert_eq!(graph.edges.len(), 2);
        assert_eq!(graph.nodes[0].label, "Client");
        assert_eq!(graph.edges[0].label.as_deref(), Some("calls"));
    }

    #[test]
    fn graph_round_trip_keeps_nodes_containers_shapes_and_styles() {
        let source = "direction: down
a: \"Team a\" {
  direction: right
  style.bold: true
  api: \"API service\" {
    shape: cylinder
    style.fill: \"#ffcc00\"
    style.stroke: \"#112233\"
    style.bold: true
  }
  ui: Web {
    shape: hexagon
  }
  api -> ui: \"calls\"
}
db: \"Database\" {
  shape: sql_table
  id: int { constraint: [primary_key] }
  name: text
}
a.api -> db.id: \"reads\"
";
        let graph = read_graph(DiagramLang::D2, source);
        let printed = print_graph(&graph);
        let back = read_graph(DiagramLang::D2, &printed);
        assert_eq!(back.nodes.len(), graph.nodes.len(), "{printed}");
        assert_eq!(back.clusters.len(), graph.clusters.len(), "{printed}");
        assert_eq!(back.edges.len(), graph.edges.len(), "{printed}");
        fn find<'a>(g: &'a Graph, label: &str) -> &'a Node {
            g.nodes
                .iter()
                .find(|n| n.label == label)
                .unwrap_or_else(|| {
                    panic!(
                        "missing {label} in {:?}",
                        g.nodes
                            .iter()
                            .map(|n| (&n.id, &n.label))
                            .collect::<Vec<_>>()
                    )
                })
        }
        for label in ["API service", "Web", "Database"] {
            let before = find(&graph, label);
            let after = find(&back, label);
            assert_eq!(after.shape, before.shape, "{label}: {printed}");
            assert_eq!(after.paint.fill, before.paint.fill, "{label}: {printed}");
            assert_eq!(
                after.paint.stroke, before.paint.stroke,
                "{label}: {printed}"
            );
            assert_eq!(after.rows, before.rows, "{label}: {printed}");
        }
        let api = find(&graph, "API service");
        let api_back = find(&back, "API service");
        assert_eq!(api_back.id, api.id, "{printed}");
        assert_eq!(api_back.cluster, api.cluster, "{printed}");
        assert_eq!(
            back.clusters[api.cluster.unwrap()].direction,
            graph.clusters[api.cluster.unwrap()].direction,
            "{printed}"
        );
        assert_eq!(
            back.clusters[api.cluster.unwrap()].paint.bold,
            graph.clusters[api.cluster.unwrap()].paint.bold,
            "{printed}"
        );
    }

    #[test]
    fn d2_edges_heads_dashes_and_class_headers_survive_printing() {
        let source = "a -> b: one
a <-> b: two
a -- b
c: Shape {
  shape: class
  +area() double
}
c <-> a {
  style.stroke-dash: dotted
  style.stroke: \"#ff0000\"
}
";
        let graph = read_graph(DiagramLang::D2, source);
        let printed = print_graph(&graph);
        let back = read_graph(DiagramLang::D2, &printed);
        assert_eq!(back.nodes.len(), graph.nodes.len(), "{printed}");
        assert_eq!(back.edges.len(), graph.edges.len(), "{printed}");
        fn edge<'a>(g: &'a Graph, label: &str, printed: &str) -> &'a Edge {
            g.edges
                .iter()
                .find(|e| e.label.as_deref() == Some(label))
                .unwrap_or_else(|| panic!("missing edge {label} in {printed}"))
        }
        let both = edge(&back, "two", &printed);
        assert!(both.start.is_some() && both.end.is_some(), "{printed}");
        assert!(
            edge(&graph, "two", &printed).start.is_some()
                && edge(&graph, "two", &printed).end.is_some()
        );
        let styled = back
            .edges
            .iter()
            .find(|e| e.from != e.to && e.paint.stroke.as_deref() == Some("#ff0000"))
            .expect("styled edge");
        assert_eq!(styled.dash, Dash::Dotted, "{printed}");
        assert!(
            back.nodes.iter().any(|n| n.shape == Shape::Table && !n.erd),
            "{printed}"
        );
    }

    #[test]
    fn uml_class_prints_as_a_d2_class_shape_and_keeps_its_kind() {
        let imported = import::import(
            Format::UmlClasses,
            "classDiagram\n  class Shape {\n    <<interface>>\n    +String name\n    +area() double\n  }\n  Shape <|-- Box\n",
            &Options::default(),
        )
        .unwrap();
        let printed = convert(&imported.elements);
        assert!(printed.contains("shape: class"), "{printed}");
        assert!(printed.contains("Shape"), "{printed}");
        let (model, _) = diagram::parse(DiagramLang::D2, &printed).unwrap();
        let Model::Graph(graph) = model else {
            panic!("D2 class graph");
        };
        let shape = graph
            .nodes
            .iter()
            .find(|n| n.uml.as_ref().is_some_and(|d| d.name == "Shape"))
            .unwrap_or_else(|| panic!("missing Shape class: {printed}"));
        let data = shape.uml.as_ref().unwrap();
        assert_eq!(data.kind, crate::scene::ClassKind::Interface);
        assert!(data.attributes.iter().any(|m| m.text == "+String name"));
        assert!(data.operations.iter().any(|m| m.text == "+area() double"));
    }

    #[test]
    fn uml_sequence_prints_as_d2_sequence_messages() {
        let imported = import::import(
            Format::UmlSequence,
            "sequenceDiagram\n  participant U as User\n  participant A as API\n  U->>A: GET /x\n  A-->>U: 200\n",
            &Options::default(),
        )
        .unwrap();
        let printed = convert(&imported.elements);
        assert!(printed.contains("shape: sequence_diagram"), "{printed}");
        assert!(printed.contains("GET /x"), "{printed}");
        let (model, _) = diagram::parse(DiagramLang::D2, &printed).unwrap();
        assert!(matches!(model, Model::Sequence(_)), "{printed}");
    }

    #[test]
    fn a_mermaid_block_prints_as_d2_and_reparses_to_the_same_picture() {
        let source = "flowchart LR\n  Auth[Sign in] --> API[API]\n  API --> DB[(Database)]\n  API --> Queue[Jobs]\n  Queue --> Worker[Worker]\n";
        let graph = read_graph(DiagramLang::Mermaid, source);
        let printed = print_graph(&graph);
        let back = read_graph(DiagramLang::D2, &printed);
        let labels = |g: &Graph| {
            let mut v: Vec<(String, Shape)> =
                g.nodes.iter().map(|n| (n.label.clone(), n.shape)).collect();
            v.sort_by(|a, b| a.0.cmp(&b.0));
            v
        };
        assert_eq!(labels(&back), labels(&graph), "{printed}");
        assert_eq!(back.direction, graph.direction, "{printed}");
        assert_eq!(back.edges.len(), graph.edges.len(), "{printed}");
        let ends = |g: &Graph| {
            let mut v: Vec<(String, String, Option<String>)> = g
                .edges
                .iter()
                .map(|e| {
                    (
                        g.nodes[e.from].label.clone(),
                        g.nodes[e.to].label.clone(),
                        e.label.clone(),
                    )
                })
                .collect();
            v.sort();
            v
        };
        assert_eq!(ends(&back), ends(&graph), "{printed}");
    }
}
