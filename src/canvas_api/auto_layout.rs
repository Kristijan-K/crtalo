//! Deterministic native auto-layout: hierarchical flow, left-to-right dependency graphs
//! (cycles included), trees and mind maps, radial rings, swimlane-aware processes, ERD
//! layering, sequences, grids and masonry, plus obstacle-avoiding orthogonal connector
//! routing. The same nodes and edges always give the same positions: no model, no
//! randomness, and ties break by input (document) order.
//!
//! Two layers live here. The pure layer ([layout_nodes], [route_orthogonal],
//! [avoid_collisions], [layered_ranks]) works on plain node sizes and edges and is what
//! later UI and script builders should call (layout.graph/flow/tree and friends).
//! The document layer ([layout_document]) adapts a [Document]: it respects locked and
//! rotated elements, lane/frame parents, element groups and connector bindings, moves
//! only elements it is given, and reroutes bound connectors around boxes. Elements stay
//! editable shapes; nothing is flattened into a picture.
//!
//! The MCP tool built on this module is documented in docs/features/layout.md.

use super::args::{Object, Problems};
use super::containment::ContainmentTree;
use super::draw::receipt;
use super::tidy::ids_in;
use super::{Draft, Host, Outcome, Profile, ToolResult, review};
use crate::scene::{Document, Element, LaneOrientation, Route};
use serde_json::{Value, json};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap, HashMap};

mod smart_grid;

/// A point in world units.
pub type Point = [f32; 2];
/// A rectangle as [x, y, w, h] in world units.
pub type Rect = [f32; 4];

/// Padding inside a lane or frame around its laid-out content.
const CONTAINER_PAD: f32 = 20.0;
/// Extra room at the head of a lane for its title.
const LANE_HEAD: f32 = 16.0;
/// Clearance kept between a routed connector and the boxes it avoids.
const ROUTE_CLEARANCE: f32 = 10.0;

/// Which deterministic engine lays the nodes out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LayoutKind {
    /// Pick from the drawing: lanes, ERD tables, edges (tree/chain/graph) or a grid.
    #[default]
    Auto,
    /// Hierarchical layered flow: predecessors in earlier ranks than successors.
    Flow,
    /// Dependency graph laid left to right by longest-path ranks (the LR default).
    Graph,
    /// A tidy rooted tree or forest (an org chart when drawn top-down).
    Tree,
    /// One root in the centre with branch subtrees balanced to its left and right.
    MindMap,
    /// Concentric rings around a centre node, by breadth-first distance.
    Radial,
    /// Nodes grouped by swimlane, laid along each lane in rank order.
    Swimlane,
    /// Entity-relationship layering: left-to-right ranks, hubs first, single-parent
    /// tables aligned with their parent.
    Erd,
    /// Participants in one horizontal row, message connectors between them.
    Sequence,
    /// Row-major grid in equal cells.
    Grid,
    /// Masonry columns: each node joins the currently shortest column.
    Masonry,
}

impl LayoutKind {
    pub const NAMES: &[&str] = &[
        "auto", "flow", "graph", "tree", "mindmap", "radial", "swimlane", "erd", "sequence",
        "grid", "masonry",
    ];

    pub fn name(self) -> &'static str {
        match self {
            LayoutKind::Auto => "auto",
            LayoutKind::Flow => "flow",
            LayoutKind::Graph => "graph",
            LayoutKind::Tree => "tree",
            LayoutKind::MindMap => "mindmap",
            LayoutKind::Radial => "radial",
            LayoutKind::Swimlane => "swimlane",
            LayoutKind::Erd => "erd",
            LayoutKind::Sequence => "sequence",
            LayoutKind::Grid => "grid",
            LayoutKind::Masonry => "masonry",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|k| k.name() == text)
    }

    pub const ALL: &[LayoutKind] = &[
        LayoutKind::Auto,
        LayoutKind::Flow,
        LayoutKind::Graph,
        LayoutKind::Tree,
        LayoutKind::MindMap,
        LayoutKind::Radial,
        LayoutKind::Swimlane,
        LayoutKind::Erd,
        LayoutKind::Sequence,
        LayoutKind::Grid,
        LayoutKind::Masonry,
    ];
}

/// The direction ranks progress in. "tb" is the default for flow, trees and sequences.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Direction {
    /// Ranks run top to bottom.
    #[default]
    TopDown,
    /// Ranks run left to right.
    LeftRight,
    /// Ranks run right to left.
    RightLeft,
    /// Ranks run bottom to top.
    BottomUp,
}

impl Direction {
    pub const NAMES: &[&str] = &["tb", "lr", "rl", "bt"];

    pub fn name(self) -> &'static str {
        match self {
            Direction::TopDown => "tb",
            Direction::LeftRight => "lr",
            Direction::RightLeft => "rl",
            Direction::BottomUp => "bt",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "tb" => Some(Direction::TopDown),
            "lr" => Some(Direction::LeftRight),
            "rl" => Some(Direction::RightLeft),
            "bt" => Some(Direction::BottomUp),
            _ => None,
        }
    }

    /// Whether ranks progress along x rather than y.
    fn horizontal(self) -> bool {
        matches!(self, Direction::LeftRight | Direction::RightLeft)
    }

    /// Whether ranks progress in the negative axis direction.
    fn mirrored(self) -> bool {
        matches!(self, Direction::RightLeft | Direction::BottomUp)
    }
}

/// Options for one layout. The defaults are the plain reading: automatic kind, kind
/// direction, a 48-unit gap, free size, top-left at the origin.
#[derive(Clone, Debug, PartialEq)]
pub struct LayoutOptions {
    pub kind: LayoutKind,
    /// None picks the kind default: graph and ERD go left-to-right, the rest top-down,
    /// swimlanes follow their lane orientation.
    pub direction: Option<Direction>,
    pub h_gap: f32,
    pub v_gap: f32,
    /// Grid and masonry column count. None derives it from width, then from the count.
    pub columns: Option<usize>,
    /// Top-left of the laid-out bounds. None anchors at the existing bounds (documents)
    /// or at (0, 0) for plain node lists.
    pub origin: Option<Point>,
    /// Target width, used to derive grid/masonry columns. None means unbounded.
    pub width: Option<f32>,
    /// The node a tree, mind map, radial or sequence layout centres on.
    pub root: Option<String>,
    /// Lane order for swimlanes. Unlisted lanes follow in first-appearance order.
    pub lane_order: Vec<String>,
    /// Document layouts only: reroute bound connectors orthogonally around boxes.
    pub route_connectors: bool,
}

impl Default for LayoutOptions {
    fn default() -> Self {
        Self {
            kind: LayoutKind::Auto,
            direction: None,
            h_gap: 48.0,
            v_gap: 48.0,
            columns: None,
            origin: None,
            width: None,
            root: None,
            lane_order: Vec::new(),
            route_connectors: true,
        }
    }
}

impl LayoutOptions {
    /// The direction this layout uses, resolving the kind default.
    pub fn resolved_direction(&self, kind: LayoutKind) -> Direction {
        if let Some(d) = self.direction {
            return d;
        }
        match kind {
            LayoutKind::Graph | LayoutKind::Erd | LayoutKind::Sequence => Direction::LeftRight,
            _ => Direction::TopDown,
        }
    }

    fn gap_along(&self, horizontal: bool) -> f32 {
        if horizontal { self.h_gap } else { self.v_gap }
    }

    fn gap_across(&self, horizontal: bool) -> f32 {
        if horizontal { self.v_gap } else { self.h_gap }
    }
}

/// One node for the pure engines: an id, its size, an optional swimlane, and an
/// optional fixed top-left it must keep (locked nodes pass theirs).
#[derive(Clone, Debug, PartialEq)]
pub struct NodeSpec {
    pub id: String,
    pub size: [f32; 2],
    pub lane: Option<String>,
    pub fixed: Option<Point>,
}

impl NodeSpec {
    pub fn new(id: impl Into<String>, w: f32, h: f32) -> Self {
        Self {
            id: id.into(),
            size: [w.max(0.0), h.max(0.0)],
            lane: None,
            fixed: None,
        }
    }

    pub fn in_lane(id: impl Into<String>, w: f32, h: f32, lane: impl Into<String>) -> Self {
        Self {
            lane: Some(lane.into()),
            ..Self::new(id, w, h)
        }
    }

    pub fn fixed_at(id: impl Into<String>, w: f32, h: f32, at: Point) -> Self {
        Self {
            fixed: Some(at),
            ..Self::new(id, w, h)
        }
    }
}

/// One directed edge between nodes, by id.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct EdgeSpec {
    pub from: String,
    pub to: String,
}

impl EdgeSpec {
    pub fn new(from: impl Into<String>, to: impl Into<String>) -> Self {
        Self {
            from: from.into(),
            to: to.into(),
        }
    }
}

/// Where a node ended up, and the rank it was laid in (0 for unranked engines).
#[derive(Clone, Debug, PartialEq)]
pub struct Placed {
    pub id: String,
    pub at: Point,
    pub rank: usize,
}

/// The result of a pure layout: every node placed once, in input order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LayoutResult {
    pub placed: Vec<Placed>,
    /// Union of the placed rects as [x, y, w, h]. The zero rect for no nodes.
    pub bounds: Rect,
    /// Edges that run against the rank direction (cycle closers and self-loops).
    pub back_edges: Vec<EdgeSpec>,
    /// Human-readable notes: cycles, unreachable radial nodes, bad edges.
    pub warnings: Vec<String>,
}

impl LayoutResult {
    pub fn position(&self, id: &str) -> Option<Point> {
        self.placed.iter().find(|p| p.id == id).map(|p| p.at)
    }

    pub fn at(&self, id: &str) -> Point {
        self.position(id).unwrap_or([0.0, 0.0])
    }
}

fn rects_overlap(a: Rect, b: Rect) -> bool {
    (a[0] + a[2]).min(b[0] + b[2]) - a[0].max(b[0]) > 0.01
        && (a[1] + a[3]).min(b[1] + b[3]) - a[1].max(b[1]) > 0.01
}

fn union_rects(rects: &[Rect]) -> Rect {
    let mut out: Option<Rect> = None;
    for r in rects {
        out = Some(match out {
            None => *r,
            Some(a) => {
                let x = a[0].min(r[0]);
                let y = a[1].min(r[1]);
                [
                    x,
                    y,
                    (a[0] + a[2]).max(r[0] + r[2]) - x,
                    (a[1] + a[3]).max(r[1] + r[3]) - y,
                ]
            }
        });
    }
    out.unwrap_or([0.0, 0.0, 0.0, 0.0])
}

/// Resolves overlaps deterministically: in the order given, each rect that overlaps an
/// obstacle or an already placed rect is pushed straight down below the deepest
/// overlapping rect, plus push_gap, repeating until it is clear. Rects never move left
/// or up, so a clean layout comes back unchanged. This is the collision pass later UI
/// and script builders can call directly as avoidCollisions.
pub fn avoid_collisions(rects: &[Rect], obstacles: &[Rect], push_gap: f32) -> Vec<Rect> {
    let mut taken: Vec<Rect> = obstacles.to_vec();
    let mut out = Vec::with_capacity(rects.len());
    for rect in rects {
        let mut next = *rect;
        for _ in 0..10_000 {
            let deepest = taken
                .iter()
                .filter(|o| rects_overlap(next, **o))
                .map(|o| o[1] + o[3])
                .reduce(f32::max);
            match deepest {
                Some(bottom) => next[1] = bottom + push_gap.max(0.0),
                None => break,
            }
        }
        taken.push(next);
        out.push(next);
    }
    out
}

/// Longest-path ranks for a directed graph, returned as groups of node indices in
/// rank order plus the back edges (edges whose target rank is not after the source).
/// Cycles are broken deterministically: when no node is ready, the earliest remaining
/// node in input order is placed next, and the edges that then run backwards are
/// reported instead of looping. Self-loops are back edges and never rank.
pub fn layered_ranks(nodes: &[NodeSpec], edges: &[EdgeSpec]) -> (Vec<Vec<usize>>, Vec<EdgeSpec>) {
    let ranks = layered_rank_of(nodes, edges);
    (ranks.groups, ranks.back_edges)
}

struct Ranked {
    groups: Vec<Vec<usize>>,
    rank_of: Vec<usize>,
    back_edges: Vec<EdgeSpec>,
}

fn index_of(nodes: &[NodeSpec]) -> BTreeMap<String, usize> {
    let mut map = BTreeMap::new();
    for (i, n) in nodes.iter().enumerate() {
        map.entry(n.id.clone()).or_insert(i);
    }
    map
}

/// Unique index edges (known ends, no duplicates), preserving input order.
fn index_edges(nodes: &[NodeSpec], edges: &[EdgeSpec]) -> Vec<(usize, usize)> {
    let map = index_of(nodes);
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for e in edges {
        if let (Some(&a), Some(&b)) = (map.get(&e.from), map.get(&e.to))
            && seen.insert((a, b))
        {
            out.push((a, b));
        }
    }
    out
}

fn layered_rank_of(nodes: &[NodeSpec], edges: &[EdgeSpec]) -> Ranked {
    let es = index_edges(nodes, edges);
    let n = nodes.len();
    let mut preds: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut succs: Vec<Vec<usize>> = vec![Vec::new(); n];
    for (a, b) in &es {
        if a != b {
            preds[*b].push(*a);
            succs[*a].push(*b);
        }
    }
    let mut remaining: Vec<usize> = preds.iter().map(|p| p.len()).collect();
    let mut ready: BTreeSet<usize> = (0..n).filter(|&i| remaining[i] == 0).collect();
    let mut rank: Vec<Option<usize>> = vec![None; n];
    while rank.iter().any(Option::is_none) {
        let i = match ready.iter().next() {
            Some(&i) => {
                ready.remove(&i);
                i
            }
            None => (0..n)
                .find(|&i| rank[i].is_none())
                .expect("an unranked node remains"),
        };
        let r = preds[i]
            .iter()
            .filter_map(|&p| rank[p])
            .max()
            .map_or(0, |m| m + 1);
        rank[i] = Some(r);
        for &s in &succs[i] {
            remaining[s] = remaining[s].saturating_sub(1);
            if remaining[s] == 0 && rank[s].is_none() {
                ready.insert(s);
            }
        }
    }
    let rank_of: Vec<usize> = rank.into_iter().map(Option::unwrap_or_default).collect();
    let mut levels: Vec<usize> = rank_of.clone();
    levels.sort_unstable();
    levels.dedup();
    let groups: Vec<Vec<usize>> = levels
        .iter()
        .map(|&lv| (0..n).filter(|&i| rank_of[i] == lv).collect::<Vec<usize>>())
        .collect();
    let mut remap = vec![0; n];
    for (gi, g) in groups.iter().enumerate() {
        for &i in g {
            remap[i] = gi;
        }
    }
    let back_edges = es
        .iter()
        .filter(|&&(a, b)| a == b || remap[b] <= remap[a])
        .map(|&(a, b)| EdgeSpec {
            from: nodes[a].id.clone(),
            to: nodes[b].id.clone(),
        })
        .collect();
    Ranked {
        groups,
        rank_of: remap,
        back_edges,
    }
}

/// Maps a (along, across) position back to (x, y) for a node of the given size.
fn uv_to_xy(uv: Point, size: [f32; 2], dir: Direction, total_u: f32) -> Point {
    let u_size = if dir.horizontal() { size[0] } else { size[1] };
    let u = if dir.mirrored() {
        total_u - (uv[0] + u_size)
    } else {
        uv[0]
    };
    if dir.horizontal() {
        [u, uv[1]]
    } else {
        [uv[1], u]
    }
}

/// Layered layout in (along, across) space, centred per rank. Returns positions in
/// (x, y) after applying the direction, plus the rank each node got.
fn layered_positions(
    nodes: &[NodeSpec],
    edges: &[EdgeSpec],
    opts: &LayoutOptions,
    dir: Direction,
    hub_first: bool,
    align_single_pred: bool,
) -> (Vec<Point>, Vec<usize>, Vec<EdgeSpec>) {
    let ranked = layered_rank_of(nodes, edges);
    let es = index_edges(nodes, edges);
    let horizontal = dir.horizontal();
    let along_gap = opts.gap_along(horizontal);
    let across_gap = opts.gap_across(horizontal);
    let u_size = |i: usize| {
        if horizontal {
            nodes[i].size[0]
        } else {
            nodes[i].size[1]
        }
    };
    let v_size = |i: usize| {
        if horizontal {
            nodes[i].size[1]
        } else {
            nodes[i].size[0]
        }
    };
    let mut groups = ranked.groups.clone();
    if hub_first {
        for g in &mut groups {
            g.sort_by(|&a, &b| {
                let deg = |i: usize| es.iter().filter(|&&(x, y)| x == i || y == i).count();
                deg(b).cmp(&deg(a)).then(a.cmp(&b))
            });
        }
    }
    // Barycentre sweeps: order each rank by where its neighbours sit in the next rank.
    for _ in 0..2 {
        for gi in 1..groups.len() {
            let prev = groups[gi - 1].clone();
            let mut keyed: Vec<(f32, usize)> = groups[gi]
                .iter()
                .map(|&i| {
                    let ps: Vec<usize> = es
                        .iter()
                        .filter(|&&(a, b)| b == i && prev.contains(&a))
                        .map(|&(a, _)| prev.iter().position(|&x| x == a).unwrap_or(0))
                        .collect();
                    let bary = if ps.is_empty() {
                        f32::MAX
                    } else {
                        ps.iter().sum::<usize>() as f32 / ps.len() as f32
                    };
                    (bary, i)
                })
                .collect();
            keyed.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            groups[gi] = keyed.into_iter().map(|(_, i)| i).collect();
        }
        for gi in (0..groups.len().saturating_sub(1)).rev() {
            let next = groups[gi + 1].clone();
            let mut keyed: Vec<(f32, usize)> = groups[gi]
                .iter()
                .map(|&i| {
                    let ss: Vec<usize> = es
                        .iter()
                        .filter(|&&(a, b)| a == i && next.contains(&b))
                        .map(|&(_, b)| next.iter().position(|&x| x == b).unwrap_or(0))
                        .collect();
                    let bary = if ss.is_empty() {
                        f32::MAX
                    } else {
                        ss.iter().sum::<usize>() as f32 / ss.len() as f32
                    };
                    (bary, i)
                })
                .collect();
            keyed.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            groups[gi] = keyed.into_iter().map(|(_, i)| i).collect();
        }
    }
    let max_across: f32 = groups
        .iter()
        .map(|g| {
            g.iter().map(|&i| v_size(i)).sum::<f32>()
                + across_gap * g.len().saturating_sub(1) as f32
        })
        .fold(0.0_f32, f32::max);
    let mut uv = vec![[0.0_f32, 0.0]; nodes.len()];
    let mut u_cursor = 0.0_f32;
    for g in &groups {
        let rank_u: f32 = g.iter().map(|&i| u_size(i)).fold(0.0_f32, f32::max);
        let rank_v: f32 = g.iter().map(|&i| v_size(i)).sum::<f32>()
            + across_gap * g.len().saturating_sub(1) as f32;
        let mut v_cursor = (max_across - rank_v) / 2.0;
        for &i in g {
            uv[i] = [u_cursor, v_cursor];
            v_cursor += v_size(i) + across_gap;
        }
        u_cursor += rank_u + along_gap;
    }
    if align_single_pred {
        for g in &groups {
            for &i in g {
                let ps: Vec<usize> = es
                    .iter()
                    .filter(|&&(a, b)| b == i && a != b)
                    .map(|&(a, _)| a)
                    .collect();
                if ps.len() == 1 {
                    let p = ps[0];
                    uv[i][1] = uv[p][1] + (v_size(p) - v_size(i)) / 2.0;
                }
            }
        }
    }
    let total_u = if groups.is_empty() {
        0.0
    } else {
        u_cursor - along_gap
    };
    let xy = (0..nodes.len())
        .map(|i| uv_to_xy(uv[i], nodes[i].size, dir, total_u))
        .collect();
    (xy, ranked.rank_of, ranked.back_edges)
}

/// Chooses columns for grid-like engines from the options.
fn grid_columns(count: usize, nodes: &[NodeSpec], opts: &LayoutOptions) -> usize {
    if count == 0 {
        return 1;
    }
    if let Some(c) = opts.columns {
        return c.clamp(1, count.max(1));
    }
    if let Some(width) = opts.width {
        let avg_w: f32 = nodes.iter().map(|n| n.size[0]).sum::<f32>() / count.max(1) as f32;
        let cols = ((width + opts.h_gap) / (avg_w + opts.h_gap).max(1.0)).floor() as usize;
        return cols.clamp(1, count.max(1));
    }
    (count as f32).sqrt().ceil() as usize
}

fn grid_positions(nodes: &[NodeSpec], opts: &LayoutOptions) -> Vec<Point> {
    let origin = opts.origin.unwrap_or([0.0, 0.0]);
    let cols = grid_columns(nodes.len(), nodes, opts);
    let rows = nodes.chunks(cols.max(1)).count();
    let mut col_w = vec![0.0_f32; cols];
    let mut row_h = vec![0.0_f32; rows];
    for (i, n) in nodes.iter().enumerate() {
        col_w[i % cols] = col_w[i % cols].max(n.size[0]);
        row_h[i / cols] = row_h[i / cols].max(n.size[1]);
    }
    let mut col_x = vec![0.0_f32; cols];
    let mut row_y = vec![0.0_f32; rows];
    for c in 1..cols {
        col_x[c] = col_x[c - 1] + col_w[c - 1] + opts.h_gap;
    }
    for r in 1..rows {
        row_y[r] = row_y[r - 1] + row_h[r - 1] + opts.v_gap;
    }
    nodes
        .iter()
        .enumerate()
        .map(|(i, n)| {
            [
                origin[0] + col_x[i % cols] + (col_w[i % cols] - n.size[0]) / 2.0,
                origin[1] + row_y[i / cols] + (row_h[i / cols] - n.size[1]) / 2.0,
            ]
        })
        .collect()
}

fn masonry_positions(nodes: &[NodeSpec], opts: &LayoutOptions) -> Vec<Point> {
    let origin = opts.origin.unwrap_or([0.0, 0.0]);
    let cols = grid_columns(nodes.len(), nodes, opts).max(1);
    let mut col_h = vec![0.0_f32; cols];
    let mut col_of = vec![0usize; nodes.len()];
    for (i, n) in nodes.iter().enumerate() {
        let c = (0..cols)
            .min_by(|&a, &b| col_h[a].total_cmp(&col_h[b]).then(a.cmp(&b)))
            .unwrap_or(0);
        col_of[i] = c;
        col_h[c] += n.size[1] + opts.v_gap;
    }
    let mut col_w = vec![0.0_f32; cols];
    for (i, n) in nodes.iter().enumerate() {
        col_w[col_of[i]] = col_w[col_of[i]].max(n.size[0]);
    }
    let mut col_x = vec![0.0_f32; cols];
    for c in 1..cols {
        col_x[c] = col_x[c - 1] + col_w[c - 1] + opts.h_gap;
    }
    let mut cursor = vec![origin[1]; cols];
    nodes
        .iter()
        .enumerate()
        .map(|(i, n)| {
            let c = col_of[i];
            let at = [
                origin[0] + col_x[c] + (col_w[c] - n.size[0]) / 2.0,
                cursor[c],
            ];
            cursor[c] += n.size[1] + opts.v_gap;
            at
        })
        .collect()
}

fn sequence_positions(nodes: &[NodeSpec], opts: &LayoutOptions, dir: Direction) -> Vec<Point> {
    let origin = opts.origin.unwrap_or([0.0, 0.0]);
    let mut order: Vec<usize> = (0..nodes.len()).collect();
    order.sort_by_key(|&i| {
        let tall = nodes[i].size[1] > nodes[i].size[0] * 2.0;
        (!tall, i)
    });
    if let Some(root) = &opts.root
        && let Some(pos) = order.iter().position(|&i| &nodes[i].id == root)
    {
        let r = order.remove(pos);
        order.insert(0, r);
    }
    if dir == Direction::RightLeft {
        order.reverse();
    }
    let mut out = vec![origin; nodes.len()];
    let mut x = origin[0];
    for &i in &order {
        out[i] = [x, origin[1]];
        x += nodes[i].size[0] + opts.h_gap;
    }
    out
}

/// Parent links for tree engines: the first predecessor that does not close a cycle.
fn tree_parents(nodes: &[NodeSpec], edges: &[EdgeSpec]) -> (Vec<Option<usize>>, Vec<EdgeSpec>) {
    let es = index_edges(nodes, edges);
    let mut parents: Vec<Option<usize>> = vec![None; nodes.len()];
    let mut back = Vec::new();
    let creates_cycle = |parents: &[Option<usize>], from: usize, to: usize| {
        let mut cur = Some(from);
        let mut guard = 0;
        while let Some(c) = cur {
            if c == to {
                return true;
            }
            guard += 1;
            if guard > parents.len() + 1 {
                return true;
            }
            cur = parents[c];
        }
        false
    };
    for &(a, b) in &es {
        if a == b || parents[b].is_some() || creates_cycle(&parents, a, b) {
            back.push(EdgeSpec {
                from: nodes[a].id.clone(),
                to: nodes[b].id.clone(),
            });
            continue;
        }
        parents[b] = Some(a);
    }
    // A forced root loses its parent edge so the forest has the requested centre.
    (parents, back)
}

fn tree_children(parents: &[Option<usize>]) -> Vec<Vec<usize>> {
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); parents.len()];
    for (i, p) in parents.iter().enumerate() {
        if let Some(parent) = p {
            children[*parent].push(i);
        }
    }
    children
}

/// Tidy forest layout in (along, across) space for the given direction. Positions are
/// relative to (0, 0); the caller shifts them to the origin.
fn forest_positions(
    nodes: &[NodeSpec],
    parents: &[Option<usize>],
    roots: &[usize],
    opts: &LayoutOptions,
    dir: Direction,
) -> Vec<Point> {
    let n = nodes.len();
    let children = tree_children(parents);
    let horizontal = dir.horizontal();
    let along_gap = opts.gap_along(horizontal);
    let across_gap = opts.gap_across(horizontal);
    let u_size = |i: usize| {
        if horizontal {
            nodes[i].size[0]
        } else {
            nodes[i].size[1]
        }
    };
    let v_size = |i: usize| {
        if horizontal {
            nodes[i].size[1]
        } else {
            nodes[i].size[0]
        }
    };
    // Depth by walking roots (iterative, so deep trees cannot overflow the stack).
    let mut depth = vec![0usize; n];
    let mut seen = vec![false; n];
    let mut stack: Vec<usize> = roots.to_vec();
    while let Some(i) = stack.pop() {
        if seen[i] {
            continue;
        }
        seen[i] = true;
        for &c in &children[i] {
            depth[c] = depth[i] + 1;
            stack.push(c);
        }
    }
    let max_depth = depth.iter().copied().max().unwrap_or(0);
    let mut level_u = vec![0.0_f32; max_depth + 1];
    for i in 0..n {
        if seen[i] {
            level_u[depth[i]] = level_u[depth[i]].max(u_size(i));
        }
    }
    let mut level_u_at = vec![0.0_f32; max_depth + 1];
    for d in 1..=max_depth {
        level_u_at[d] = level_u_at[d - 1] + level_u[d - 1] + along_gap;
    }
    // Subtree across extents, children before parents.
    let mut order: Vec<usize> = (0..n).filter(|&i| seen[i]).collect();
    order.sort_by_key(|&i| std::cmp::Reverse(depth[i]));
    let mut extent = vec![0.0_f32; n];
    for &i in &order {
        let kids = &children[i];
        let sum: f32 = if kids.is_empty() {
            v_size(i)
        } else {
            kids.iter().map(|&c| extent[c]).sum::<f32>()
                + across_gap * kids.len().saturating_sub(1) as f32
        };
        extent[i] = v_size(i).max(sum);
    }
    // Place roots side by side, then each subtree interval top-down.
    let mut uv = vec![[0.0_f32, 0.0]; n];
    let mut v_cursor = 0.0_f32;
    let mut place_stack: Vec<(usize, f32)> = Vec::new();
    for &r in roots {
        if seen[r] {
            place_stack.push((r, v_cursor));
            v_cursor += extent[r] + across_gap;
        }
    }
    while let Some((i, start)) = place_stack.pop() {
        uv[i] = [level_u_at[depth[i]], start + (extent[i] - v_size(i)) / 2.0];
        let mut child_at = start;
        for &c in &children[i] {
            place_stack.push((c, child_at));
            child_at += extent[c] + across_gap;
        }
    }
    let total_u: f32 = (0..=max_depth)
        .map(|d| level_u_at[d] + level_u[d])
        .fold(0.0_f32, f32::max);
    // Unseen nodes (should not happen after cycle breaking) stack at the origin.
    (0..n)
        .map(|i| {
            if seen[i] {
                uv_to_xy(uv[i], nodes[i].size, dir, total_u)
            } else {
                [0.0, 0.0]
            }
        })
        .collect()
}

fn tree_positions(
    nodes: &[NodeSpec],
    edges: &[EdgeSpec],
    opts: &LayoutOptions,
    dir: Direction,
) -> (Vec<Point>, Vec<EdgeSpec>) {
    let (mut parents, back) = tree_parents(nodes, edges);
    let mut roots: Vec<usize> = (0..nodes.len()).filter(|&i| parents[i].is_none()).collect();
    if let Some(ri) = opts
        .root
        .as_ref()
        .and_then(|r| nodes.iter().position(|n| &n.id == r))
    {
        roots.retain(|&i| i != ri);
        roots.insert(0, ri);
        // Only the requested root's tree is rooted first; other roots stay forests.
        parents[ri] = None;
    }
    if roots.is_empty() && !nodes.is_empty() {
        roots.push(0);
        parents[0] = None;
    }
    let pos = forest_positions(nodes, &parents, &roots, opts, dir);
    (pos, back)
}

fn mindmap_positions(
    nodes: &[NodeSpec],
    edges: &[EdgeSpec],
    opts: &LayoutOptions,
) -> (Vec<Point>, Vec<EdgeSpec>) {
    let origin = opts.origin.unwrap_or([0.0, 0.0]);
    let (mut parents, mut back) = tree_parents(nodes, edges);
    let root = opts
        .root
        .as_ref()
        .and_then(|r| nodes.iter().position(|n| &n.id == r))
        .or_else(|| (0..nodes.len()).find(|&i| parents[i].is_none()))
        .unwrap_or(0);
    if parents[root].is_some() {
        let old = parents[root].take().unwrap();
        back.push(EdgeSpec {
            from: nodes[old].id.clone(),
            to: nodes[root].id.clone(),
        });
    }
    // Every other root hangs directly off the centre.
    for (i, parent) in parents.iter_mut().enumerate() {
        if i != root && parent.is_none() {
            *parent = Some(root);
        }
    }
    let children = tree_children(&parents);
    let branches = children[root].clone();
    if branches.is_empty() {
        return (vec![origin; nodes.len()], back);
    }
    // Lay each branch subtree pointing right, measure it, then mirror the left ones.
    let mut branch_pos: Vec<(Vec<Point>, Rect)> = Vec::new();
    for &b in &branches {
        let sub_parents: Vec<Option<usize>> = parents.clone();
        let pos = forest_positions(nodes, &sub_parents, &[b], opts, Direction::LeftRight);
        let mut subtree: Vec<usize> = Vec::new();
        let mut stack = vec![b];
        while let Some(i) = stack.pop() {
            if subtree.contains(&i) {
                continue;
            }
            subtree.push(i);
            stack.extend(children[i].iter().copied());
        }
        let rects: Vec<Rect> = subtree
            .iter()
            .map(|&i| [pos[i][0], pos[i][1], nodes[i].size[0], nodes[i].size[1]])
            .collect();
        branch_pos.push((pos, union_rects(&rects)));
    }
    let gap = opts.h_gap.max(opts.v_gap);
    // Greedy balance by default; LeftRight puts all branches right, RightLeft puts all left.
    let mut left: Vec<usize> = Vec::new();
    let mut right: Vec<usize> = Vec::new();
    let mut left_h = 0.0_f32;
    let mut right_h = 0.0_f32;
    match opts.direction {
        Some(Direction::LeftRight) => {
            for (bi, (_, rect)) in branch_pos.iter().enumerate() {
                right.push(bi);
                right_h += rect[3];
            }
        }
        Some(Direction::RightLeft) => {
            for (bi, (_, rect)) in branch_pos.iter().enumerate() {
                left.push(bi);
                left_h += rect[3];
            }
        }
        _ => {
            for (bi, (_, rect)) in branch_pos.iter().enumerate() {
                if left_h < right_h {
                    left.push(bi);
                    left_h += rect[3];
                } else {
                    right.push(bi);
                    right_h += rect[3];
                }
            }
        }
    }
    let mut out = vec![origin; nodes.len()];
    let root_size = nodes[root].size;
    let left_w: f32 = left
        .iter()
        .map(|&bi| branch_pos[bi].1[2])
        .fold(0.0_f32, f32::max);
    let centre_x = origin[0] + left_w + if left.is_empty() { 0.0 } else { gap };
    let total_h = left_h.max(right_h);
    out[root] = [centre_x, origin[1] + (total_h - root_size[1]) / 2.0];
    let place_side = |side: &[usize], flip: bool, out: &mut Vec<Point>| {
        let mut y = origin[1];
        for &bi in side {
            let (pos, rect) = &branch_pos[bi];
            let subtree: Vec<usize> = {
                let mut seen = Vec::new();
                let mut stack = vec![branches[bi]];
                while let Some(i) = stack.pop() {
                    if seen.contains(&i) {
                        continue;
                    }
                    seen.push(i);
                    stack.extend(children[i].iter().copied());
                }
                seen
            };
            for &i in &subtree {
                let local = [pos[i][0] - rect[0], pos[i][1] - rect[1]];
                out[i] = if flip {
                    [centre_x - gap - (local[0] + nodes[i].size[0]), y + local[1]]
                } else {
                    [centre_x + root_size[0] + gap + local[0], y + local[1]]
                };
            }
            y += rect[3] + opts.v_gap;
        }
    };
    place_side(&right, false, &mut out);
    place_side(&left, true, &mut out);
    out[root] = [centre_x, origin[1] + (total_h - root_size[1]) / 2.0];
    (out, back)
}

fn radial_positions(
    nodes: &[NodeSpec],
    edges: &[EdgeSpec],
    opts: &LayoutOptions,
) -> (Vec<Point>, Vec<String>) {
    let origin = opts.origin.unwrap_or([0.0, 0.0]);
    let mut warnings = Vec::new();
    if nodes.is_empty() {
        return (Vec::new(), warnings);
    }
    let es = index_edges(nodes, edges);
    let centre = opts
        .root
        .as_ref()
        .and_then(|r| nodes.iter().position(|n| &n.id == r))
        .unwrap_or(0);
    // Breadth-first rings following outgoing edges.
    let mut layer = vec![usize::MAX; nodes.len()];
    let mut parent = vec![usize::MAX; nodes.len()];
    let mut order: Vec<usize> = Vec::new();
    layer[centre] = 0;
    let mut queue = std::collections::VecDeque::from([centre]);
    while let Some(i) = queue.pop_front() {
        order.push(i);
        for &(a, b) in &es {
            if a == i && layer[b] == usize::MAX {
                layer[b] = layer[i] + 1;
                parent[b] = i;
                queue.push_back(b);
            }
        }
    }
    let max_layer = layer
        .iter()
        .copied()
        .filter(|&l| l != usize::MAX)
        .max()
        .unwrap_or(0);
    if order.len() < nodes.len() {
        if !es.is_empty() {
            warnings.push(format!(
                "{} node(s) are not connected to the centre {} and sit on the outer ring",
                nodes.len() - order.len(),
                nodes[centre].id
            ));
        }
        for i in 0..nodes.len() {
            if layer[i] == usize::MAX {
                layer[i] = max_layer + 1;
                parent[i] = centre;
                order.push(i);
            }
        }
    }
    // Leaf weights from the BFS tree give wide branches wide angles.
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); nodes.len()];
    for i in 0..nodes.len() {
        if i != centre && parent[i] != usize::MAX {
            children[parent[i]].push(i);
        }
    }
    let mut weight = vec![1.0_f32; nodes.len()];
    for &i in order.iter().rev() {
        if !children[i].is_empty() {
            weight[i] = children[i].iter().map(|&c| weight[c]).sum();
        }
    }
    let outer = layer.iter().copied().max().unwrap_or(0);
    let mut rings: Vec<Vec<usize>> = vec![Vec::new(); outer + 1];
    for i in 0..nodes.len() {
        rings[layer[i]].push(i);
    }
    // Ring order follows BFS discovery, which rings[] already approximates by index;
    // stable-sort each ring by discovery order.
    for ring in &mut rings {
        ring.sort_by_key(|&i| order.iter().position(|&x| x == i).unwrap_or(usize::MAX));
    }
    let extent = |i: usize| (nodes[i].size[0] + nodes[i].size[1]) / 2.0;
    let diag = |i: usize| nodes[i].size[0].hypot(nodes[i].size[1]);
    let along_gap = (opts.h_gap + opts.v_gap) / 2.0;
    let mut radius = vec![0.0_f32; outer + 1];
    for l in 1..=outer {
        let prev_ext = rings[l - 1]
            .iter()
            .map(|&i| extent(i))
            .fold(0.0_f32, f32::max);
        let cur_ext = rings[l].iter().map(|&i| extent(i)).fold(0.0_f32, f32::max);
        let mut r = radius[l - 1] + prev_ext + cur_ext + along_gap;
        let n = rings[l].len().max(1) as f32;
        let need = n * (rings[l].iter().map(|&i| diag(i)).fold(0.0_f32, f32::max) + along_gap)
            / (2.0 * std::f32::consts::PI);
        r = r.max(need);
        radius[l] = r;
    }
    let mut rel = vec![[0.0_f32, 0.0]; nodes.len()];
    for (l, ring) in rings.iter().enumerate() {
        if l == 0 || radius[l] == 0.0 {
            continue;
        }
        let total: f32 = ring.iter().map(|&i| weight[i]).sum();
        let mut angle = -std::f32::consts::FRAC_PI_2;
        for &i in ring {
            let span = if total > 0.0 {
                weight[i] / total * 2.0 * std::f32::consts::PI
            } else {
                0.0
            };
            let mid = angle + span / 2.0;
            rel[i] = [
                radius[l] * mid.cos() - nodes[i].size[0] / 2.0,
                radius[l] * mid.sin() - nodes[i].size[1] / 2.0,
            ];
            angle += span;
        }
    }
    rel[centre] = [-nodes[centre].size[0] / 2.0, -nodes[centre].size[1] / 2.0];
    let rects: Vec<Rect> = rel
        .iter()
        .enumerate()
        .map(|(i, p)| [p[0], p[1], nodes[i].size[0], nodes[i].size[1]])
        .collect();
    let b = union_rects(&rects);
    let pos = rel
        .iter()
        .map(|p| [origin[0] + (p[0] - b[0]), origin[1] + (p[1] - b[1])])
        .collect();
    (pos, warnings)
}

fn swimlane_positions(
    nodes: &[NodeSpec],
    edges: &[EdgeSpec],
    opts: &LayoutOptions,
    dir: Direction,
) -> Vec<Point> {
    let origin = opts.origin.unwrap_or([0.0, 0.0]);
    let horizontal_lanes = dir == Direction::TopDown || dir == Direction::BottomUp;
    // Lane order: requested first, then first appearance.
    let mut lanes: Vec<String> = Vec::new();
    for name in &opts.lane_order {
        if nodes
            .iter()
            .any(|n| n.lane.as_deref() == Some(name.as_str()))
            && !lanes.contains(name)
        {
            lanes.push(name.clone());
        }
    }
    for n in nodes {
        let key = n.lane.clone().unwrap_or_default();
        if !lanes.contains(&key) {
            lanes.push(key);
        }
    }
    let ranked = layered_rank_of(nodes, edges);
    let mut members: Vec<Vec<usize>> = lanes
        .iter()
        .map(|lane| {
            let mut m: Vec<usize> = (0..nodes.len())
                .filter(|&i| nodes[i].lane.clone().unwrap_or_default() == *lane)
                .collect();
            m.sort_by_key(|&i| (ranked.rank_of[i], i));
            m
        })
        .collect();
    if dir == Direction::RightLeft || dir == Direction::BottomUp {
        members.reverse();
    }
    let pad = CONTAINER_PAD;
    let mut out = vec![origin; nodes.len()];
    let lane_gap = if horizontal_lanes {
        opts.v_gap
    } else {
        opts.h_gap
    };
    let mut cross_cursor = if horizontal_lanes {
        origin[1]
    } else {
        origin[0]
    };
    for lane_members in &members {
        if lane_members.is_empty() {
            continue;
        }
        let (along_gap, cross_size) = if horizontal_lanes {
            let cross: f32 = lane_members
                .iter()
                .map(|&i| nodes[i].size[1])
                .fold(0.0_f32, f32::max)
                + pad * 2.0;
            (opts.h_gap, cross)
        } else {
            let cross: f32 = lane_members
                .iter()
                .map(|&i| nodes[i].size[0])
                .fold(0.0_f32, f32::max)
                + pad * 2.0;
            (opts.v_gap, cross)
        };
        let mut along_cursor = if horizontal_lanes {
            origin[0] + pad
        } else {
            origin[1] + pad
        };
        for &i in lane_members {
            if horizontal_lanes {
                out[i] = [
                    along_cursor,
                    cross_cursor + pad + (cross_size - pad * 2.0 - nodes[i].size[1]) / 2.0,
                ];
                along_cursor += nodes[i].size[0] + along_gap;
            } else {
                out[i] = [
                    cross_cursor + pad + (cross_size - pad * 2.0 - nodes[i].size[0]) / 2.0,
                    along_cursor,
                ];
                along_cursor += nodes[i].size[1] + along_gap;
            }
        }
        cross_cursor += cross_size + lane_gap;
    }
    out
}

/// Resolves the automatic kind for a plain node list (the document layer adds lane
/// and table detection on top of this).
fn resolve_auto_pure(nodes: &[NodeSpec], edges: &[EdgeSpec]) -> LayoutKind {
    if nodes.iter().any(|n| n.lane.is_some()) {
        return LayoutKind::Swimlane;
    }
    let es = index_edges(nodes, edges);
    if es.is_empty() {
        return LayoutKind::Grid;
    }
    let mut indeg = vec![0usize; nodes.len()];
    let mut outdeg = vec![0usize; nodes.len()];
    for &(a, b) in &es {
        if a == b {
            continue;
        }
        outdeg[a] += 1;
        indeg[b] += 1;
    }
    let ranked = layered_rank_of(nodes, edges);
    let acyclic = ranked.back_edges.iter().all(|e| e.from != e.to)
        && es
            .iter()
            .all(|&(a, b)| a != b && ranked.rank_of[b] > ranked.rank_of[a]);
    if indeg.iter().all(|&d| d <= 1) && outdeg.iter().all(|&d| d <= 1) {
        return LayoutKind::Flow;
    }
    if acyclic && indeg.iter().all(|&d| d <= 1) {
        return LayoutKind::Tree;
    }
    LayoutKind::Graph
}

/// Lays out plain nodes with the chosen engine. Deterministic for identical inputs:
/// duplicate ids keep their first node, edges to unknown ids are ignored and reported,
/// and fixed nodes keep their fixed top-left while the rest flow around them.
pub fn layout_nodes(nodes: &[NodeSpec], edges: &[EdgeSpec], opts: &LayoutOptions) -> LayoutResult {
    let mut warnings = Vec::new();
    let mut seen = BTreeSet::new();
    let mut uniq: Vec<NodeSpec> = Vec::new();
    for n in nodes {
        if seen.insert(n.id.clone()) {
            uniq.push(n.clone());
        } else {
            warnings.push(format!("duplicate node {} ignored", n.id));
        }
    }
    let known: BTreeSet<&str> = uniq.iter().map(|n| n.id.as_str()).collect();
    let mut bad = 0usize;
    for e in edges {
        if !known.contains(e.from.as_str()) || !known.contains(e.to.as_str()) {
            bad += 1;
        }
    }
    if bad > 0 {
        warnings.push(format!(
            "{bad} edge(s) mention an unknown node and were ignored"
        ));
    }
    if uniq.is_empty() {
        return LayoutResult {
            placed: Vec::new(),
            bounds: [
                opts.origin.unwrap_or([0.0, 0.0])[0],
                opts.origin.unwrap_or([0.0, 0.0])[1],
                0.0,
                0.0,
            ],
            back_edges: Vec::new(),
            warnings,
        };
    }
    let kind = if opts.kind == LayoutKind::Auto {
        resolve_auto_pure(&uniq, edges)
    } else {
        opts.kind
    };
    let dir = opts.resolved_direction(kind);
    let origin = opts.origin.unwrap_or([0.0, 0.0]);
    let mut back_edges: Vec<EdgeSpec> = Vec::new();
    let mut ranks = vec![0usize; uniq.len()];
    let positions: Vec<Point> = match kind {
        LayoutKind::Auto => unreachable!("resolved above"),
        LayoutKind::Flow => {
            let (p, r, b) = layered_positions(&uniq, edges, opts, dir, false, false);
            ranks = r;
            back_edges = b;
            p.into_iter()
                .map(|p| [p[0] + origin[0], p[1] + origin[1]])
                .collect()
        }
        LayoutKind::Graph => {
            let (p, r, b) = layered_positions(&uniq, edges, opts, dir, false, false);
            ranks = r;
            back_edges = b;
            p.into_iter()
                .map(|p| [p[0] + origin[0], p[1] + origin[1]])
                .collect()
        }
        LayoutKind::Erd => {
            let (p, r, b) = layered_positions(&uniq, edges, opts, dir, true, true);
            ranks = r;
            back_edges = b;
            p.into_iter()
                .map(|p| [p[0] + origin[0], p[1] + origin[1]])
                .collect()
        }
        LayoutKind::Tree => {
            let (p, b) = tree_positions(&uniq, edges, opts, dir);
            back_edges = b;
            p.into_iter()
                .map(|p| [p[0] + origin[0], p[1] + origin[1]])
                .collect()
        }
        LayoutKind::MindMap => {
            let (p, b) = mindmap_positions(&uniq, edges, opts);
            back_edges = b;
            p
        }
        LayoutKind::Radial => {
            let (p, w) = radial_positions(&uniq, edges, opts);
            warnings.extend(w);
            p
        }
        LayoutKind::Swimlane => swimlane_positions(&uniq, edges, opts, dir),
        LayoutKind::Sequence => sequence_positions(&uniq, opts, dir),
        LayoutKind::Grid => grid_positions(&uniq, opts),
        LayoutKind::Masonry => masonry_positions(&uniq, opts),
    };
    // Fixed nodes keep their place; everything else is collision-cleared around them.
    let mut rects: Vec<Rect> = positions
        .iter()
        .enumerate()
        .map(|(i, p)| [p[0], p[1], uniq[i].size[0], uniq[i].size[1]])
        .collect();
    let fixed_rects: Vec<Rect> = uniq
        .iter()
        .filter_map(|n| n.fixed.map(|f| [f[0], f[1], n.size[0], n.size[1]]))
        .collect();
    let movable: Vec<usize> = (0..uniq.len())
        .filter(|&i| uniq[i].fixed.is_none())
        .collect();
    let movable_rects: Vec<Rect> = movable.iter().map(|&i| rects[i]).collect();
    let cleared = avoid_collisions(&movable_rects, &fixed_rects, opts.v_gap.clamp(0.0, 24.0));
    for (slot, &i) in movable.iter().enumerate() {
        rects[i] = cleared[slot];
    }
    for (i, n) in uniq.iter().enumerate() {
        if let Some(f) = n.fixed {
            rects[i][0] = f[0];
            rects[i][1] = f[1];
        }
    }
    if !back_edges.is_empty() {
        let list: Vec<String> = back_edges
            .iter()
            .take(6)
            .map(|e| format!("{} -> {}", e.from, e.to))
            .collect();
        warnings.push(format!(
            "{} connector(s) run against the flow ({}); drawn as back edges",
            back_edges.len(),
            list.join(", ")
        ));
    }
    LayoutResult {
        placed: uniq
            .iter()
            .enumerate()
            .map(|(i, n)| Placed {
                id: n.id.clone(),
                at: [rects[i][0], rects[i][1]],
                rank: ranks[i],
            })
            .collect(),
        bounds: union_rects(&rects),
        back_edges,
        warnings,
    }
}

/// Corners-form rect [left, top, right, bottom].
fn corners(r: Rect) -> [f32; 4] {
    [r[0], r[1], r[0] + r[2], r[1] + r[3]]
}

fn expanded(r: Rect, by: f32) -> Rect {
    let c = corners(r);
    [
        c[0] - by,
        c[1] - by,
        (c[2] - c[0]) + by * 2.0,
        (c[3] - c[1]) + by * 2.0,
    ]
}

/// Whether an axis-aligned segment passes through a rect interior (the boundary is free).
fn segment_blocked(a: Point, b: Point, obs: &[[f32; 4]]) -> bool {
    for o in obs {
        let (l, t, r, bt) = (o[0], o[1], o[2], o[3]);
        if a[1] == b[1] {
            let y = a[1];
            let (x1, x2) = (a[0].min(b[0]), a[0].max(b[0]));
            if y > t + 0.01 && y < bt - 0.01 && x2.max(l) - x1.min(r) > 0.01 && x1 < r && x2 > l {
                return true;
            }
        } else if a[0] == b[0] {
            let x = a[0];
            let (y1, y2) = (a[1].min(b[1]), a[1].max(b[1]));
            if x > l + 0.01 && x < r - 0.01 && y1 < bt && y2 > t && y2.min(bt) - y1.max(t) > 0.01 {
                return true;
            }
        } else {
            return true;
        }
    }
    false
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct RouteState {
    cost_bits: u32,
    turns: u32,
    ix: usize,
    iy: usize,
    dir: u8,
}

impl Ord for RouteState {
    fn cmp(&self, other: &Self) -> Ordering {
        self.cost_bits
            .cmp(&other.cost_bits)
            .then(self.turns.cmp(&other.turns))
            .then(self.ix.cmp(&other.ix))
            .then(self.iy.cmp(&other.iy))
            .then(self.dir.cmp(&other.dir))
    }
}

impl PartialOrd for RouteState {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn simplify_points(mut pts: Vec<Point>) -> Vec<Point> {
    pts.dedup_by(|a, b| (*a)[0] == (*b)[0] && (*a)[1] == (*b)[1]);
    let mut out: Vec<Point> = Vec::new();
    for p in pts {
        out.push(p);
        while out.len() >= 3 {
            let n = out.len();
            let (a, b, c) = (out[n - 3], out[n - 2], out[n - 1]);
            let collinear = (a[0] == b[0] && b[0] == c[0]) || (a[1] == b[1] && b[1] == c[1]);
            if collinear {
                out.remove(n - 2);
            } else {
                break;
            }
        }
    }
    out
}

fn fallback_elbow(start: Point, end: Point) -> Vec<Point> {
    if start == end {
        return vec![
            start,
            [start[0] + 48.0, start[1]],
            [start[0] + 48.0, start[1] + 48.0],
            [start[0], start[1] + 48.0],
            end,
        ];
    }
    let pts = if (end[0] - start[0]).abs() >= (end[1] - start[1]).abs() {
        let m = (start[0] + end[0]) / 2.0;
        vec![start, [m, start[1]], [m, end[1]], end]
    } else {
        let m = (start[1] + end[1]) / 2.0;
        vec![start, [start[0], m], [end[0], m], end]
    };
    simplify_points(pts)
}

/// Routes an orthogonal (Manhattan) path from start to end avoiding the interiors of
/// the obstacle rects ([x, y, w, h]), expanded by clearance on every side. The search
/// runs on the grid formed by start, end and obstacle edges (a Hanan grid), with a
/// small penalty per bend, so the result is the shortest route found with few bends.
/// Ties break lexicographically, which makes it deterministic. When no route exists
/// inside the searched area, a plain midpoint elbow is returned instead.
pub fn route_orthogonal(
    start: Point,
    end: Point,
    obstacles: &[Rect],
    clearance: f32,
) -> Vec<Point> {
    if start == end {
        return simplify_points(fallback_elbow(start, end));
    }
    let obs: Vec<[f32; 4]> = obstacles
        .iter()
        .map(|r| corners(expanded(*r, clearance.max(0.0))))
        .collect();
    if (start[1] == end[1] || start[0] == end[0]) && !segment_blocked(start, end, &obs) {
        return vec![start, end];
    }
    // Search areas grow until a route is found or the whole obstacle field is covered.
    let base = [
        start[0].min(end[0]),
        start[1].min(end[1]),
        start[0].max(end[0]),
        start[1].max(end[1]),
    ];
    let grown = |by: f32| [base[0] - by, base[1] - by, base[2] + by, base[3] + by];
    let whole: [f32; 4] = obs.iter().fold(
        [
            f32::INFINITY,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::NEG_INFINITY,
        ],
        |acc, o| {
            [
                acc[0].min(o[0]),
                acc[1].min(o[1]),
                acc[2].max(o[2]),
                acc[3].max(o[3]),
            ]
        },
    );
    let areas: Vec<[f32; 4]> = if whole[0].is_finite() {
        vec![
            grown(clearance + 60.0),
            grown(clearance + 500.0),
            [
                whole[0].min(base[0]),
                whole[1].min(base[1]),
                whole[2].max(base[2]),
                whole[3].max(base[3]),
            ],
        ]
    } else {
        vec![grown(clearance + 60.0)]
    };
    for area in areas {
        if let Some(path) = route_in_area(start, end, &obs, area) {
            return path;
        }
    }
    fallback_elbow(start, end)
}

fn route_in_area(start: Point, end: Point, obs: &[[f32; 4]], area: [f32; 4]) -> Option<Vec<Point>> {
    let mut xs: Vec<f32> = vec![start[0], end[0], (start[0] + end[0]) / 2.0];
    let mut ys: Vec<f32> = vec![start[1], end[1], (start[1] + end[1]) / 2.0];
    for o in obs {
        let (l, t, r, b) = (o[0], o[1], o[2], o[3]);
        if r < area[0] || l > area[2] || b < area[1] || t > area[3] {
            continue;
        }
        for x in [l, r] {
            if x >= area[0] && x <= area[2] {
                xs.push(x);
            }
        }
        for y in [t, b] {
            if y >= area[1] && y <= area[3] {
                ys.push(y);
            }
        }
    }
    xs.sort_by(f32::total_cmp);
    xs.dedup_by(|a, b| (*b - *a).abs() <= 0.01);
    ys.sort_by(f32::total_cmp);
    ys.dedup_by(|a, b| (*b - *a).abs() <= 0.01);
    if xs.len().saturating_mul(ys.len()) > 250_000 {
        return None;
    }
    let at = |v: &[f32], x: f32| v.iter().position(|&c| (c - x).abs() <= 0.01);
    let (sx, sy) = (at(&xs, start[0])?, at(&ys, start[1])?);
    let (ex, ey) = (at(&xs, end[0])?, at(&ys, end[1])?);
    // A-star over (grid x, grid y, heading). Heading 4 starts with no turn penalty.
    let key = |ix: usize, iy: usize, dir: u8| (ix, iy, dir);
    let mut dist: HashMap<(usize, usize, u8), f32> = HashMap::new();
    let mut came: HashMap<(usize, usize, u8), (usize, usize, u8)> = HashMap::new();
    let mut heap = BinaryHeap::new();
    let push = |heap: &mut BinaryHeap<std::cmp::Reverse<RouteState>>,
                dist: &mut HashMap<(usize, usize, u8), f32>,
                ix: usize,
                iy: usize,
                dir: u8,
                cost: f32,
                turns: u32| {
        let bits = cost.to_bits();
        heap.push(std::cmp::Reverse(RouteState {
            cost_bits: bits,
            turns,
            ix,
            iy,
            dir,
        }));
        dist.insert(key(ix, iy, dir), cost);
    };
    push(&mut heap, &mut dist, sx, sy, 4, 0.0, 0);
    let mut goal: Option<(usize, usize, u8)> = None;
    while let Some(std::cmp::Reverse(state)) = heap.pop() {
        let here = key(state.ix, state.iy, state.dir);
        let cost = f32::from_bits(state.cost_bits);
        if dist.get(&here).is_some_and(|&d| cost > d + f32::EPSILON) {
            continue;
        }
        if state.ix == ex && state.iy == ey {
            goal = Some(here);
            break;
        }
        // Neighbours: 0 east, 1 west, 2 south, 3 north.
        let options: [(isize, isize, u8); 4] = [(1, 0, 0), (-1, 0, 1), (0, 1, 2), (0, -1, 3)];
        for (dx, dy, dir) in options {
            let nx = state.ix as isize + dx;
            let ny = state.iy as isize + dy;
            if nx < 0 || ny < 0 || nx as usize >= xs.len() || ny as usize >= ys.len() {
                continue;
            }
            let (nx, ny) = (nx as usize, ny as usize);
            let a = [xs[state.ix], ys[state.iy]];
            let b = [xs[nx], ys[ny]];
            if segment_blocked(a, b, obs) {
                continue;
            }
            let step = (b[0] - a[0]).abs() + (b[1] - a[1]).abs();
            let turn = state.dir != 4 && state.dir != dir;
            let ncost = cost + step + if turn { 15.0 } else { 0.0 };
            let nkey = key(nx, ny, dir);
            if dist.get(&nkey).is_some_and(|&d| ncost >= d - f32::EPSILON) {
                continue;
            }
            came.insert(nkey, here);
            push(
                &mut heap,
                &mut dist,
                nx,
                ny,
                dir,
                ncost,
                state.turns + u32::from(turn),
            );
        }
    }
    let goal = goal?;
    let mut cells = vec![goal];
    let mut cur = goal;
    while let Some(prev) = came.get(&cur).copied() {
        cells.push(prev);
        cur = prev;
        if cells.len() > xs.len() * ys.len() * 2 + 16 {
            break;
        }
    }
    cells.reverse();
    let pts: Vec<Point> = cells.iter().map(|&(ix, iy, _)| [xs[ix], ys[iy]]).collect();
    Some(simplify_points(pts))
}

/// Whether a kind is a layable box (not a container, connector, scene or stroke).
pub fn is_layout_box(kind: &str) -> bool {
    crate::source_element::is_source(kind)
        || matches!(
            kind,
            "rect"
                | "ellipse"
                | "diamond"
                | "triangle"
                | "shape"
                | "sticky"
                | "text"
                | "database"
                | "code"
                | "table"
                | "markdown"
                | "image"
                | "ui_button"
                | "ui_input"
                | "ui_card"
                | "ui_modal"
                | "ui_navbar"
        )
}

/// The result of laying out a document: the new document plus what changed.
#[derive(Clone, Debug)]
pub struct LaidOut {
    pub document: Document,
    /// Ids whose own box moved or was resized by the layout (not connectors).
    pub moved: Vec<String>,
    /// Connector ids rerouted orthogonally around boxes.
    pub rerouted: Vec<String>,
    /// Final top-left for every placed element.
    pub positions: BTreeMap<String, Point>,
    /// Final world route for every rerouted connector.
    pub routes: BTreeMap<String, Vec<Point>>,
    pub bounds: Option<Rect>,
    pub kind: LayoutKind,
    pub direction: Direction,
    /// The element id used as root/centre/first when the engine is rooted.
    pub resolved_root: Option<String>,
    pub warnings: Vec<String>,
}

#[derive(Clone, Debug)]
struct Unit {
    rep: String,
    members: Vec<String>,
    offsets: BTreeMap<String, Point>,
    size: [f32; 2],
    order: usize,
    fixed: Option<Point>,
    locked: bool,
    container: Option<String>,
}

struct GroupOut {
    size: [f32; 2],
    placements: BTreeMap<String, Point>,
}

struct DocCtx<'a> {
    doc: &'a Document,
    opts: &'a LayoutOptions,
    kind: LayoutKind,
    direction: Direction,
    selected: BTreeSet<String>,
    index: BTreeMap<String, usize>,
    tree: ContainmentTree,
    warnings: Vec<String>,
    global_rank: BTreeMap<String, usize>,
    group_origin: Point,
    sub_placements: BTreeMap<String, BTreeMap<String, Point>>,
    container_sizes: BTreeMap<String, [f32; 2]>,
    busy: BTreeSet<String>,
    content_units: Vec<Unit>,
}

impl<'a> DocCtx<'a> {
    fn elem(&self, id: &str) -> Option<&'a Element> {
        self.index.get(id).map(|&i| &self.doc.elements[i])
    }

    fn is_container(&self, id: &str) -> bool {
        self.tree.is_structural_container(id)
    }

    fn movable(&self, e: &Element) -> bool {
        !e.locked && !e.hidden && e.rotation == 0.0
    }

    fn has_selected_descendant(&self, ancestor: &str) -> bool {
        self.doc.elements.iter().any(|e| {
            self.selected.contains(&e.id) && self.ancestors(&e.id).iter().any(|a| a == ancestor)
        })
    }

    fn ancestors(&self, id: &str) -> Vec<String> {
        self.tree.ancestors(id)
    }

    fn interior(&self, container: &Element) -> Point {
        if container.kind == "lane" {
            return match container.lane.as_ref().map(|l| l.orientation) {
                Some(LaneOrientation::Vertical) => [CONTAINER_PAD + LANE_HEAD, CONTAINER_PAD],
                _ => [CONTAINER_PAD, CONTAINER_PAD + LANE_HEAD],
            };
        }
        if let Some(hid) = self.tree.container_header_text(self.doc, &container.id)
            && let Some(header) = self.elem(&hid)
        {
            let hb = crate::render::text::visual_bounds(header);
            let header_h = (hb[3] - hb[1]).max(0.0);
            return [CONTAINER_PAD, CONTAINER_PAD + header_h + 12.0];
        }
        [CONTAINER_PAD, CONTAINER_PAD]
    }

    fn lane_along_x(&self, lane: &Element) -> bool {
        !matches!(
            lane.lane.as_ref().map(|l| l.orientation),
            Some(LaneOrientation::Vertical)
        )
    }

    /// Builds the units of one parent group (a container, or None for the top level).
    fn group_units(&mut self, container: Option<&str>) -> Vec<Unit> {
        let frame_origin: Point = match container {
            Some(c) => self.elem(c).map_or([0.0, 0.0], |e| [e.x, e.y]),
            None => self.group_origin,
        };
        let header_id = container.and_then(|cid| self.tree.container_header_text(self.doc, cid));
        let mut cand: Vec<usize> = Vec::new();
        for (i, e) in self.doc.elements.iter().enumerate() {
            let mine = self.tree.parent_of(&e.id) == container;
            if !mine || e.hidden || e.pin {
                continue;
            }
            if header_id.as_deref() == Some(e.id.as_str()) {
                continue;
            }
            if self.is_container(&e.id) {
                if self.selected.contains(&e.id) || self.has_selected_descendant(&e.id) {
                    cand.push(i);
                }
            } else if is_layout_box(&e.kind) && self.selected.contains(&e.id) {
                cand.push(i);
            }
        }
        // Recurse into sub-containers first so their sizes are known.
        let subs: Vec<usize> = cand
            .iter()
            .copied()
            .filter(|&i| self.is_container(&self.doc.elements[i].id))
            .collect();
        let mut sub_sizes: BTreeMap<String, [f32; 2]> = BTreeMap::new();
        for i in subs {
            let sub_id = self.doc.elements[i].id.clone();
            if self.busy.contains(&sub_id) {
                self.warnings.push(format!(
                    "container {sub_id} is its own ancestor; left as it is"
                ));
                continue;
            }
            self.busy.insert(sub_id.clone());
            let out = self.layout_group(Some(&sub_id));
            self.busy.remove(&sub_id);
            sub_sizes.insert(sub_id.clone(), out.size);
            self.sub_placements.insert(sub_id, out.placements);
        }
        // Cluster content sharing an element group so it keeps its internal layout.
        let mut units: Vec<Unit> = Vec::new();
        let mut clustered: BTreeSet<usize> = BTreeSet::new();
        let mut by_group: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for &i in &cand {
            let e = &self.doc.elements[i];
            if !self.is_container(&e.id)
                && let Some(g) = &e.group
            {
                by_group.entry(g.clone()).or_default().push(i);
            }
        }
        for (_, members) in by_group {
            if members.len() < 2 {
                continue;
            }
            let min_x = members
                .iter()
                .map(|&i| self.doc.elements[i].x)
                .fold(f32::INFINITY, f32::min);
            let min_y = members
                .iter()
                .map(|&i| self.doc.elements[i].y)
                .fold(f32::INFINITY, f32::min);
            let max_x = members
                .iter()
                .map(|&i| self.doc.elements[i].x + self.doc.elements[i].w)
                .fold(f32::NEG_INFINITY, f32::max);
            let max_y = members
                .iter()
                .map(|&i| self.doc.elements[i].y + self.doc.elements[i].h)
                .fold(f32::NEG_INFINITY, f32::max);
            let locked = members
                .iter()
                .any(|&i| !self.movable(&self.doc.elements[i]));
            let mut offsets = BTreeMap::new();
            let mut ids = Vec::new();
            for &i in &members {
                let e = &self.doc.elements[i];
                offsets.insert(e.id.clone(), [e.x - min_x, e.y - min_y]);
                ids.push(e.id.clone());
                for kid_id in self.tree.compound_descendants(&e.id) {
                    if (self.selected.contains(&kid_id) || self.tree.parent_is_explicit(&kid_id))
                        && let Some(kid) = self.elem(&kid_id)
                        && !offsets.contains_key(&kid_id)
                    {
                        offsets.insert(kid_id.clone(), [kid.x - min_x, kid.y - min_y]);
                        ids.push(kid_id);
                    }
                }
                clustered.insert(i);
            }
            units.push(Unit {
                rep: ids[0].clone(),
                members: ids,
                offsets,
                size: [max_x - min_x, max_y - min_y],
                order: members[0],
                fixed: locked.then_some([min_x - frame_origin[0], min_y - frame_origin[1]]),
                locked,
                container: None,
            });
        }
        for &i in &cand {
            if clustered.contains(&i) {
                continue;
            }
            let e = &self.doc.elements[i];
            let is_cont = self.is_container(&e.id);
            let locked = !self.movable(e) || (is_cont && !self.selected.contains(&e.id));
            if is_cont {
                let size = if self.selected.contains(&e.id) && self.movable(e) {
                    sub_sizes.get(&e.id).copied().unwrap_or([e.w, e.h])
                } else {
                    [e.w, e.h]
                };
                units.push(Unit {
                    rep: e.id.clone(),
                    members: vec![e.id.clone()],
                    offsets: BTreeMap::from([(e.id.clone(), [0.0, 0.0])]),
                    size,
                    order: i,
                    fixed: locked.then_some([e.x - frame_origin[0], e.y - frame_origin[1]]),
                    locked,
                    container: Some(e.id.clone()),
                });
            } else {
                let mut members = vec![e.id.clone()];
                let mut offsets = BTreeMap::from([(e.id.clone(), [0.0, 0.0])]);
                for kid_id in self.tree.compound_descendants(&e.id) {
                    if (self.selected.contains(&kid_id) || self.tree.parent_is_explicit(&kid_id))
                        && let Some(kid) = self.elem(&kid_id)
                        && !offsets.contains_key(&kid_id)
                    {
                        offsets.insert(kid_id.clone(), [kid.x - e.x, kid.y - e.y]);
                        members.push(kid_id);
                    }
                }
                units.push(Unit {
                    rep: e.id.clone(),
                    members,
                    offsets,
                    size: [e.w, e.h],
                    order: i,
                    fixed: locked.then_some([e.x - frame_origin[0], e.y - frame_origin[1]]),
                    locked,
                    container: None,
                });
            }
        }
        units.sort_by_key(|u| u.order);
        units
    }

    fn unit_edges(&self, units: &[Unit]) -> Vec<EdgeSpec> {
        let mut member_unit: BTreeMap<&str, usize> = BTreeMap::new();
        for (ui, u) in units.iter().enumerate() {
            for m in &u.members {
                member_unit.insert(m.as_str(), ui);
            }
        }
        let mut out = Vec::new();
        for e in &self.doc.elements {
            if !matches!(e.kind.as_str(), "line" | "arrow") {
                continue;
            }
            let Some(b) = &e.bindings else { continue };
            let (Some(a), Some(c)) = (b.start_id.as_ref(), b.end_id.as_ref()) else {
                continue;
            };
            let ra = self.tree.effective_unit_root(a.as_str());
            let rc = self.tree.effective_unit_root(c.as_str());
            if let (Some(&ua), Some(&uc)) = (member_unit.get(ra), member_unit.get(rc))
                && ua != uc
            {
                out.push(EdgeSpec {
                    from: units[ua].rep.clone(),
                    to: units[uc].rep.clone(),
                });
            }
        }
        out
    }

    /// Lays out one parent group. Placements are relative to the container top-left
    /// (or to the group origin at the top level).
    fn layout_group(&mut self, container: Option<&str>) -> GroupOut {
        let units = self.group_units(container);
        for u in &units {
            if u.container.is_none() {
                self.content_units.push(u.clone());
            }
        }
        if units.is_empty() {
            let size = match container {
                Some(c) => self.elem(c).map_or([0.0, 0.0], |e| [e.w, e.h]),
                None => [0.0, 0.0],
            };
            return GroupOut {
                size,
                placements: BTreeMap::new(),
            };
        }
        let interior: Point = match container {
            Some(c) => self
                .elem(c)
                .map_or([CONTAINER_PAD, CONTAINER_PAD], |e| self.interior(e)),
            None => [0.0, 0.0],
        };
        let mut placements: BTreeMap<String, Point> = BTreeMap::new();
        let place_unit =
            |placements: &mut BTreeMap<String, Point>, u: &Unit, at: Point, ctx: &DocCtx| {
                for (id, off) in &u.offsets {
                    placements.insert(id.clone(), [at[0] + off[0], at[1] + off[1]]);
                }
                if let Some(sub) = &u.container
                    && let Some(inner) = ctx.sub_placements.get(sub)
                {
                    for (id, p) in inner {
                        placements.insert(id.clone(), [at[0] + p[0], at[1] + p[1]]);
                    }
                }
            };
        let container_elem = container.and_then(|c| self.elem(c).cloned());
        let is_lane_group = container_elem.as_ref().is_some_and(|e| e.kind == "lane");
        if self.kind == LayoutKind::Swimlane && container.is_none() {
            self.place_swimlane_top(&units, interior, &mut placements);
        } else if self.kind == LayoutKind::Swimlane && is_lane_group {
            let lane = container_elem.clone().expect("lane group");
            self.place_lane_members(&lane, &units, interior, &mut placements);
        } else {
            let kind = if self.kind == LayoutKind::Swimlane {
                LayoutKind::Flow
            } else {
                self.kind
            };
            let specs: Vec<NodeSpec> = units
                .iter()
                .map(|u| match u.fixed {
                    Some(f) => NodeSpec::fixed_at(u.rep.clone(), u.size[0], u.size[1], f),
                    None => NodeSpec::new(u.rep.clone(), u.size[0], u.size[1]),
                })
                .collect();
            let edges = self.unit_edges(&units);
            let mut gopts = self.opts.clone();
            gopts.kind = kind;
            gopts.direction = Some(self.direction);
            gopts.origin = Some(interior);
            gopts.columns = if container.is_none() {
                self.opts.columns
            } else {
                None
            };
            gopts.width = if container.is_none() {
                self.opts.width
            } else {
                None
            };
            gopts.lane_order = Vec::new();
            gopts.root = self.opts.root.as_ref().and_then(|r| {
                units
                    .iter()
                    .find(|u| u.members.contains(r))
                    .map(|u| u.rep.clone())
            });
            let result = layout_nodes(&specs, &edges, &gopts);
            for w in &result.warnings {
                self.warnings.push(w.clone());
            }
            for u in &units {
                place_unit(&mut placements, u, result.at(&u.rep), self);
            }
        }
        // Required container size from the placed content.
        let size = match container {
            Some(c) => {
                let pad = CONTAINER_PAD;
                let mut need = [pad * 2.0, pad * 2.0];
                for (id, p) in &placements {
                    let Some(e) = self.elem(id) else { continue };
                    let [w, h] = if self.is_container(id) {
                        self.container_sizes.get(id).copied().unwrap_or([e.w, e.h])
                    } else {
                        [e.w, e.h]
                    };
                    need[0] = need[0].max(p[0] + w + pad);
                    need[1] = need[1].max(p[1] + h + pad);
                }
                let e = self.elem(c).expect("container exists");
                let header_info = self
                    .tree
                    .container_header_text(self.doc, c)
                    .and_then(|hid| {
                        let header = self.elem(&hid)?;
                        (self.selected.contains(&hid) || self.tree.parent_is_explicit(&hid))
                            .then_some((hid, header))
                    });
                if let Some((_, header)) = &header_info {
                    let hb = crate::render::text::visual_bounds(header);
                    let header_w = (hb[2] - hb[0]).max(0.0);
                    let header_h = (hb[3] - hb[1]).max(0.0);
                    need[0] = need[0].max(pad + header_w + pad);
                    need[1] = need[1].max(pad + header_h + pad);
                }
                let final_size = if self.selected.contains(c) && self.movable(e) {
                    need
                } else {
                    [e.w, e.h]
                };
                if let Some((hid, header)) = header_info
                    && self.movable(header)
                {
                    let hb = crate::render::text::visual_bounds(header);
                    let header_w = (hb[2] - hb[0]).max(0.0);
                    let orig_center_diff = ((hb[0] + hb[2]) / 2.0 - (e.x + e.w / 2.0)).abs();
                    let is_centered = orig_center_diff <= (e.w * 0.15).max(16.0);
                    let target_vx = if is_centered {
                        (final_size[0] - header_w) / 2.0
                    } else {
                        pad
                    };
                    let vb_dx = hb[0] - header.x;
                    let vb_dy = hb[1] - header.y;
                    placements.insert(hid, [target_vx - vb_dx, pad - vb_dy]);
                }
                self.container_sizes.insert(c.to_owned(), final_size);
                final_size
            }
            None => {
                let mut need = [0.0_f32, 0.0];
                for (id, p) in &placements {
                    let Some(e) = self.elem(id) else { continue };
                    let [w, h] = if self.is_container(id) {
                        self.container_sizes.get(id).copied().unwrap_or([e.w, e.h])
                    } else {
                        [e.w, e.h]
                    };
                    need[0] = need[0].max(p[0] + w);
                    need[1] = need[1].max(p[1] + h);
                }
                need
            }
        };
        GroupOut { size, placements }
    }

    /// Swimlane top level: lanes stack, unlaned content forms a block at the end.
    fn place_swimlane_top(
        &self,
        units: &[Unit],
        interior: Point,
        placements: &mut BTreeMap<String, Point>,
    ) {
        let lanes: Vec<&Unit> = units
            .iter()
            .filter(|u| {
                u.container
                    .as_ref()
                    .is_some_and(|c| self.elem(c).is_some_and(|e| e.kind == "lane"))
                    || u.container.is_some()
            })
            .collect();
        let others: Vec<&Unit> = units
            .iter()
            .filter(|u| !lanes.iter().any(|l| l.rep == u.rep))
            .collect();
        let vertical = lanes.iter().any(|u| {
            u.container
                .as_ref()
                .and_then(|c| self.elem(c))
                .is_some_and(|e| {
                    matches!(
                        e.lane.as_ref().map(|l| l.orientation),
                        Some(LaneOrientation::Vertical)
                    )
                })
        });
        let mut cursor = if vertical { interior[0] } else { interior[1] };
        for u in &lanes {
            let at = if vertical {
                [cursor, interior[1]]
            } else {
                [interior[0], cursor]
            };
            for (id, off) in &u.offsets {
                placements.insert(id.clone(), [at[0] + off[0], at[1] + off[1]]);
            }
            if let Some(sub) = &u.container
                && let Some(inner) = self.sub_placements.get(sub)
            {
                for (id, p) in inner {
                    placements.insert(id.clone(), [at[0] + p[0], at[1] + p[1]]);
                }
            }
            cursor += if vertical {
                u.size[0] + self.opts.h_gap
            } else {
                u.size[1] + self.opts.v_gap
            };
        }
        if !others.is_empty() {
            let block_at = if vertical {
                [cursor, interior[1]]
            } else {
                [interior[0], cursor]
            };
            let specs: Vec<NodeSpec> = others
                .iter()
                .map(|u| match u.fixed {
                    Some(f) => NodeSpec::fixed_at(u.rep.clone(), u.size[0], u.size[1], f),
                    None => NodeSpec::new(u.rep.clone(), u.size[0], u.size[1]),
                })
                .collect();
            let edges: Vec<EdgeSpec> = self
                .unit_edges(units)
                .into_iter()
                .filter(|e| {
                    specs.iter().any(|s| s.id == e.from) && specs.iter().any(|s| s.id == e.to)
                })
                .collect();
            let mut gopts = self.opts.clone();
            gopts.kind = LayoutKind::Flow;
            gopts.direction = Some(if vertical {
                Direction::TopDown
            } else {
                Direction::LeftRight
            });
            gopts.origin = Some(block_at);
            gopts.columns = None;
            gopts.width = None;
            gopts.lane_order = Vec::new();
            gopts.root = None;
            let result = layout_nodes(&specs, &edges, &gopts);
            for u in &others {
                let at = result.at(&u.rep);
                for (id, off) in &u.offsets {
                    placements.insert(id.clone(), [at[0] + off[0], at[1] + off[1]]);
                }
            }
        }
    }

    /// Members of one lane in rank order along the lane axis.
    fn place_lane_members(
        &self,
        lane: &Element,
        units: &[Unit],
        interior: Point,
        placements: &mut BTreeMap<String, Point>,
    ) {
        let along_x = self.lane_along_x(lane);
        let mut ordered: Vec<&Unit> = units.iter().collect();
        ordered.sort_by_key(|u| {
            let rank = u
                .members
                .iter()
                .map(|m| self.global_rank.get(m).copied().unwrap_or(usize::MAX))
                .min()
                .unwrap_or(usize::MAX);
            (rank, u.order)
        });
        let cross: f32 = ordered
            .iter()
            .map(|u| if along_x { u.size[1] } else { u.size[0] })
            .fold(0.0_f32, f32::max);
        let mut cursor = if along_x { interior[0] } else { interior[1] };
        for u in ordered {
            let at = if along_x {
                [cursor, interior[1] + (cross - u.size[1]) / 2.0]
            } else {
                [interior[0] + (cross - u.size[0]) / 2.0, cursor]
            };
            for (id, off) in &u.offsets {
                placements.insert(id.clone(), [at[0] + off[0], at[1] + off[1]]);
            }
            if let Some(sub) = &u.container
                && let Some(inner) = self.sub_placements.get(sub)
            {
                for (id, p) in inner {
                    placements.insert(id.clone(), [at[0] + p[0], at[1] + p[1]]);
                }
            }
            cursor += if along_x {
                u.size[0] + self.opts.h_gap
            } else {
                u.size[1] + self.opts.v_gap
            };
        }
    }
}

/// The side-midpoint attach an elbow connector uses, independent of stored points
/// and of the route style the connector had before rerouting. Stable across passes.
fn side_midpoint(target: &Element, other: [f32; 4]) -> (Point, Point) {
    let c = crate::geometry::centre(target);
    let gap = |lo: f32, size: f32, olo: f32, osize: f32| (olo - lo - size).max(lo - olo - osize);
    let horizontal =
        gap(target.x, target.w, other[0], other[2]) >= gap(target.y, target.h, other[1], other[3]);
    let out = if horizontal {
        [
            if other[0] + other[2] / 2.0 >= c[0] {
                1.0
            } else {
                -1.0
            },
            0.0,
        ]
    } else {
        [
            0.0,
            if other[1] + other[3] / 2.0 >= c[1] {
                1.0
            } else {
                -1.0
            },
        ]
    };
    let at = [
        c[0] + out[0] * target.w / 2.0,
        c[1] + out[1] * target.h / 2.0,
    ];
    (
        crate::geometry::rotate(at, c, target.rotation),
        crate::geometry::rotate(out, [0.0, 0.0], target.rotation),
    )
}

fn nearest_out(target: &Element, at: Point) -> Point {
    let c = crate::geometry::centre(target);
    let local = crate::geometry::rotate(at, c, -target.rotation);
    let sides = [
        (local[0] - target.x, [-1.0, 0.0]),
        (target.x + target.w - local[0], [1.0, 0.0]),
        (local[1] - target.y, [0.0, -1.0]),
        (target.y + target.h - local[1], [0.0, 1.0]),
    ];
    let out = sides
        .into_iter()
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, o)| o)
        .unwrap_or([1.0, 0.0]);
    crate::geometry::rotate(out, [0.0, 0.0], target.rotation)
}

/// The endpoint routing should use for one connector end, and the direction it
/// leaves its target in. Unbound and unresolvable ends fall back to the drawn point.
fn connector_endpoint(
    doc: &Document,
    index: &BTreeMap<String, usize>,
    conn: &Element,
    start: bool,
    drawn: &[Point],
) -> (Point, Option<Point>) {
    let drawn_at = if start {
        drawn[0]
    } else {
        drawn[drawn.len() - 1]
    };
    let Some(b) = &conn.bindings else {
        return (drawn_at, None);
    };
    let (target_id, anchor, other_id) = if start {
        (b.start_id.clone(), b.start_anchor.clone(), b.end_id.clone())
    } else {
        (b.end_id.clone(), b.end_anchor.clone(), b.start_id.clone())
    };
    let Some(target_id) = target_id else {
        return (drawn_at, None);
    };
    let Some(&ti) = index.get(&target_id) else {
        return (drawn_at, None);
    };
    let target = &doc.elements[ti];
    let other_rect: [f32; 4] = match other_id
        .as_ref()
        .and_then(|id| index.get(id))
        .map(|&i| &doc.elements[i])
    {
        Some(o) => [o.x, o.y, o.w, o.h],
        None => {
            let p = if start {
                drawn[drawn.len() - 1]
            } else {
                drawn[0]
            };
            [p[0], p[1], 0.0, 0.0]
        }
    };
    match anchor {
        None => {
            let (at, out) = side_midpoint(target, other_rect);
            (at, Some(out))
        }
        Some(a) => {
            let other_c = [
                other_rect[0] + other_rect[2] / 2.0,
                other_rect[1] + other_rect[3] / 2.0,
            ];
            match crate::geometry::anchor_point(target, Some(a), Some(other_c)) {
                Some(at) => (at, Some(nearest_out(target, at))),
                None => (drawn_at, None),
            }
        }
    }
}

/// A short step out of an attach point, so the stored route leaves and arrives the
/// way the renderer attaches elbow connectors. Diagonal outs get no stub.
fn stub_point(at: Point, out: Option<Point>) -> Point {
    let Some(d) = out else { return at };
    let len = d[0].hypot(d[1]);
    if len <= 0.01 || (d[0].abs() > 0.01 && d[1].abs() > 0.01) {
        return at;
    }
    [at[0] + d[0] / len * 16.0, at[1] + d[1] / len * 16.0]
}

/// Reroutes connectors bound to placed elements (or themselves selected) around boxes.
/// Returns the rerouted ids in document order and their world routes.
fn route_connectors(
    doc: &mut Document,
    placed: &BTreeSet<String>,
    selected: &BTreeSet<String>,
    tree: &ContainmentTree,
    warnings: &mut Vec<String>,
) -> (Vec<String>, BTreeMap<String, Vec<Point>>) {
    let index: BTreeMap<String, usize> = doc
        .elements
        .iter()
        .enumerate()
        .map(|(i, e)| (e.id.clone(), i))
        .collect();
    let ancestors_of = |id: &str| -> BTreeSet<String> { tree.ancestors(id).into_iter().collect() };
    let mut rerouted = Vec::new();
    let mut routes = BTreeMap::new();
    let mut blocked_notes = 0usize;
    let smart_candidates: BTreeSet<String> = doc
        .elements
        .iter()
        .filter(|e| {
            matches!(e.kind.as_str(), "line" | "arrow")
                && !e.hidden
                && !e.locked
                && e.rotation == 0.0
                && e.style.smart_grid
        })
        .filter(|e| {
            let bound_here = e.bindings.as_ref().is_some_and(|b| {
                [&b.start_id, &b.end_id]
                    .into_iter()
                    .flatten()
                    .any(|t| placed.contains(t))
            });
            selected.contains(&e.id) || bound_here
        })
        .map(|e| e.id.clone())
        .collect();
    let candidates: Vec<String> = doc
        .elements
        .iter()
        .filter(|e| matches!(e.kind.as_str(), "line" | "arrow"))
        .map(|e| e.id.clone())
        .collect();
    for id in candidates {
        let Some(&ci) = index.get(&id) else { continue };
        if smart_candidates.contains(&id) {
            continue;
        }
        let conn = &doc.elements[ci];
        if conn.hidden || conn.locked || conn.rotation != 0.0 {
            continue;
        }
        let bound_here = conn.bindings.as_ref().is_some_and(|b| {
            [&b.start_id, &b.end_id]
                .into_iter()
                .flatten()
                .any(|t| placed.contains(t))
        });
        if !selected.contains(&id) && !bound_here {
            continue;
        }
        let end_ids: BTreeSet<String> = conn
            .bindings
            .as_ref()
            .map(|b| {
                [&b.start_id, &b.end_id]
                    .into_iter()
                    .flatten()
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        let excluded: BTreeSet<String> = end_ids
            .iter()
            .flat_map(|t| {
                let mut s = ancestors_of(t);
                s.insert(t.clone());
                s
            })
            .collect();
        let drawn = crate::geometry::arrow_points(doc, conn);
        if drawn.len() < 2 {
            blocked_notes += 1;
            continue;
        }
        let (start, start_out) = connector_endpoint(doc, &index, conn, true, &drawn);
        let (end, end_out) = connector_endpoint(doc, &index, conn, false, &drawn);
        let obstacles: Vec<Rect> = doc
            .elements
            .iter()
            .filter(|e| {
                !e.hidden
                    && is_layout_box(&e.kind)
                    && e.id != id
                    && !excluded.contains(&e.id)
                    // Compound children belong to their outer box; never treat them as obstacles.
                    && tree.effective_unit_root(&e.id) == e.id
                    // Descendants of an endpoint ride on it; they are not obstacles.
                    && !ancestors_of(&e.id).iter().any(|a| end_ids.contains(a))
            })
            .map(|e| [e.x, e.y, e.w, e.h])
            .collect();
        let start_stub = stub_point(start, start_out);
        let end_stub = stub_point(end, end_out);
        let routed = route_orthogonal(start_stub, end_stub, &obstacles, ROUTE_CLEARANCE);
        let mut full = Vec::with_capacity(routed.len() + 2);
        full.push(start);
        full.extend(routed);
        full.push(end);
        let route = simplify_points(full);
        let same = route.len() == drawn.len()
            && route
                .iter()
                .zip(&drawn)
                .all(|(a, b)| (a[0] - b[0]).abs() <= 0.01 && (a[1] - b[1]).abs() <= 0.01);
        if same {
            continue;
        }
        let min_x = route.iter().map(|p| p[0]).fold(f32::INFINITY, f32::min);
        let min_y = route.iter().map(|p| p[1]).fold(f32::INFINITY, f32::min);
        let max_x = route.iter().map(|p| p[0]).fold(f32::NEG_INFINITY, f32::max);
        let max_y = route.iter().map(|p| p[1]).fold(f32::NEG_INFINITY, f32::max);
        let e = &mut doc.elements[ci];
        e.x = min_x;
        e.y = min_y;
        e.w = max_x - min_x;
        e.h = max_y - min_y;
        e.points = route.iter().map(|p| [p[0] - min_x, p[1] - min_y]).collect();
        e.d = None;
        e.pressure.clear();
        e.time_ms.clear();
        e.tilt.clear();
        e.style.route = Route::Elbow;
        rerouted.push(id.clone());
        routes.insert(id, route);
    }
    if !smart_candidates.is_empty() {
        let smart = smart_grid::route_smart_selected(doc, &smart_candidates, tree);
        rerouted.extend(smart.rerouted);
        routes.extend(smart.routes);
        warnings.extend(smart.warnings);
        rerouted.sort_by_key(|id| index.get(id).copied().unwrap_or(usize::MAX));
    }
    if blocked_notes > 0 {
        warnings.push(format!(
            "{blocked_notes} connector(s) could not be rerouted (an end does not resolve) and were left as they are"
        ));
    }
    (rerouted, routes)
}

/// Lays out the selected elements of a document and returns the new document. Only
/// the given ids move: locked and rotated elements keep their exact geometry, lane
/// and frame parents keep their children inside them (resizing only when the parent
/// itself is selected and movable), groups keep their internal offsets, and bound
/// connectors follow their ends. Elements stay exactly the kinds they were.
pub fn layout_document(document: &Document, ids: &[String], opts: &LayoutOptions) -> LaidOut {
    let selected: BTreeSet<String> = ids.iter().cloned().collect();
    let index: BTreeMap<String, usize> = document
        .elements
        .iter()
        .enumerate()
        .map(|(i, e)| (e.id.clone(), i))
        .collect();
    let elem = |id: &str| index.get(id).map(|&i| &document.elements[i]);
    let tree = ContainmentTree::build(document);
    let header_texts: BTreeSet<String> = document
        .elements
        .iter()
        .filter(|e| tree.is_structural_container(&e.id))
        .filter_map(|e| tree.container_header_text(document, &e.id))
        .collect();
    // Element-level edges and ranks, for swimlane ordering and auto detection.
    let content: Vec<&Element> = document
        .elements
        .iter()
        .filter(|e| {
            selected.contains(&e.id)
                && !e.hidden
                && !e.pin
                && is_layout_box(&e.kind)
                && !tree.is_structural_container(&e.id)
                && !header_texts.contains(&e.id)
                && {
                    let root = tree.effective_unit_root(&e.id);
                    root == e.id || !selected.contains(root)
                }
        })
        .collect();
    let content_ids: BTreeSet<String> = content.iter().map(|e| e.id.clone()).collect();
    let specs: Vec<NodeSpec> = content
        .iter()
        .map(|e| {
            match tree
                .structural_parent_of(&e.id)
                .filter(|p| elem(p).is_some_and(|c| c.kind == "lane"))
            {
                Some(lane) => NodeSpec::in_lane(e.id.clone(), e.w, e.h, lane.to_owned()),
                None => NodeSpec::new(e.id.clone(), e.w, e.h),
            }
        })
        .collect();
    let elem_edges: Vec<EdgeSpec> = document
        .elements
        .iter()
        .filter(|e| matches!(e.kind.as_str(), "line" | "arrow"))
        .filter_map(|e| {
            let b = e.bindings.as_ref()?;
            let (a, c) = (b.start_id.as_ref()?, b.end_id.as_ref()?);
            let ra = tree.effective_unit_root(a.as_str());
            let rc = tree.effective_unit_root(c.as_str());
            (ra != rc && content_ids.contains(ra) && content_ids.contains(rc))
                .then(|| EdgeSpec::new(ra.to_owned(), rc.to_owned()))
        })
        .collect();
    let (rank_groups, _) = layered_ranks(&specs, &elem_edges);
    let mut global_rank = BTreeMap::new();
    for (gi, g) in rank_groups.iter().enumerate() {
        for &i in g {
            global_rank.insert(specs[i].id.clone(), gi);
        }
    }
    // Resolve the automatic kind and any direction override.
    let (kind, dir_override) =
        resolve_document_kind(document, &selected, &tree, &specs, &elem_edges, opts);
    let direction = dir_override.unwrap_or_else(|| opts.resolved_direction(kind));
    // Anchor: the requested origin, else the top-left of the top-level bounds.
    let group_origin = opts.origin.unwrap_or_else(|| {
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        for e in &document.elements {
            let top = tree.parent_of(&e.id).is_none();
            let involved = selected.contains(&e.id)
                || (tree.is_structural_container(&e.id)
                    && document.elements.iter().any(|d| {
                        selected.contains(&d.id) && tree.ancestors(&d.id).iter().any(|a| a == &e.id)
                    }));
            if top && involved && !e.hidden && e.kind != "scene" {
                min_x = min_x.min(e.x);
                min_y = min_y.min(e.y);
            }
        }
        if min_x.is_finite() {
            [min_x, min_y]
        } else {
            [0.0, 0.0]
        }
    });
    let mut lane_order = opts.lane_order.clone();
    if kind == LayoutKind::Swimlane && lane_order.is_empty() {
        for e in &document.elements {
            if e.kind == "lane" {
                lane_order.push(e.id.clone());
            }
        }
    }
    let mut ctx_opts = opts.clone();
    ctx_opts.lane_order = lane_order;
    let mut ctx = DocCtx {
        doc: document,
        opts: &ctx_opts,
        kind,
        direction,
        selected: selected.clone(),
        index: index.clone(),
        tree,
        warnings: Vec::new(),
        global_rank,
        group_origin,
        sub_placements: BTreeMap::new(),
        container_sizes: BTreeMap::new(),
        busy: BTreeSet::new(),
        content_units: Vec::new(),
    };
    let top = ctx.layout_group(None);
    let container_sizes = ctx.container_sizes.clone();
    let mut warnings = std::mem::take(&mut ctx.warnings);
    let tree = ctx.tree;
    let content_units = ctx.content_units;
    // Absolute placements.
    let mut placements: BTreeMap<String, Point> = top
        .placements
        .iter()
        .map(|(id, p)| (id.clone(), [p[0] + group_origin[0], p[1] + group_origin[1]]))
        .collect();
    // Global collision pass over movable content units against everything unplaced
    // and every locked box.
    let placed_ids: BTreeSet<String> = placements.keys().cloned().collect();
    let ancestors_of = |id: &str| -> BTreeSet<String> { tree.ancestors(id).into_iter().collect() };
    let related: BTreeSet<String> = placed_ids
        .iter()
        .flat_map(|id| {
            let mut s = ancestors_of(id);
            s.insert(id.clone());
            s
        })
        .collect();
    let mut obstacles: Vec<Rect> = Vec::new();
    for e in &document.elements {
        if e.hidden || !is_layout_box(&e.kind) {
            continue;
        }
        if tree.effective_unit_root(&e.id) != e.id {
            continue;
        }
        let is_locked_placed =
            placed_ids.contains(&e.id) && !(!e.locked && !e.hidden && e.rotation == 0.0);
        let unplaced_unrelated = !placed_ids.contains(&e.id)
            && !related.contains(&e.id)
            && !ancestors_of(&e.id).iter().any(|a| placed_ids.contains(a));
        if is_locked_placed || unplaced_unrelated {
            obstacles.push([e.x, e.y, e.w, e.h]);
        }
    }
    // One entry per content unit (groups and singles share their displacement).
    let mut seen_units: Vec<Vec<String>> = Vec::new();
    let mut unit_rects: Vec<Rect> = Vec::new();
    let mut unit_members: Vec<Vec<String>> = Vec::new();
    for u in &content_units {
        if u.locked || seen_units.iter().any(|m| m == &u.members) {
            continue;
        }
        seen_units.push(u.members.clone());
        let rect = union_rects(
            &u.members
                .iter()
                .filter(|m| tree.effective_unit_root(m) == *m)
                .filter_map(|m| {
                    placements.get(m).map(|p| {
                        [
                            p[0],
                            p[1],
                            elem(m).map_or(0.0, |e| e.w),
                            elem(m).map_or(0.0, |e| e.h),
                        ]
                    })
                })
                .collect::<Vec<_>>(),
        );
        unit_rects.push(rect);
        unit_members.push(u.members.clone());
    }
    let cleared = avoid_collisions(&unit_rects, &obstacles, opts.v_gap.clamp(0.0, 24.0));
    for (slot, members) in unit_members.iter().enumerate() {
        let delta = [
            cleared[slot][0] - unit_rects[slot][0],
            cleared[slot][1] - unit_rects[slot][1],
        ];
        if delta == [0.0, 0.0] {
            continue;
        }
        for m in members {
            if let Some(p) = placements.get_mut(m) {
                p[0] += delta[0];
                p[1] += delta[1];
            }
        }
    }
    // Apply placements; locked and rotated elements never move.
    let mut next = document.clone();
    let mut applied: BTreeMap<String, [f32; 4]> = BTreeMap::new();
    for e in next.elements.iter_mut() {
        let Some(&at) = placements.get(&e.id) else {
            continue;
        };
        let movable = !e.locked && !e.hidden && e.rotation == 0.0;
        let is_cont = tree.is_structural_container(&e.id);
        if !movable || (is_cont && !selected.contains(&e.id)) {
            placements.insert(e.id.clone(), [e.x, e.y]);
            continue;
        }
        applied.insert(e.id.clone(), [e.x, e.y, e.w, e.h]);
        e.x = at[0];
        e.y = at[1];
        if is_cont
            && let Some(size) = container_sizes.get(&e.id)
            && selected.contains(&e.id)
        {
            e.w = size[0];
            e.h = size[1];
        }
    }
    // Carry unplaced descendants (pins, labels, unselected children, unbound strokes)
    // with the nearest placed ancestor, respecting scope (only if selected or explicit parent).
    let deltas: BTreeMap<String, Point> = applied
        .iter()
        .filter_map(|(id, old)| {
            let p = placements.get(id)?;
            Some((id.clone(), [p[0] - old[0], p[1] - old[1]]))
                .filter(|d| d.1 != [0.0, 0.0] || tree.is_structural_container(id))
        })
        .collect();
    for e in next.elements.iter_mut() {
        if placements.contains_key(&e.id) || e.locked || e.hidden {
            continue;
        }
        if matches!(e.kind.as_str(), "line" | "arrow") {
            let is_bound = e
                .bindings
                .as_ref()
                .is_some_and(|b| b.start_id.is_some() || b.end_id.is_some());
            if is_bound {
                continue;
            }
        }
        let in_scope = selected.contains(&e.id);
        if !in_scope && !tree.parent_is_explicit(&e.id) {
            continue;
        }
        let mut cur = if in_scope {
            tree.parent_of(&e.id).map(str::to_owned)
        } else {
            e.parent.clone()
        };
        let mut seen = BTreeSet::new();
        while let Some(p) = cur {
            if let Some(d) = deltas.get(&p)
                && *d != [0.0, 0.0]
            {
                e.x += d[0];
                e.y += d[1];
                break;
            }
            if !seen.insert(p.clone()) {
                break;
            }
            cur = if in_scope {
                tree.parent_of(&p).map(str::to_owned)
            } else {
                elem(&p).and_then(|x| x.parent.clone())
            };
        }
    }
    // Overflow notes for containers whose content no longer fits.
    let mut overflowed: BTreeSet<String> = BTreeSet::new();
    for e in &next.elements {
        let Some(pid) = tree.parent_of(&e.id) else {
            continue;
        };
        if !tree.is_structural_container(pid) || e.hidden {
            continue;
        }
        let Some(after_parent) = next.elements.iter().find(|x| x.id == pid) else {
            continue;
        };
        let [ex0, ey0, ex1, ey1] = if e.kind == "text" {
            crate::render::text::visual_bounds(e)
        } else {
            [e.x, e.y, e.x + e.w, e.y + e.h]
        };
        let outside = ex0 < after_parent.x - 1.0
            || ey0 < after_parent.y - 1.0
            || ex1 > after_parent.x + after_parent.w + 1.0
            || ey1 > after_parent.y + after_parent.h + 1.0;
        if outside && overflowed.insert(pid.to_owned()) {
            warnings.push(format!(
                "content overflows {} {pid} after layout; the container was left at its size",
                after_parent.kind
            ));
        }
    }
    let moved: Vec<String> = next
        .elements
        .iter()
        .zip(&document.elements)
        .filter(|(a, b)| a.id == b.id && (a.x, a.y, a.w, a.h) != (b.x, b.y, b.w, b.h))
        .filter(|(a, _)| !matches!(a.kind.as_str(), "line" | "arrow"))
        .map(|(a, _)| a.id.clone())
        .collect();
    let placed_content: BTreeSet<String> = placements
        .keys()
        .filter(|id| elem(id).is_some_and(|e| is_layout_box(&e.kind)))
        .cloned()
        .collect();
    let (rerouted, routes) = if opts.route_connectors {
        route_connectors(&mut next, &placed_content, &selected, &tree, &mut warnings)
    } else {
        (Vec::new(), BTreeMap::new())
    };
    // Carried elements that moved but were not placed should not be reported as
    // connectors, and rerouted connectors are already listed separately.
    let final_moved: Vec<String> = moved
        .into_iter()
        .filter(|id| !rerouted.contains(id))
        .collect();
    let bounds = union_rects(
        &next
            .elements
            .iter()
            .filter(|e| placements.contains_key(&e.id))
            .map(|e| [e.x, e.y, e.w, e.h])
            .collect::<Vec<_>>(),
    );
    let resolved_root = match kind {
        LayoutKind::Tree | LayoutKind::MindMap => {
            if let Some(r) = opts.root.as_ref().filter(|r| content_ids.contains(*r)) {
                Some(r.clone())
            } else {
                let (parents, _) = tree_parents(&specs, &elem_edges);
                (0..specs.len())
                    .find(|&i| parents[i].is_none())
                    .or_else(|| (!specs.is_empty()).then_some(0))
                    .map(|i| specs[i].id.clone())
            }
        }
        LayoutKind::Radial => opts
            .root
            .as_ref()
            .filter(|r| content_ids.contains(*r))
            .cloned()
            .or_else(|| specs.first().map(|s| s.id.clone())),
        LayoutKind::Sequence => {
            if let Some(r) = opts.root.as_ref().filter(|r| content_ids.contains(*r)) {
                Some(r.clone())
            } else {
                let mut order: Vec<usize> = (0..specs.len()).collect();
                order.sort_by_key(|&i| {
                    let tall = specs[i].size[1] > specs[i].size[0] * 2.0;
                    (!tall, i)
                });
                if direction == Direction::RightLeft {
                    order.reverse();
                }
                order.first().map(|&i| specs[i].id.clone())
            }
        }
        _ => None,
    };
    LaidOut {
        document: next,
        moved: final_moved,
        rerouted,
        positions: placements,
        routes,
        bounds: Some(bounds),
        kind,
        direction,
        resolved_root,
        warnings,
    }
}

/// The result of rerouting connectors only: the new document plus what changed.
/// Boxes never move; only bound connectors in scope are redrawn around them.
#[derive(Clone, Debug)]
pub struct ReroutedDocument {
    pub document: Document,
    /// Connector ids whose stored points changed, in document order.
    pub rerouted: Vec<String>,
    /// Final world route for every rerouted connector.
    pub routes: BTreeMap<String, Vec<Point>>,
    /// How many bound connectors were in scope and eligible for rerouting.
    pub candidates: usize,
    pub warnings: Vec<String>,
}

/// Automatically recomputes every unlocked smart elbow connector in `doc`
/// after edits without moving any shapes. Locked, hidden, non-elbow and
/// non-smart connectors are left untouched (visible ones still act as
/// existing edges to avoid). Deterministic and idempotent.
pub fn reroute_smart(doc: &mut crate::scene::Document) {
    smart_grid::reroute_smart(doc);
}

/// Reroute bound connectors around obstacles without moving any box: the
/// standalone form of the routing pass layout_document runs after placing
/// nodes. A connector is a candidate when it is unlocked and unrotated and
/// either is itself in the given ids or is bound to an element in them.
/// Endpoints attach at the same side-midpoint anchors a full layout uses, so
/// rerouting twice is stable, and locked or unbound connectors are left
/// exactly as they are. This is the engine behind the editor's reroute command.
pub fn reroute_document(document: &Document, ids: &[String]) -> ReroutedDocument {
    let scope: BTreeSet<String> = ids.iter().cloned().collect();
    let mut candidates = 0usize;
    for e in &document.elements {
        if !matches!(e.kind.as_str(), "line" | "arrow") || e.hidden || e.locked || e.rotation != 0.0
        {
            continue;
        }
        let bound_here = e.bindings.as_ref().is_some_and(|b| {
            [&b.start_id, &b.end_id]
                .into_iter()
                .flatten()
                .any(|t| scope.contains(t))
        });
        if scope.contains(&e.id) || bound_here {
            candidates += 1;
        }
    }
    let mut next = document.clone();
    let mut warnings = Vec::new();
    let tree = ContainmentTree::build(document);
    let (rerouted, mut routes) = route_connectors(&mut next, &scope, &scope, &tree, &mut warnings);
    // A reroute that rewrites the points it found changes nothing: only ids
    // whose stored form actually differs count as rerouted, so a second pass
    // over its own output reports an empty reroute.
    let index: BTreeMap<&str, usize> = document
        .elements
        .iter()
        .enumerate()
        .map(|(i, e)| (e.id.as_str(), i))
        .collect();
    let rerouted: Vec<String> = rerouted
        .into_iter()
        .filter(|id| {
            index
                .get(id.as_str())
                .is_some_and(|&i| next.elements[i] != document.elements[i])
        })
        .collect();
    let kept: BTreeSet<&str> = rerouted.iter().map(String::as_str).collect();
    routes.retain(|id, _| kept.contains(id.as_str()));
    ReroutedDocument {
        document: next,
        rerouted,
        routes,
        candidates,
        warnings,
    }
}

/// Resolves automatic kind for a document selection and any direction override
/// (a collinear no-edge selection flows along its line).
fn resolve_document_kind(
    document: &Document,
    selected: &BTreeSet<String>,
    tree: &ContainmentTree,
    specs: &[NodeSpec],
    elem_edges: &[EdgeSpec],
    opts: &LayoutOptions,
) -> (LayoutKind, Option<Direction>) {
    if opts.kind != LayoutKind::Auto {
        return (opts.kind, None);
    }
    let has_lane = document.elements.iter().any(|e| {
        (selected.contains(&e.id) && e.kind == "lane")
            || (selected.contains(&e.id)
                && tree.structural_parent_of(&e.id).is_some_and(|p| {
                    document
                        .elements
                        .iter()
                        .any(|c| c.id == p && c.kind == "lane")
                }))
    });
    if has_lane {
        let vertical = document.elements.iter().any(|e| {
            e.kind == "lane"
                && matches!(
                    e.lane.as_ref().map(|l| l.orientation),
                    Some(LaneOrientation::Vertical)
                )
        });
        return (
            LayoutKind::Swimlane,
            Some(if vertical {
                Direction::LeftRight
            } else {
                Direction::TopDown
            }),
        );
    }
    let has_erd = document.elements.iter().any(|e| {
        selected.contains(&e.id)
            && e.kind == "table"
            && e.table.as_ref().is_some_and(|t| !t.row_ids.is_empty())
    });
    if has_erd {
        return (LayoutKind::Erd, None);
    }
    if elem_edges.is_empty() {
        if specs.len() >= 2 {
            let centres: Vec<Point> = document
                .elements
                .iter()
                .filter(|e| specs.iter().any(|s| s.id == e.id))
                .map(|e| [e.x + e.w / 2.0, e.y + e.h / 2.0])
                .collect();
            if centres.len() >= 2 {
                let level_y = centres.iter().all(|c| (c[1] - centres[0][1]).abs() <= 24.0);
                let level_x = centres.iter().all(|c| (c[0] - centres[0][0]).abs() <= 24.0);
                if level_y && !level_x {
                    return (LayoutKind::Flow, Some(Direction::LeftRight));
                }
                if level_x && !level_y {
                    return (LayoutKind::Flow, Some(Direction::TopDown));
                }
            }
        }
        return (LayoutKind::Grid, None);
    }
    (resolve_auto_pure(specs, elem_edges), None)
}

/// The MCP auto_layout tool: deterministic engines over the current selection scope
/// (ids or a group, a region, the selection, or the whole drawing), with an optional
/// preview that plans without applying. Locked and rotated elements never move,
/// lanes/framed parents and bindings are preserved, and connectors bound to moved
/// elements are rerouted orthogonally around boxes unless route_connectors is false.
pub(super) fn auto_layout_tool(
    draft: &mut Draft,
    arguments: &Value,
    host: &mut dyn Host,
) -> Outcome {
    let mut problems = Problems::default();
    let call = Object::read(
        arguments,
        "",
        &[
            ("ids", &["elements"]),
            ("region", &["area", "rect"]),
            ("scope", &["in"]),
            ("kind", &["layout", "engine", "algorithm"]),
            ("direction", &["dir"]),
            ("gap", &["spacing"]),
            ("h_gap", &["gap_x", "horizontal_gap"]),
            ("v_gap", &["gap_y", "vertical_gap"]),
            ("columns", &[]),
            ("at", &["origin"]),
            ("width", &[]),
            ("root", &["center", "centre"]),
            ("preview", &["dry_run"]),
            (
                "route_connectors",
                &["route", "routing", "avoid_collisions"],
            ),
        ],
        &mut problems,
    );
    let has_ids = call.has("ids");
    let has_region = call.has("region");
    let names = call.strings("ids", 500, &mut problems);
    let region = call.rect("region", &mut problems);
    let scope_word = call.one_of(
        "scope",
        &["selection", "ids", "region", "drawing"],
        |s| match s {
            "selection" => Some("selection"),
            "ids" => Some("ids"),
            "region" => Some("region"),
            "drawing" => Some("drawing"),
            _ => None,
        },
        &[
            ("selected", "selection"),
            ("current", "selection"),
            ("all", "drawing"),
            ("canvas", "drawing"),
            ("whole", "drawing"),
        ],
        &mut problems,
    );
    let kind = call
        .one_of(
            "kind",
            LayoutKind::NAMES,
            LayoutKind::parse,
            &[
                ("hierarchical", "flow"),
                ("layered", "graph"),
                ("dag", "graph"),
                ("dependency_graph", "graph"),
                ("depgraph", "graph"),
                ("org_chart", "tree"),
                ("orgchart", "tree"),
                ("mind_map", "mindmap"),
                ("mind-map", "mindmap"),
                ("lanes", "swimlane"),
                ("swimlanes", "swimlane"),
                ("er", "erd"),
                ("entity_relationship", "erd"),
                ("sequence_diagram", "sequence"),
            ],
            &mut problems,
        )
        .unwrap_or(LayoutKind::Auto);
    let direction = call.one_of(
        "direction",
        Direction::NAMES,
        Direction::parse,
        &[
            ("vertical", "tb"),
            ("top_down", "tb"),
            ("top-down", "tb"),
            ("down", "tb"),
            ("horizontal", "lr"),
            ("left_to_right", "lr"),
            ("right", "lr"),
            ("right_to_left", "rl"),
            ("left", "rl"),
            ("bottom_up", "bt"),
            ("bottom-up", "bt"),
            ("up", "bt"),
        ],
        &mut problems,
    );
    let gap = call.number("gap", 0.0..=1_000.0, &mut problems);
    let h_gap = call
        .number("h_gap", 0.0..=1_000.0, &mut problems)
        .or(gap)
        .unwrap_or(48.0);
    let v_gap = call
        .number("v_gap", 0.0..=1_000.0, &mut problems)
        .or(gap)
        .unwrap_or(48.0);
    let columns = call
        .integer("columns", 1..=100, &mut problems)
        .map(|n| n as usize);
    let at = call.point("at", &mut problems);
    let width = call.number("width", 1.0..=100_000.0, &mut problems);
    let root_name = call.id("root", &mut problems);
    let preview = call.flag("preview", &mut problems).unwrap_or(false);
    let route_connectors = call.flag("route_connectors", &mut problems).unwrap_or(true);
    let scope_error = |problems: &mut Problems, path: &str, msg: &str| {
        problems.add(path.to_owned(), msg.to_owned());
    };
    if has_ids && has_region {
        scope_error(&mut problems, "region", "give ids or region, not both");
    }
    let mode = match scope_word {
        Some("selection") => {
            if has_ids || has_region {
                scope_error(
                    &mut problems,
                    "scope",
                    "scope selection takes no ids or region",
                );
            }
            "selection"
        }
        Some("ids") => {
            if !has_ids {
                scope_error(&mut problems, "ids", "required with scope ids");
            }
            if has_region {
                scope_error(&mut problems, "scope", "scope ids takes no region");
            }
            "ids"
        }
        Some("region") => {
            if !has_region {
                scope_error(&mut problems, "region", "required with scope region");
            }
            "region"
        }
        Some("drawing") => {
            if has_ids || has_region {
                scope_error(
                    &mut problems,
                    "scope",
                    "scope drawing takes neither ids nor region",
                );
            }
            "drawing"
        }
        _ => {
            if has_ids {
                "ids"
            } else if has_region {
                "region"
            } else {
                "drawing"
            }
        }
    };
    let resolved: Vec<String> = if mode == "ids" && has_ids && !has_region {
        if names.is_empty() && problems.is_empty() {
            problems.add("ids", "is empty");
        }
        draft.resolve(&names, "ids", &mut problems)
    } else {
        Vec::new()
    };
    let root = match &root_name {
        Some(name) => {
            let got = draft.resolve(std::slice::from_ref(name), "root", &mut problems);
            if got.len() == 1 {
                got.into_iter().next()
            } else {
                if got.len() > 1 {
                    problems.add("root", "must name one element, not a group");
                }
                None
            }
        }
        None => None,
    };
    problems.check()?;
    let ids: Vec<String> = match mode {
        "ids" => resolved,
        "region" => {
            let [x, y, w, h] = region.expect("region scope checked");
            ids_in(&draft.document, [x, y, x + w, y + h])
        }
        "selection" => {
            if draft.selection.is_empty() {
                return Err(Problems::one(
                    "scope",
                    "nothing is selected; select elements first, or use ids, region or drawing",
                ));
            }
            draft.selection.clone()
        }
        _ => draft
            .document
            .elements
            .iter()
            .map(|e| e.id.clone())
            .collect(),
    };
    if mode == "region" && ids.is_empty() {
        return Ok(ToolResult::ok(json!({
            "revision": draft.revision,
            "preview": preview,
            "changed": 0,
            "ids": [],
            "kind": kind.name(),
            "note": "Nothing is in this region, so nothing was laid out; the rest of the drawing was left alone.",
        })));
    }
    if let Some(id) = ids.iter().find(|id| !draft.may_edit(id)) {
        problems.add(
            "ids",
            format!(
                "{id} is outside what this request may change: {}",
                draft.scope.describe()
            ),
        );
        problems.check()?;
    }
    let mut opts = LayoutOptions {
        kind,
        direction,
        h_gap,
        v_gap,
        columns,
        origin: at.or_else(|| region.map(|[x, y, _, _]| [x, y])),
        width: width.or_else(|| region.map(|[_, _, w, _]| w)),
        root,
        lane_order: Vec::new(),
        route_connectors,
    };
    if at.is_none() && mode != "region" {
        opts.origin = None;
    }
    let mut laid = layout_document(&draft.document, &ids, &opts);
    let mut skipped: Vec<String> = Vec::new();
    for e in laid.document.elements.iter_mut() {
        let Some(orig) = draft.element(&e.id).cloned() else {
            continue;
        };
        if *e != orig && (!draft.may_edit(&e.id) || orig.locked) {
            *e = orig;
            skipped.push(e.id.clone());
        }
    }
    if !skipped.is_empty() {
        for id in &skipped {
            laid.moved.retain(|m| m != id);
            laid.rerouted.retain(|m| m != id);
            laid.routes.remove(id);
            if let Some(o) = draft.element(id) {
                laid.positions.insert(id.clone(), [o.x, o.y]);
            }
        }
        laid.warnings.push(format!(
            "{} element(s) kept their place because this request may not change them: {}",
            skipped.len(),
            skipped.join(", ")
        ));
    }
    let changed_ids: Vec<String> = laid
        .document
        .elements
        .iter()
        .zip(&draft.document.elements)
        .filter(|(a, b)| a != b)
        .map(|(a, _)| a.id.clone())
        .collect();
    let warnings = laid.warnings.clone();
    if preview {
        let positions: serde_json::Map<String, Value> = laid
            .positions
            .iter()
            .map(|(id, p)| (id.clone(), json!([p[0], p[1]])))
            .collect();
        let routes: serde_json::Map<String, Value> = laid
            .routes
            .iter()
            .map(|(id, pts)| {
                (
                    id.clone(),
                    json!(pts.iter().map(|p| json!([p[0], p[1]])).collect::<Vec<_>>()),
                )
            })
            .collect();
        return Ok(ToolResult::ok(json!({
            "revision": draft.revision,
            "preview": true,
            "kind": laid.kind.name(),
            "direction": laid.direction.name(),
            "changed": changed_ids.len(),
            "moved": laid.moved,
            "rerouted": laid.rerouted,
            "ids": ids,
            "positions": positions,
            "routes": routes,
            "bounds": laid.bounds.map(|b| json!([b[0], b[1], b[2], b[3]])),
            "layout_warnings": warnings,
            "note": "Preview only; nothing was changed. Repeat without preview to apply.",
        })));
    }
    if changed_ids.is_empty() {
        return Ok(ToolResult::ok(json!({
            "revision": draft.revision,
            "preview": false,
            "kind": laid.kind.name(),
            "direction": laid.direction.name(),
            "changed": 0,
            "moved": [],
            "rerouted": [],
            "ids": ids,
            "layout_warnings": warnings,
            "note": "Already laid out; nothing moved.",
        })));
    }
    let rerouted = laid.rerouted.clone();
    let moved_ids = laid.moved.clone();
    let layout_kind = laid.kind;
    let layout_dir = laid.direction;
    draft.accept(laid.document, None, host)?;
    let mut answer = receipt(draft, &changed_ids, review::off_canvas(draft, &changed_ids));
    answer.value["changed"] = json!(changed_ids.len());
    answer.value["preview"] = json!(false);
    answer.value["kind"] = json!(layout_kind.name());
    answer.value["direction"] = json!(layout_dir.name());
    answer.value["moved"] = json!(moved_ids);
    answer.value["rerouted"] = json!(rerouted);
    answer.value["layout_warnings"] = json!(warnings);
    Ok(answer)
}

/// The MCP tool definition for auto_layout, in every profile. Headless callers also
/// pass id and revision, as with every headless edit tool.
pub fn tool_value(profile: Profile) -> Value {
    let mut properties = json!({
        "ids": {"type":"array","items":{"type":"string"},"description":"Ids or group names"},
        "region": {"type":"array","items":{"type":"number"},"minItems":4,"maxItems":4,"description":"[x, y, w, h] in world units"},
        "scope": {"type":"string","enum":["selection","ids","region","drawing"],"description":"Where the elements come from; ids/region imply it, default is the whole drawing"},
        "kind": {"type":"string","enum":["auto","flow","graph","tree","mindmap","radial","swimlane","erd","sequence","grid","masonry"]},
        "direction": {"type":"string","enum":["tb","lr","rl","bt"]},
        "gap": {"type":"number","description":"Gap used for both axes when h_gap/v_gap are absent"},
        "h_gap": {"type":"number"},
        "v_gap": {"type":"number"},
        "columns": {"type":"integer","minimum":1,"maximum":100},
        "at": {"type":"array","items":{"type":"number"},"minItems":2,"maxItems":2,"description":"Top-left the layout starts at"},
        "width": {"type":"number","description":"Target width for grid/masonry columns"},
        "root": {"type":"string","description":"Centre/root element for tree, mindmap, radial and sequence"},
        "preview": {"type":"boolean","description":"Plan only: return positions and routes without changing anything"},
        "route_connectors": {"type":"boolean","description":"Reroute bound connectors orthogonally around boxes (default true)"},
    });
    let mut required: Vec<Value> = Vec::new();
    if profile == Profile::Headless {
        properties.as_object_mut().expect("object").insert(
            "id".into(),
            json!({"type":"string","description":"Drawing id"}),
        );
        properties.as_object_mut().expect("object").insert(
            "revision".into(),
            json!({"type":"integer","description":"Latest revision"}),
        );
        required = vec![json!("id"), json!("revision")];
    }
    let mut schema = json!({"type":"object","properties":properties});
    if !required.is_empty() {
        schema["required"] = json!(required);
    }
    json!({
        "name": "auto_layout",
        "title": "Auto-layout elements",
        "description": r##"Deterministic layout engines: flow, graph (LR dependency, cycles ok), tree/mindmap, radial, swimlane, erd, sequence, grid or masonry. Scope by ids/group, region [x,y,w,h], scope selection, or the whole drawing by default. Locked/rotated stay put, lanes/parents/groups/bindings preserved, bound connectors rerouted orthogonally around boxes. preview:true plans without applying. Example: {"kind":"grid","region":[40,40,900,600],"preview":true}"##,
        "inputSchema": schema,
        "annotations": {"readOnlyHint": false, "destructiveHint": false, "idempotentHint": false, "openWorldHint": false},
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas_api::testing::Recorder;
    use crate::canvas_api::{Draft, Mode, Profile, call};
    use crate::scene::{Bindings, LaneOrientation};

    fn node(id: &str, w: f32, h: f32) -> NodeSpec {
        NodeSpec::new(id, w, h)
    }

    fn edge(a: &str, b: &str) -> EdgeSpec {
        EdgeSpec::new(a, b)
    }

    fn opts(kind: LayoutKind) -> LayoutOptions {
        LayoutOptions {
            kind,
            ..LayoutOptions::default()
        }
    }

    fn boxed(id: &str, x: f32, y: f32, w: f32, h: f32) -> Element {
        let mut e = Element::new("rect", x, y);
        e.id = id.into();
        (e.x, e.y, e.w, e.h) = (x, y, w, h);
        e
    }

    fn bound(id: &str, from: &str, to: &str) -> Element {
        let mut e = Element::new("arrow", 0.0, 0.0);
        e.id = id.into();
        e.points = vec![[0.0, 0.0], [10.0, 0.0]];
        e.bindings = Some(Bindings {
            start_id: Some(from.into()),
            end_id: Some(to.into()),
            ..Default::default()
        });
        e
    }

    fn doc(elements: Vec<Element>) -> Document {
        Document {
            elements,
            ..Document::default()
        }
    }

    fn rects_of(result: &LayoutResult, nodes: &[NodeSpec]) -> Vec<(String, Rect)> {
        nodes
            .iter()
            .filter_map(|n| {
                result
                    .position(&n.id)
                    .map(|p| (n.id.clone(), [p[0], p[1], n.size[0], n.size[1]]))
            })
            .collect()
    }

    fn assert_clear(result: &LayoutResult, nodes: &[NodeSpec]) {
        let rects = rects_of(result, nodes);
        for (i, (ia, a)) in rects.iter().enumerate() {
            for (ib, b) in rects.iter().skip(i + 1) {
                assert!(!rects_overlap(*a, *b), "{ia} and {ib} overlap: {a:?} {b:?}");
            }
        }
    }

    fn segment_crosses(a: Point, b: Point, r: Rect) -> bool {
        let c = corners(r);
        if a[1] == b[1] {
            let y = a[1];
            y > c[1] && y < c[3] && a[0].max(b[0]) > c[0] && a[0].min(b[0]) < c[2]
        } else if a[0] == b[0] {
            let x = a[0];
            x > c[0] && x < c[2] && a[1].max(b[1]) > c[1] && a[1].min(b[1]) < c[3]
        } else {
            true
        }
    }

    #[test]
    fn flow_ranks_run_top_down_and_repeat_exactly() {
        let nodes = vec![
            node("c", 100.0, 40.0),
            node("a", 100.0, 40.0),
            node("b", 100.0, 40.0),
        ];
        let edges = vec![edge("a", "b"), edge("b", "c")];
        let first = layout_nodes(&nodes, &edges, &opts(LayoutKind::Flow));
        let second = layout_nodes(&nodes, &edges, &opts(LayoutKind::Flow));
        assert_eq!(first, second, "same input, same layout");
        assert!(first.at("a")[1] < first.at("b")[1]);
        assert!(first.at("b")[1] < first.at("c")[1]);
        assert_clear(&first, &nodes);
    }

    #[test]
    fn graph_goes_left_to_right_and_reports_the_cycle_as_a_back_edge() {
        let nodes = vec![
            node("a", 100.0, 40.0),
            node("b", 100.0, 40.0),
            node("c", 100.0, 40.0),
        ];
        let edges = vec![
            edge("a", "b"),
            edge("b", "c"),
            edge("c", "a"),
            edge("a", "a"),
        ];
        let result = layout_nodes(&nodes, &edges, &opts(LayoutKind::Graph));
        assert!(result.at("a")[0] < result.at("b")[0]);
        assert!(result.at("b")[0] < result.at("c")[0]);
        assert_eq!(result.back_edges.len(), 2, "{:?}", result.back_edges);
        assert!(
            result.warnings.iter().any(|w| w.contains("back edge")),
            "{:?}",
            result.warnings
        );
        assert_clear(&result, &nodes);
    }

    #[test]
    fn tree_root_sits_centred_above_its_children() {
        let nodes = vec![
            node("root", 100.0, 40.0),
            node("l", 100.0, 40.0),
            node("r", 100.0, 40.0),
        ];
        let edges = vec![edge("root", "l"), edge("root", "r")];
        let result = layout_nodes(&nodes, &edges, &opts(LayoutKind::Tree));
        let root_c = result.at("root")[0] + 50.0;
        let mid = (result.at("l")[0] + 50.0 + result.at("r")[0] + 50.0) / 2.0;
        assert!(
            (root_c - mid).abs() < 1.0,
            "root {root_c} children mid {mid}"
        );
        assert!(result.at("root")[1] < result.at("l")[1]);
        assert_clear(&result, &nodes);
    }

    #[test]
    fn mindmap_puts_the_root_between_its_branches() {
        let nodes = vec![
            node("idea", 120.0, 50.0),
            node("a", 100.0, 40.0),
            node("b", 100.0, 40.0),
            node("c", 100.0, 40.0),
            node("d", 100.0, 40.0),
        ];
        let edges = vec![
            edge("idea", "a"),
            edge("idea", "b"),
            edge("idea", "c"),
            edge("idea", "d"),
        ];
        let result = layout_nodes(&nodes, &edges, &opts(LayoutKind::MindMap));
        let root_x = result.at("idea")[0];
        assert!(
            ["a", "b", "c", "d"]
                .iter()
                .any(|id| result.at(id)[0] < root_x)
        );
        assert!(
            ["a", "b", "c", "d"]
                .iter()
                .any(|id| result.at(id)[0] > root_x)
        );
        assert_clear(&result, &nodes);
    }

    #[test]
    fn radial_places_a_centre_and_a_clear_ring() {
        let nodes = vec![
            node("o", 80.0, 80.0),
            node("a", 80.0, 40.0),
            node("b", 80.0, 40.0),
            node("c", 80.0, 40.0),
            node("d", 80.0, 40.0),
        ];
        let edges = vec![
            edge("o", "a"),
            edge("o", "b"),
            edge("o", "c"),
            edge("o", "d"),
        ];
        let result = layout_nodes(&nodes, &edges, &opts(LayoutKind::Radial));
        let centre = [result.at("o")[0] + 40.0, result.at("o")[1] + 40.0];
        for id in ["a", "b", "c", "d"] {
            let p = [result.at(id)[0] + 40.0, result.at(id)[1] + 20.0];
            let d = (p[0] - centre[0]).hypot(p[1] - centre[1]);
            assert!(d > 120.0, "{id} distance {d}");
        }
        assert_clear(&result, &nodes);
    }

    #[test]
    fn grid_is_row_major_and_masonry_stacks_the_shortest_column() {
        let nodes: Vec<NodeSpec> = ["a", "b", "c", "d"]
            .iter()
            .map(|id| node(id, 100.0, 40.0))
            .collect();
        let mut go = opts(LayoutKind::Grid);
        go.columns = Some(2);
        let grid = layout_nodes(&nodes, &[], &go);
        assert!(grid.at("b")[0] > grid.at("a")[0]);
        assert_eq!(grid.at("a")[1], grid.at("b")[1]);
        assert!(grid.at("c")[1] > grid.at("a")[1]);
        assert_clear(&grid, &nodes);

        let tall = vec![
            node("tall", 200.0, 200.0),
            node("s1", 200.0, 40.0),
            node("s2", 200.0, 40.0),
            node("s3", 200.0, 40.0),
        ];
        let mut mo = opts(LayoutKind::Masonry);
        mo.columns = Some(2);
        let masonry = layout_nodes(&tall, &[], &mo);
        assert_ne!(masonry.at("s1")[0], masonry.at("tall")[0]);
        assert_eq!(masonry.at("s1")[0], masonry.at("s2")[0]);
        assert!(masonry.at("s2")[1] > masonry.at("s1")[1]);
        assert_clear(&masonry, &tall);
    }

    #[test]
    fn sequence_is_one_row_with_lifelines_first() {
        let nodes = vec![
            node("a", 100.0, 40.0),
            node("life", 40.0, 300.0),
            node("b", 100.0, 40.0),
        ];
        let result = layout_nodes(&nodes, &[], &opts(LayoutKind::Sequence));
        assert!(result.at("life")[0] < result.at("a")[0]);
        assert!(result.at("a")[0] < result.at("b")[0]);
        assert_eq!(result.at("a")[1], result.at("b")[1]);
    }

    #[test]
    fn swimlane_pure_groups_by_lane_in_order() {
        let nodes = vec![
            NodeSpec::in_lane("d1", 100.0, 40.0, "dev"),
            NodeSpec::in_lane("o1", 100.0, 40.0, "ops"),
            NodeSpec::in_lane("o2", 100.0, 40.0, "ops"),
        ];
        let mut o = opts(LayoutKind::Swimlane);
        o.lane_order = vec!["ops".into(), "dev".into()];
        let result = layout_nodes(&nodes, &[edge("o1", "o2")], &o);
        assert!(result.at("o1")[1] < result.at("d1")[1], "ops lane first");
        assert!(result.at("o2")[0] > result.at("o1")[0], "along the lane");
        assert_clear(&result, &nodes);
    }

    #[test]
    fn erd_layers_left_to_right() {
        let nodes = vec![
            node("order", 140.0, 80.0),
            node("customer", 140.0, 80.0),
            node("line", 140.0, 80.0),
            node("sku", 140.0, 80.0),
        ];
        let edges = vec![
            edge("customer", "order"),
            edge("order", "line"),
            edge("sku", "line"),
        ];
        let result = layout_nodes(&nodes, &edges, &opts(LayoutKind::Erd));
        assert_eq!(result.at("customer")[0], result.at("sku")[0]);
        assert!(result.at("customer")[0] < result.at("order")[0]);
        assert!(result.at("order")[0] < result.at("line")[0]);
        assert_clear(&result, &nodes);
    }

    #[test]
    fn avoid_collisions_pushes_down_and_leaves_clean_rects_alone() {
        let rects = vec![[0.0, 0.0, 100.0, 50.0], [0.0, 10.0, 100.0, 50.0]];
        let out = avoid_collisions(&rects, &[], 10.0);
        assert_eq!(out[0], rects[0]);
        assert_eq!(out[1][1], 60.0);
        let clean = avoid_collisions(
            &[[0.0, 0.0, 10.0, 10.0]],
            &[[100.0, 100.0, 10.0, 10.0]],
            5.0,
        );
        assert_eq!(clean[0], [0.0, 0.0, 10.0, 10.0]);
    }

    #[test]
    fn fixed_nodes_keep_their_place_in_pure_layouts() {
        let nodes = vec![
            NodeSpec::fixed_at("pin", 100.0, 40.0, [500.0, 500.0]),
            node("a", 100.0, 40.0),
            node("b", 100.0, 40.0),
        ];
        let mut go = opts(LayoutKind::Grid);
        go.columns = Some(3);
        go.origin = Some([480.0, 480.0]);
        let result = layout_nodes(&nodes, &[], &go);
        assert_eq!(result.at("pin"), [500.0, 500.0]);
        assert_clear(&result, &nodes);
    }

    #[test]
    fn orthogonal_routes_avoid_box_interiors() {
        let route = route_orthogonal(
            [0.0, 30.0],
            [300.0, 30.0],
            &[[140.0, -20.0, 60.0, 100.0]],
            10.0,
        );
        assert!(route.len() > 2, "detour expected: {route:?}");
        for w in route.windows(2) {
            let (a, b) = (w[0], w[1]);
            assert!(a[0] == b[0] || a[1] == b[1], "orthogonal segment");
            assert!(
                !segment_crosses(a, b, [140.0, -20.0, 60.0, 100.0]),
                "segment {a:?} {b:?} crosses the box"
            );
        }
        assert_eq!(route[0], [0.0, 30.0]);
        assert_eq!(*route.last().unwrap(), [300.0, 30.0]);
        let again = route_orthogonal(
            [0.0, 30.0],
            [300.0, 30.0],
            &[[140.0, -20.0, 60.0, 100.0]],
            10.0,
        );
        assert_eq!(route, again, "routing is deterministic");
    }

    #[test]
    fn document_flow_keeps_bindings_kinds_and_locked_geometry() {
        let mut locked = boxed("pin", 700.0, 500.0, 160.0, 80.0);
        locked.locked = true;
        let d = doc(vec![
            boxed("a", 600.0, 600.0, 120.0, 50.0),
            boxed("b", 0.0, 700.0, 120.0, 50.0),
            boxed("c", 300.0, 50.0, 120.0, 50.0),
            locked.clone(),
            bound("ab", "a", "b"),
            bound("bc", "b", "c"),
        ]);
        let laid = layout_document(
            &d,
            &["a".into(), "b".into(), "c".into(), "pin".into()],
            &opts(LayoutKind::Flow),
        );
        let get = |id: &str| laid.document.elements.iter().find(|e| e.id == id).unwrap();
        assert_eq!(get("pin"), &locked, "locked element is exact");
        assert!(get("a").y < get("b").y && get("b").y < get("c").y);
        for id in ["a", "b", "c", "pin"] {
            let want = d.elements.iter().find(|e| e.id == id).unwrap();
            assert_eq!(get(id).kind, want.kind, "{id} stays editable in kind");
        }
        let ab = get("ab");
        assert_eq!(ab.bindings.as_ref().unwrap().start_id.as_deref(), Some("a"));
        assert_eq!(ab.bindings.as_ref().unwrap().end_id.as_deref(), Some("b"));
        assert_eq!(laid.document.elements.len(), d.elements.len());
        // A second pass over its own output moves nothing.
        let again = layout_document(
            &laid.document,
            &["a".into(), "b".into(), "c".into(), "pin".into()],
            &opts(LayoutKind::Flow),
        );
        assert!(
            again.moved.is_empty(),
            "idempotent: {:?} first={:?} second={:?}",
            again.moved,
            laid.positions,
            again.positions
        );
        assert_eq!(again.document, laid.document);
    }

    #[test]
    fn swimlane_document_keeps_children_in_their_lanes_and_resizes_them() {
        let mut lane1 = crate::architecture::lane(0.0, 0.0, LaneOrientation::Horizontal, "Ops");
        lane1.id = "lane-ops".into();
        (lane1.x, lane1.y, lane1.w, lane1.h) = (0.0, 0.0, 900.0, 400.0);
        let mut lane2 = crate::architecture::lane(0.0, 500.0, LaneOrientation::Horizontal, "Dev");
        lane2.id = "lane-dev".into();
        (lane2.x, lane2.y, lane2.w, lane2.h) = (0.0, 500.0, 900.0, 400.0);
        let mut o1 = boxed("o1", 700.0, 200.0, 120.0, 50.0);
        o1.parent = Some("lane-ops".into());
        let mut o2 = boxed("o2", 100.0, 300.0, 120.0, 50.0);
        o2.parent = Some("lane-ops".into());
        let mut d1 = boxed("d1", 800.0, 800.0, 120.0, 50.0);
        d1.parent = Some("lane-dev".into());
        let d = doc(vec![lane1, lane2, o1, o2, d1, bound("oo", "o1", "o2")]);
        let ids = ["lane-ops", "lane-dev", "o1", "o2", "d1"]
            .iter()
            .map(|s| s.to_string())
            .collect::<Vec<_>>();
        let laid = layout_document(&d, &ids, &opts(LayoutKind::Swimlane));
        let get = |id: &str| laid.document.elements.iter().find(|e| e.id == id).unwrap();
        for (child, lane) in [("o1", "lane-ops"), ("o2", "lane-ops"), ("d1", "lane-dev")] {
            let c = get(child);
            let l = get(lane);
            assert_eq!(c.parent.as_deref(), Some(lane), "{child} keeps its lane");
            assert!(
                c.x >= l.x
                    && c.y >= l.y
                    && c.x + c.w <= l.x + l.w + 1.0
                    && c.y + c.h <= l.y + l.h + 1.0,
                "{child} inside {lane}: {c:?} in {l:?}"
            );
        }
        assert!(
            get("lane-ops").y < get("lane-dev").y,
            "lanes stack in order"
        );
        assert!(
            get("lane-ops").h < 400.0,
            "resized lane shrinks to its content"
        );
        assert!(get("o2").x > get("o1").x, "rank order along the lane");
    }

    #[test]
    fn document_routing_detours_a_bound_connector_around_a_box() {
        let d = doc(vec![
            boxed("a", 0.0, 0.0, 100.0, 60.0),
            boxed("b", 900.0, 400.0, 100.0, 60.0),
            boxed("block", 170.0, -20.0, 60.0, 100.0),
            bound("call", "a", "b"),
        ]);
        let mut o = opts(LayoutKind::Flow);
        o.direction = Some(Direction::LeftRight);
        o.h_gap = 200.0;
        o.origin = Some([0.0, 0.0]);
        let laid = layout_document(&d, &["a".into(), "b".into()], &o);
        assert_eq!(laid.rerouted, vec!["call".to_string()]);
        let route = laid.routes.get("call").expect("route recorded");
        for w in route.windows(2) {
            assert!(w[0][0] == w[1][0] || w[0][1] == w[1][1], "orthogonal");
            assert!(
                !segment_crosses(w[0], w[1], [170.0, -20.0, 60.0, 100.0]),
                "route crosses the block: {route:?}"
            );
        }
        let call = laid
            .document
            .elements
            .iter()
            .find(|e| e.id == "call")
            .unwrap();
        assert_eq!(call.style.route, Route::Elbow);
        assert_eq!(call.bindings.as_ref().unwrap().end_id.as_deref(), Some("b"));
        assert!(call.points.len() >= 3, "stored intermediate points");
    }

    #[test]
    fn reroute_only_moves_no_box_and_detours_bound_connectors() {
        let mut locked_conn = bound("held", "a", "b");
        locked_conn.locked = true;
        let mut loose = Element::new("arrow", 0.0, 0.0);
        loose.id = "loose".into();
        loose.points = vec![[0.0, 0.0], [300.0, 0.0]];
        loose.x = 0.0;
        loose.y = 0.0;
        loose.w = 300.0;
        let d = doc(vec![
            boxed("a", 0.0, 0.0, 100.0, 60.0),
            boxed("b", 400.0, 0.0, 100.0, 60.0),
            boxed("block", 170.0, -20.0, 60.0, 100.0),
            bound("call", "a", "b"),
            locked_conn,
            loose.clone(),
        ]);
        let out = reroute_document(&d, &["a".into(), "b".into()]);
        assert_eq!(out.candidates, 1, "only the unlocked bound connector");
        assert_eq!(out.rerouted, vec!["call".to_string()]);
        let get = |id: &str| out.document.elements.iter().find(|e| e.id == id).unwrap();
        for id in ["a", "b", "block"] {
            let want = d.elements.iter().find(|e| e.id == id).unwrap();
            assert_eq!(get(id), want, "{id} keeps its exact box");
        }
        assert_eq!(get("loose"), &loose, "unbound connectors are untouched");
        let route = out.routes.get("call").expect("route recorded");
        for w in route.windows(2) {
            assert!(w[0][0] == w[1][0] || w[0][1] == w[1][1], "orthogonal");
            assert!(
                !segment_crosses(w[0], w[1], [170.0, -20.0, 60.0, 100.0]),
                "route crosses the block: {route:?}"
            );
        }
        assert_eq!(
            get("call").bindings.as_ref().unwrap().end_id.as_deref(),
            Some("b")
        );
        // The second pass over its own output reroutes nothing.
        let again = reroute_document(&out.document, &["a".into(), "b".into()]);
        assert!(again.rerouted.is_empty(), "stable: {:?}", again.rerouted);
        assert_eq!(again.document, out.document);
    }

    #[test]
    fn a_child_layout_never_moves_its_unselected_lane() {
        let mut lane = crate::architecture::lane(100.0, 100.0, LaneOrientation::Horizontal, "Ops");
        lane.id = "lane".into();
        (lane.x, lane.y, lane.w, lane.h) = (100.0, 100.0, 900.0, 400.0);
        let mut child = boxed("child", 700.0, 300.0, 120.0, 50.0);
        child.parent = Some("lane".into());
        let mut other = boxed("other", 200.0, 180.0, 120.0, 50.0);
        other.parent = Some("lane".into());
        let d = doc(vec![lane.clone(), child, other]);
        let laid = layout_document(&d, &["child".into()], &opts(LayoutKind::Grid));
        let get = |id: &str| laid.document.elements.iter().find(|e| e.id == id).unwrap();
        assert_eq!(
            get("lane"),
            &lane,
            "the unselected lane keeps its exact box"
        );
        let c = get("child");
        let l = get("lane");
        assert!(
            c.x >= l.x && c.y >= l.y && c.x + c.w <= l.x + l.w && c.y + c.h <= l.y + l.h,
            "child stays inside its lane: {c:?}"
        );
        assert_eq!(get("other").x, 200.0, "unselected lane-mates stay put");
    }

    fn draft_of(d: Document) -> Draft {
        Draft::new(d, 0, Profile::Headless, Mode::Diagram)
    }

    #[test]
    fn tool_preview_changes_nothing_and_apply_moves_once() {
        let d = doc(vec![
            boxed("a", 600.0, 600.0, 120.0, 50.0),
            boxed("b", 0.0, 700.0, 120.0, 50.0),
            bounded_pair(),
        ]);
        let mut draft = draft_of(d.clone());
        let preview = call(
            &mut draft,
            "auto_layout",
            &json!({"revision":0,"kind":"flow","ids":["a","b"],"preview":true}),
            &mut Recorder::default(),
        );
        assert!(!preview.error, "{}", preview.value);
        assert_eq!(preview.value["preview"], json!(true));
        assert_eq!(preview.value["positions"]["a"].as_array().unwrap().len(), 2);
        assert_eq!(*draft.document, d, "preview changed nothing");
        assert_eq!(draft.revision, 0, "preview spends no revision");

        let applied = call(
            &mut draft,
            "auto_layout",
            &json!({"revision":0,"kind":"flow","ids":["a","b"]}),
            &mut Recorder::default(),
        );
        assert!(!applied.error, "{}", applied.value);
        assert_eq!(applied.value["preview"], json!(false));
        assert_eq!(applied.value["kind"], json!("flow"));
        assert_eq!(draft.revision, 1);
        let a = draft.element("a").unwrap();
        let b = draft.element("b").unwrap();
        assert!(a.y < b.y, "flow order applied");
        assert!(
            applied.value["changed"].as_u64().unwrap_or(0) >= 1,
            "{}",
            applied.value
        );
    }

    fn bounded_pair() -> Element {
        bound("ab", "a", "b")
    }

    #[test]
    fn tool_scope_rules_are_exact_and_leave_the_drawing_alone_on_errors() {
        let d = doc(vec![
            boxed("a", 0.0, 0.0, 100.0, 50.0),
            boxed("b", 400.0, 0.0, 100.0, 50.0),
        ]);
        let mut draft = draft_of(d.clone());
        for args in [
            json!({"revision":0,"ids":["a"],"region":[0,0,100,100]}),
            json!({"revision":0,"scope":"selection"}),
            json!({"revision":0,"scope":"ids"}),
            json!({"revision":0,"kind":"bogus"}),
            json!({"revision":0,"ids":["missing"]}),
        ] {
            let result = call(&mut draft, "auto_layout", &args, &mut Recorder::default());
            assert!(result.error, "{args} must fail: {}", result.value);
            assert_eq!(*draft.document, d, "{args} changed the draft");
            assert_eq!(draft.revision, 0);
        }
        let region = call(
            &mut draft,
            "auto_layout",
            &json!({"revision":0,"region":[5000,5000,100,100]}),
            &mut Recorder::default(),
        );
        assert!(!region.error, "{}", region.value);
        assert_eq!(region.value["changed"], json!(0));
        assert_eq!(*draft.document, d, "empty region changes nothing");
        assert_eq!(draft.revision, 0);
    }

    #[test]
    fn tool_auto_infers_flow_for_a_chain() {
        let d = doc(vec![
            boxed("a", 500.0, 0.0, 100.0, 50.0),
            boxed("b", 0.0, 300.0, 100.0, 50.0),
            bound("ab", "a", "b"),
        ]);
        let mut draft = draft_of(d);
        let result = call(
            &mut draft,
            "auto_layout",
            &json!({"revision":0,"kind":"auto","ids":["a","b"],"preview":true}),
            &mut Recorder::default(),
        );
        assert!(!result.error, "{}", result.value);
        assert_eq!(result.value["kind"], json!("flow"));
    }

    #[test]
    fn schema_offers_auto_layout_directly_except_in_the_script_first_editor() {
        let _pin = crate::canvas_api::scoped_script::pin_scoped_on(true);
        for profile in [Profile::Headless, Profile::Live] {
            let tools = crate::canvas_api::registry::catalogue(profile);
            let tool = tools
                .iter()
                .find(|t| t["name"] == "auto_layout")
                .unwrap_or_else(|| panic!("{profile:?} offers auto_layout"));
            assert_eq!(tool["inputSchema"]["type"], "object");
            if profile == Profile::Headless {
                let required = tool["inputSchema"]["required"].as_array().unwrap();
                assert!(required.contains(&json!("id")));
                assert!(required.contains(&json!("revision")));
            }
        }
        // The editor agent reaches auto_layout only inside script (same schema
        // builder, preview included) — see the parity test in schema.rs.
        let editor = crate::canvas_api::tools(Profile::Editor);
        assert!(!editor.iter().any(|t| t["name"] == "auto_layout"));
        assert!(crate::canvas_api::registry::script_names().contains(&"auto_layout"));
    }

    fn text_el(id: &str, label: &str, x: f32, y: f32, w: f32, h: f32) -> Element {
        let mut e = Element::new("text", x, y);
        e.id = id.into();
        e.label = Some(label.into());
        (e.x, e.y, e.w, e.h) = (x, y, w, h);
        e
    }

    #[test]
    fn compound_boxes_with_overhanging_text_layout_as_flow_and_repeat_idempotently() {
        let r1 = boxed("r1", 400.0, 200.0, 140.0, 60.0);
        let r2 = boxed("r2", 50.0, 20.0, 140.0, 60.0);
        let r3 = boxed("r3", 250.0, 420.0, 140.0, 60.0);
        // Overhanging 160x36 text boxes centered on each 140x60 rect.
        let t1 = text_el("t1", "A", 400.0 - 10.0, 200.0 + 12.0, 160.0, 36.0);
        let t2 = text_el("t2", "B", 50.0 - 10.0, 20.0 + 12.0, 160.0, 36.0);
        let t3 = text_el("t3", "C", 250.0 - 10.0, 420.0 + 12.0, 160.0, 36.0);
        let d = doc(vec![
            r1,
            r2,
            r3,
            t1,
            t2,
            t3,
            bound("e12", "r1", "r2"),
            bound("e23", "r2", "r3"),
        ]);
        let ids: Vec<String> = ["r1", "r2", "r3", "t1", "t2", "t3"]
            .into_iter()
            .map(str::to_owned)
            .collect();
        let first = layout_document(&d, &ids, &opts(LayoutKind::Auto));
        assert_eq!(first.kind, LayoutKind::Flow);
        let by_id = |id: &str| first.document.elements.iter().find(|e| e.id == id).unwrap();
        for (rid, tid) in [("r1", "t1"), ("r2", "t2"), ("r3", "t3")] {
            let r = by_id(rid);
            let t = by_id(tid);
            assert!(
                ((t.x + t.w / 2.0) - (r.x + r.w / 2.0)).abs() < 0.1,
                "{tid} drifted horizontally from {rid}"
            );
            assert!(
                ((t.y + t.h / 2.0) - (r.y + r.h / 2.0)).abs() < 0.1,
                "{tid} drifted vertically from {rid}"
            );
        }
        let second = layout_document(&first.document, &ids, &opts(LayoutKind::Auto));
        assert!(
            second.moved.is_empty(),
            "expected idempotent moved, got {:?}",
            second.moved
        );
        assert!(
            second.rerouted.is_empty(),
            "expected idempotent rerouted, got {:?}",
            second.rerouted
        );
        assert_eq!(second.document, first.document);
    }

    #[test]
    fn unparented_frame_lays_out_contents_and_respects_frame_selection() {
        let mut frame = Element::new("frame", 0.0, 0.0);
        frame.id = "f1".into();
        (frame.x, frame.y, frame.w, frame.h) = (100.0, 100.0, 500.0, 400.0);
        let d = doc(vec![
            frame,
            boxed("b1", 320.0, 260.0, 100.0, 50.0),
            boxed("b2", 140.0, 140.0, 100.0, 50.0),
            boxed("b3", 220.0, 320.0, 100.0, 50.0),
            bound("e12", "b1", "b2"),
            bound("e23", "b2", "b3"),
        ]);
        // Frame unselected: contents lay out inside, frame keeps its exact size.
        let box_ids = vec!["b1".into(), "b2".into(), "b3".into()];
        let out_unselected = layout_document(&d, &box_ids, &opts(LayoutKind::Auto));
        let f_unsel = out_unselected
            .document
            .elements
            .iter()
            .find(|e| e.id == "f1")
            .unwrap();
        assert_eq!(
            (f_unsel.x, f_unsel.y, f_unsel.w, f_unsel.h),
            (100.0, 100.0, 500.0, 400.0)
        );
        assert_eq!(out_unselected.kind, LayoutKind::Flow);

        // Frame selected: contents lay out inside and frame resizes to fit them.
        let all_ids = vec!["f1".into(), "b1".into(), "b2".into(), "b3".into()];
        let out_selected = layout_document(&d, &all_ids, &opts(LayoutKind::Auto));
        let f_sel = out_selected
            .document
            .elements
            .iter()
            .find(|e| e.id == "f1")
            .unwrap();
        assert!(
            f_sel.w < 500.0 && f_sel.h < 400.0,
            "frame should shrink-fit: {f_sel:?}"
        );
        for bid in ["b1", "b2", "b3"] {
            let b = out_selected
                .document
                .elements
                .iter()
                .find(|e| e.id == bid)
                .unwrap();
            assert!(
                b.x >= f_sel.x
                    && b.y >= f_sel.y
                    && b.x + b.w <= f_sel.x + f_sel.w
                    && b.y + b.h <= f_sel.y + f_sel.h,
                "{bid} should be inside resized frame"
            );
        }
    }

    #[test]
    fn structural_container_rect_keeps_header_text_at_top_above_children() {
        let vpc = boxed("vpc", 50.0, 50.0, 420.0, 340.0);
        let hdr = text_el("hdr", "VPC", 70.0, 66.0, 60.0, 24.0);
        let api = boxed("api", 260.0, 220.0, 100.0, 50.0);
        let db = boxed("db", 100.0, 140.0, 100.0, 50.0);
        let d = doc(vec![vpc, hdr, api, db, bound("e", "api", "db")]);
        let ids: Vec<String> = ["vpc", "hdr", "api", "db"]
            .into_iter()
            .map(str::to_owned)
            .collect();
        let out = layout_document(&d, &ids, &opts(LayoutKind::Auto));
        let by_id = |id: &str| out.document.elements.iter().find(|e| e.id == id).unwrap();
        let vpc_out = by_id("vpc");
        let hdr_out = by_id("hdr");
        let api_out = by_id("api");
        let db_out = by_id("db");
        let hdr_vb = crate::render::text::visual_bounds(hdr_out);
        assert!(
            hdr_vb[3] < api_out.y && hdr_vb[3] < db_out.y,
            "header {hdr_vb:?} should sit above api ({}) and db ({})",
            api_out.y,
            db_out.y
        );
        assert!(
            hdr_vb[0] >= vpc_out.x && hdr_vb[2] <= vpc_out.x + vpc_out.w,
            "header should stay horizontally inside vpc"
        );
    }

    #[test]
    fn nested_frame_compound_rect_and_text_three_levels() {
        let mut frame = Element::new("frame", 0.0, 0.0);
        frame.id = "f1".into();
        (frame.x, frame.y, frame.w, frame.h) = (0.0, 0.0, 500.0, 400.0);
        let r1 = boxed("r1", 250.0, 220.0, 120.0, 50.0);
        let t1 = text_el("t1", "One", 240.0, 227.0, 140.0, 36.0);
        let r2 = boxed("r2", 40.0, 60.0, 120.0, 50.0);
        let t2 = text_el("t2", "Two", 30.0, 67.0, 140.0, 36.0);
        let d = doc(vec![frame, r1, t1, r2, t2, bound("e12", "r1", "r2")]);
        let ids: Vec<String> = ["f1", "r1", "t1", "r2", "t2"]
            .into_iter()
            .map(str::to_owned)
            .collect();
        let out = layout_document(&d, &ids, &opts(LayoutKind::Auto));
        let by_id = |id: &str| out.document.elements.iter().find(|e| e.id == id).unwrap();
        let f_out = by_id("f1");
        for (rid, tid) in [("r1", "t1"), ("r2", "t2")] {
            let r = by_id(rid);
            let t = by_id(tid);
            assert!(
                r.x >= f_out.x
                    && r.y >= f_out.y
                    && r.x + r.w <= f_out.x + f_out.w
                    && r.y + r.h <= f_out.y + f_out.h,
                "{rid} should be inside f1"
            );
            assert!(((t.x + t.w / 2.0) - (r.x + r.w / 2.0)).abs() < 0.1);
            assert!(((t.y + t.h / 2.0) - (r.y + r.h / 2.0)).abs() < 0.1);
        }
    }

    #[test]
    fn reroute_document_ignores_compound_text_as_obstacle() {
        let a = boxed("a", 0.0, 0.0, 100.0, 50.0);
        // Overhanging 160x36 text inside `a`, extending 30px past `a`'s right edge.
        let t_a = text_el("t_a", "Alpha", -30.0, 7.0, 160.0, 36.0);
        let b = boxed("b", 200.0, 0.0, 100.0, 50.0);
        let mut ab = bound("ab", "a", "b");
        ab.points = vec![[100.0, 25.0], [150.0, 80.0], [200.0, 25.0]];
        let d = doc(vec![a, t_a, b, ab]);
        let res = reroute_document(&d, &["ab".into()]);
        let route = res.routes.get("ab").expect("ab should be rerouted cleanly");
        assert_eq!(
            route.len(),
            2,
            "straight route should not detour around compound text: {route:?}"
        );
        assert_eq!(route[0], [100.0, 25.0]);
        assert_eq!(route[1], [200.0, 25.0]);
    }
}
