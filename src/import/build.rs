//! Turns a laid-out graph into elements with bound arrows.
use super::colour::{self, Swatch};
use super::graph::{Edge, Graph, Node, Paint, Role, Shape};
use super::layout::{self, Group, Input, Item, Link};
use super::route::{self, Outline};
use super::text;
use crate::scene::{
    Align, Anchor, Arrowhead, Bindings, Brush, Dash, Element, Font, Hand, Route, Style, TableData,
};

/// Table geometry the renderer is expected to share: equal rows, columns sized to their content.
pub const ROW: f32 = 28.0;
pub const CELL_PAD: f32 = 12.0;
/// The widest a cell is drawn before its text is cut.
const CELL_MAX: f32 = 280.0;

pub fn fresh() -> String {
    format!("el_{}", uuid::Uuid::new_v4().simple())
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
        e.style.text_color = Some(colour::ink_on(swatch.fill).into());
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
        Shape::Note => Some(Role::Note),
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
        Shape::Table => table_size(&node.rows, scale),
        Shape::Bare => at_least(tw + 12.0, th + 8.0, [20.0, 20.0]),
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

/// Lays a graph out and draws it.
pub fn build(graph: &Graph, hand: Hand) -> Canvas {
    let mut canvas = Canvas::new(hand);
    canvas.warnings = graph.warnings.clone();
    let scale = canvas.scale();
    let across = graph.direction.across();
    let labels: Vec<Option<String>> = graph
        .edges
        .iter()
        .map(|e| {
            let label = e.label.as_deref().filter(|l| !l.trim().is_empty())?;
            Some(text::wrap(&text::clip(label, 400), text::SMALL * scale, 190.0).join("\n"))
        })
        .collect();
    let any_label = labels.iter().any(Option::is_some);
    let tables = graph.nodes.iter().any(|n| n.shape == Shape::Table);
    let input = Input {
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
        direction: graph.direction,
        undirected: graph.undirected,
        gap: if across { 30.0 } else { 40.0 },
        rank_gap: match (across, tables, any_label) {
            (_, true, _) => 84.0,
            (true, ..) => 64.0,
            _ => 56.0,
        },
    };
    let placed = layout::layout(&input);

    // Clusters, outermost first.
    let mut cluster_ids: Vec<Option<(String, [f32; 4])>> = vec![None; graph.clusters.len()];
    let mut order: Vec<usize> = (0..graph.clusters.len()).collect();
    order.sort_by_key(|&c| graph.chain(Some(c)).len());
    for c in order {
        let r = placed.groups[c];
        if r[2] <= 0.0 {
            continue;
        }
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
        apply(&mut e.style, &cluster.paint);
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
            t.parent = Some(id.clone());
        }
        cluster_ids[c] = Some((id, r));
    }

    let mut ids = Vec::with_capacity(graph.nodes.len());
    for (node, r) in graph.nodes.iter().zip(&placed.items) {
        let parent = node
            .cluster
            .and_then(|c| cluster_ids.get(c)?.as_ref())
            .map(|p| p.0.clone());
        ids.push(draw_node(&mut canvas, node, *r, parent));
    }
    for ((edge, label), points) in graph.edges.iter().zip(&labels).zip(&placed.routes) {
        if edge.hidden || points.len() < 2 {
            continue;
        }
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
    }
    if let Some(title) = graph.title.as_deref().filter(|t| !t.is_empty()) {
        add_title(&mut canvas, title);
    }
    canvas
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
    // Multiplicities sit beside the line, just off the node.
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

fn apply(style: &mut Style, paint: &Paint) {
    if let Some(c) = &paint.stroke {
        style.stroke = c.clone();
    }
    if let Some(c) = &paint.fill {
        style.fill = c.clone();
        style.text_color = Some(colour::ink_on(c).into());
    }
    if let Some(c) = &paint.text {
        style.text_color = Some(c.clone());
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
    let mut paint = swatch(node);
    let [x, y, w, h] = r;
    let first = canvas.elements.len();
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
            let e = canvas.shape("sticky", r, colour::YELLOW, label);
            e.style.corner_radius = 4.0;
            e.style.stroke_width = 1.25;
            e.id.clone()
        }
        Shape::Table => {
            let e = canvas.shape("table", r, paint, "");
            // Cells read ink for the fill they sit on; a colour taken from the header fill would
            // stay dark on a dark theme.
            e.style.text_color = None;
            e.style.corner_radius = 8.0;
            e.style.stroke_width = 1.5;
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
        Shape::Rect | Shape::Round | Shape::Stadium | Shape::Subroutine => {
            let e = canvas.shape("rect", r, paint, label);
            e.style.corner_radius = match node.shape {
                Shape::Rect => 6.0,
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
            e.style.text_color = Some(colour::ink_on(paint.fill).into());
            e.style.corner_radius = 0.0;
            e.style.stroke_width = 0.0;
            let id = e.id.clone();
            let style = &mut canvas.elements[outline].style;
            apply(style, &node.paint);
            style.text_color = None;
            id
        }
    };
    let count = canvas.elements.len();
    for e in &mut canvas.elements[first..count] {
        if e.id == main {
            e.parent.clone_from(&parent);
            if e.style.stroke != "transparent" {
                apply(&mut e.style, &node.paint);
            } else if let Some(c) = node.paint.text.clone().or(node
                .paint
                .fill
                .as_deref()
                .map(|f| colour::ink_on(f).into()))
            {
                e.style.text_color = Some(c);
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
