//! Diagram blocks: a single element whose saved data is Mermaid or D2 source text. It is parsed,
//! laid out and expanded into ordinary elements when drawn, exactly like a timeline or chart.
//!
//! D2 parsing lives in `d2.rs`; this module owns the Mermaid pipeline, the shared layout and
//! capabilities, the deterministic child IDs, marks and layout overrides.
use crate::geometry::{self, Point};
use crate::import::build;
pub use crate::import::graph::Direction;
use crate::import::graph::Graph;
use crate::import::layout;
use crate::import::mermaid::sequence::Sequence;
use crate::import::mermaid::{self, Kind as MermaidKind};
use crate::import::preflight;
use crate::scene::{
    Align, ChartData, DiagramData, DiagramLang, Document, Element, Hand, SequenceData, Style,
};
use crate::source_element::{Ctx, Mark, SourceError, SourceKind};
use std::collections::{BTreeSet, HashMap, HashSet};

pub mod d2;
#[cfg(test)]
mod d2_tests;
// Source export needs editor state and the native canvas API.
#[cfg(not(target_arch = "wasm32"))]
pub mod print;

/// Characters of source one diagram block may hold.
pub const MAX_CHARS: usize = 200_000;

/// The source a new diagram block starts with: a five-node Mermaid flowchart.
pub const EXAMPLE: &str = "flowchart LR
  title Sign-in flow
  Auth[Sign in] --> API[API]
  API --> DB[(Database)]
  API --> Queue[Jobs]
  Queue --> Worker[Worker]
";

/// One parsed diagram, before layout.
#[derive(Debug)]
pub enum Model {
    Graph(Graph),
    Sequence(Sequence),
    /// A chart DSL source converted from a Mermaid pie or xychart.
    Chart(String),
}

/// One node of a laid-out graph, in natural coordinates.
#[derive(Clone, Debug, PartialEq)]
pub struct PlacedNode {
    pub id: String,
    /// `[x, y, w, h]` in the natural layout before fitting to the block's box.
    pub rect: [f32; 4],
}

/// One edge of a laid-out graph, in natural coordinates.
#[derive(Clone, Debug, PartialEq)]
pub struct PlacedEdge {
    pub index: usize,
    pub from: String,
    pub to: String,
    /// World points of the route in the natural layout.
    pub points: Vec<[f32; 2]>,
}

/// A laid-out diagram: its natural size, nodes and edges and the natural children it draws.
#[derive(Clone, Debug)]
#[allow(dead_code)]
pub struct Placed {
    pub size: [f32; 2],
    pub nodes: Vec<PlacedNode>,
    pub edges: Vec<PlacedEdge>,
    pub children: Vec<Element>,
}

#[derive(Clone, Debug)]
struct NaturalGraph {
    graph: Graph,
    /// Node ids exposed as marks and used by `placed`.
    node_ids: Vec<String>,
    /// Element ids the graph builder gave each node's main child.
    main_elem_ids: Vec<String>,
    node_index: HashMap<String, usize>,
    node_ranges: Vec<(usize, usize)>,
    edge_ranges: Vec<Option<(usize, usize)>>,
    cluster_ids: Vec<Option<String>>,
    cluster_ranges: Vec<(usize, usize)>,
    title_range: Option<(usize, usize)>,
}

#[derive(Clone, Debug)]
struct Natural {
    size: [f32; 2],
    children: Vec<Element>,
    nodes: Vec<PlacedNode>,
    edges: Vec<PlacedEdge>,
    placed: Option<layout::Placed>,
    graph: Option<NaturalGraph>,
    span: f32,
    scale: f32,
}

fn first_word_lower(kind: MermaidKind) -> String {
    kind.name()
        .split_whitespace()
        .next()
        .unwrap_or("this diagram")
        .to_ascii_lowercase()
}

/// The 1-based line of the first content line, for an error that names the keyword line.
fn first_content_line(text: &str) -> u32 {
    let mut in_front = false;
    for (i, line) in text.lines().enumerate() {
        let t = line.trim();
        if t.is_empty() || t.starts_with("%%") {
            continue;
        }
        if t == "---" && i == 0 {
            in_front = true;
            continue;
        }
        if in_front {
            if t == "---" {
                in_front = false;
            }
            continue;
        }
        return i as u32 + 1;
    }
    1
}

fn graph_warnings(graph: &Graph) -> Vec<String> {
    graph.warnings.clone()
}

fn sequence_warnings(sequence: &Sequence) -> Vec<String> {
    sequence.warnings.clone()
}

fn chart_source_from_mermaid(text: &str) -> Result<(String, Vec<String>), SourceError> {
    match crate::import::chart::from_mermaid(text, Hand::Clean) {
        Some(Ok(canvas)) => {
            let Some(dsl) = canvas
                .elements
                .first()
                .and_then(|e| e.chart.as_ref())
                .map(|c| c.text.clone())
            else {
                return Err(SourceError::new(
                    "this Mermaid chart could not be read as a chart",
                ));
            };
            Ok((dsl, canvas.warnings))
        }
        Some(Err(message)) => Err(SourceError::new(message)),
        None => Err(SourceError::new("this is not a Mermaid chart")),
    }
}

fn parse_mermaid(text: &str) -> Result<(Model, Vec<String>), SourceError> {
    preflight::mermaid(text).map_err(SourceError::new)?;
    let source =
        mermaid::open(text).ok_or_else(|| SourceError::new("This is not a Mermaid diagram"))?;
    match source.kind {
        MermaidKind::Flowchart | MermaidKind::State | MermaidKind::Class | MermaidKind::Er => {
            let graph = match source.kind {
                MermaidKind::Flowchart => mermaid::flowchart::parse(&source),
                MermaidKind::State => mermaid::state::parse(&source),
                MermaidKind::Class => mermaid::class::parse(&source),
                MermaidKind::Er => mermaid::er::parse(&source),
                _ => unreachable!(),
            };
            if graph.nodes.is_empty() {
                return Err(SourceError::new(format!(
                    "This Mermaid {} has nothing to draw",
                    source.kind.name()
                )));
            }
            preflight::graph(graph.nodes.len(), graph.edges.len()).map_err(SourceError::new)?;
            let warnings = graph_warnings(&graph);
            Ok((Model::Graph(graph), warnings))
        }
        MermaidKind::Sequence => {
            let sequence = mermaid::sequence::parse(&source);
            if sequence.people.is_empty() {
                return Err(SourceError::new(
                    "This Mermaid sequence diagram has nothing to draw",
                ));
            }
            let warnings = sequence_warnings(&sequence);
            Ok((Model::Sequence(sequence), warnings))
        }
        MermaidKind::Other("pie chart" | "XY chart") => {
            let (dsl, warnings) = chart_source_from_mermaid(text)?;
            Ok((Model::Chart(dsl), warnings))
        }
        MermaidKind::Other(_) => {
            let word = first_word_lower(source.kind);
            Err(SourceError {
                line: Some(first_content_line(text)),
                message: format!("{word} is not supported as a block; paste it as a picture"),
            })
        }
    }
}

/// Parses source text in `lang` into a diagram model and any warnings.
pub fn parse(lang: DiagramLang, text: &str) -> Result<(Model, Vec<String>), SourceError> {
    if text.chars().count() > MAX_CHARS {
        return Err(SourceError::new(format!(
            "diagram source is longer than {MAX_CHARS} characters"
        )));
    }
    let mut parsed = match lang {
        DiagramLang::Mermaid => parse_mermaid(text),
        DiagramLang::D2 => d2::parse(text),
    }?;
    if let Model::Graph(graph) = &mut parsed.0 {
        crate::import::mermaid::class::normalize_graph(graph);
    }
    Ok(parsed)
}

fn node_ids_for(graph: &Graph) -> Vec<String> {
    let mut seen = HashSet::new();
    graph
        .nodes
        .iter()
        .enumerate()
        .map(|(i, node)| {
            let base = if node.id.trim().is_empty() {
                format!("n{i}")
            } else {
                node.id.clone()
            };
            let mut id = base.clone();
            let mut n = 2;
            while !seen.insert(id.clone()) {
                id = format!("{base}-{n}");
                n += 1;
            }
            id
        })
        .collect()
}

fn person_ids(sequence: &Sequence) -> Vec<String> {
    let mut seen = HashSet::new();
    sequence
        .people
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let base = if p.id.trim().is_empty() {
                let label = p.label.trim();
                if label.is_empty() {
                    format!("p{i}")
                } else {
                    label.to_owned()
                }
            } else {
                p.id.clone()
            };
            let mut id = base.clone();
            let mut n = 2;
            while !seen.insert(id.clone()) {
                id = format!("{base}-{n}");
                n += 1;
            }
            id
        })
        .collect()
}

fn shift_elements(children: &mut [Element], dx: f32, dy: f32) {
    for child in children {
        child.x += dx;
        child.y += dy;
    }
}

fn chart_element(
    id: &str,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    dsl: &str,
    hand: Option<Hand>,
) -> Element {
    let mut e = Element::new("chart", 0.0, 0.0);
    e.id = id.to_owned();
    e.x = x;
    e.y = y;
    e.w = w;
    e.h = h;
    e.hand = hand;
    e.chart = Some(ChartData {
        text: dsl.to_owned(),
        reveal: None,
    });
    e
}

fn natural_graph(graph: &Graph, hand: Hand) -> Natural {
    let scale = build::scale_of(hand);
    let mut placed = build::place_at(graph, scale);
    let drawn = build::drawn(graph, &placed, hand);
    let mut children = drawn.elements;
    let b = build::extent(&children);
    let (dx, dy) = if children.is_empty() {
        (0.0, 0.0)
    } else {
        (-b[0], -b[1])
    };
    shift_elements(&mut children, dx, dy);
    for item in &mut placed.items {
        item[0] += dx;
        item[1] += dy;
    }
    for group in &mut placed.groups {
        group[0] += dx;
        group[1] += dy;
    }
    for route in &mut placed.routes {
        for p in route {
            p[0] += dx;
            p[1] += dy;
        }
    }
    let size = [
        if children.is_empty() {
            1.0
        } else {
            b[2].max(1.0)
        },
        if children.is_empty() {
            1.0
        } else {
            b[3].max(1.0)
        },
    ];
    let node_ids = node_ids_for(graph);
    let mut node_index = HashMap::new();
    for (i, id) in node_ids.iter().enumerate() {
        node_index.entry(id.clone()).or_insert(i);
    }
    let nodes = graph
        .nodes
        .iter()
        .enumerate()
        .map(|(i, _)| PlacedNode {
            id: node_ids[i].clone(),
            rect: placed.items.get(i).copied().unwrap_or([0.0; 4]),
        })
        .collect();
    let edges = graph
        .edges
        .iter()
        .enumerate()
        .map(|(i, edge)| PlacedEdge {
            index: i,
            from: node_ids.get(edge.from).cloned().unwrap_or_default(),
            to: node_ids.get(edge.to).cloned().unwrap_or_default(),
            points: placed.routes.get(i).cloned().unwrap_or_default(),
        })
        .collect();
    let span = build::rank_span(graph, &placed);
    let main_elem_ids = drawn.node_ids.clone();
    Natural {
        size,
        children,
        nodes,
        edges,
        placed: Some(placed),
        graph: Some(NaturalGraph {
            graph: graph.clone(),
            node_ids,
            main_elem_ids,
            node_index,
            node_ranges: drawn.node_ranges.clone(),
            edge_ranges: drawn.edge_ranges.clone(),
            cluster_ids: drawn.cluster_ids.clone(),
            cluster_ranges: drawn.cluster_ranges.clone(),
            title_range: drawn.title_range,
        }),
        span,
        scale,
    }
}

fn sequence_mermaid_text(sequence: &Sequence) -> String {
    let mut out = String::from("sequenceDiagram\n");
    if let Some(title) = &sequence.title
        && !title.trim().is_empty()
    {
        out.push_str(&format!("title {title}\n"));
    }
    for person in &sequence.people {
        let word = if person.actor { "actor" } else { "participant" };
        out.push_str(&format!("{word} {} as {}\n", person.id, person.label));
    }
    let name = |v: usize| sequence.people.get(v).map(|p| p.id.as_str()).unwrap_or("");
    for event in &sequence.events {
        match event {
            mermaid::sequence::Event::Message(m) => {
                let mut to = name(m.to).to_owned();
                if m.activate {
                    to.insert(0, '+');
                } else if m.deactivate {
                    to.insert(0, '-');
                }
                let arrow = if m.both {
                    if m.dashed { "<<-->>" } else { "<<->>" }
                } else if m.head == crate::scene::Arrowhead::None {
                    if m.dashed { "-->" } else { "->" }
                } else if m.head == crate::scene::Arrowhead::Bar {
                    if m.dashed { "--x" } else { "-x" }
                } else if m.dashed {
                    "-->>"
                } else {
                    "->>"
                };
                if m.text.is_empty() {
                    out.push_str(&format!("{}{arrow}{to}\n", name(m.from)));
                } else {
                    out.push_str(&format!("{}{arrow}{to}: {}\n", name(m.from), m.text));
                }
            }
            mermaid::sequence::Event::Note {
                first,
                last,
                side,
                text,
            } => {
                let place = match side {
                    -1 => "left of",
                    1 => "right of",
                    _ => "over",
                };
                let names = if first == last {
                    name(*first).to_owned()
                } else {
                    format!("{},{}", name(*first), name(*last))
                };
                out.push_str(&format!("note {place} {names}: {text}\n"));
            }
            mermaid::sequence::Event::Activate(v) => {
                out.push_str(&format!("activate {}\n", name(*v)));
            }
            mermaid::sequence::Event::Deactivate(v) => {
                out.push_str(&format!("deactivate {}\n", name(*v)));
            }
            mermaid::sequence::Event::Create(v) => {
                out.push_str(&format!(
                    "create participant {} as {}\n",
                    name(*v),
                    name(*v)
                ));
            }
            mermaid::sequence::Event::Destroy(v) => {
                out.push_str(&format!("destroy {}\n", name(*v)));
            }
            mermaid::sequence::Event::Open { kind, text, fill } => {
                if kind.is_empty() {
                    match fill {
                        Some(color) if !color.is_empty() => {
                            out.push_str(&format!("rect {color}\n"))
                        }
                        _ => out.push_str("rect\n"),
                    }
                } else if text.is_empty() {
                    out.push_str(&format!("{kind}\n"));
                } else {
                    out.push_str(&format!("{kind} {text}\n"));
                }
            }
            mermaid::sequence::Event::Else(text) => {
                if text.is_empty() {
                    out.push_str("else\n");
                } else {
                    out.push_str(&format!("else {text}\n"));
                }
            }
            mermaid::sequence::Event::End => out.push_str("end\n"),
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn uml_sequence_temp(
    id: &str,
    text: String,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    hand: Hand,
    reveal: Option<f32>,
) -> Element {
    let mut temp = Element::new("uml_sequence", 0.0, 0.0);
    temp.id = id.to_owned();
    temp.x = x;
    temp.y = y;
    temp.w = w;
    temp.h = h;
    temp.hand = Some(hand);
    temp.uml_sequence = Some(SequenceData { text, reveal });
    temp
}

fn natural_sequence(
    sequence: &Sequence,
    hand: Hand,
    text: Option<&str>,
    owner_id: &str,
) -> Natural {
    let source = text
        .filter(|text| mermaid::open(text).is_some_and(|open| open.kind == MermaidKind::Sequence))
        .map(str::to_owned)
        .unwrap_or_else(|| sequence_mermaid_text(sequence));
    let mut temp = uml_sequence_temp(owner_id, source, 0.0, 0.0, 0.0, 0.0, hand, None);
    crate::uml::sequence::sync_size(&mut temp);
    let size = [temp.w.max(1.0), temp.h.max(1.0)];
    let mut children =
        crate::uml::sequence::expand(&temp, &Ctx::new(None, false), None).unwrap_or_default();
    if !children.is_empty() {
        let b = build::extent(&children);
        let (dx, dy) = (-b[0], -b[1]);
        shift_elements(&mut children, dx, dy);
    }
    let nodes = sequence
        .people
        .iter()
        .filter_map(|person| {
            let child_id = format!("{owner_id}/p/{}", person.id);
            let child = children.iter().find(|c| c.id == child_id)?;
            Some(PlacedNode {
                id: person.id.clone(),
                rect: [child.x, child.y, child.w, child.h],
            })
        })
        .collect();
    let edges = children
        .iter()
        .enumerate()
        .filter(|(_, e)| e.kind == "arrow")
        .map(|(n, e)| PlacedEdge {
            index: n,
            from: String::new(),
            to: String::new(),
            points: e.points.iter().map(|p| [e.x + p[0], e.y + p[1]]).collect(),
        })
        .collect();
    Natural {
        size,
        children,
        nodes,
        edges,
        placed: None,
        graph: None,
        span: 0.0,
        scale: 1.0,
    }
}

fn natural_chart(dsl: &str, hand: Hand) -> Natural {
    let temp = chart_element("diagram", 0.0, 0.0, 640.0, 420.0, dsl, Some(hand));
    let mut children = crate::chart::expand(&temp, None);
    let b = build::extent(&children);
    let (dx, dy) = if children.is_empty() {
        (0.0, 0.0)
    } else {
        (-b[0], -b[1])
    };
    shift_elements(&mut children, dx, dy);
    let size = [
        if children.is_empty() {
            1.0
        } else {
            b[2].max(1.0)
        },
        if children.is_empty() {
            1.0
        } else {
            b[3].max(1.0)
        },
    ];
    Natural {
        size,
        children,
        nodes: Vec::new(),
        edges: Vec::new(),
        placed: None,
        graph: None,
        span: 0.0,
        scale: build::scale_of(hand),
    }
}

fn natural_with_hand(
    model: &Model,
    direction: Option<Direction>,
    hand: Hand,
    text: Option<&str>,
    owner_id: &str,
) -> Natural {
    match model {
        Model::Graph(graph) => {
            let mut graph = graph.clone();
            crate::import::mermaid::class::normalize_graph(&mut graph);
            if let Some(direction) = direction {
                graph.direction = direction;
            }
            natural_graph(&graph, hand)
        }
        Model::Sequence(sequence) => natural_sequence(sequence, hand, text, owner_id),
        Model::Chart(dsl) => natural_chart(dsl, hand),
    }
}

/// Lays a diagram out in natural coordinates: its natural size, nodes, edges and children.
pub fn layout(model: &Model, direction: Option<Direction>) -> Placed {
    let natural = natural_with_hand(model, direction, Hand::Clean, None, "diagram");
    Placed {
        size: natural.size,
        nodes: natural.nodes,
        edges: natural.edges,
        children: natural.children,
    }
}

/// Builds the full old-to-new child id map for a graph's drawn elements.
fn graph_id_map_from_children(
    block: &str,
    info: &NaturalGraph,
    children: &[Element],
) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let mut covered = vec![false; children.len()];
    for (c, range) in info.cluster_ranges.iter().enumerate() {
        let Some(old_main) = info.cluster_ids.get(c).and_then(Option::as_ref) else {
            continue;
        };
        let new_main = format!("{block}/c/{c}");
        map.insert(old_main.clone(), new_main.clone());
        for (k, idx) in (range.0..range.1).enumerate() {
            if idx >= children.len() {
                continue;
            }
            covered[idx] = true;
            if &children[idx].id != old_main {
                map.insert(children[idx].id.clone(), format!("{new_main}/{k}"));
            }
        }
    }
    for (i, range) in info.node_ranges.iter().enumerate() {
        let node_id = &info.node_ids[i];
        let old_main = &info.main_elem_ids[i];
        let new_main = format!("{block}/n/{node_id}");
        map.insert(old_main.clone(), new_main.clone());
        for (k, idx) in (range.0..range.1).enumerate() {
            if idx >= children.len() {
                continue;
            }
            covered[idx] = true;
            if &children[idx].id != old_main {
                map.insert(children[idx].id.clone(), format!("{new_main}/p{k}"));
            }
        }
    }
    for (i, range) in info.edge_ranges.iter().enumerate() {
        let Some((a, b)) = range else {
            continue;
        };
        let new_main = format!("{block}/e/{i}");
        for k in *a..*b {
            if k >= children.len() {
                continue;
            }
            covered[k] = true;
            if k == *a {
                map.insert(children[k].id.clone(), new_main.clone());
            } else {
                map.insert(children[k].id.clone(), format!("{new_main}/t{k}"));
            }
        }
    }
    if let Some((a, b)) = info.title_range {
        for k in a..b {
            if k >= children.len() {
                continue;
            }
            covered[k] = true;
            if k == a {
                map.insert(children[k].id.clone(), format!("{block}/title"));
            } else {
                map.insert(children[k].id.clone(), format!("{block}/title/{k}"));
            }
        }
    }
    for (i, child) in children.iter().enumerate() {
        if !covered[i] {
            map.entry(child.id.clone())
                .or_insert_with(|| format!("{block}/x/{i}"));
        }
    }
    map
}

fn remap_children(children: &mut [Element], map: &HashMap<String, String>) {
    for child in children.iter_mut() {
        if let Some(new) = map.get(&child.id) {
            child.id = new.clone();
        }
        if let Some(parent) = &child.parent
            && let Some(new) = map.get(parent)
        {
            child.parent = Some(new.clone());
        }
        if let Some(bindings) = &mut child.bindings {
            if let Some(id) = &bindings.start_id
                && let Some(new) = map.get(id)
            {
                bindings.start_id = Some(new.clone());
            }
            if let Some(id) = &bindings.end_id
                && let Some(new) = map.get(id)
            {
                bindings.end_id = Some(new.clone());
            }
        }
    }
}

fn fit(size: [f32; 2], w: f32, h: f32) -> (f32, f32, f32) {
    let k = (w / size[0].max(0.001))
        .min(h / size[1].max(0.001))
        .max(0.0001);
    ((w - k * size[0]) / 2.0, (h - k * size[1]) / 2.0, k)
}

/// Expands one diagram block into ordinary elements fitted and centred in its box.
pub fn expand(e: &Element, ctx: &Ctx, reveal: Option<f32>) -> Result<Vec<Element>, SourceError> {
    let Some(data) = e.diagram.as_ref() else {
        return Err(SourceError::new("this diagram block has no source"));
    };
    let (model, _warnings) = parse(data.lang, &data.text)?;
    let reveal = reveal.or(data.reveal);
    let hand = e.hand.unwrap_or(Hand::Clean);
    if matches!(model, Model::Sequence(_)) {
        return expand_sequence(e, ctx, reveal);
    }
    if let Model::Chart(dsl) = &model {
        let temp = chart_element(&e.id, e.x, e.y, e.w, e.h, dsl, Some(hand));
        let mut temp = temp;
        temp.style.opacity = e.style.opacity;
        let mut children = crate::chart::expand(&temp, reveal);
        let mut map = HashMap::new();
        for (n, child) in children.iter().enumerate() {
            map.insert(child.id.clone(), format!("{}/ch/{n}", e.id));
        }
        remap_children(&mut children, &map);
        for child in &mut children {
            if child.hand.is_none() {
                child.hand = Some(hand);
            }
        }
        let theme = ctx.resolved_theme();
        crate::contrast::adapt_imported_elements(&mut children, &theme);
        return Ok(children);
    }

    let mut natural = natural_with_hand(&model, data.direction, hand, Some(&data.text), &e.id);
    let (ox, oy, k) = fit(natural.size, e.w, e.h);

    if let Some(ng) = natural.graph.take() {
        if !data.placed.is_empty()
            && let Some(mut placed) = natural.placed.take()
        {
            let mut moved = BTreeSet::new();
            for (id, frac) in &data.placed {
                let Some(&i) = ng.node_index.get(id) else {
                    continue;
                };
                if i >= placed.items.len() || i >= ng.node_ranges.len() {
                    continue;
                }
                let r = placed.items[i];
                let cx = (frac[0] * e.w - ox) / k;
                let cy = (frac[1] * e.h - oy) / k;
                let dx = cx - (r[0] + r[2] / 2.0);
                let dy = cy - (r[1] + r[3] / 2.0);
                if dx.abs() < 0.001 && dy.abs() < 0.001 {
                    continue;
                }
                let (a, b) = ng.node_ranges[i];
                for child in &mut natural.children[a..b] {
                    child.x += dx;
                    child.y += dy;
                }
                placed.items[i][0] += dx;
                placed.items[i][1] += dy;
                moved.insert(i);
            }
            if !moved.is_empty() {
                build::reroute(&ng.graph, &mut placed, &moved, natural.span, natural.scale);
                for (idx, edge) in ng.graph.edges.iter().enumerate() {
                    if !(moved.contains(&edge.from) || moved.contains(&edge.to)) {
                        continue;
                    }
                    let Some(Some((a, _))) = ng.edge_ranges.get(idx) else {
                        continue;
                    };
                    let Some(points) = placed.routes.get(idx) else {
                        continue;
                    };
                    if *a < natural.children.len()
                        && natural.children[*a].kind == "arrow"
                        && points.len() >= 2
                        && edge.from < placed.items.len()
                        && edge.to < placed.items.len()
                    {
                        build::set_edge_route(
                            &mut natural.children[*a],
                            points,
                            placed.items[edge.from],
                            placed.items[edge.to],
                        );
                    }
                }
            }
            natural.placed = Some(placed);
        }
        let map = graph_id_map_from_children(&e.id, &ng, &natural.children);
        remap_children(&mut natural.children, &map);
    }

    let mut overflow = false;
    for child in &mut natural.children {
        let base_font = geometry::font_size(child);
        let has_text = child.label.is_some() || child.kind == "text";
        child.x = e.x + ox + k * child.x;
        child.y = e.y + oy + k * child.y;
        child.w *= k;
        child.h *= k;
        for p in &mut child.points {
            p[0] *= k;
            p[1] *= k;
        }
        child.style.stroke_width *= k;
        child.style.corner_radius *= k;
        if has_text {
            let scaled = base_font * k;
            if scaled < 9.0 {
                overflow = true;
                child.style.font_size = Some(9.0);
            } else if (k - 1.0).abs() > 0.0001 {
                child.style.font_size = Some(scaled);
            }
        }
        child.hand = Some(hand);
    }
    let theme = ctx.resolved_theme();
    if overflow {
        let danger = if theme.dark { "#f87171" } else { "#c92a2a" };
        natural.children.push(Element {
            id: format!("{}/overflow", e.id),
            kind: "text".into(),
            x: e.x + (e.w - 22.0).max(2.0),
            y: e.y + 4.0,
            w: 20.0,
            h: 16.0,
            label: Some("…".into()),
            style: Style {
                stroke: "transparent".into(),
                fill: "transparent".into(),
                stroke_width: 0.0,
                font_size: Some(12.0),
                align: Some(Align::Right),
                text_color: Some(danger.into()),
                ..Style::default()
            },
            hand: Some(hand),
            ..Element::default()
        });
    }
    crate::contrast::adapt_imported_elements(&mut natural.children, &theme);
    Ok(natural.children)
}

/// Expands a sequence block through the native UML sequence renderer, scaled to the block box.
fn expand_sequence(
    e: &Element,
    ctx: &Ctx,
    reveal: Option<f32>,
) -> Result<Vec<Element>, SourceError> {
    let data = e
        .diagram
        .as_ref()
        .ok_or_else(|| SourceError::new("this diagram block has no source"))?;
    let source = if data.lang == DiagramLang::Mermaid
        && mermaid::open(&data.text).is_some_and(|open| open.kind == MermaidKind::Sequence)
    {
        data.text.clone()
    } else {
        let (model, _) = parse(data.lang, &data.text)?;
        let Model::Sequence(sequence) = model else {
            return Err(SourceError::new(
                "this diagram block is not a sequence diagram",
            ));
        };
        sequence_mermaid_text(&sequence)
    };
    let hand = e.hand.unwrap_or(Hand::Clean);
    let mut temp = uml_sequence_temp(
        &e.id,
        source,
        e.x,
        e.y,
        e.w,
        e.h,
        hand,
        reveal.or(data.reveal),
    );
    temp.style.opacity = e.style.opacity;
    let mut children = crate::uml::sequence::expand(&temp, ctx, reveal.or(data.reveal))?;
    let mut overflow = false;
    for child in &mut children {
        if let Some(size) = child.style.font_size.as_mut()
            && *size < 9.0
        {
            *size = 9.0;
            overflow = true;
        }
    }
    if overflow {
        let danger = if ctx.dark { "#f87171" } else { "#c92a2a" };
        children.push(Element {
            id: format!("{}/overflow", e.id),
            kind: "text".into(),
            x: e.x + (e.w - 22.0).max(2.0),
            y: e.y + 4.0,
            w: 20.0,
            h: 16.0,
            label: Some("…".into()),
            style: Style {
                stroke: "transparent".into(),
                fill: "transparent".into(),
                stroke_width: 0.0,
                font_size: Some(12.0),
                align: Some(Align::Right),
                text_color: Some(danger.into()),
                ..Style::default()
            },
            hand: Some(hand),
            ..Element::default()
        });
    }
    Ok(children)
}

fn model_labels(model: &Model) -> Vec<String> {
    let mut out = Vec::new();
    match model {
        Model::Graph(graph) => {
            for node in &graph.nodes {
                if !node.label.is_empty() {
                    out.push(node.label.clone());
                }
                for row in &node.rows {
                    for cell in row {
                        if !cell.is_empty() {
                            out.push(cell.clone());
                        }
                    }
                }
            }
            for edge in &graph.edges {
                if let Some(label) = &edge.label {
                    out.push(label.clone());
                }
            }
            if let Some(title) = &graph.title {
                out.push(title.clone());
            }
        }
        Model::Sequence(sequence) => {
            for person in &sequence.people {
                out.push(person.label.clone());
            }
            if let Some(title) = &sequence.title {
                out.push(title.clone());
            }
            for event in &sequence.events {
                let text = match event {
                    mermaid::sequence::Event::Message(message) => Some(&message.text),
                    mermaid::sequence::Event::Note { text, .. }
                    | mermaid::sequence::Event::Open { text, .. }
                    | mermaid::sequence::Event::Else(text) => Some(text),
                    _ => None,
                };
                if let Some(text) = text.filter(|t| !t.is_empty()) {
                    out.push(text.clone());
                }
            }
        }
        Model::Chart(dsl) => {
            if let Ok(chart) = crate::chart::parse(dsl) {
                if let Some(title) = &chart.title {
                    out.push(title.clone());
                }
                out.extend(chart.categories.iter().cloned());
                for series in &chart.series {
                    out.push(series.name.clone());
                }
            }
        }
    }
    out
}

fn model_mark_ids(model: &Model) -> Vec<String> {
    match model {
        Model::Graph(graph) => node_ids_for(graph),
        Model::Sequence(sequence) => person_ids(sequence),
        Model::Chart(_) => Vec::new(),
    }
}

fn error_parts(e: &Element, err: &SourceError) -> Vec<Element> {
    let frame = Element {
        id: format!("{}/error", e.id),
        kind: "rect".into(),
        x: e.x,
        y: e.y,
        w: e.w,
        h: e.h,
        style: Style {
            stroke: "#c92a2a".into(),
            fill: "transparent".into(),
            stroke_width: 1.5,
            corner_radius: 10.0,
            ..Style::default()
        },
        ..Element::default()
    };
    let text = Element {
        id: format!("{}/error-text", e.id),
        kind: "text".into(),
        x: e.x + 12.0,
        y: e.y + 12.0,
        w: (e.w - 24.0).max(24.0),
        h: (e.h - 24.0).max(24.0),
        label: Some(format!("Diagram error: {}", err.full())),
        style: Style {
            stroke: "transparent".into(),
            fill: "transparent".into(),
            stroke_width: 0.0,
            font_size: Some(14.0),
            align: Some(Align::Left),
            text_color: Some("#c92a2a".into()),
            ..Style::default()
        },
        ..Element::default()
    };
    vec![frame, text]
}

/// The ordered children for the pen replay: clusters, nodes by rank, then edges.
fn replay_children(e: &Element, ctx: &Ctx) -> Vec<(Element, f32)> {
    let Ok((model, _)) = parse(
        e.diagram
            .as_ref()
            .map(|d| d.lang)
            .unwrap_or(DiagramLang::Mermaid),
        e.diagram.as_ref().map(|d| d.text.as_str()).unwrap_or(""),
    ) else {
        return Vec::new();
    };
    let packed = match &model {
        Model::Sequence(sequence) => {
            let hand = e.hand.unwrap_or(Hand::Clean);
            let lang = e
                .diagram
                .as_ref()
                .map(|d| d.lang)
                .unwrap_or(DiagramLang::Mermaid);
            let text = if lang == DiagramLang::Mermaid
                && e.diagram.as_ref().is_some_and(|d| {
                    mermaid::open(&d.text).is_some_and(|open| open.kind == MermaidKind::Sequence)
                }) {
                e.diagram
                    .as_ref()
                    .map(|d| d.text.clone())
                    .unwrap_or_default()
            } else {
                sequence_mermaid_text(sequence)
            };
            let mut temp = uml_sequence_temp(&e.id, text, e.x, e.y, e.w, e.h, hand, None);
            temp.style.opacity = e.style.opacity;
            if let Some(kind) = crate::source_element::of(&temp) {
                return kind.replay_parts(&temp, ctx);
            }
            Vec::new()
        }
        Model::Chart(dsl) => {
            let hand = e.hand.unwrap_or(Hand::Clean);
            let mut temp = chart_element(&e.id, e.x, e.y, e.w, e.h, dsl, Some(hand));
            temp.style.opacity = e.style.opacity;
            let children = crate::chart::expand_pen_order(&temp);
            let n = children.len().max(1) as f32;
            return children.into_iter().map(|c| (c, 1.0 / n)).collect();
        }
        _ => expand(e, ctx, None).unwrap_or_default(),
    };
    let n = packed.len().max(1) as f32;
    let share = 1.0 / n;
    let block = e.id.as_str();
    match &model {
        Model::Graph(graph) => {
            let placed = layout(&model, e.diagram.as_ref().and_then(|d| d.direction));
            let mut ordered = Vec::new();
            let mut used = vec![false; packed.len()];
            let take =
                |pred: &dyn Fn(&str) -> bool, used: &mut Vec<bool>, out: &mut Vec<Element>| {
                    for (i, child) in packed.iter().enumerate() {
                        if !used[i] && pred(&child.id) {
                            used[i] = true;
                            out.push(child.clone());
                        }
                    }
                };
            take(
                &|id| id.starts_with(&format!("{block}/c/")),
                &mut used,
                &mut ordered,
            );
            let across = graph.direction.across();
            let mut node_order: Vec<(f32, f32, usize)> = placed
                .nodes
                .iter()
                .enumerate()
                .map(|(i, n)| {
                    let cx = n.rect[0] + n.rect[2] / 2.0;
                    let cy = n.rect[1] + n.rect[3] / 2.0;
                    let (rank, cross) = if across { (cx, cy) } else { (cy, cx) };
                    (rank, cross, i)
                })
                .collect();
            node_order.sort_by(|a, b| {
                a.0.total_cmp(&b.0)
                    .then(a.1.total_cmp(&b.1))
                    .then(a.2.cmp(&b.2))
            });
            let ids = node_ids_for(graph);
            for &(_, _, i) in &node_order {
                if let Some(node_id) = ids.get(i) {
                    let prefix = format!("{block}/n/{node_id}");
                    take(
                        &|id| id == prefix || id.starts_with(&format!("{prefix}/")),
                        &mut used,
                        &mut ordered,
                    );
                }
            }
            for (i, edge) in graph.edges.iter().enumerate() {
                let _ = edge;
                let prefix = format!("{block}/e/{i}");
                take(
                    &|id| id == prefix || id.starts_with(&format!("{prefix}/")),
                    &mut used,
                    &mut ordered,
                );
            }
            take(
                &|id| id == format!("{block}/title") || id.starts_with(&format!("{block}/title/")),
                &mut used,
                &mut ordered,
            );
            for (i, child) in packed.into_iter().enumerate() {
                if !used[i] {
                    ordered.push(child);
                }
            }
            let mut flat = Vec::new();
            for child in ordered {
                if let Some(kind) = crate::source_element::of(&child) {
                    flat.extend(kind.replay_parts(&child, ctx).into_iter().map(|(el, _)| el));
                } else {
                    flat.push(child);
                }
            }
            let n = flat.len().max(1) as f32;
            flat.into_iter().map(|c| (c, 1.0 / n)).collect()
        }
        Model::Sequence(_) => {
            let block = e.id.as_str();
            let mut ordered = Vec::new();
            let mut used = vec![false; packed.len()];
            let take_prefix = |prefix: &str, used: &mut Vec<bool>, out: &mut Vec<Element>| {
                for (i, child) in packed.iter().enumerate() {
                    if !used[i]
                        && (child.id == prefix || child.id.starts_with(&format!("{prefix}/")))
                    {
                        used[i] = true;
                        out.push(child.clone());
                    }
                }
            };
            let seq = match &model {
                Model::Sequence(s) => s,
                _ => unreachable!(),
            };
            for pid in person_ids(seq) {
                take_prefix(&format!("{block}/n/{pid}"), &mut used, &mut ordered);
            }
            let mut arrows: Vec<(f32, Element)> = Vec::new();
            for (i, child) in packed.iter().enumerate() {
                if !used[i] && child.kind == "arrow" && child.id.starts_with(&format!("{block}/e/"))
                {
                    used[i] = true;
                    arrows.push((child.y, child.clone()));
                }
            }
            arrows.sort_by(|a, b| a.0.total_cmp(&b.0));
            ordered.extend(arrows.into_iter().map(|(_, c)| c));
            for (i, child) in packed.into_iter().enumerate() {
                if !used[i] {
                    ordered.push(child);
                }
            }
            ordered.into_iter().map(|c| (c, share)).collect()
        }
        Model::Chart(_) => unreachable!(),
    }
}

/// Refuses a diagram edit that removes a node an arrow is bound to or a pin sits on.
pub fn check_removed_marks(
    document: &Document,
    host: &str,
    before: &[String],
    after: &[String],
) -> Result<(), String> {
    let after: HashSet<&str> = after.iter().map(String::as_str).collect();
    for mark in before {
        if after.contains(mark.as_str()) {
            continue;
        }
        match crate::timeline::attached_to(document, host, mark) {
            Some(crate::timeline::Attachment::Arrow(arrow)) => {
                return Err(format!(
                    "node {mark:?} is the end of arrow {arrow}; keep that node, or detach the arrow first"
                ));
            }
            Some(crate::timeline::Attachment::Pin(pin)) => {
                return Err(format!(
                    "node {mark:?} has pin {pin} on it; keep that node, or move the pin first"
                ));
            }
            None => {}
        }
    }
    Ok(())
}

fn mark_child<'a>(children: &'a [Element], e: &Element, id: &str) -> Option<&'a Element> {
    let plain = id.strip_prefix("p:").unwrap_or(id);
    let graph_id = format!("{}/n/{}", e.id, id);
    if let Some(child) = children.iter().find(|c| c.id == graph_id) {
        return Some(child);
    }
    let participant_id = format!("{}/p/{}", e.id, plain);
    children.iter().find(|c| c.id == participant_id)
}

/// The diagram block as a registered source kind.
pub const KIND: DiagramKind = DiagramKind;
pub struct DiagramKind;

impl SourceKind for DiagramKind {
    fn kind(&self) -> &'static str {
        "diagram"
    }

    fn title(&self) -> &'static str {
        "Diagram"
    }

    fn source<'e>(&self, e: &'e Element) -> Option<&'e str> {
        e.diagram.as_ref().map(|d| d.text.as_str())
    }

    fn source_mut<'e>(&self, e: &'e mut Element) -> Option<&'e mut String> {
        e.diagram.as_mut().map(|d| &mut d.text)
    }

    fn set_source(&self, e: &mut Element, text: String) -> Result<Vec<String>, SourceError> {
        let lang = e
            .diagram
            .as_ref()
            .map(|d| d.lang)
            .unwrap_or(DiagramLang::Mermaid);
        let direction = e.diagram.as_ref().and_then(|d| d.direction);
        let (model, warnings) = parse(lang, &text)?;
        let ids: HashSet<String> = model_mark_ids(&model).into_iter().collect();
        let hand = e.hand.unwrap_or(Hand::Clean);
        let natural = natural_with_hand(&model, direction, hand, Some(&text), &e.id);
        let aspect = natural.size[1] / natural.size[0].max(0.001);
        let data = e.diagram.get_or_insert_with(|| DiagramData {
            lang,
            ..DiagramData::default()
        });
        data.text = text;
        data.placed.retain(|id, _| ids.contains(id));
        // Keep the box's width and top-left; the height follows the new natural aspect so an edit
        // never squashes the drawing.
        if e.w > 0.0 && aspect.is_finite() {
            e.h = (e.w * aspect).max(1.0);
        }
        Ok(warnings)
    }

    fn clear(&self, e: &mut Element) {
        e.diagram = None;
    }

    fn reveal(&self, e: &Element) -> Option<f32> {
        e.diagram.as_ref().and_then(|d| d.reveal)
    }

    fn with_progress(&self, e: &Element, progress: f32) -> Element {
        let mut e = e.clone();
        if let Some(data) = e.diagram.as_mut() {
            data.reveal = Some(progress);
        }
        e
    }

    fn uses_own_fill(&self) -> bool {
        false
    }

    fn expand(
        &self,
        e: &Element,
        ctx: &Ctx,
        reveal: Option<f32>,
    ) -> Result<Vec<Element>, SourceError> {
        expand(e, ctx, reveal)
    }

    fn error_parts(&self, e: &Element, err: &SourceError) -> Vec<Element> {
        error_parts(e, err)
    }

    fn mark_ids(&self, e: &Element, _ctx: &Ctx) -> Vec<String> {
        let Some(data) = e.diagram.as_ref() else {
            return Vec::new();
        };
        match parse(data.lang, &data.text) {
            Ok((model, _)) => match model {
                Model::Chart(dsl) => crate::chart::datum_ids(&dsl, e.w, e.h)
                    .into_iter()
                    .collect(),
                other => model_mark_ids(&other),
            },
            Err(_) => Vec::new(),
        }
    }

    fn mark_point(&self, e: &Element, ctx: &Ctx, id: &str) -> Option<Point> {
        let data = e.diagram.as_ref()?;
        let (model, _) = parse(data.lang, &data.text).ok()?;
        if let Model::Chart(dsl) = &model {
            let hand = e.hand.unwrap_or(Hand::Clean);
            let temp = chart_element(&e.id, e.x, e.y, e.w, e.h, dsl, Some(hand));
            return crate::chart::mark_point(&temp, id);
        }
        let children = expand(e, ctx, None).ok()?;
        let child = mark_child(&children, e, id)?;
        Some([child.x + child.w / 2.0, child.y + child.h / 2.0])
    }

    fn mark_toward(&self, e: &Element, ctx: &Ctx, id: &str, towards: Point) -> Option<Point> {
        let data = e.diagram.as_ref()?;
        let (model, _) = parse(data.lang, &data.text).ok()?;
        if let Model::Chart(dsl) = &model {
            let hand = e.hand.unwrap_or(Hand::Clean);
            let temp = chart_element(&e.id, e.x, e.y, e.w, e.h, dsl, Some(hand));
            return crate::chart::mark_point(&temp, id);
        }
        let children = expand(e, ctx, None).ok()?;
        let child = mark_child(&children, e, id)?;
        Some(geometry::edge(child, towards))
    }

    fn marks(&self, e: &Element, ctx: &Ctx) -> Result<Vec<Mark>, SourceError> {
        Ok(self
            .mark_ids(e, ctx)
            .into_iter()
            .map(|id| match self.mark_point(e, ctx, &id) {
                Some(point) => Mark {
                    id,
                    point,
                    shown: true,
                },
                None => Mark {
                    id,
                    point: [0.0, 0.0],
                    shown: false,
                },
            })
            .collect())
    }

    fn nearest_mark(&self, e: &Element, ctx: &Ctx, at: Point, within: f32) -> Option<String> {
        self.mark_ids(e, ctx)
            .into_iter()
            .filter_map(|id| {
                let p = self.mark_point(e, ctx, &id)?;
                let d = (p[0] - at[0]).hypot(p[1] - at[1]);
                (d <= within).then_some((d, id))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, id)| id)
    }

    fn mark_noun(&self) -> &'static str {
        "node"
    }

    fn searchable(&self, e: &Element) -> Vec<String> {
        let Some(data) = e.diagram.as_ref() else {
            return Vec::new();
        };
        let mut out = vec![data.text.clone()];
        if let Ok((model, _)) = parse(data.lang, &data.text) {
            out.extend(model_labels(&model));
        }
        out
    }

    fn replay_parts(&self, e: &Element, ctx: &Ctx) -> Vec<(Element, f32)> {
        // Keep the source text in the moved element for callers that inspect it.
        let mut e = e.clone();
        if let Some(data) = e.diagram.as_mut() {
            data.reveal = None;
        }
        replay_children(&e, ctx)
    }

    fn max_chars(&self) -> usize {
        MAX_CHARS
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{Anchor, Bindings, Document};
    use crate::source_element::KINDS;

    fn block(id: &str, text: &str) -> Element {
        let mut e = Element::new("diagram", 100.0, 80.0);
        e.id = id.into();
        if let Some(d) = e.diagram.as_mut() {
            d.text = text.into();
        }
        e
    }

    #[test]
    fn diagram_kind_is_registered() {
        assert!(KINDS.iter().any(|k| k.kind() == "diagram"));
        assert!(super::parse(DiagramLang::Mermaid, EXAMPLE).is_ok());
        let e = Element::new("diagram", 0.0, 0.0);
        assert_eq!((e.w, e.h), (640.0, 420.0));
        assert!(e.diagram.is_some());
        let ctx = Ctx::new(None, false);
        let children = expand(&e, &ctx, None).unwrap();
        assert!(!children.is_empty());
    }

    #[test]
    fn mermaid_flowchart_parses_lays_out_and_expands_with_node_and_edge_ids() {
        let text = "flowchart LR\n  Auth[Sign in] --> API[API]\n  API --> DB[(Database)]\n  API --> Queue[Jobs]\n  Queue --> Worker[Worker]\n";
        let (model, warnings) = parse(DiagramLang::Mermaid, text).unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        let Model::Graph(graph) = &model else {
            panic!("flowchart is a graph");
        };
        assert_eq!(graph.nodes.len(), 5);
        assert_eq!(graph.nodes[0].id, "Auth");
        let placed = layout(&model, None);
        assert!(placed.size[0] > 100.0 && placed.size[1] > 50.0);
        let e = block("d1", text);
        let ctx = Ctx::new(None, false);
        let children = expand(&e, &ctx, None).unwrap();
        assert!(children.iter().any(|c| c.id == "d1/n/Auth"));
        assert!(children.iter().any(|c| c.id == "d1/n/DB"));
        assert!(children.iter().any(|c| c.id == "d1/e/0"));
        assert!(children.iter().any(|c| c.kind == "arrow"));
        assert!(
            children
                .iter()
                .any(|c| c.label.as_deref() == Some("Sign in"))
        );
    }

    #[test]
    fn direction_override_and_placed_nodes_survive_relayout_with_rerouted_edges() {
        let text = "flowchart TD\n  A[One] --> B[Two]\n  B --> C[Three]\n  C --> D[Four]\n";
        let e = block("d1", text);
        let mut base_e = e.clone();
        base_e.diagram.as_mut().unwrap().direction = Some(Direction::Right);
        let ctx = Ctx::new(None, false);
        let base = expand(&base_e, &ctx, None).unwrap();
        let b_box = base
            .iter()
            .find(|c| c.id == "d1/n/B")
            .map(|c| [c.x, c.y, c.w, c.h])
            .unwrap();
        let untouched = base
            .iter()
            .find(|c| {
                c.kind == "arrow"
                    && c.bindings.as_ref().is_some_and(|b| {
                        b.start_id.as_deref() == Some("d1/n/C")
                            && b.end_id.as_deref() == Some("d1/n/D")
                    })
            })
            .cloned()
            .expect("the C to D arrow");
        let mut moved = e.clone();
        if let Some(d) = moved.diagram.as_mut() {
            d.direction = Some(Direction::Right);
            d.placed.insert("B".into(), [0.2, 0.8]);
        }
        let children = expand(&moved, &ctx, None).unwrap();
        let new_b = children
            .iter()
            .find(|c| c.id == "d1/n/B")
            .map(|c| [c.x, c.y, c.w, c.h])
            .unwrap();
        assert!((new_b[0] - b_box[0]).abs() > 1.0 || (new_b[1] - b_box[1]).abs() > 1.0);
        // The node's centre lands at its stored fraction of the block box.
        let cx = new_b[0] + new_b[2] / 2.0;
        let cy = new_b[1] + new_b[3] / 2.0;
        assert!((cx - (moved.x + 0.2 * moved.w)).abs() < 1.0, "{cx}");
        assert!((cy - (moved.y + 0.8 * moved.h)).abs() < 1.0, "{cy}");
        let arrows: Vec<_> = children.iter().filter(|c| c.kind == "arrow").collect();
        assert_eq!(arrows.len(), 3);
        for arrow in &arrows {
            let b = arrow.bindings.as_ref().expect("bound arrows");
            assert!(b.start_id.is_some() && b.end_id.is_some());
        }
        let now_untouched = arrows
            .iter()
            .find(|c| {
                c.bindings.as_ref().is_some_and(|b| {
                    b.start_id.as_deref() == Some("d1/n/C") && b.end_id.as_deref() == Some("d1/n/D")
                })
            })
            .expect("the C to D arrow stays");
        assert_eq!(now_untouched.x, untouched.x);
        assert_eq!(now_untouched.y, untouched.y);
        assert_eq!(now_untouched.points, untouched.points);
    }

    #[test]
    fn marks_are_nodes_and_bind_to_the_block() {
        let mut e = block("d1", EXAMPLE);
        e.x = 100.0;
        e.y = 80.0;
        let kind = crate::source_element::of(&e).unwrap();
        let ctx = Ctx::new(None, false);
        let ids = kind.mark_ids(&e, &ctx);
        assert_eq!(ids, vec!["Auth", "API", "DB", "Queue", "Worker"]);
        let point = kind.mark_point(&e, &ctx, "API").unwrap();
        assert!(point[0] > e.x && point[0] < e.x + e.w, "{point:?}");
        assert!(point[1] > e.y && point[1] < e.y + e.h, "{point:?}");
        let near = kind.nearest_mark(&e, &ctx, point, 10.0).unwrap();
        assert_eq!(near, "API");
        let doc = Document {
            elements: vec![e.clone()],
            ..Document::default()
        };
        let mut arrow = Element::new("arrow", 0.0, 0.0);
        arrow.id = "a1".into();
        arrow.bindings = Some(Bindings {
            start_id: Some("d1".into()),
            start_anchor: Some(Anchor::Mark("API".into())),
            ..Bindings::default()
        });
        let mut doc2 = doc.clone();
        doc2.elements.push(arrow);
        let point =
            geometry::anchor_point(&doc2.elements[0], Some(Anchor::Mark("API".into())), None)
                .unwrap();
        assert_eq!(point, kind_mark_point(&e, "API"));
    }

    fn kind_mark_point(e: &Element, id: &str) -> [f32; 2] {
        crate::source_element::of(e)
            .unwrap()
            .mark_point(e, &Ctx::new(None, false), id)
            .unwrap()
    }

    #[test]
    fn sequence_and_pie_blocks_expand() {
        let seq = block(
            "seq",
            "sequenceDiagram\n  participant U as User\n  participant A as API\n  U->>A: GET /x\n  A-->>U: 200\n",
        );
        assert!(
            crate::diagram::parse(
                DiagramLang::Mermaid,
                seq.diagram.as_ref().unwrap().text.as_str()
            )
            .is_ok()
        );
        let ctx = Ctx::new(None, false);
        let children = expand(&seq, &ctx, None).unwrap();
        assert!(children.iter().any(|c| c.id == "seq/p/U"));
        assert!(children.iter().any(|c| c.id == "seq/p/A"));
        assert!(children.iter().filter(|c| c.kind == "arrow").count() >= 2);
        let pie = block("p1", "pie title Pets\n  \"Dogs\" : 386\n  \"Cats\" : 85\n");
        let children = expand(&pie, &ctx, None).unwrap();
        assert!(!children.is_empty());
        assert!(children.iter().all(|c| c.id.starts_with("p1/ch/")));
    }

    #[test]
    fn class_block_expands_to_uml_classes_with_relations_and_multiplicities() {
        let text = "classDiagram\n  class Animal {\n    <<abstract>>\n    +String name\n    +speak()*\n  }\n  class Duck {\n    +quack()\n  }\n  Animal <|-- Duck\n  Car *-- Wheel\n  Pond o-- Duck\n  Customer \"1\" --> \"*\" Ticket\n";
        let e = block("cls", text);
        let ctx = Ctx::new(None, false);
        let children = expand(&e, &ctx, None).unwrap();
        let animal = children
            .iter()
            .find(|c| c.id == "cls/n/Animal")
            .expect("Animal class child");
        assert_eq!(animal.kind, "uml_class");
        let data = animal.uml_class.as_ref().expect("class data");
        assert_eq!(data.name, "Animal");
        assert_eq!(data.kind, crate::scene::ClassKind::Abstract);
        assert_eq!(data.attributes[0].text, "+String name");
        assert!(data.operations[0].is_abstract);
        assert!(
            children
                .iter()
                .any(|c| c.id == "cls/n/Duck" && c.kind == "uml_class")
        );
        let arrow = |from: &str, to: &str| {
            children
                .iter()
                .find(|c| {
                    c.kind == "arrow"
                        && c.bindings.as_ref().is_some_and(|b| {
                            b.start_id.as_deref() == Some(from) && b.end_id.as_deref() == Some(to)
                        })
                })
                .unwrap_or_else(|| panic!("arrow {from} -> {to}"))
        };
        let generalization = arrow("cls/n/Duck", "cls/n/Animal");
        assert_eq!(
            generalization.connector.as_ref().and_then(|c| c.relation),
            Some(crate::scene::Relation::Generalization)
        );
        assert_eq!(
            generalization.style.arrow_end,
            Some(crate::scene::Arrowhead::TriangleOpen)
        );
        let composition = arrow("cls/n/Car", "cls/n/Wheel");
        assert_eq!(
            composition.connector.as_ref().and_then(|c| c.relation),
            Some(crate::scene::Relation::Composition)
        );
        assert_eq!(
            composition.style.arrow_start,
            Some(crate::scene::Arrowhead::Diamond)
        );
        let aggregation = arrow("cls/n/Pond", "cls/n/Duck");
        assert_eq!(
            aggregation.connector.as_ref().and_then(|c| c.relation),
            Some(crate::scene::Relation::Aggregation)
        );
        assert_eq!(
            aggregation.style.arrow_start,
            Some(crate::scene::Arrowhead::DiamondOpen)
        );
        let directed = arrow("cls/n/Customer", "cls/n/Ticket");
        assert_eq!(
            directed.connector.as_ref(),
            Some(&crate::scene::ConnectorExtras {
                relation: Some(crate::scene::Relation::Directed),
                start_label: Some("1".into()),
                end_label: Some("*".into()),
            })
        );
        assert_eq!(directed.label, None, "no separate multiplicity text");
    }

    #[test]
    fn state_block_uses_uml_pack_shapes_and_transition_relations() {
        let text = "stateDiagram-v2\n  [*] --> Idle\n  Idle --> Busy : go\n  Busy --> [*]\n";
        let e = block("st", text);
        let ctx = Ctx::new(None, false);
        let children = expand(&e, &ctx, None).unwrap();
        let stencil = |shape_id: &str| {
            children.iter().any(|c| {
                c.kind == "shape"
                    && c.stencil
                        .as_ref()
                        .is_some_and(|s| s.pack == "uml" && s.id == shape_id)
            })
        };
        assert!(stencil("initial"), "initial state uses the pack shape");
        assert!(stencil("final"), "final state uses the pack shape");
        assert!(stencil("state"), "states use the pack shape");
        let idle = children
            .iter()
            .find(|c| c.id == "st/n/Idle")
            .expect("Idle shape");
        assert_eq!(idle.kind, "shape");
        assert_eq!(idle.label.as_deref(), Some("Idle"));
        assert!(
            children.iter().filter(|c| c.kind == "arrow").all(|c| c
                .connector
                .as_ref()
                .and_then(|x| x.relation)
                == Some(crate::scene::Relation::Transition))
        );
    }

    #[test]
    fn sequence_block_renders_fragments_and_activation_bars_and_replays_top_to_bottom() {
        let text = "sequenceDiagram\n  participant U as User\n  participant A as API\n  activate A\n  U->>+A: POST /login\n  alt ok\n    A-->>-U: 200\n  else bad\n    A-->>U: 500\n  end\n";
        let e = block("sq", text);
        let ctx = Ctx::new(None, false);
        let children = expand(&e, &ctx, None).unwrap();
        assert!(children.iter().any(|c| c.id == "sq/p/U"));
        assert!(children.iter().any(|c| c.id == "sq/p/A"));
        assert!(
            children
                .iter()
                .any(|c| c.id.starts_with("sq/f/") && c.label.as_deref() == Some("alt")),
            "fragment frame draws: {:?}",
            children
                .iter()
                .map(|c| (&c.id, &c.label))
                .collect::<Vec<_>>()
        );
        assert!(
            children
                .iter()
                .any(|c| c.id.starts_with("sq/a/") && c.kind == "rect"),
            "activation bar draws"
        );
        assert_eq!(children.iter().filter(|c| c.kind == "arrow").count(), 3);
        let kind = crate::source_element::of(&e).unwrap();
        let parts = kind.replay_parts(&e, &ctx);
        let participants_at = parts
            .iter()
            .position(|(c, _)| c.id == "sq/p/U")
            .expect("participants replayed");
        let arrows: Vec<&Element> = parts
            .iter()
            .filter(|(c, _)| c.kind == "arrow")
            .map(|(c, _)| c)
            .collect();
        assert_eq!(arrows.len(), 3, "messages replayed");
        let first_arrow = parts.iter().position(|(c, _)| c.kind == "arrow").unwrap();
        assert!(participants_at < first_arrow, "participants come first");
        assert!(arrows[0].y <= arrows[1].y && arrows[1].y <= arrows[2].y);
    }

    #[test]
    fn d2_class_shape_expands_to_a_uml_class() {
        let mut e = block("d2c", "");
        if let Some(d) = e.diagram.as_mut() {
            d.lang = DiagramLang::D2;
            d.text = "Shape: {\n  shape: class\n  name: string\n  area(): float\n}\n".into();
        }
        let ctx = Ctx::new(None, false);
        let children = expand(&e, &ctx, None).unwrap();
        let shape = children
            .iter()
            .find(|c| c.id == "d2c/n/Shape")
            .expect("Shape class child");
        assert_eq!(shape.kind, "uml_class");
        let data = shape.uml_class.as_ref().expect("class data");
        assert_eq!(data.name, "Shape");
        assert_eq!(data.attributes[0].text, "name: string");
        assert_eq!(data.operations[0].text, "area(): float");
    }

    #[test]
    fn unsupported_kinds_and_d2_report_errors_with_lines() {
        let err = parse(DiagramLang::Mermaid, "gantt\n  title A\n").unwrap_err();
        assert_eq!(err.line, Some(1));
        assert!(
            err.full().contains("gantt is not supported as a block"),
            "{err}"
        );
        let (model, warnings) = parse(DiagramLang::D2, "direction: right\na -> b").unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        assert!(matches!(model, Model::Graph(_)));
        let err = parse(DiagramLang::D2, "a -> {\n}").unwrap_err();
        assert!(err.message.contains("missing a node"), "{err}");
        let err = parse(DiagramLang::Mermaid, "not a diagram").unwrap_err();
        assert!(err.message.contains("not a Mermaid"), "{err}");
    }

    #[test]
    fn set_source_prunes_placed_and_refuses_bad_text() {
        let mut e = block("d1", "flowchart LR\n  A --> B\n  B --> C\n");
        if let Some(d) = e.diagram.as_mut() {
            d.placed.insert("A".into(), [0.5, 0.5]);
            d.placed.insert("C".into(), [0.4, 0.4]);
        }
        let kind = crate::source_element::of(&e).unwrap();
        let Err(err) = kind.set_source(&mut e, "gantt\n".into()) else {
            panic!("bad source refused");
        };
        assert!(err.full().contains("not supported"));
        assert_eq!(
            kind.source(&e),
            Some("flowchart LR\n  A --> B\n  B --> C\n")
        );
        let warnings = kind
            .set_source(&mut e, "flowchart LR\n  A --> B\n".into())
            .unwrap();
        assert!(warnings.is_empty());
        let placed = &e.diagram.as_ref().unwrap().placed;
        assert!(placed.contains_key("A"));
        assert!(!placed.contains_key("C"), "disappeared node is forgotten");
    }

    #[test]
    fn save_load_round_trip_keeps_diagram_data() {
        let mut e = block("d1", EXAMPLE);
        if let Some(d) = e.diagram.as_mut() {
            d.placed.insert("API".into(), [0.25, 0.75]);
            d.direction = Some(Direction::Right);
            d.reveal = Some(0.5);
        }
        let doc = Document {
            elements: vec![e.clone()],
            ..Document::default()
        };
        doc.validate().unwrap();
        let json = serde_json::to_string(&doc).unwrap();
        assert!(!json.contains("\"reveal\""), "{json}");
        let back: Document = serde_json::from_str(&json).unwrap();
        let before = doc.elements[0].diagram.as_ref().unwrap();
        let after = back.elements[0].diagram.as_ref().unwrap();
        assert_eq!(after.lang, before.lang);
        assert_eq!(after.text, before.text);
        assert_eq!(after.placed, before.placed);
        assert_eq!(after.direction, before.direction);
        assert_eq!(after.reveal, None, "reveal is transient, never saved");
        assert_eq!(back.elements[0].x, doc.elements[0].x);
        assert_eq!(
            back.elements[0].diagram.as_ref().unwrap().direction,
            Some(Direction::Right)
        );
        assert_eq!(
            back.elements[0].diagram.as_ref().unwrap().placed["API"],
            [0.25, 0.75]
        );
    }

    #[test]
    fn removed_bound_node_is_reported() {
        let doc = Document {
            elements: vec![block("d1", "flowchart LR\n A --> B\n")],
            ..Document::default()
        };
        assert!(check_removed_marks(&doc, "d1", &["A".into(), "B".into()], &["B".into()]).is_ok());

        let mut with_arrow = doc.clone();
        let mut arrow = Element::new("arrow", 0.0, 0.0);
        arrow.id = "arrow-1".into();
        arrow.bindings = Some(Bindings {
            start_id: Some("d1".into()),
            start_anchor: Some(Anchor::Mark("A".into())),
            ..Bindings::default()
        });
        with_arrow.elements.push(arrow);
        let err = check_removed_marks(&with_arrow, "d1", &["A".into()], &[])
            .expect_err("bound node removal is refused");
        assert!(err.contains("arrow-1"), "{err}");

        let mut with_pin = doc.clone();
        let mut pin = Element::new("ellipse", 0.0, 0.0);
        pin.id = "pin-1".into();
        pin.pin = true;
        pin.bindings = Some(Bindings {
            start_id: Some("d1".into()),
            start_anchor: Some(Anchor::Mark("A".into())),
            ..Bindings::default()
        });
        with_pin.elements.push(pin);
        let err = check_removed_marks(&with_pin, "d1", &["A".into()], &[])
            .expect_err("pinned node removal is refused");
        assert!(err.contains("pin-1"), "{err}");
    }

    #[test]
    fn all_supported_mermaid_graph_kinds_expand_with_their_node_ids() {
        let ctx = Ctx::new(None, false);
        for (index, (text, node_id)) in [
            (
                "stateDiagram-v2\n  [*] --> Idle\n  Idle --> Busy: go\n  Busy --> [*]\n",
                "Idle",
            ),
            (
                "classDiagram\n  class Order {\n    +id: uuid\n  }\n  Order --> Item\n",
                "Order",
            ),
            (
                "erDiagram\n  CUSTOMER ||--o{ ORDER : places\n  CUSTOMER {\n    string name PK\n  }\n",
                "CUSTOMER",
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let (model, _) = parse(DiagramLang::Mermaid, text).unwrap();
            let Model::Graph(graph) = &model else {
                panic!("case {index} is a graph");
            };
            assert!(graph.nodes.iter().any(|n| n.id == node_id), "case {index}: {:?}", graph.nodes.iter().map(|n| &n.id).collect::<Vec<_>>());
            let e = block(&format!("d{index}"), text);
            let children = expand(&e, &ctx, None).unwrap();
            assert!(children.iter().any(|c| c.id == format!("d{index}/n/{node_id}")));
        }
        let xy = block(
            "xy",
            "xychart-beta\n  title \"Sales\"\n  x-axis [jan, feb, mar]\n  bar [5, 6, 7]\n",
        );
        let children = expand(&xy, &ctx, None).unwrap();
        assert!(!children.is_empty());
        assert!(
            children
                .iter()
                .any(|c| c.kind == "text" && c.label.as_deref() == Some("Sales"))
        );
    }

    #[test]
    fn source_edit_keeps_top_left_and_width_and_takes_the_new_aspect() {
        let mut e = block("d1", "flowchart LR\n  A --> B\n");
        let x = e.x;
        let y = e.y;
        let w = e.w;
        let next = "flowchart TD\n  A --> B\n  B --> C\n  C --> D\n";
        let kind = crate::source_element::of(&e).unwrap();
        kind.set_source(&mut e, next.into()).unwrap();
        let (model, _) = parse(DiagramLang::Mermaid, next).unwrap();
        let natural = layout(&model, None);
        assert_eq!((e.x, e.y, e.w), (x, y, w));
        assert!(
            (e.h - w * natural.size[1] / natural.size[0]).abs() < 0.05,
            "{} vs {}",
            e.h,
            w * natural.size[1] / natural.size[0]
        );
    }

    #[test]
    fn tiny_boxes_clamp_text_to_nine_and_show_the_overflow_badge() {
        let mut e = Element::new("diagram", 0.0, 0.0);
        e.id = "tiny".into();
        e.w = 70.0;
        e.h = 40.0;
        e.diagram.as_mut().unwrap().text =
            "flowchart LR\n  A[Alpha] --> B[Beta]\n  B --> C[Gamma]\n".into();
        let ctx = Ctx::new(None, false);
        let children = expand(&e, &ctx, None).unwrap();
        assert!(children.iter().any(|c| c.id == "tiny/overflow"));
        for child in &children {
            if child.label.is_some() || child.kind == "text" {
                let size = geometry::font_size(child);
                assert!(size >= 9.0, "{} has font {size}", child.id);
            }
        }
    }

    #[test]
    fn block_hand_applies_to_every_child_and_mark_toward_meets_the_node_edge() {
        let mut e = block("d1", EXAMPLE);
        e.hand = Some(Hand::Sketch);
        let ctx = Ctx::new(None, false);
        let children = expand(&e, &ctx, None).unwrap();
        assert!(children.iter().all(|c| c.hand == Some(Hand::Sketch)));
        assert!(children.iter().any(|c| c.kind == "arrow"));
        let kind = crate::source_element::of(&e).unwrap();
        let centre = kind.mark_point(&e, &ctx, "API").unwrap();
        let far = [e.x + e.w + 100.0, centre[1]];
        let edge = kind.mark_toward(&e, &ctx, "API", far).unwrap();
        assert!(
            edge[0] > centre[0],
            "{edge:?} should meet right edge from {centre:?}"
        );
        assert!((edge[1] - centre[1]).abs() < 0.5);
    }

    #[test]
    fn error_card_names_the_line_and_message() {
        let e = block("d1", EXAMPLE);
        let parts = error_parts(
            &e,
            &SourceError {
                line: Some(3),
                message: "bad node".into(),
            },
        );
        let text = parts
            .iter()
            .find_map(|c| c.label.as_deref())
            .expect("error text");
        assert!(text.contains("line 3: bad node"), "{text}");
    }

    #[test]
    fn source_children_fit_inside_a_small_box() {
        let mut e = Element::new("diagram", 50.0, 40.0);
        e.id = "small".into();
        e.w = 160.0;
        e.h = 90.0;
        let ctx = Ctx::new(None, false);
        let children = expand(&e, &ctx, None).unwrap();
        assert!(!children.is_empty());
        for child in &children {
            if child.id.ends_with("/overflow") {
                continue;
            }
            assert!(
                child.x >= e.x - 1.0
                    && child.y >= e.y - 1.0
                    && child.x + child.w <= e.x + e.w + 1.0
                    && child.y + child.h <= e.y + e.h + 1.0,
                "{:?} {:?} in {:?}",
                child.id,
                [child.x, child.y, child.w, child.h],
                [e.x, e.y, e.w, e.h]
            );
        }
    }
}
