//! Turns a laid-out graph into elements with bound arrows.
use super::colour::{self, Swatch};
use super::graph::{Direction, Edge, Graph, Node, Paint, Role, Shape};
use super::layout::{self, Group, Input, Item, Link};
use super::route::{self, Outline};
use super::text;
use crate::scene::{
    Align, Anchor, Arrowhead, Bindings, Brush, ConnectorExtras, Dash, Element, FillStyle, Font,
    Hand, Route, StencilRef, Style, TableData,
};
use std::collections::HashMap;
use std::sync::OnceLock;

/// Table geometry the renderer is expected to share: equal rows, columns sized to their content.
pub const ROW: f32 = 28.0;
pub const CELL_PAD: f32 = 12.0;
/// The widest a cell is drawn before its text is cut.
const CELL_MAX: f32 = 280.0;

pub fn fresh() -> String {
    format!("el_{}", uuid::Uuid::new_v4().simple())
}

/// One bundled pack shape by (pack id, shape id), with its pack version. Parsed once.
fn bundled_pack_shape(pack: &str, id: &str) -> Option<(String, crate::packs::format::PackShape)> {
    static SHAPES: OnceLock<HashMap<(String, String), (String, crate::packs::format::PackShape)>> =
        OnceLock::new();
    let shapes = SHAPES.get_or_init(|| {
        let mut map = HashMap::new();
        for (expected, text) in crate::packs::BUNDLED {
            let Ok(pack) = crate::packs::format::parse(text.as_bytes()) else {
                continue;
            };
            if &pack.id != expected {
                continue;
            }
            for shape in &pack.shapes {
                map.insert(
                    (pack.id.clone(), shape.id.clone()),
                    (pack.version.clone(), shape.clone()),
                );
            }
        }
        map
    });
    shapes.get(&(pack.to_owned(), id.to_owned())).cloned()
}

fn stencil_node_size(node: &Node, scale: f32, across: bool) -> Option<[f32; 2]> {
    let (pack, id) = node.stencil.as_ref()?;
    let (_, shape) = bundled_pack_shape(pack, id)?;
    let mut w = shape.size[0] * scale;
    let mut h = shape.size[1] * scale;
    if id == "fork-join" && across {
        std::mem::swap(&mut w, &mut h);
    }
    if id == "state" && !node.label.trim().is_empty() {
        let label_w = text::width(&node.label, text::BODY * scale) + 32.0;
        w = w.max(label_w);
    }
    Some([w.max(1.0), h.max(1.0)])
}

/// Elements being made, in drawing order.
#[derive(Default)]
pub struct Canvas {
    pub elements: Vec<Element>,
    pub hand: Hand,
    pub warnings: Vec<String>,
}

impl Canvas {
    pub fn new(hand: Hand) -> Self {
        Canvas {
            hand,
            ..Canvas::default()
        }
    }

    /// Lettering runs wider than type.
    pub fn scale(&self) -> f32 {
        if self.hand == Hand::Clean { 1.0 } else { 1.12 }
    }

    /// Adds an element covering `[x, y, w, h]` and returns it.
    pub fn add(&mut self, kind: &str, r: [f32; 4]) -> &mut Element {
        self.elements.push(Element {
            id: fresh(),
            kind: kind.into(),
            x: r[0],
            y: r[1],
            w: r[2].max(0.0),
            h: r[3].max(0.0),
            ..Element::default()
        });
        let at = self.elements.len() - 1;
        &mut self.elements[at]
    }

    pub fn shape(&mut self, kind: &str, r: [f32; 4], swatch: Swatch, label: &str) -> &mut Element {
        let e = self.add(kind, r);
        e.style.stroke = swatch.stroke.into();
        e.style.fill = swatch.fill.into();
        e.style.text_color = None;
        if !label.is_empty() {
            e.label = Some(text::clip(label, 8_000));
        }
        e
    }

    /// A line of text with its top left corner at a point, sized to fit.
    pub fn text(&mut self, at: [f32; 2], content: &str, size: f32, color: &str) -> &mut Element {
        let scale = self.scale();
        let [w, h] = text::block(content, size * scale, f32::MAX);
        self.text_in([at[0], at[1], w + 6.0, h + 4.0], content, size, color)
    }

    pub fn text_in(&mut self, r: [f32; 4], content: &str, size: f32, color: &str) -> &mut Element {
        let e = self.add("text", r);
        e.label = Some(text::clip(content, 8_000));
        e.style = Style {
            stroke: color.into(),
            fill: "transparent".into(),
            stroke_width: 0.0,
            font_size: Some(size),
            align: Some(Align::Left),
            text_color: Some(color.into()),
            ..Style::default()
        };
        e
    }

    /// A stroke through world points.
    pub fn path(&mut self, kind: &str, points: &[[f32; 2]], closed: bool) -> &mut Element {
        let hand = self.hand;
        let (r, local) = bounds(points);
        let e = self.add(kind, r);
        e.points = local;
        e.closed = closed;
        e.style.fill = "transparent".into();
        if kind == "freehand" && hand != Hand::Clean {
            e.brush = Some(Brush::Ink);
        }
        e
    }
}

/// The box around world points, and the points relative to it.
/// The axis-aligned box around world points, `[x, y, w, h]`.
pub fn bounds(points: &[[f32; 2]]) -> ([f32; 4], Vec<[f32; 2]>) {
    let mut b = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
    for p in points {
        b = [
            b[0].min(p[0]),
            b[1].min(p[1]),
            b[2].max(p[0]),
            b[3].max(p[1]),
        ];
    }
    if b[0] > b[2] {
        return ([0.0; 4], vec![]);
    }
    let local = points.iter().map(|p| [p[0] - b[0], p[1] - b[1]]).collect();
    ([b[0], b[1], b[2] - b[0], b[3] - b[1]], local)
}

pub fn center(r: [f32; 4]) -> [f32; 2] {
    [r[0] + r[2] / 2.0, r[1] + r[3] / 2.0]
}

/// Where a connector without an anchor meets a box, as the document resolves it.
fn natural(r: [f32; 4], toward: [f32; 2]) -> [f32; 2] {
    let (hw, hh) = (r[2] / 2.0, r[3] / 2.0);
    let c = center(r);
    let (dx, dy) = (toward[0] - c[0], toward[1] - c[1]);
    let scale = (dx.abs() / hw.max(0.01))
        .max(dy.abs() / hh.max(0.01))
        .max(0.001);
    [c[0] + dx / scale, c[1] + dy / scale]
}

fn fraction(r: [f32; 4], p: [f32; 2]) -> Anchor {
    let f = |v: f32, start: f32, len: f32| {
        if len > 0.01 {
            ((v - start) / len).clamp(0.0, 1.0)
        } else {
            0.5
        }
    };
    let round = |v: f32| (v * 1_000.0).round() / 1_000.0;
    Anchor::At([round(f(p[0], r[0], r[2])), round(f(p[1], r[1], r[3]))])
}

/// One end of an arrow: what it is bound to and where that is.
pub struct Bound<'a> {
    pub id: &'a str,
    pub rect: [f32; 4],
    pub row: Option<usize>,
}

/// A connector along world points. A straight one between centres keeps the document's own way of
/// meeting edges, so it stays tidy when a shape moves; any other is anchored where it was routed.
pub fn connect<'a>(
    canvas: &'a mut Canvas,
    points: &[[f32; 2]],
    start: Option<Bound>,
    end: Option<Bound>,
) -> &'a mut Element {
    let points = if points.len() < 2 {
        vec![[0.0, 0.0], [1.0, 1.0]]
    } else {
        points.to_vec()
    };
    let (first, last) = (points[0], points[points.len() - 1]);
    let same = |a: [f32; 2], b: [f32; 2]| (a[0] - b[0]).abs() < 1.0 && (a[1] - b[1]).abs() < 1.0;
    let plain = points.len() == 2
        && match (&start, &end) {
            (Some(s), Some(e)) => {
                s.row.is_none()
                    && e.row.is_none()
                    && s.id != e.id
                    && same(natural(s.rect, center(e.rect)), first)
                    && same(natural(e.rect, center(s.rect)), last)
            }
            _ => false,
        };
    let anchor = |b: &Bound, p: [f32; 2]| match b.row {
        Some(row) => Some(Anchor::Row(row as u32)),
        None if plain => None,
        None => Some(fraction(b.rect, p)),
    };
    let bindings = Bindings {
        start_anchor: start.as_ref().and_then(|b| anchor(b, first)),
        end_anchor: end.as_ref().and_then(|b| anchor(b, last)),
        start_id: start.map(|b| b.id.to_owned()),
        end_id: end.map(|b| b.id.to_owned()),
        ..Bindings::default()
    };
    let (r, local) = bounds(&points);
    let e = canvas.add("arrow", r);
    e.points = local;
    e.bindings = Some(bindings);
    e.style = Style {
        stroke: "auto".into(),
        fill: "transparent".into(),
        stroke_width: 1.75,
        corner_radius: 8.0,
        route: if points.len() > 2 {
            Route::Elbow
        } else {
            Route::Straight
        },
        font_size: Some(text::SMALL),
        ..Style::default()
    };
    e
}

/// Arrowheads as the style stores them: an absent end head means the normal one.
pub fn heads(style: &mut Style, start: Option<Arrowhead>, end: Option<Arrowhead>) {
    style.arrow_start = start.filter(|h| *h != Arrowhead::None);
    style.arrow_end = match end {
        Some(Arrowhead::Arrow) => None,
        Some(h) => Some(h),
        None => Some(Arrowhead::None),
    };
}

/// Colours of a node: what the source says, then its role, its shape and the words on it.
fn swatch(node: &Node) -> Swatch {
    let shape = match node.shape {
        Shape::Diamond => Some(Role::Decision),
        Shape::Stadium | Shape::Circle | Shape::DoubleCircle => Some(Role::Terminal),
        Shape::Cylinder => Some(Role::Store),
        Shape::Hexagon => Some(Role::Data),
        Shape::Subroutine => Some(Role::Worker),
        Shape::LeanLeft
        | Shape::LeanRight
        | Shape::Trapezoid
        | Shape::TrapezoidAlt
        | Shape::Flag => Some(Role::Data),
        Shape::Note | Shape::Callout => Some(Role::Note),
        Shape::Queue => Some(Role::Queue),
        Shape::Page | Shape::Document | Shape::Package => Some(Role::Data),
        Shape::Cloud => Some(Role::External),
        Shape::Person => Some(Role::Client),
        Shape::Step => Some(Role::Service),
        _ => None,
    };
    node.role
        .or(shape)
        .or_else(|| Role::guess(&node.label))
        .unwrap_or_default()
        .swatch()
}

/// Column widths of a table.
pub fn table_columns(rows: &[Vec<String>], scale: f32) -> Vec<f32> {
    let count = rows.iter().map(Vec::len).max().unwrap_or(0);
    (0..count)
        .map(|c| {
            let widest = rows
                .iter()
                .filter_map(|r| r.get(c))
                .map(|t| text::width(t, 13.0 * scale))
                .fold(0.0, f32::max);
            (widest.min(CELL_MAX) + 2.0 * CELL_PAD).max(44.0)
        })
        .collect()
}

pub fn table_size(rows: &[Vec<String>], scale: f32) -> [f32; 2] {
    let w: f32 = table_columns(rows, scale).iter().sum();
    [w.max(120.0), ROW * rows.len().max(1) as f32]
}

fn label_wrap(label: &str, scale: f32) -> f32 {
    text::comfortable(label, text::BODY * scale)
}

fn node_size(node: &Node, scale: f32, across: bool) -> [f32; 2] {
    let size = text::BODY * scale;
    let [tw, th] = text::block(&node.label, size, label_wrap(&node.label, scale));
    let at_least = |w: f32, h: f32, min: [f32; 2]| [w.max(min[0]).ceil(), h.max(min[1]).ceil()];
    if let Some(size) = stencil_node_size(node, scale, across) {
        return size;
    }
    match node.shape {
        Shape::Rect | Shape::Round => at_least(tw + 36.0, th + 26.0, [88.0, 48.0]),
        Shape::Stadium => at_least(tw + 48.0, th + 22.0, [88.0, 44.0]),
        Shape::Subroutine => at_least(tw + 56.0, th + 26.0, [100.0, 48.0]),
        Shape::Cylinder => at_least(tw + 40.0, th + 48.0, [100.0, 68.0]),
        Shape::Circle | Shape::DoubleCircle => {
            let d = (tw * tw + th * th).sqrt()
                + if node.shape == Shape::Circle {
                    22.0
                } else {
                    34.0
                };
            at_least(d, d, [56.0, 56.0])
        }
        Shape::Ellipse => at_least(tw * 1.3 + 30.0, th * 1.4 + 22.0, [96.0, 52.0]),
        Shape::Diamond => {
            // Text fits where |x|/hw + |y|/hh <= 1.
            let w = (tw * 1.42 + 44.0).max(th * 1.8 + 60.0);
            let h = th / (1.0 - tw / w).max(0.2) + 16.0;
            at_least(w, h, [110.0, 72.0])
        }
        Shape::Hexagon => at_least(tw + 60.0, th + 26.0, [104.0, 50.0]),
        Shape::LeanRight | Shape::LeanLeft | Shape::Trapezoid | Shape::TrapezoidAlt => {
            at_least(tw + 72.0, th + 26.0, [110.0, 48.0])
        }
        Shape::Flag => at_least(tw + 52.0, th + 26.0, [96.0, 48.0]),
        Shape::Note => at_least(tw + 28.0, th + 22.0, [88.0, 44.0]),
        Shape::Start => [22.0, 22.0],
        Shape::End => [26.0, 26.0],
        Shape::Bar => {
            if across {
                [8.0, 76.0]
            } else {
                [76.0, 8.0]
            }
        }
        Shape::Table => {
            if let Some(data) = &node.uml {
                crate::import::mermaid::class::measure(data, scale)
            } else {
                table_size(&node.rows, scale)
            }
        }
        Shape::Bare => at_least(tw + 12.0, th + 8.0, [20.0, 20.0]),
        Shape::Square => {
            let side = (tw + 36.0).max(th + 26.0).max(88.0).ceil();
            [side, side]
        }
        Shape::Queue => at_least(tw + 54.0, th + 26.0, [104.0, 48.0]),
        Shape::Page | Shape::Document => at_least(tw + 44.0, th + 34.0, [100.0, 62.0]),
        Shape::Cloud => at_least(tw + 76.0, th + 48.0, [132.0, 76.0]),
        Shape::Person => {
            let crowd = (tw * 1.5 + 16.0).max(64.0);
            [crowd.ceil(), (th + 82.0).ceil().max(104.0)]
        }
        Shape::Package => at_least(tw + 48.0, th + 38.0, [108.0, 62.0]),
        Shape::Step => at_least(tw + 72.0, th + 26.0, [116.0, 48.0]),
        Shape::Callout => at_least(tw + 48.0, th + 40.0, [104.0, 58.0]),
    }
}

fn outline_of(shape: Shape) -> Outline {
    match shape {
        Shape::Stadium => Outline::Pill,
        Shape::Circle | Shape::DoubleCircle | Shape::Ellipse | Shape::Start | Shape::End => {
            Outline::Ellipse
        }
        Shape::Diamond => Outline::Diamond,
        _ => Outline::Box,
    }
}

/// The text scale of a hand (matches [`Canvas::scale`]).
pub fn scale_of(hand: Hand) -> f32 {
    if hand == Hand::Clean { 1.0 } else { 1.12 }
}

fn labels_for(graph: &Graph, scale: f32) -> Vec<Option<String>> {
    graph
        .edges
        .iter()
        .map(|e| {
            let label = e.label.as_deref().filter(|l| !l.trim().is_empty())?;
            Some(text::wrap(&text::clip(label, 400), text::SMALL * scale, 190.0).join("\n"))
        })
        .collect()
}

fn input_for(graph: &Graph, scale: f32) -> Input {
    let across = graph.direction.across();
    let labels = labels_for(graph, scale);
    let any_label = labels.iter().any(Option::is_some);
    let tables = graph.nodes.iter().any(|n| n.shape == Shape::Table);
    Input {
        items: graph
            .nodes
            .iter()
            .map(|n| Item {
                size: node_size(n, scale, across),
                cluster: n.cluster.filter(|c| *c < graph.clusters.len()),
                outline: outline_of(n.shape),
            })
            .collect(),
        links: graph
            .edges
            .iter()
            .zip(&labels)
            .map(|(e, label)| {
                let row = |v: usize, row: Option<usize>| {
                    let rows = graph.nodes[v].rows.len();
                    row.filter(|r| *r < rows && across)
                        .map(|r| (r as f32 + 0.5) / rows as f32)
                };
                Link {
                    from: e.from,
                    to: e.to,
                    from_at: row(e.from, e.from_row),
                    to_at: row(e.to, e.to_row),
                    from_cluster: e.from_cluster,
                    to_cluster: e.to_cluster,
                    label: label.as_ref().map(|l| {
                        let [w, h] = text::block(l, text::SMALL * scale, f32::MAX);
                        [w + 8.0, h + 2.0]
                    }),
                    span: e.span.max(1),
                    hidden: e.hidden,
                }
            })
            .collect(),
        groups: graph
            .clusters
            .iter()
            .map(|c| Group {
                parent: c.parent,
                title: if c.title.is_empty() {
                    [0.0, 0.0]
                } else {
                    [text::width(&c.title, 13.0 * scale) + 8.0, 20.0]
                },
            })
            .collect(),
        group_directions: graph.clusters.iter().map(|c| c.direction).collect(),
        direction: graph.direction,
        undirected: graph.undirected,
        gap: if across { 30.0 } else { 40.0 },
        rank_gap: match (across, tables, any_label) {
            (_, true, _) => 84.0,
            (true, ..) => 64.0,
            _ => 56.0,
        },
    }
}

/// Lays a graph out at the default clean text scale, giving each node box and edge route.
pub fn place(graph: &Graph) -> layout::Placed {
    place_at(graph, 1.0)
}

/// Lays a graph out at the given text scale, giving each node box and each edge route.
pub fn place_at(graph: &Graph, scale: f32) -> layout::Placed {
    layout::layout(&input_for(graph, scale))
}

/// The elements drawn for a laid-out graph, with the ids and element ranges of its parts.
pub struct Drawn {
    pub elements: Vec<Element>,
    /// The element id arrows bind to for each graph node.
    pub node_ids: Vec<String>,
    /// The elements made for each graph node, in order.
    pub node_ranges: Vec<(usize, usize)>,
    /// The box element id of each cluster that drew, if any.
    pub cluster_ids: Vec<Option<String>>,
    /// The elements made for each cluster box and its title.
    pub cluster_ranges: Vec<(usize, usize)>,
    /// The elements made for each edge, in order, when it drew.
    pub edge_ranges: Vec<Option<(usize, usize)>>,
    /// The title's elements, when the graph has one.
    pub title_range: Option<(usize, usize)>,
}

/// Draws a laid-out graph. `scale` is `scale_of(hand)`, matching the placement.
pub fn drawn(graph: &Graph, placed: &layout::Placed, hand: Hand) -> Drawn {
    let mut canvas = Canvas::new(hand);
    let scale = canvas.scale();
    let labels = labels_for(graph, scale);

    // Clusters, outermost first.
    let mut cluster_ids: Vec<Option<(String, [f32; 4])>> = vec![None; graph.clusters.len()];
    let mut cluster_ranges: Vec<(usize, usize)> = vec![(0, 0); graph.clusters.len()];
    let mut cluster_element_ids: Vec<Option<String>> = vec![None; graph.clusters.len()];
    let mut order: Vec<usize> = (0..graph.clusters.len()).collect();
    order.sort_by_key(|&c| graph.chain(Some(c)).len());
    for c in order {
        let r = placed.groups[c];
        if r[2] <= 0.0 {
            continue;
        }
        let first = canvas.elements.len();
        let cluster = &graph.clusters[c];
        let parent = cluster
            .parent
            .and_then(|p| cluster_ids[p].as_ref())
            .map(|p| p.0.clone());
        let e = canvas.add("rect", r);
        e.style = Style {
            stroke: colour::CLUSTER.stroke.into(),
            fill: colour::CLUSTER.fill.into(),
            stroke_width: 1.25,
            corner_radius: 14.0,
            ..Style::default()
        };
        apply(&mut e.style, &cluster.paint, false);
        e.parent = parent;
        let id = e.id.clone();
        if !cluster.title.is_empty() {
            let color = cluster.paint.text.clone().unwrap_or_else(|| {
                cluster
                    .paint
                    .fill
                    .as_deref()
                    .map_or("auto", colour::ink_on)
                    .to_owned()
            });
            let t = canvas.text([r[0] + 14.0, r[1] + 9.0], &cluster.title, 13.0, &color);
            if let Some(bold) = cluster.paint.bold {
                t.style.bold = bold;
            }
            t.parent = Some(id.clone());
        }
        cluster_ids[c] = Some((id.clone(), r));
        cluster_element_ids[c] = Some(id);
        cluster_ranges[c] = (first, canvas.elements.len());
    }

    let mut ids = Vec::with_capacity(graph.nodes.len());
    let mut node_ranges = Vec::with_capacity(graph.nodes.len());
    for (node, r) in graph.nodes.iter().zip(&placed.items) {
        let parent = node
            .cluster
            .and_then(|c| cluster_ids.get(c)?.as_ref())
            .map(|p| p.0.clone());
        let first = canvas.elements.len();
        ids.push(draw_node(&mut canvas, node, *r, parent));
        node_ranges.push((first, canvas.elements.len()));
    }
    let mut edge_ranges: Vec<Option<(usize, usize)>> = vec![None; graph.edges.len()];
    for (index, ((edge, label), points)) in graph
        .edges
        .iter()
        .zip(&labels)
        .zip(&placed.routes)
        .enumerate()
    {
        if edge.hidden || points.len() < 2 {
            continue;
        }
        let first = canvas.elements.len();
        let end = |v: usize, row: Option<usize>, cluster: Option<usize>| match cluster
            .and_then(|c| cluster_ids.get(c)?.as_ref())
        {
            Some((id, r)) => (id.clone(), *r, None),
            None => (
                ids[v].clone(),
                placed.items[v],
                row.filter(|r| *r < graph.nodes[v].rows.len()),
            ),
        };
        let (a, b) = (
            end(edge.from, edge.from_row, edge.from_cluster),
            end(edge.to, edge.to_row, edge.to_cluster),
        );
        draw_edge(&mut canvas, edge, label.as_deref(), points, a, b);
        edge_ranges[index] = Some((first, canvas.elements.len()));
    }
    let mut title_range = None;
    if let Some(title) = graph.title.as_deref().filter(|t| !t.is_empty()) {
        let first = canvas.elements.len();
        add_title(&mut canvas, title);
        title_range = Some((first, canvas.elements.len()));
    }
    Drawn {
        elements: canvas.elements,
        node_ids: ids,
        node_ranges,
        cluster_ids: cluster_element_ids,
        cluster_ranges,
        edge_ranges,
        title_range,
    }
}

/// The ordinary elements a laid-out graph is drawn as.
pub fn elements(graph: &Graph, placed: &layout::Placed, hand: Hand) -> Vec<Element> {
    drawn(graph, placed, hand).elements
}

/// Lays a graph out and draws it.
pub fn build(graph: &Graph, hand: Hand) -> Canvas {
    let placed = place_at(graph, Canvas::new(hand).scale());
    let drawn = drawn(graph, &placed, hand);
    Canvas {
        elements: drawn.elements,
        hand,
        warnings: graph.warnings.clone(),
    }
}

type Target = (String, [f32; 4], Option<usize>);

fn draw_edge(
    canvas: &mut Canvas,
    edge: &Edge,
    label: Option<&str>,
    points: &[[f32; 2]],
    a: Target,
    b: Target,
) {
    let reversed_points: Vec<[f32; 2]>;
    let (points, a, b) = if edge.reversed {
        reversed_points = points.iter().rev().copied().collect();
        (reversed_points.as_slice(), b, a)
    } else {
        (points, a, b)
    };
    let e = connect(
        canvas,
        points,
        Some(Bound {
            id: &a.0,
            rect: a.1,
            row: a.2,
        }),
        Some(Bound {
            id: &b.0,
            rect: b.1,
            row: b.2,
        }),
    );
    e.label = label.map(str::to_owned);
    e.style.dash = edge.dash;
    if edge.thick {
        e.style.stroke_width = 3.5;
    }
    heads(&mut e.style, edge.start, edge.end);
    if let Some(relation) = edge.relation {
        let (dash, tail, head, preset_label) = crate::uml::relation::preset(relation);
        e.style.dash = dash;
        e.style.arrow_start = Some(tail.unwrap_or(Arrowhead::None));
        e.style.arrow_end = Some(head.unwrap_or(Arrowhead::None));
        if e.label.as_deref().is_none_or(|text| text.is_empty())
            && let Some(preset) = preset_label
        {
            e.label = Some(preset.to_owned());
        }
        let (start_text, end_text) = if edge.reversed {
            (&edge.to_text, &edge.from_text)
        } else {
            (&edge.from_text, &edge.to_text)
        };
        let clean = |text: &Option<String>| {
            text.as_deref()
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .map(str::to_owned)
        };
        let extras = ConnectorExtras {
            relation: Some(relation),
            start_label: clean(start_text),
            end_label: clean(end_text),
        };
        if !extras.is_empty() {
            e.connector = Some(extras);
        }
    }
    let paint = &edge.paint;
    if let Some(c) = &paint.stroke {
        e.style.stroke = c.clone();
    }
    if let Some(w) = paint.width {
        e.style.stroke_width = w;
    }
    if let Some(d) = paint.dash {
        e.style.dash = d;
    }
    e.style.text_color = paint.text.clone();
    if let Some(bold) = paint.bold {
        e.style.bold = bold;
    }
    // Multiplicities sit beside the line, just off the node. Native UML connectors carry them
    // as end labels on the connector instead.
    if edge.relation.is_some() {
        return;
    }
    let ends = [(&edge.from_text, false), (&edge.to_text, true)];
    for (content, last) in ends {
        let Some(content) = content.as_deref().filter(|t| !t.is_empty()) else {
            continue;
        };
        let (p, q) = if last {
            (points[points.len() - 1], points[points.len() - 2])
        } else {
            (points[0], points[1])
        };
        let (dx, dy) = (q[0] - p[0], q[1] - p[1]);
        let w = text::width(content, text::SMALL * canvas.scale()) + 6.0;
        let at = if dy.abs() >= dx.abs() {
            let y = if dy > 0.0 { p[1] + 8.0 } else { p[1] - 26.0 };
            [p[0] + 8.0, y]
        } else {
            let x = if dx > 0.0 {
                p[0] + 14.0
            } else {
                p[0] - 14.0 - w
            };
            [x, p[1] - 20.0]
        };
        canvas.text(at, content, text::SMALL, "auto");
    }
}

fn apply(style: &mut Style, paint: &Paint, is_table: bool) {
    if let Some(c) = &paint.stroke {
        style.stroke = c.clone();
    }
    if let Some(c) = &paint.fill {
        style.fill = c.clone();
    }
    if !is_table && let Some(c) = &paint.text {
        style.text_color = Some(c.clone());
    }
    if let Some(bold) = paint.bold {
        style.bold = bold;
    }
    if let Some(w) = paint.width {
        style.stroke_width = w;
    }
    if let Some(d) = paint.dash {
        style.dash = d;
    }
}

/// Puts a heading over everything drawn so far.
pub fn add_title(canvas: &mut Canvas, title: &str) {
    let b = extent(&canvas.elements);
    let size = 18.0;
    let w = text::width(title, size * canvas.scale()) + 10.0;
    let x = if b[2] > w {
        b[0]
    } else {
        b[0] + (b[2] - w) / 2.0
    };
    let r = [x, b[1] - 44.0, w, 28.0];
    canvas.text_in(r, title, size, "auto");
}

/// The span along the layout's rank axis (the screen's y for vertical directions, x for
/// horizontal ones) before anything is moved, needed to map screen coordinates back to the
/// router's [across, rank] axes for flipped directions.
pub fn rank_span(graph: &Graph, placed: &layout::Placed) -> f32 {
    let mut span = 0.0_f32;
    for item in &placed.items {
        let edge = if graph.direction.across() {
            item[0] + item[2]
        } else {
            item[1] + item[3]
        };
        span = span.max(edge);
    }
    for route in &placed.routes {
        for p in route {
            span = span.max(if graph.direction.across() { p[0] } else { p[1] });
        }
    }
    span
}

fn screen_to_layout(direction: Direction, p: [f32; 2], span: f32) -> [f32; 2] {
    match direction {
        Direction::Down => p,
        Direction::Up => [p[0], span - p[1]],
        Direction::Right => [p[1], p[0]],
        Direction::Left => [p[1], span - p[0]],
    }
}

fn layout_to_screen(direction: Direction, p: [f32; 2], span: f32) -> [f32; 2] {
    match direction {
        Direction::Down => p,
        Direction::Up => [p[0], span - p[1]],
        Direction::Right => [p[1], p[0]],
        Direction::Left => [span - p[1], p[0]],
    }
}

fn layout_rect(direction: Direction, r: [f32; 4], span: f32) -> [f32; 4] {
    let a = screen_to_layout(direction, [r[0], r[1]], span);
    let b = screen_to_layout(direction, [r[0] + r[2], r[1] + r[3]], span);
    [
        a[0].min(b[0]),
        a[1].min(b[1]),
        a[0].max(b[0]),
        a[1].max(b[1]),
    ]
}

/// Re-routes the edges that touch a moved node, leaving every other route and node as laid out.
/// `placed` already holds the moved node boxes in the same screen coordinates as [`place`].
/// `span` is [`rank_span`] taken before the move.
pub(crate) fn reroute(
    graph: &Graph,
    placed: &mut layout::Placed,
    moved: &std::collections::BTreeSet<usize>,
    span: f32,
    scale: f32,
) {
    reroute_at_scale(graph, placed, moved, span, scale);
}

fn reroute_at_scale(
    graph: &Graph,
    placed: &mut layout::Placed,
    moved: &std::collections::BTreeSet<usize>,
    span: f32,
    scale: f32,
) {
    let direction = graph.direction;
    let rects: Vec<[f32; 4]> = placed
        .items
        .iter()
        .map(|r| layout_rect(direction, *r, span))
        .collect();
    let frames: Vec<[f32; 4]> = placed
        .groups
        .iter()
        .map(|r| layout_rect(direction, *r, span))
        .collect();
    let titles: Vec<[f32; 4]> = Vec::new();
    let mut by_rank: std::collections::BTreeMap<i32, (f32, f32)> =
        std::collections::BTreeMap::new();
    for r in &rects {
        if r[2] <= r[0] || r[3] <= r[1] {
            continue;
        }
        let centre = (r[1] + r[3]) / 2.0;
        let key = (centre * 10.0).round() as i32;
        let entry = by_rank.entry(key).or_insert((r[1], r[3]));
        entry.0 = entry.0.min(r[1]);
        entry.1 = entry.1.max(r[3]);
    }
    let levels: Vec<route::Level> = by_rank
        .into_values()
        .map(|(top, bottom)| route::Level { top, bottom })
        .collect();
    let labels = labels_for(graph, scale);
    let across = direction.across();
    let outline = |v: usize| match (outline_of(graph.nodes[v].shape), across) {
        (Outline::Pill, true) => Outline::Box,
        (o, _) => o,
    };
    let row_at = |v: usize, row: Option<usize>| {
        let rows = graph.nodes[v].rows.len();
        row.filter(|r| *r < rows && across)
            .map(|r| (r as f32 + 0.5) / rows as f32)
    };
    let mut indices = Vec::new();
    let mut jobs = Vec::new();
    for (i, (edge, label)) in graph.edges.iter().zip(&labels).enumerate() {
        if edge.hidden || !(moved.contains(&edge.from) || moved.contains(&edge.to)) {
            continue;
        }
        if edge.from >= graph.nodes.len() || edge.to >= graph.nodes.len() {
            continue;
        }
        let frame = |cluster: Option<usize>| cluster.filter(|c| *c < frames.len());
        jobs.push(route::Job {
            from: route::End {
                item: edge.from,
                outline: outline(edge.from),
                at: row_at(edge.from, edge.from_row),
                frame: frame(edge.from_cluster),
            },
            to: route::End {
                item: edge.to,
                outline: outline(edge.to),
                at: row_at(edge.to, edge.to_row),
                frame: frame(edge.to_cluster),
            },
            label: label.as_ref().map(|l| {
                let [w, h] = text::block(l, text::SMALL * scale, f32::MAX);
                [w + 8.0, h + 2.0]
            }),
            reversed: false,
            columns: Vec::new(),
            hidden: false,
        });
        indices.push(i);
    }
    if jobs.is_empty() {
        return;
    }
    let paths = route::routes(
        &route::Scene {
            rects: &rects,
            frames: &frames,
            titles: &titles,
            levels: &levels,
        },
        &jobs,
    );
    for (index, path) in indices.into_iter().zip(paths) {
        placed.routes[index] = path
            .into_iter()
            .map(|p| layout_to_screen(direction, p, span))
            .collect();
    }
}

/// Replaces an arrow's drawn route and anchors after a moved node has been re-routed.
/// `points` are world coordinates of the graph's natural layout.
pub(crate) fn set_edge_route(
    e: &mut Element,
    points: &[[f32; 2]],
    start_rect: [f32; 4],
    end_rect: [f32; 4],
) {
    if points.len() < 2 {
        return;
    }
    let (r, local) = bounds(points);
    e.x = r[0];
    e.y = r[1];
    e.w = r[2];
    e.h = r[3];
    e.points = local;
    if let Some(b) = e.bindings.as_mut() {
        let plain = points.len() == 2 && b.start_anchor.is_none() && b.end_anchor.is_none();
        if !plain {
            if !matches!(b.start_anchor, Some(Anchor::Row(_) | Anchor::Line(_))) {
                b.start_anchor = Some(fraction(start_rect, points[0]));
            }
            if !matches!(b.end_anchor, Some(Anchor::Row(_) | Anchor::Line(_))) {
                b.end_anchor = Some(fraction(end_rect, points[points.len() - 1]));
            }
        }
    }
}

/// The box around elements, `[x, y, w, h]`.
pub fn extent(elements: &[Element]) -> [f32; 4] {
    let mut b = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
    for e in elements {
        b = [
            b[0].min(e.x),
            b[1].min(e.y),
            b[2].max(e.x + e.w),
            b[3].max(e.y + e.h),
        ];
    }
    if b[0] > b[2] {
        [0.0; 4]
    } else {
        [b[0], b[1], b[2] - b[0], b[3] - b[1]]
    }
}

/// Draws one node and returns the ID arrows bind to.
fn draw_node(canvas: &mut Canvas, node: &Node, r: [f32; 4], parent: Option<String>) -> String {
    let [x, y, w, h] = r;
    let first = canvas.elements.len();
    // A native UML class box draws through the class source element.
    if let Some(data) = &node.uml {
        let mut e = Element::new("uml_class", 0.0, 0.0);
        e.id = fresh();
        e.x = x;
        e.y = y;
        e.w = w;
        e.h = h;
        e.uml_class = Some(data.clone());
        e.label = None;
        e.style.stroke = "auto".into();
        e.style.fill = "auto".into();
        e.style.stroke_width = 1.2;
        e.style.corner_radius = 6.0;
        e.style.text_color = None;
        e.hand = Some(canvas.hand);
        apply(&mut e.style, &node.paint, false);
        crate::uml::class::sync_height(&mut e);
        e.parent = parent;
        let id = e.id.clone();
        canvas.elements.push(e);
        return id;
    }
    // A bundled pack shape (UML states) draws as a shape element with its stencil and ports.
    if let Some((pack, shape_id)) = &node.stencil
        && let Some((version, shape)) = bundled_pack_shape(pack, shape_id)
    {
        let hand = canvas.hand;
        let e = canvas.add("shape", r);
        e.shape = Some(crate::shape::from_pack_shape(pack, &version, &shape));
        e.stencil = Some(StencilRef {
            pack: pack.clone(),
            id: shape_id.clone(),
            version,
        });
        e.ports = crate::icons::ports_from_shape(&shape);
        e.label = (!node.label.trim().is_empty()).then(|| node.label.clone());
        e.style.stroke = "auto".into();
        e.style.fill = "transparent".into();
        e.style.fill_style = FillStyle::None;
        e.style.stroke_width = shape.style.as_ref().map_or(2.0, |style| style.stroke_width);
        e.style.corner_radius = 0.0;
        e.style.font_size = Some(text::SMALL);
        e.style.align = Some(Align::Center);
        e.hand = Some(hand);
        apply(&mut e.style, &node.paint, false);
        if e.style.fill != "transparent" {
            e.style.fill_style = FillStyle::Solid;
        }
        let id = e.id.clone();
        e.parent = parent;
        return id;
    }
    let mut paint = swatch(node);
    let neutral = "#6b7280";
    if matches!(node.shape, Shape::Start | Shape::End | Shape::Bar) {
        paint = Swatch {
            stroke: "#6b7280",
            fill: "#6b7280",
        };
    }
    let label = node.label.as_str();
    let main = match node.shape {
        Shape::Circle | Shape::Ellipse => canvas.shape("ellipse", r, paint, label).id.clone(),
        Shape::DoubleCircle => {
            let id = canvas.shape("ellipse", r, paint, label).id.clone();
            let ring = canvas.shape("ellipse", [x + 6.0, y + 6.0, w - 12.0, h - 12.0], paint, "");
            ring.style.fill = "transparent".into();
            ring.style.stroke_width = 1.5;
            id
        }
        Shape::Diamond => canvas.shape("diamond", r, paint, label).id.clone(),
        Shape::Start => canvas.shape("ellipse", r, paint, "").id.clone(),
        Shape::End => {
            let e = canvas.shape("ellipse", r, paint, "");
            e.style.fill = "transparent".into();
            let id = e.id.clone();
            canvas.shape("ellipse", [x + 6.0, y + 6.0, w - 12.0, h - 12.0], paint, "");
            id
        }
        Shape::Bar => {
            let e = canvas.shape("rect", r, paint, "");
            e.style.corner_radius = 3.0;
            e.id.clone()
        }
        Shape::Note => {
            let e = canvas.shape("sticky", r, colour::STICKY, label);
            e.style.corner_radius = 4.0;
            e.style.stroke_width = 1.25;
            e.id.clone()
        }
        Shape::Table => {
            let e = canvas.add("table", r);
            e.style.stroke = "auto".into();
            e.style.fill = "auto".into();
            // Cells read ink for the fill they sit on; a colour taken from the header fill would
            // stay dark on a dark theme.
            e.style.text_color = None;
            e.style.corner_radius = 8.0;
            e.style.stroke_width = 1.25;
            e.style.align = Some(Align::Left);
            e.style.font_size = Some(13.0);
            e.table = Some(TableData {
                rows: node.rows.clone(),
                header: true,
                row_ids: if node.erd {
                    crate::architecture::new_row_ids(node.rows.len())
                } else {
                    Vec::new()
                },
            });
            e.id.clone()
        }
        Shape::Bare => {
            let e = canvas.text_in(r, label, text::BODY, "auto");
            e.style.align = Some(Align::Center);
            e.id.clone()
        }
        Shape::Person => {
            // A head and shoulders above the label; arrows bind to the figure's box.
            let main = canvas
                .shape(
                    "rect",
                    [x, y + h * 0.15, w, h * 0.85],
                    Swatch {
                        stroke: "transparent",
                        fill: "transparent",
                    },
                    label,
                )
                .id
                .clone();
            let head = (w.min(h * 0.55) * 0.34).max(10.0);
            let head_cy = y + head + 4.0;
            canvas.shape(
                "ellipse",
                [x + w / 2.0 - head, head_cy - head, head * 2.0, head * 2.0],
                paint,
                "",
            );
            let shoulders_top = head_cy + head + 4.0;
            let shoulders_bottom = (y + h - 30.0).max(shoulders_top + 22.0);
            let shoulder_half = (w * 0.34).max(head * 1.5).min(w * 0.46);
            let body = canvas.path(
                "freehand",
                &[
                    [x + w / 2.0 - shoulder_half, shoulders_bottom],
                    [x + w / 2.0 - shoulder_half * 0.82, shoulders_top],
                    [x + w / 2.0, shoulders_top - 5.0],
                    [x + w / 2.0 + shoulder_half * 0.82, shoulders_top],
                    [x + w / 2.0 + shoulder_half, shoulders_bottom],
                ],
                true,
            );
            body.style.stroke = paint.stroke.into();
            body.style.fill = paint.fill.into();
            body.style.stroke_width = 1.75;
            main
        }
        Shape::Rect | Shape::Round | Shape::Stadium | Shape::Subroutine | Shape::Square => {
            let e = canvas.shape("rect", r, paint, label);
            e.style.corner_radius = match node.shape {
                Shape::Rect => 6.0,
                Shape::Square => 2.0,
                Shape::Round => 16.0,
                Shape::Stadium => h / 2.0,
                _ => 3.0,
            };
            let id = e.id.clone();
            if node.shape == Shape::Subroutine {
                for at in [x + 9.0, x + w - 9.0] {
                    let bar = canvas.path("line", &[[at, y], [at, y + h]], false);
                    bar.style.stroke = paint.stroke.into();
                    bar.style.stroke_width = 1.5;
                }
            }
            id
        }
        shape => {
            // An outline behind a clear box that carries the label and the arrows.
            let e = canvas.path("freehand", &polygon(shape, r), true);
            e.style.stroke = paint.stroke.into();
            e.style.fill = paint.fill.into();
            let outline = canvas.elements.len() - 1;
            let e = canvas.shape(
                "rect",
                r,
                Swatch {
                    stroke: "transparent",
                    fill: "transparent",
                },
                label,
            );
            e.style.text_color = None;
            e.style.corner_radius = 0.0;
            e.style.stroke_width = 0.0;
            let id = e.id.clone();
            let style = &mut canvas.elements[outline].style;
            apply(style, &node.paint, false);
            style.text_color = None;
            id
        }
    };
    let count = canvas.elements.len();
    for e in &mut canvas.elements[first..count] {
        if e.id == main {
            e.parent.clone_from(&parent);
            let is_table = e.kind == "table";
            if e.style.stroke != "transparent" {
                apply(&mut e.style, &node.paint, is_table);
            } else if !is_table && let Some(c) = node.paint.text.clone() {
                e.style.text_color = Some(c);
            }
            if !is_table && let Some(bold) = node.paint.bold {
                e.style.bold = bold;
            }
        } else {
            e.parent = Some(main.clone());
            if node.paint.stroke.is_some() && e.style.stroke != "transparent" {
                e.style
                    .stroke
                    .clone_from(node.paint.stroke.as_ref().unwrap_or(&neutral.to_owned()));
            }
        }
    }
    main
}

/// Outlines that are not a basic shape, as one pen stroke.
fn polygon(shape: Shape, [x, y, w, h]: [f32; 4]) -> Vec<[f32; 2]> {
    let lean = (h * 0.4).min(w * 0.2).min(22.0);
    let local: Vec<[f32; 2]> = match shape {
        Shape::Hexagon => {
            let q = (h * 0.45).min(w * 0.22);
            vec![
                [q, 0.0],
                [w - q, 0.0],
                [w, h / 2.0],
                [w - q, h],
                [q, h],
                [0.0, h / 2.0],
                [q, 0.0],
            ]
        }
        Shape::LeanRight => vec![[lean, 0.0], [w, 0.0], [w - lean, h], [0.0, h], [lean, 0.0]],
        Shape::LeanLeft => vec![[0.0, 0.0], [w - lean, 0.0], [w, h], [lean, h], [0.0, 0.0]],
        Shape::Trapezoid => vec![[lean, 0.0], [w - lean, 0.0], [w, h], [0.0, h], [lean, 0.0]],
        Shape::TrapezoidAlt => vec![[0.0, 0.0], [w, 0.0], [w - lean, h], [lean, h], [0.0, 0.0]],
        Shape::Flag => {
            vec![
                [0.0, 0.0],
                [w, 0.0],
                [w, h],
                [0.0, h],
                [lean, h / 2.0],
                [0.0, 0.0],
            ]
        }
        Shape::Cylinder => {
            let cap = 9.0f32.min(h / 5.0);
            let arc = |from: f32, to: f32, cy: f32| {
                (0..=12).map(move |i| {
                    let t = from + (to - from) * i as f32 / 12.0;
                    [w / 2.0 + w / 2.0 * t.cos(), cy + cap * t.sin()]
                })
            };
            use std::f32::consts::{PI, TAU};
            // Front lip, back rim, right side, bottom, left side, front lip again.
            let mut p: Vec<[f32; 2]> = arc(0.0, PI, cap).collect();
            p.extend(arc(PI, TAU, cap));
            p.extend(arc(0.0, PI, h - cap));
            p.extend(arc(PI, 0.0, cap));
            p
        }
        Shape::Queue => {
            // A box whose right end is a semicircle.
            let r = (h / 2.0).min(w * 0.28);
            let straight = (w - r).max(0.0);
            let mut p = vec![[0.0, 0.0], [straight, 0.0]];
            for i in 1..=10 {
                let t = -std::f32::consts::FRAC_PI_2 + std::f32::consts::PI * i as f32 / 10.0;
                p.push([
                    straight + r * t.cos().max(0.0),
                    h / 2.0 + (h / 2.0) * t.sin(),
                ]);
            }
            p.push([straight, h]);
            p.push([0.0, h]);
            p.push([0.0, 0.0]);
            p
        }
        Shape::Page => {
            let fold = (w * 0.22).min(h * 0.28).min(22.0);
            vec![
                [0.0, 0.0],
                [w - fold, 0.0],
                [w, fold],
                [w, h],
                [0.0, h],
                [0.0, 0.0],
            ]
        }
        Shape::Document => {
            let wave = (h * 0.12).min(12.0);
            let mut p = vec![[0.0, 0.0], [w, 0.0], [w, h - wave]];
            for i in 1..=12 {
                let t = i as f32 / 12.0;
                let x = w * (1.0 - t);
                let y = h - wave + (t * std::f32::consts::TAU).sin() * wave * 0.7;
                p.push([x, y]);
            }
            p.push([0.0, h - wave]);
            p.push([0.0, 0.0]);
            p
        }
        Shape::Cloud => {
            let cx = w / 2.0;
            let cy = h / 2.0;
            let mut p = Vec::new();
            for i in 0..=36 {
                let a = std::f32::consts::TAU * i as f32 / 36.0;
                let ripple = 1.0 + 0.1 * (a * 6.0).sin() + 0.05 * (a * 3.0).cos();
                p.push([
                    cx + cx * 0.92 * ripple * a.cos(),
                    cy + cy * 0.86 * ripple * a.sin(),
                ]);
            }
            p
        }
        Shape::Package => {
            let tab_w = (w * 0.42).min(w);
            let tab_h = (h * 0.2).min(18.0);
            vec![
                [0.0, 0.0],
                [tab_w, 0.0],
                [tab_w + tab_h * 0.6, tab_h],
                [w, tab_h],
                [w, h],
                [0.0, h],
                [0.0, 0.0],
            ]
        }
        Shape::Step => {
            let lx = (h * 0.25).min(w * 0.14).min(18.0);
            vec![
                [0.0, 0.0],
                [w - lx, 0.0],
                [w, h / 2.0],
                [w - lx, h],
                [0.0, h],
                [lx, h / 2.0],
                [0.0, 0.0],
            ]
        }
        Shape::Callout => {
            let tail = (h * 0.18).min(12.0);
            let body = h - tail;
            vec![
                [0.0, 0.0],
                [w, 0.0],
                [w, body],
                [w * 0.3, body],
                [w * 0.12, h],
                [w * 0.18, body],
                [0.0, body],
                [0.0, 0.0],
            ]
        }
        _ => vec![[0.0, 0.0], [w, 0.0], [w, h], [0.0, h], [0.0, 0.0]],
    };
    local.into_iter().map(|p| [p[0] + x, p[1] + y]).collect()
}

/// A small label in a type that does not change with the hand.
pub fn mono(e: &mut Element) {
    e.style.font = Some(Font::Mono);
}

/// The point where an arrow's label is drawn.
pub fn label_point(points: &[[f32; 2]]) -> [f32; 2] {
    route::middle(points)
}

pub fn dashed(style: &mut Style) {
    style.dash = Dash::Dashed;
}
