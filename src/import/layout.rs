//! Layered (Sugiyama) layout with clusters and orthogonal edge routes.
//!
//! The ranking, ordering and isotonic placement steps are adapted from rune-mermaid's
//! "layered.rs", Copyright (c) 2026 Anomaly, used under the MIT License:
//!
//! Permission is hereby granted, free of charge, to any person obtaining a copy of this software
//! and associated documentation files (the "Software"), to deal in the Software without
//! restriction, including without limitation the rights to use, copy, modify, merge, publish,
//! distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the
//! Software is furnished to do so, subject to the following conditions: the above copyright
//! notice and this permission notice shall be included in all copies or substantial portions of
//! the Software. THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
//! IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A
//! PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE
//! LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR
//! OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS
//! IN THE SOFTWARE.
//!
//! Inside this module points are `[along a layer, across layers]`; ranks run down the second axis
//! and the result is turned to the asked direction at the end.
use super::graph::Direction;
use super::route::{self, End, Job, Level, Outline};

/// Longest links draw this many ranks long.
const MAX_SPAN: usize = 8;
/// Long edges past this many bend points are laid out without them.
const MAX_DUMMIES: usize = 4_000;

#[derive(Clone, Debug)]
pub struct Item {
    /// Screen width and height.
    pub size: [f32; 2],
    pub cluster: Option<usize>,
    pub outline: Outline,
}

#[derive(Clone, Debug, Default)]
pub struct Link {
    pub from: usize,
    pub to: usize,
    /// Where each end attaches along the side it leaves from, as a fraction. Fixed when given.
    pub from_at: Option<f32>,
    pub to_at: Option<f32>,
    pub from_cluster: Option<usize>,
    pub to_cluster: Option<usize>,
    /// Screen size of the label.
    pub label: Option<[f32; 2]>,
    pub span: usize,
    pub hidden: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Group {
    pub parent: Option<usize>,
    /// Screen size of the title. Zero height for none.
    pub title: [f32; 2],
}

#[derive(Clone, Debug)]
pub struct Input {
    pub items: Vec<Item>,
    pub links: Vec<Link>,
    pub groups: Vec<Group>,
    /// Explicit layout direction for a container; absent inherits the parent's direction.
    pub group_directions: Vec<Option<Direction>>,
    pub direction: Direction,
    /// Ends may swap to balance the drawing.
    pub undirected: bool,
    /// Gap between neighbours in a layer, and between layers.
    pub gap: f32,
    pub rank_gap: f32,
}

#[derive(Clone, Debug, Default)]
pub struct Placed {
    /// `[x, y, w, h]` per item.
    pub items: Vec<[f32; 4]>,
    /// Empty clusters have zero size.
    pub groups: Vec<[f32; 4]>,
    /// Screen points per link, from its source to its target. Empty for hidden links.
    pub routes: Vec<Vec<[f32; 2]>>,
}

/// Padding inside a cluster's border.
pub const PAD: f32 = 18.0;

pub fn layout(input: &Input) -> Placed {
    if has_effective_direction_change(input) {
        return layout_scoped(input);
    }
    layout_flat(input)
}

/// Whether any container's effective direction differs from its parent's, so the scoped
/// solver is needed. Explicit directions equal to the inherited one keep the flat solver's
/// existing layout.
fn has_effective_direction_change(input: &Input) -> bool {
    fn effective(input: &Input, c: usize, depth: usize) -> Direction {
        if let Some(d) = input.group_directions.get(c).and_then(|d| *d) {
            return d;
        }
        if depth > input.groups.len() {
            return input.direction;
        }
        match input.groups.get(c).and_then(|g| g.parent) {
            Some(p) => effective(input, p, depth + 1),
            None => input.direction,
        }
    }
    for c in 0..input.groups.len() {
        let parent = input.groups[c].parent;
        let inherited = match parent {
            Some(p) => effective(input, p, 0),
            None => input.direction,
        };
        if effective(input, c, 0) != inherited {
            return true;
        }
    }
    false
}

/// Lays out a graph with per-container directions. Containers are solved as nested blocks:
/// each container's contents use its own direction (inheriting the parent's when unset), then
/// become one box in the parent's layout. Graphs without container directions keep the flat
/// solver unchanged.
fn layout_scoped(input: &Input) -> Placed {
    let n = input.items.len();
    let m = input.groups.len();
    let l = input.links.len();
    let mut out = Placed {
        items: vec![[0.0; 4]; n],
        groups: vec![[0.0; 4]; m],
        routes: vec![Vec::new(); l],
    };
    let mut reroute = vec![false; l];
    solve_scope(input, None, input.direction, &mut out, &mut reroute);
    if reroute.iter().any(|f| *f) {
        reroute_crossing(input, &mut out, &reroute);
    }
    out
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Placement {
    Direct,
    Child(usize),
    Outside,
}

fn placement_in_scope(input: &Input, scope: Option<usize>, node: usize) -> Placement {
    let mut at = input.items[node].cluster;
    for _ in 0..=input.groups.len() {
        if at == scope {
            return Placement::Direct;
        }
        let Some(c) = at else {
            return Placement::Outside;
        };
        let parent = input.groups.get(c).and_then(|g| g.parent);
        if parent == scope {
            return Placement::Child(c);
        }
        at = parent;
    }
    Placement::Outside
}

fn translate_inside(c: usize, dx: f32, dy: f32, input: &Input, out: &mut Placed) {
    if dx == 0.0 && dy == 0.0 {
        return;
    }
    let inside = |mut at: Option<usize>| {
        for _ in 0..=input.groups.len() {
            let Some(p) = at else { return false };
            if p == c {
                return true;
            }
            at = input.groups.get(p).and_then(|g| g.parent);
        }
        false
    };
    for (v, rect) in out.items.iter_mut().enumerate() {
        if inside(input.items[v].cluster) {
            rect[0] += dx;
            rect[1] += dy;
        }
    }
    for (g, rect) in out.groups.iter_mut().enumerate() {
        if g != c {
            let parent = input.groups.get(g).and_then(|group| group.parent);
            if inside(parent) {
                rect[0] += dx;
                rect[1] += dy;
            }
        }
    }
    for (i, route) in out.routes.iter_mut().enumerate() {
        let link = &input.links[i];
        if inside(input.items[link.from].cluster) && inside(input.items[link.to].cluster) {
            for point in route.iter_mut() {
                point[0] += dx;
                point[1] += dy;
            }
        }
    }
}

fn solve_scope(
    input: &Input,
    scope: Option<usize>,
    inherited: Direction,
    out: &mut Placed,
    reroute: &mut [bool],
) -> [f32; 2] {
    let dir = match scope {
        Some(c) => input
            .group_directions
            .get(c)
            .and_then(|d| *d)
            .unwrap_or(inherited),
        None => input.direction,
    };
    let children: Vec<usize> = (0..input.groups.len())
        .filter(|&c| input.groups[c].parent == scope)
        .collect();
    let mut child_sizes = Vec::with_capacity(children.len());
    for &c in &children {
        let size = solve_scope(input, Some(c), dir, out, reroute);
        child_sizes.push((c, size));
    }
    let mut local = Input {
        items: Vec::new(),
        links: Vec::new(),
        groups: Vec::new(),
        group_directions: Vec::new(),
        direction: dir,
        undirected: input.undirected,
        gap: input.gap,
        rank_gap: input.rank_gap,
    };
    #[derive(Clone, Copy)]
    enum Source {
        Node(usize),
        Child(usize),
    }
    let mut sources: Vec<Source> = Vec::new();
    let mut local_for_node: Vec<Option<usize>> = vec![None; input.items.len()];
    for (v, input_item) in input.items.iter().enumerate() {
        if placement_in_scope(input, scope, v) == Placement::Direct {
            let li = local.items.len();
            let mut item = input_item.clone();
            item.cluster = None;
            local.items.push(item);
            sources.push(Source::Node(v));
            local_for_node[v] = Some(li);
        }
    }
    let mut child_group_local: Vec<(usize, usize)> = Vec::new();
    let mut child_item_local: Vec<(usize, usize)> = Vec::new();
    for (c, size) in child_sizes {
        let gl = local.groups.len();
        local.groups.push(Group {
            parent: None,
            title: input.groups[c].title,
        });
        local.group_directions.push(None);
        let li = local.items.len();
        local.items.push(Item {
            size: [size[0].max(1.0), size[1].max(1.0)],
            cluster: Some(gl),
            outline: Outline::Box,
        });
        sources.push(Source::Child(c));
        child_group_local.push((c, gl));
        child_item_local.push((c, li));
    }
    // Map every node inside the scope to its local item (a direct node or its child block).
    for (v, slot) in local_for_node.iter_mut().enumerate() {
        if slot.is_some() {
            continue;
        }
        if let Placement::Child(c) = placement_in_scope(input, scope, v)
            && let Some(&(_, li)) = child_item_local.iter().find(|(child, _)| *child == c)
        {
            *slot = Some(li);
        }
    }
    let group_local = |c: Option<usize>| {
        c.and_then(|c| {
            child_group_local
                .iter()
                .find(|(child, _)| *child == c)
                .map(|(_, gl)| *gl)
        })
    };
    let mut link_sources: Vec<usize> = Vec::new();
    for (orig, link) in input.links.iter().enumerate() {
        let (Some(fl), Some(tl)) = (local_for_node[link.from], local_for_node[link.to]) else {
            continue;
        };
        let same_child = matches!(
            (sources.get(fl), sources.get(tl)),
            (Some(Source::Child(a)), Some(Source::Child(b))) if a == b
        );
        if same_child {
            continue;
        }
        let from_child = matches!(sources.get(fl), Some(Source::Child(_)));
        let to_child = matches!(sources.get(tl), Some(Source::Child(_)));
        if (from_child && link.from_cluster.is_none()) || (to_child && link.to_cluster.is_none()) {
            reroute[orig] = true;
        }
        let from_cluster = group_local(link.from_cluster);
        let to_cluster = group_local(link.to_cluster);
        local.links.push(Link {
            from: fl,
            to: tl,
            from_at: if from_child { None } else { link.from_at },
            to_at: if to_child { None } else { link.to_at },
            from_cluster,
            to_cluster,
            label: link.label,
            span: link.span,
            hidden: link.hidden,
        });
        link_sources.push(orig);
    }
    let placed = layout_flat(&local);
    let mut low = [f32::MAX; 2];
    let mut high = [f32::MIN; 2];
    let mut grow = |r: [f32; 4]| {
        if r[2] <= 0.0 && r[3] <= 0.0 {
            return;
        }
        low[0] = low[0].min(r[0]);
        low[1] = low[1].min(r[1]);
        high[0] = high[0].max(r[0] + r[2]);
        high[1] = high[1].max(r[1] + r[3]);
    };
    for r in &placed.items {
        grow(*r);
    }
    for r in &placed.groups {
        grow(*r);
    }
    if low[0] > high[0] || low[1] > high[1] {
        low = [0.0; 2];
        high = [0.0; 2];
    }
    let offset = low;
    let size = [(high[0] - low[0]).max(0.0), (high[1] - low[1]).max(0.0)];
    for (li, source) in sources.iter().enumerate() {
        let mut r = placed.items[li];
        r[0] -= offset[0];
        r[1] -= offset[1];
        match *source {
            Source::Node(v) => out.items[v] = r,
            Source::Child(c) => translate_inside(c, r[0], r[1], input, out),
        }
    }
    for &(c, gl) in &child_group_local {
        let mut g = placed.groups[gl];
        g[0] -= offset[0];
        g[1] -= offset[1];
        out.groups[c] = g;
    }
    for (lli, &orig) in link_sources.iter().enumerate() {
        out.routes[orig] = placed.routes[lli]
            .iter()
            .map(|p| [p[0] - offset[0], p[1] - offset[1]])
            .collect();
    }
    size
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

fn reroute_crossing(input: &Input, out: &mut Placed, reroute: &[bool]) {
    let direction = input.direction;
    let across = direction.across();
    let mut span = 0.0f32;
    for r in &out.items {
        span = span.max(if across { r[0] + r[2] } else { r[1] + r[3] });
    }
    for r in &out.groups {
        if r[2] > 0.0 || r[3] > 0.0 {
            span = span.max(if across { r[0] + r[2] } else { r[1] + r[3] });
        }
    }
    for path in &out.routes {
        for p in path {
            span = span.max(if across { p[0] } else { p[1] });
        }
    }
    let rects: Vec<[f32; 4]> = out
        .items
        .iter()
        .map(|r| layout_rect(direction, *r, span))
        .collect();
    let frames: Vec<[f32; 4]> = out
        .groups
        .iter()
        .map(|r| layout_rect(direction, *r, span))
        .collect();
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
    let levels: Vec<Level> = by_rank
        .into_values()
        .map(|(top, bottom)| Level { top, bottom })
        .collect();
    let swap = |s: [f32; 2]| if across { [s[1], s[0]] } else { s };
    let mut indices = Vec::new();
    let mut jobs = Vec::new();
    for (i, link) in input.links.iter().enumerate() {
        if !reroute[i] || link.hidden {
            continue;
        }
        if link.from >= rects.len() || link.to >= rects.len() {
            continue;
        }
        let outline = |v: usize| match (input.items[v].outline, across) {
            (Outline::Pill, true) => Outline::Box,
            (o, _) => o,
        };
        let frame = |c: Option<usize>| c.filter(|c| *c < frames.len());
        jobs.push(Job {
            from: End {
                item: link.from,
                outline: outline(link.from),
                at: link.from_at,
                frame: frame(link.from_cluster),
            },
            to: End {
                item: link.to,
                outline: outline(link.to),
                at: link.to_at,
                frame: frame(link.to_cluster),
            },
            label: link.label.map(|s| swap([s[0] + 10.0, s[1] + 8.0])),
            reversed: false,
            columns: Vec::new(),
            hidden: false,
        });
        indices.push(i);
    }
    if jobs.is_empty() {
        return;
    }
    let titles: Vec<[f32; 4]> = Vec::new();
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
        out.routes[index] = path
            .into_iter()
            .map(|p| layout_to_screen(direction, p, span))
            .collect();
    }
}

fn layout_flat(input: &Input) -> Placed {
    let n = input.items.len();
    let mut placed = Placed {
        items: vec![[0.0; 4]; n],
        groups: vec![[0.0; 4]; input.groups.len()],
        routes: vec![Vec::new(); input.links.len()],
    };
    let parts = components(input);
    let mut sheets = Vec::new();
    for part in &parts {
        sheets.push(Sheet::solve(input, part));
    }
    let offsets = pack(
        &sheets.iter().map(|s| s.size).collect::<Vec<_>>(),
        input.gap.max(48.0),
    );
    for ((sheet, part), at) in sheets.into_iter().zip(&parts).zip(offsets) {
        for (&v, r) in part.items.iter().zip(&sheet.items) {
            placed.items[v] = [r[0] + at[0], r[1] + at[1], r[2], r[3]];
        }
        for (&c, r) in part.groups.iter().zip(&sheet.groups) {
            placed.groups[c] = [r[0] + at[0], r[1] + at[1], r[2], r[3]];
        }
        for (&l, points) in part.links.iter().zip(sheet.routes) {
            placed.routes[l] = points
                .iter()
                .map(|p| [p[0] + at[0], p[1] + at[1]])
                .collect();
        }
    }
    placed
}

type ClusterMembers = (Option<usize>, Vec<(usize, f32)>);
type KeyedGroup = (f32, Option<usize>, Vec<usize>);

struct Component {
    items: Vec<usize>,
    links: Vec<usize>,
    groups: Vec<usize>,
}

fn find(root: &mut [usize], mut v: usize) -> usize {
    while root[v] != v {
        root[v] = root[root[v]];
        v = root[v];
    }
    v
}

/// Parts that share no link and no cluster.
fn components(input: &Input) -> Vec<Component> {
    let n = input.items.len();
    let mut root: Vec<usize> = (0..n + input.groups.len()).collect();
    let join = |root: &mut Vec<usize>, a: usize, b: usize| {
        let (a, b) = (find(root, a), find(root, b));
        root[a.max(b)] = a.min(b);
    };
    for (v, item) in input.items.iter().enumerate() {
        if let Some(c) = item.cluster {
            join(&mut root, v, n + c);
        }
    }
    for (c, group) in input.groups.iter().enumerate() {
        if let Some(p) = group.parent {
            join(&mut root, n + c, n + p);
        }
    }
    for link in &input.links {
        join(&mut root, link.from, link.to);
    }
    let mut parts: Vec<Component> = Vec::new();
    let mut index = std::collections::HashMap::new();
    for v in 0..n {
        let r = find(&mut root, v);
        let at = *index.entry(r).or_insert_with(|| {
            parts.push(Component {
                items: vec![],
                links: vec![],
                groups: vec![],
            });
            parts.len() - 1
        });
        parts[at].items.push(v);
    }
    for (l, link) in input.links.iter().enumerate() {
        if let Some(&at) = index.get(&find(&mut root, link.from)) {
            parts[at].links.push(l);
        }
    }
    for c in 0..input.groups.len() {
        if let Some(&at) = index.get(&find(&mut root, n + c)) {
            parts[at].groups.push(c);
        }
    }
    parts
}

/// Places boxes on shelves, in order, aiming for a page a little wider than tall.
pub fn pack(sizes: &[[f32; 2]], gap: f32) -> Vec<[f32; 2]> {
    if sizes.len() < 2 {
        return vec![[0.0, 0.0]; sizes.len()];
    }
    let area: f32 = sizes.iter().map(|s| (s[0] + gap) * (s[1] + gap)).sum();
    let widest = sizes.iter().map(|s| s[0]).fold(0.0, f32::max);
    let target = (area * 1.7).sqrt().max(widest);
    // Tall pieces first keeps shelves tidy; equal heights keep the order they were written in.
    let mut order: Vec<usize> = (0..sizes.len()).collect();
    order.sort_by(|&a, &b| {
        let key = |i: usize| (sizes[i][1] / 60.0).round();
        key(b).total_cmp(&key(a)).then(a.cmp(&b))
    });
    let mut out = vec![[0.0, 0.0]; sizes.len()];
    // Each shelf: top, height, used width, and the columns open under a short piece.
    let (mut x, mut y, mut shelf) = (0.0f32, 0.0f32, 0.0f32);
    for i in order {
        if x > 0.0 && x + sizes[i][0] > target + 1.0 {
            y += shelf + gap;
            x = 0.0;
            shelf = 0.0;
        }
        out[i] = [x, y];
        x += sizes[i][0] + gap;
        shelf = shelf.max(sizes[i][1]);
    }
    out
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Real,
    /// A point on a long edge; `true` carries its label.
    Dummy(bool),
    /// Holds a cluster's place on a rank none of its members use.
    Hold,
}

struct Cell {
    kind: Kind,
    rank: usize,
    size: [f32; 2],
    cluster: Option<usize>,
    up: Vec<usize>,
    down: Vec<usize>,
    /// Neighbours that steer ordering only.
    ghosts: [Vec<usize>; 2],
}

struct Frame {
    parent: Option<usize>,
    /// Extra room before the content along each axis, and after it across layers.
    lead: [f32; 2],
    tail: f32,
    min: [f32; 2],
}

/// One connected part, solved in layout axes and turned to the screen.
struct Sheet {
    size: [f32; 2],
    items: Vec<[f32; 4]>,
    groups: Vec<[f32; 4]>,
    routes: Vec<Vec<[f32; 2]>>,
}

struct Wire {
    from: usize,
    to: usize,
    span: usize,
    label: Option<[f32; 2]>,
    reversed: bool,
    chain: Vec<usize>,
}

impl Sheet {
    fn solve(input: &Input, part: &Component) -> Sheet {
        let across = input.direction.across();
        let swap = |s: [f32; 2]| if across { [s[1], s[0]] } else { s };
        let mut item_of = std::collections::HashMap::new();
        for (i, &v) in part.items.iter().enumerate() {
            item_of.insert(v, i);
        }
        let mut group_of = std::collections::HashMap::new();
        for (i, &c) in part.groups.iter().enumerate() {
            group_of.insert(c, i);
        }
        let n = part.items.len();
        // Self links need room beside their node.
        let mut sizes: Vec<[f32; 2]> = part
            .items
            .iter()
            .map(|&v| swap(input.items[v].size))
            .collect();
        let boxes = sizes.clone();
        for &l in &part.links {
            let link = &input.links[l];
            if link.from == link.to && !link.hidden {
                let label = link.label.map_or(0.0, |s| swap(s)[0]);
                let v = item_of[&link.from];
                sizes[v][0] =
                    sizes[v][0].max(boxes[v][0] + 2.0 * (route::LOOP + label / 2.0 + 10.0));
            }
        }
        let frames: Vec<Frame> = part
            .groups
            .iter()
            .map(|&c| {
                let group = &input.groups[c];
                let title = if group.title[1] > 0.0 {
                    group.title[1] + 6.0
                } else {
                    0.0
                };
                let (lead, tail) = match input.direction {
                    Direction::Down => ([0.0, title], 0.0),
                    Direction::Up => ([0.0, 0.0], title),
                    Direction::Right | Direction::Left => ([title, 0.0], 0.0),
                };
                let min = swap([group.title[0] + 2.0 * PAD, 0.0]);
                Frame {
                    parent: group.parent.and_then(|p| group_of.get(&p).copied()),
                    lead,
                    tail,
                    min,
                }
            })
            .collect();
        let clusters: Vec<Option<usize>> = part
            .items
            .iter()
            .map(|&v| {
                input.items[v]
                    .cluster
                    .and_then(|c| group_of.get(&c).copied())
            })
            .collect();
        let mut wires: Vec<Wire> = part
            .links
            .iter()
            .map(|&l| {
                let link = &input.links[l];
                Wire {
                    from: item_of[&link.from],
                    to: item_of[&link.to],
                    span: link.span.clamp(1, MAX_SPAN),
                    label: link.label.map(|s| swap([s[0] + 10.0, s[1] + 8.0])),
                    reversed: false,
                    chain: Vec::new(),
                }
            })
            .collect();
        let mut grid = Grid::new(sizes, clusters, frames, input.gap, input.rank_gap);
        let ranks = rank(n, &mut wires, &grid.cells, input.undirected);
        for (v, r) in ranks.into_iter().enumerate() {
            grid.cells[v].rank = r;
        }
        grid.thread(&mut wires);
        grid.order(n);
        grid.place_along();
        let tracks = grid.tracks(&wires);
        grid.place_across(&tracks, if across { 14.0 } else { 12.0 });
        let frames = grid.frames();

        // Routes.
        let center = |v: usize| [grid.x[v], grid.y[grid.cells[v].rank]];
        let rects: Vec<[f32; 4]> = (0..n)
            .map(|v| {
                let (c, s) = (center(v), boxes[v]);
                [
                    c[0] - s[0] / 2.0,
                    c[1] - s[1] / 2.0,
                    c[0] + s[0] / 2.0,
                    c[1] + s[1] / 2.0,
                ]
            })
            .collect();
        let levels: Vec<Level> = grid.levels(n);
        let titles: Vec<[f32; 4]> = part
            .groups
            .iter()
            .zip(&frames)
            .filter(|(c, _)| input.groups[**c].title[1] > 0.0)
            .map(|(&c, f)| {
                let t = swap(input.groups[c].title);
                match input.direction {
                    Direction::Up => [f[0], f[3] - t[1] - 10.0, f[0] + t[0] + 24.0, f[3]],
                    Direction::Left => [f[0], f[3] - t[1] - 24.0, f[0] + t[0] + 10.0, f[3]],
                    _ => [f[0], f[1], f[0] + t[0] + 16.0, f[1] + t[1] + 10.0],
                }
            })
            .collect();
        let jobs: Vec<Job> = part
            .links
            .iter()
            .zip(&wires)
            .map(|(&l, wire)| {
                let link = &input.links[l];
                let outline = |v: usize| match (input.items[v].outline, across) {
                    (Outline::Pill, true) => Outline::Box,
                    (o, _) => o,
                };
                Job {
                    from: End {
                        item: wire.from,
                        outline: outline(link.from),
                        at: link.from_at,
                        frame: link.from_cluster.and_then(|c| group_of.get(&c).copied()),
                    },
                    to: End {
                        item: wire.to,
                        outline: outline(link.to),
                        at: link.to_at,
                        frame: link.to_cluster.and_then(|c| group_of.get(&c).copied()),
                    },
                    label: link.label.map(swap),
                    reversed: wire.reversed,
                    columns: wire
                        .chain
                        .iter()
                        .filter(|&&c| matches!(grid.cells[c].kind, Kind::Dummy(_)))
                        .map(|&c| [grid.x[c], grid.y[grid.cells[c].rank]])
                        .collect(),
                    hidden: link.hidden,
                }
            })
            .collect();
        let mut routes = route::routes(
            &route::Scene {
                rects: &rects,
                frames: &frames,
                titles: &titles,
                levels: &levels,
            },
            &jobs,
        );

        // Normalise, then turn to the screen.
        let mut low = [f32::MAX; 2];
        let mut high = [f32::MIN; 2];
        let mut grow = |p: [f32; 2]| {
            for k in 0..2 {
                low[k] = low[k].min(p[k]);
                high[k] = high[k].max(p[k]);
            }
        };
        for r in rects.iter().chain(frames.iter().filter(|f| f[0] <= f[2])) {
            grow([r[0], r[1]]);
            grow([r[2], r[3]]);
        }
        routes.iter().flatten().for_each(|p| grow(*p));
        if low[0] > high[0] {
            low = [0.0; 2];
            high = [0.0; 2];
        }
        let span = [high[0] - low[0], high[1] - low[1]];
        let turn = |p: [f32; 2]| {
            let p = [p[0] - low[0], p[1] - low[1]];
            match input.direction {
                Direction::Down => p,
                Direction::Up => [p[0], span[1] - p[1]],
                Direction::Right => [p[1], p[0]],
                Direction::Left => [span[1] - p[1], p[0]],
            }
        };
        let turn_rect = |r: &[f32; 4]| {
            if r[0] > r[2] {
                return [0.0; 4];
            }
            let (a, b) = (turn([r[0], r[1]]), turn([r[2], r[3]]));
            [
                a[0].min(b[0]),
                a[1].min(b[1]),
                (a[0] - b[0]).abs(),
                (a[1] - b[1]).abs(),
            ]
        };
        for points in &mut routes {
            points.iter_mut().for_each(|p| *p = turn(*p));
        }
        Sheet {
            size: if across { [span[1], span[0]] } else { span },
            items: rects.iter().map(turn_rect).collect(),
            groups: frames.iter().map(turn_rect).collect(),
            routes,
        }
    }
}

/// Breaks cycles and assigns ranks, doubled so labels have a rank of their own.
fn rank(n: usize, wires: &mut [Wire], cells: &[Cell], undirected: bool) -> Vec<usize> {
    let mut out: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut indegree = vec![0usize; n];
    for (i, w) in wires.iter().enumerate() {
        if w.from != w.to {
            out[w.from].push(i);
            indegree[w.to] += 1;
        }
    }
    // Start from sources, so a loop is broken at its return and not at its entry.
    let mut roots: Vec<usize> = (0..n).filter(|&v| indegree[v] == 0).collect();
    roots.extend((0..n).filter(|&v| indegree[v] > 0));
    let mut state = vec![0u8; n];
    let mut back = vec![false; wires.len()];
    for root in roots {
        if state[root] != 0 {
            continue;
        }
        state[root] = 1;
        let mut stack = vec![(root, 0usize)];
        while let Some((v, k)) = stack.last_mut() {
            let v = *v;
            if let Some(&e) = out[v].get(*k) {
                *k += 1;
                let w = wires[e].to;
                match state[w] {
                    0 => {
                        state[w] = 1;
                        stack.push((w, 0));
                    }
                    1 => back[e] = true,
                    _ => {}
                }
            } else {
                state[v] = 2;
                stack.pop();
            }
        }
    }
    for (w, b) in wires.iter_mut().zip(back) {
        w.reversed = b;
    }
    if undirected {
        balance(n, wires, cells);
    }
    let ends = |w: &Wire| {
        if w.reversed {
            (w.to, w.from)
        } else {
            (w.from, w.to)
        }
    };
    let span = |w: &Wire| 2 * w.span;
    let mut up: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut down: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut waiting = vec![0usize; n];
    for (i, w) in wires.iter().enumerate() {
        let (a, b) = ends(w);
        if a != b {
            down[a].push(i);
            up[b].push(i);
            waiting[b] += 1;
        }
    }
    let mut topo = Vec::with_capacity(n);
    let mut ready: std::collections::VecDeque<usize> =
        (0..n).filter(|&v| waiting[v] == 0).collect();
    while let Some(v) = ready.pop_front() {
        topo.push(v);
        for &i in &down[v] {
            let b = ends(&wires[i]).1;
            waiting[b] -= 1;
            if waiting[b] == 0 {
                ready.push_back(b);
            }
        }
    }
    let mut rank = vec![0usize; n];
    for &v in &topo {
        for &i in &up[v] {
            rank[v] = rank[v].max(rank[ends(&wires[i]).0] + span(&wires[i]));
        }
    }
    // Move nodes inside their slack toward the side with more links, so edges stay short.
    for _ in 0..6 {
        let mut moved = false;
        for &v in topo.iter().rev() {
            if down[v].len() > up[v].len()
                && let Some(most) = down[v]
                    .iter()
                    .map(|&i| rank[ends(&wires[i]).1] - span(&wires[i]))
                    .min()
                && most > rank[v]
            {
                rank[v] = most;
                moved = true;
            }
        }
        for &v in &topo {
            if up[v].len() >= down[v].len() {
                let least = up[v]
                    .iter()
                    .map(|&i| rank[ends(&wires[i]).0] + span(&wires[i]))
                    .max();
                if let Some(least) = least
                    && least < rank[v]
                {
                    rank[v] = least;
                    moved = true;
                }
            }
        }
        if !moved {
            break;
        }
    }
    let low = rank.iter().copied().min().unwrap_or(0);
    rank.iter_mut().for_each(|r| *r -= low);
    rank
}

/// For diagrams without a flow: a node many others point at gets neighbours on both sides.
fn balance(n: usize, wires: &mut [Wire], cells: &[Cell]) {
    let ends = |w: &Wire| {
        if w.reversed {
            (w.to, w.from)
        } else {
            (w.from, w.to)
        }
    };
    let mut degree = vec![0usize; n];
    for w in wires.iter().filter(|w| w.from != w.to) {
        degree[w.from] += 1;
        degree[w.to] += 1;
    }
    let mut hubs: Vec<usize> = (0..n).filter(|&v| degree[v] >= 4).collect();
    hubs.sort_by_key(|&v| std::cmp::Reverse(degree[v]));
    for hub in hubs {
        // Leaves on the hub, by which side they sit on now.
        let mut sides: [Vec<usize>; 2] = [vec![], vec![]];
        let mut depth = [0.0f32; 2];
        for (i, w) in wires.iter().enumerate() {
            let (a, b) = ends(w);
            if a == b || (a != hub && b != hub) {
                continue;
            }
            let (side, other) = if b == hub { (0, a) } else { (1, b) };
            depth[side] += cells[other].size[0] + 30.0;
            if degree[other] == 1 {
                sides[side].push(i);
            }
        }
        for _ in 0..n {
            let heavy = usize::from(depth[1] > depth[0]);
            let Some(&i) = sides[heavy].last() else { break };
            let (a, b) = ends(&wires[i]);
            let size = cells[if a == hub { b } else { a }].size[0] + 30.0;
            if depth[heavy] - size < depth[1 - heavy] {
                break;
            }
            sides[heavy].pop();
            depth[heavy] -= size;
            depth[1 - heavy] += size;
            wires[i].reversed = !wires[i].reversed;
        }
    }
}

struct Grid {
    cells: Vec<Cell>,
    frames: Vec<Frame>,
    /// Clusters around each cluster, outermost first and itself last.
    chains: Vec<Vec<usize>>,
    layers: Vec<Vec<usize>>,
    x: Vec<f32>,
    y: Vec<f32>,
    gap: f32,
    rank_gap: f32,
    /// Ranks each cluster spans.
    reach: Vec<Option<(usize, usize)>>,
    /// The room each cluster was given along its layers.
    sides: Vec<f32>,
    /// Extra room before and after each cluster across layers, so its title fits.
    extra: Vec<f32>,
}

impl Grid {
    fn new(
        sizes: Vec<[f32; 2]>,
        clusters: Vec<Option<usize>>,
        frames: Vec<Frame>,
        gap: f32,
        rank_gap: f32,
    ) -> Grid {
        let chains = (0..frames.len())
            .map(|c| {
                let mut chain = vec![c];
                let mut at = frames[c].parent;
                while let Some(p) = at {
                    if chain.contains(&p) {
                        break;
                    }
                    chain.push(p);
                    at = frames[p].parent;
                }
                chain.reverse();
                chain
            })
            .collect();
        let cells = sizes
            .into_iter()
            .zip(clusters)
            .map(|(size, cluster)| Cell {
                kind: Kind::Real,
                rank: 0,
                size,
                cluster,
                up: vec![],
                down: vec![],
                ghosts: [vec![], vec![]],
            })
            .collect();
        let reach = vec![None; frames.len()];
        let extra = vec![0.0; frames.len()];
        Grid {
            cells,
            frames,
            chains,
            layers: vec![],
            x: vec![],
            y: vec![],
            gap,
            rank_gap,
            reach,
            sides: vec![],
            extra,
        }
    }

    fn chain(&self, v: usize) -> &[usize] {
        self.cells[v]
            .cluster
            .map_or(&[], |c| self.chains[c].as_slice())
    }

    /// Splits long edges into a point per rank, and holds clusters' places.
    fn thread(&mut self, wires: &mut [Wire]) {
        let mut budget = MAX_DUMMIES;
        for w in wires.iter_mut() {
            if w.from == w.to {
                continue;
            }
            let (a, b) = if w.reversed {
                (w.to, w.from)
            } else {
                (w.from, w.to)
            };
            let (ra, rb) = (self.cells[a].rank, self.cells[b].rank);
            w.chain = vec![a];
            if rb <= ra || rb - ra - 1 > budget {
                w.chain.push(b);
                continue;
            }
            budget -= rb - ra - 1;
            let common = self
                .chain(a)
                .iter()
                .zip(self.chain(b))
                .take_while(|(x, y)| x == y)
                .count();
            let cluster = (common > 0).then(|| self.chain(a)[common - 1]);
            let middle = ra + (rb - ra) / 2;
            let mut last = a;
            for r in ra + 1..rb {
                let label = w.label.filter(|_| r == middle);
                let id = self.cells.len();
                self.cells.push(Cell {
                    kind: Kind::Dummy(label.is_some()),
                    rank: r,
                    size: label.unwrap_or([0.0, 0.0]),
                    cluster,
                    up: vec![last],
                    down: vec![],
                    ghosts: [vec![], vec![]],
                });
                self.cells[last].down.push(id);
                w.chain.push(id);
                last = id;
            }
            self.cells[last].down.push(b);
            self.cells[b].up.push(last);
            w.chain.push(b);
        }
        // Cluster spans, and a holder on each rank a cluster spans without a member.
        for v in 0..self.cells.len() {
            let cell = &self.cells[v];
            if matches!(cell.kind, Kind::Dummy(false)) {
                continue;
            }
            let r = cell.rank;
            for c in self.chain(v).to_vec() {
                let span = self.reach[c].get_or_insert((r, r));
                *span = (span.0.min(r), span.1.max(r));
            }
        }
        for c in 0..self.frames.len() {
            let Some((lo, hi)) = self.reach[c] else {
                continue;
            };
            let mut members: Vec<Vec<usize>> = vec![vec![]; hi - lo + 1];
            for v in 0..self.cells.len() {
                let r = self.cells[v].rank;
                if (lo..=hi).contains(&r) && self.chain(v).contains(&c) {
                    members[r - lo].push(v);
                }
            }
            for r in lo..=hi {
                if members[r - lo].is_empty() {
                    members[r - lo].push(self.cells.len());
                    self.cells.push(Cell {
                        kind: Kind::Hold,
                        rank: r,
                        size: [0.0, 0.0],
                        cluster: Some(c),
                        up: vec![],
                        down: vec![],
                        ghosts: [vec![], vec![]],
                    });
                }
            }
            for k in 0..members.len() {
                for &v in &members[k] {
                    if self.cells[v].kind != Kind::Hold {
                        continue;
                    }
                    if k > 0 {
                        self.cells[v].ghosts[0] = members[k - 1].clone();
                    }
                    if k + 1 < members.len() {
                        self.cells[v].ghosts[1] = members[k + 1].clone();
                    }
                }
            }
        }
    }

    /// Orders each layer: depth-first for a start, then barycentre sweeps and neighbour swaps,
    /// keeping the fewest crossings. Clusters stay together and in one order on every rank.
    fn order(&mut self, n: usize) {
        let ranks = self.cells.iter().map(|c| c.rank).max().map_or(0, |r| r + 1);
        let mut best: Option<(usize, Vec<Vec<usize>>)> = None;
        for start in 0..2 {
            let mut layers: Vec<Vec<usize>> = vec![Vec::new(); ranks];
            let mut seen = vec![false; self.cells.len()];
            let mut roots: Vec<usize> = (0..n).collect();
            roots.sort_by_key(|&v| self.cells[v].rank);
            if start == 1 {
                roots.reverse();
            }
            for root in roots {
                let mut stack = vec![root];
                while let Some(v) = stack.pop() {
                    if std::mem::replace(&mut seen[v], true) {
                        continue;
                    }
                    layers[self.cells[v].rank].push(v);
                    let next = if start == 0 {
                        &self.cells[v].down
                    } else {
                        &self.cells[v].up
                    };
                    stack.extend(next.iter().rev().copied());
                }
            }
            for (v, s) in seen.iter().enumerate() {
                if !s {
                    layers[self.cells[v].rank].push(v);
                }
            }
            if start == 1 {
                layers.iter_mut().for_each(|l| l.reverse());
            }
            for layer in &mut layers {
                let keys: Vec<f32> = (0..layer.len()).map(|i| i as f32).collect();
                *layer = self.grouped(layer, &keys);
            }
            self.align_clusters(&mut layers);
            self.sweep(&mut layers);
            let crossings = self.crossings(&layers);
            if best.as_ref().is_none_or(|b| crossings < b.0) {
                best = Some((crossings, layers));
            }
        }
        self.layers = best.map(|b| b.1).unwrap_or_default();
    }

    fn sweep(&self, layers: &mut Vec<Vec<usize>>) {
        let ranks = layers.len();
        let large = self.cells.len() > 1_500;
        let mut best = layers.clone();
        let mut fewest = self.crossings(layers);
        for it in 0..if large { 8 } else { 24 } {
            if fewest == 0 {
                break;
            }
            let down = it % 2 == 0;
            let order: Vec<usize> = if down {
                (1..ranks).collect()
            } else {
                (0..ranks.saturating_sub(1)).rev().collect()
            };
            let mut at = positions(layers, self.cells.len());
            for r in order {
                let layer = &layers[r];
                let keys: Vec<f32> = layer
                    .iter()
                    .enumerate()
                    .map(|(i, &v)| {
                        let cell = &self.cells[v];
                        let near = if down { &cell.up } else { &cell.down };
                        let near = if near.is_empty() {
                            &cell.ghosts[usize::from(!down)]
                        } else {
                            near
                        };
                        if near.is_empty() {
                            i as f32
                        } else {
                            near.iter().map(|&u| at[u] as f32).sum::<f32>() / near.len() as f32
                        }
                    })
                    .collect();
                layers[r] = self.grouped(layer, &keys);
                for (i, &v) in layers[r].iter().enumerate() {
                    at[v] = i;
                }
            }
            if !large {
                self.swap_neighbours(layers);
            }
            self.align_clusters(layers);
            let x = self.crossings(layers);
            if x < fewest {
                fewest = x;
                best.clone_from(layers);
            }
        }
        *layers = best;
    }

    /// Swaps neighbours in the same cluster while that removes crossings.
    fn swap_neighbours(&self, layers: &mut [Vec<usize>]) {
        let mut at = positions(layers, self.cells.len());
        let count = |a: &[usize], b: &[usize], at: &[usize]| {
            let mut total = 0;
            for &u in a {
                for &w in b {
                    total += usize::from(at[u] > at[w]);
                }
            }
            total
        };
        for _ in 0..4 {
            let mut improved = false;
            for layer in layers.iter_mut() {
                for i in 1..layer.len() {
                    let (a, b) = (layer[i - 1], layer[i]);
                    if self.cells[a].cluster != self.cells[b].cluster {
                        continue;
                    }
                    let (ca, cb) = (&self.cells[a], &self.cells[b]);
                    let now = count(&ca.up, &cb.up, &at) + count(&ca.down, &cb.down, &at);
                    if now == 0 {
                        continue;
                    }
                    let swapped = count(&cb.up, &ca.up, &at) + count(&cb.down, &ca.down, &at);
                    if swapped < now {
                        layer.swap(i - 1, i);
                        at[a] = i;
                        at[b] = i - 1;
                        improved = true;
                    }
                }
            }
            if !improved {
                break;
            }
        }
    }

    /// Sorts a layer by key with each cluster's members together.
    fn grouped(&self, layer: &[usize], keys: &[f32]) -> Vec<usize> {
        let items = layer.iter().copied().zip(keys.iter().copied()).collect();
        self.group_level(items, 0, &|_, key| key, true)
    }

    /// Sorts items at one nesting depth. Clusters move as one at their members' mean key.
    fn group_level(
        &self,
        items: Vec<(usize, f32)>,
        depth: usize,
        cluster_key: &dyn Fn(usize, f32) -> f32,
        sort: bool,
    ) -> Vec<usize> {
        let mut groups: Vec<ClusterMembers> = Vec::new();
        let mut index: std::collections::HashMap<usize, usize> = std::collections::HashMap::new();
        for item in items {
            match self.chain(item.0).get(depth) {
                Some(&c) => match index.get(&c) {
                    Some(&g) => groups[g].1.push(item),
                    None => {
                        index.insert(c, groups.len());
                        groups.push((Some(c), vec![item]));
                    }
                },
                None => groups.push((None, vec![item])),
            }
        }
        let mut keyed: Vec<KeyedGroup> = groups
            .into_iter()
            .map(|(c, members)| {
                let mean = members.iter().map(|m| m.1).sum::<f32>() / members.len() as f32;
                let key = c.map_or(mean, |c| cluster_key(c, mean));
                let members = match c {
                    Some(_) => self.group_level(members, depth + 1, cluster_key, sort),
                    None => members.into_iter().map(|m| m.0).collect(),
                };
                (key, c, members)
            })
            .collect();
        if sort {
            keyed.sort_by(|a, b| a.0.total_cmp(&b.0));
        } else {
            // Only clusters trade places, among the slots clusters hold.
            let slots: Vec<usize> = (0..keyed.len()).filter(|&i| keyed[i].1.is_some()).collect();
            let mut order = slots.clone();
            order.sort_by(|&a, &b| {
                keyed[a]
                    .0
                    .total_cmp(&keyed[b].0)
                    .then(keyed[a].1.cmp(&keyed[b].1))
            });
            let mut moved: Vec<Option<KeyedGroup>> = keyed.into_iter().map(Some).collect();
            let taken: Vec<_> = order.iter().map(|&i| moved[i].take()).collect();
            for (&slot, item) in slots.iter().zip(taken) {
                moved[slot] = item;
            }
            keyed = moved.into_iter().flatten().collect();
        }
        keyed.into_iter().flat_map(|(_, _, m)| m).collect()
    }

    /// Gives sibling clusters the same left-to-right order on every rank.
    fn align_clusters(&self, layers: &mut [Vec<usize>]) {
        if self.frames.len() < 2 {
            return;
        }
        let mut sum = vec![0.0f32; self.frames.len()];
        let mut count = vec![0.0f32; self.frames.len()];
        for layer in layers.iter() {
            let len = layer.len().max(1) as f32;
            for (i, &v) in layer.iter().enumerate() {
                // Real nodes say more about where a cluster belongs than lines passing through.
                let weight = if self.cells[v].kind == Kind::Real {
                    4.0
                } else {
                    1.0
                };
                for &c in self.chain(v) {
                    sum[c] += weight * (i as f32 + 0.5) / len;
                    count[c] += weight;
                }
            }
        }
        let key = |c: usize, _: f32| {
            if count[c] > 0.0 {
                sum[c] / count[c]
            } else {
                0.0
            }
        };
        for layer in layers.iter_mut() {
            let items = layer.iter().map(|&v| (v, 0.0)).collect();
            *layer = self.group_level(items, 0, &key, false);
        }
    }

    /// Edge crossings, with a cluster's sides counting as edges so lines do not cut through it.
    fn crossings(&self, layers: &[Vec<usize>]) -> usize {
        let at = positions(layers, self.cells.len());
        let mut total = 0;
        for (r, layer) in layers.iter().enumerate() {
            let mut edges: Vec<(usize, usize)> = Vec::new();
            for &v in layer {
                edges.extend(
                    self.cells[v]
                        .down
                        .iter()
                        .map(|&w| (2 * at[v] + 1, 2 * at[w] + 1)),
                );
            }
            edges.sort_unstable();
            total += inversions(&edges, 2 * layers.get(r + 1).map_or(0, Vec::len) + 2);
            let Some(next) = layers.get(r + 1) else {
                continue;
            };
            for (c, reach) in self.reach.iter().enumerate() {
                let Some((lo, hi)) = reach else { continue };
                if r < *lo || r + 1 > *hi {
                    continue;
                }
                let ends = |layer: &[usize]| {
                    let mut inside = layer
                        .iter()
                        .enumerate()
                        .filter(|(_, v)| self.chain(**v).contains(&c));
                    let first = inside.next().map(|(i, _)| i);
                    let last = inside.next_back().map(|(i, _)| i).or(first);
                    first.zip(last)
                };
                if let (Some((a, b)), Some((x, y))) = (ends(layer), ends(next)) {
                    for side in [(2 * a, 2 * x), (2 * b + 2, 2 * y + 2)] {
                        total += edges
                            .iter()
                            .filter(|e| (e.0 < side.0) != (e.1 < side.1))
                            .count();
                    }
                }
            }
        }
        total
    }

    /// Distance two neighbours in a layer keep, centre to centre.
    fn separation(&self, u: usize, v: usize) -> f32 {
        let (a, b) = (&self.cells[u], &self.cells[v]);
        let (cu, cv) = (self.chain(u), self.chain(v));
        let common = cu.iter().zip(cv).take_while(|(x, y)| x == y).count();
        let closing = (cu.len() - common) as f32 * PAD;
        let opening: f32 = cv[common..]
            .iter()
            .map(|&c| PAD + self.frames[c].lead[0])
            .sum();
        (a.size[0] + b.size[0]) / 2.0 + self.between(u, v) + closing + opening
    }

    fn between(&self, u: usize, v: usize) -> f32 {
        let solid = |k: Kind| matches!(k, Kind::Real | Kind::Dummy(true));
        match (self.cells[u].kind, self.cells[v].kind) {
            (a, b) if solid(a) && solid(b) => {
                if a == Kind::Real && b == Kind::Real {
                    self.gap
                } else {
                    self.gap * 0.7
                }
            }
            (Kind::Hold, _) | (_, Kind::Hold) => self.gap * 0.5,
            (a, b) if solid(a) || solid(b) => self.gap * 0.6,
            _ => (self.gap * 0.4).max(14.0),
        }
    }

    fn place_along(&mut self) {
        let ranks = self.layers.len();
        self.x = vec![0.0; self.cells.len()];
        let seps: Vec<Vec<f32>> = self
            .layers
            .iter()
            .map(|l| l.windows(2).map(|w| self.separation(w[0], w[1])).collect())
            .collect();
        for (layer, sep) in self.layers.iter().zip(&seps) {
            let mut at = -sep.iter().sum::<f32>() / 2.0;
            for (i, &v) in layer.iter().enumerate() {
                if i > 0 {
                    at += sep[i - 1];
                }
                self.x[v] = at;
            }
        }
        let rounds = if self.cells.len() > 1_500 { 24 } else { 60 };
        for it in 0..rounds {
            let order: Vec<usize> = if it % 2 == 0 {
                (0..ranks).collect()
            } else {
                (0..ranks).rev().collect()
            };
            for r in order {
                let layer = &self.layers[r];
                let (want, weight) = self.wants(layer, it, rounds);
                let placed = isotonic(&want, &weight, &seps[r]);
                for (&v, p) in layer.iter().zip(placed) {
                    self.x[v] = p;
                }
            }
        }
        if self.frames.is_empty() {
            return;
        }
        // With clusters, every rank a cluster spans must keep clear of it: solve together.
        let rules = self.rules();
        let mut pull = vec![0.0f32; rules.len()];
        let n = self.cells.len();
        let mut sides: Vec<f32> = Vec::with_capacity(2 * self.frames.len());
        for c in 0..self.frames.len() {
            let (mut lo, mut hi) = (f32::MAX, f32::MIN);
            for v in 0..n {
                if self.chain(v).contains(&c) {
                    lo = lo.min(self.x[v] - self.cells[v].size[0] / 2.0 - PAD);
                    hi = hi.max(self.x[v] + self.cells[v].size[0] / 2.0 + PAD);
                }
            }
            if lo > hi {
                (lo, hi) = (0.0, 0.0);
            }
            sides.extend([lo, hi]);
        }
        let sweeps = (400_000 / rules.len().max(1)).clamp(20, 400);
        for round in 0..6 {
            let mut x = self.x.clone();
            let mut weight = vec![1.0f32; n];
            if round > 0 {
                for layer in &self.layers {
                    let (want, w) = self.wants(layer, 2, 3);
                    for ((&v, d), w) in layer.iter().zip(want).zip(w) {
                        x[v] = d;
                        weight[v] = w.max(0.2);
                    }
                }
            }
            x.extend(&sides);
            weight.extend(std::iter::repeat_n(0.05, sides.len()));
            pull.iter_mut().for_each(|p| *p = 0.0);
            project(&mut x, &weight, &rules, &mut pull, sweeps);
            push(&mut x, &rules);
            sides.copy_from_slice(&x[n..]);
            x.truncate(n);
            self.x = x;
        }
        self.sides = sides;
    }

    /// Where each cell of a layer would like to be, and how strongly.
    fn wants(&self, layer: &[usize], it: usize, rounds: usize) -> (Vec<f32>, Vec<f32>) {
        let (ups, downs) = match it % 3 {
            _ if it + 4 > rounds => (true, true),
            0 => (true, false),
            1 => (false, true),
            _ => (true, true),
        };
        let mut want = Vec::with_capacity(layer.len());
        let mut weight = Vec::with_capacity(layer.len());
        for &v in layer {
            let cell = &self.cells[v];
            let (mut sum, mut total) = (0.0, 0.0);
            let dummy = |u: usize| matches!(self.cells[u].kind, Kind::Dummy(_));
            let near = cell
                .up
                .iter()
                .filter(|_| ups)
                .chain(cell.down.iter().filter(|_| downs));
            for &u in near {
                let w = match (dummy(v), dummy(u)) {
                    (true, true) => 8.0,
                    (true, false) | (false, true) => 2.0,
                    _ => 1.0,
                };
                sum += self.x[u] * w;
                total += w;
            }
            if total > 0.0 {
                want.push(sum / total);
                weight.push(total);
            } else {
                want.push(self.x[v]);
                weight.push(0.1);
            }
        }
        (want, weight)
    }

    /// Separation rules over the cells, then each cluster's two sides.
    fn rules(&self) -> Vec<Rule> {
        let n = self.cells.len();
        let left = |c: usize| n + 2 * c;
        let right = |c: usize| n + 2 * c + 1;
        let mut rules = Vec::new();
        for (c, frame) in self.frames.iter().enumerate() {
            rules.push(Rule {
                a: left(c),
                b: right(c),
                gap: frame.min[0],
            });
        }
        let half = |v: usize| self.cells[v].size[0] / 2.0;
        for layer in &self.layers {
            let mut last: Option<usize> = None;
            for &v in layer {
                let chain = self.chain(v);
                let before = last.map_or(&[][..], |u| self.chain(u));
                let common = chain.iter().zip(before).take_while(|(x, y)| x == y).count();
                // Close clusters that end after the last cell.
                let mut edge: Option<(usize, f32)> = last.map(|u| (u, half(u)));
                for &c in before[common..].iter().rev() {
                    if let Some((e, h)) = edge {
                        rules.push(Rule {
                            a: e,
                            b: right(c),
                            gap: h + PAD,
                        });
                    }
                    edge = Some((right(c), 0.0));
                }
                // Open those that begin before this one.
                let gap = last.map_or(0.0, |u| self.between(u, v));
                let mut room = gap;
                for &c in &chain[common..] {
                    if let Some((e, h)) = edge {
                        rules.push(Rule {
                            a: e,
                            b: left(c),
                            gap: h + room,
                        });
                    }
                    edge = Some((left(c), 0.0));
                    room = PAD + self.frames[c].lead[0];
                }
                if let Some((e, h)) = edge {
                    rules.push(Rule {
                        a: e,
                        b: v,
                        gap: h + room + half(v),
                    });
                }
                last = Some(v);
            }
            if let Some(u) = last {
                let mut edge = (u, half(u));
                for &c in self.chain(u).iter().rev() {
                    rules.push(Rule {
                        a: edge.0,
                        b: right(c),
                        gap: edge.1 + PAD,
                    });
                    edge = (right(c), 0.0);
                }
            }
        }
        rules.sort_by_key(|r| (r.a, r.b));
        rules.dedup_by(|b, a| {
            let same = a.a == b.a && a.b == b.b;
            if same {
                a.gap = a.gap.max(b.gap);
            }
            same
        });
        rules
    }

    /// How many sideways runs overlap in the gap above each rank.
    fn tracks(&self, wires: &[Wire]) -> Vec<usize> {
        let mut runs: Vec<Vec<(f32, f32)>> = vec![vec![]; self.layers.len() + 1];
        for w in wires {
            for pair in w.chain.windows(2) {
                let (a, b) = (self.x[pair[0]], self.x[pair[1]]);
                let r = self.cells[pair[0]].rank.max(self.cells[pair[1]].rank);
                if (a - b).abs() > 14.0 && r < runs.len() {
                    runs[r].push((a.min(b), a.max(b)));
                }
            }
        }
        runs.into_iter()
            .map(|mut list| {
                list.sort_by(|a, b| a.0.total_cmp(&b.0));
                let mut ends: Vec<f32> = Vec::new();
                for (lo, hi) in list {
                    match ends.iter_mut().find(|e| **e + 8.0 < lo) {
                        Some(e) => *e = hi,
                        None => ends.push(hi),
                    }
                }
                ends.len()
            })
            .collect()
    }

    /// Room a set of clusters nested at one rank needs.
    fn nested(&self, at: impl Fn(usize) -> bool, room: impl Fn(usize) -> f32) -> f32 {
        (0..self.frames.len())
            .filter(|&c| at(c))
            .map(|c| {
                self.chains[c]
                    .iter()
                    .filter(|&&p| at(p))
                    .map(|&p| room(p))
                    .sum::<f32>()
            })
            .fold(0.0, f32::max)
    }

    fn place_across(&mut self, tracks: &[usize], step: f32) {
        self.stack(tracks, step);
        let mut grown = false;
        for c in 0..self.frames.len() {
            let short = self.frames[c].min[1] - self.content(c);
            if self.reach[c].is_some() && short > 0.5 {
                self.extra[c] = short / 2.0;
                grown = true;
            }
        }
        if grown {
            self.stack(tracks, step);
        }
    }

    /// A cluster's length across layers without the room added for its title.
    fn content(&self, c: usize) -> f32 {
        let Some((lo, hi)) = self.reach[c] else {
            return 0.0;
        };
        let half = |r: usize| {
            let sizes = self.layers[r]
                .iter()
                .filter(|&&v| self.chain(v).contains(&c));
            sizes
                .map(|&v| self.cells[v].size[1] / 2.0)
                .fold(0.0, f32::max)
        };
        self.y[hi] - self.y[lo] + half(lo) + half(hi) + 2.0 * PAD
    }

    fn stack(&mut self, tracks: &[usize], step: f32) {
        let ranks = self.layers.len();
        let heights: Vec<f32> = self
            .layers
            .iter()
            .map(|l| l.iter().map(|&v| self.cells[v].size[1]).fold(0.0, f32::max))
            .collect();
        let opening: Vec<f32> = (0..ranks)
            .map(|r| {
                self.nested(
                    |c| self.reach[c].is_some_and(|s| s.0 == r),
                    |c| PAD + self.frames[c].lead[1] + self.extra[c],
                )
            })
            .collect();
        let closing: Vec<f32> = (0..ranks)
            .map(|r| {
                self.nested(
                    |c| self.reach[c].is_some_and(|s| s.1 == r),
                    |c| PAD + self.frames[c].tail + self.extra[c],
                )
            })
            .collect();
        let mut y = vec![0.0f32; ranks];
        let mut at = 0.0;
        for r in 0..ranks {
            if r > 0 {
                let busy = tracks.get(r).copied().unwrap_or(0);
                let extra = busy.saturating_sub(2) as f32 * step;
                at += heights[r - 1] / 2.0 + self.rank_gap / 2.0 + extra + closing[r - 1];
            }
            at += opening[r] + heights[r] / 2.0;
            y[r] = at;
        }
        self.y = y;
    }

    /// Cluster boxes, `[x0, y0, x1, y1]`. Inverted when empty.
    fn frames(&self) -> Vec<[f32; 4]> {
        let mut boxes = vec![[f32::MAX, f32::MAX, f32::MIN, f32::MIN]; self.frames.len()];
        for (v, cell) in self.cells.iter().enumerate() {
            let (Kind::Real | Kind::Dummy(_), Some(c)) = (cell.kind, cell.cluster) else {
                continue;
            };
            let (x, y, b) = (self.x[v], self.y[cell.rank], &mut boxes[c]);
            let (hw, hh) = (cell.size[0] / 2.0, cell.size[1] / 2.0);
            *b = [
                b[0].min(x - hw),
                b[1].min(y - hh),
                b[2].max(x + hw),
                b[3].max(y + hh),
            ];
        }
        let mut order: Vec<usize> = (0..self.frames.len()).collect();
        order.sort_by_key(|&c| std::cmp::Reverse(self.chains[c].len()));
        for c in order {
            let b = boxes[c];
            if b[0] > b[2] {
                continue;
            }
            let frame = &self.frames[c];
            let mut b = [
                b[0] - PAD - frame.lead[0],
                b[1] - PAD - frame.lead[1],
                b[2] + PAD,
                b[3] + PAD + frame.tail,
            ];
            for k in 0..2 {
                let short = frame.min[k] - (b[k + 2] - b[k]);
                if short > 0.0 {
                    b[k] -= short / 2.0;
                    b[k + 2] += short / 2.0;
                }
            }
            if let (Some(&lo), Some(&hi)) = (self.sides.get(2 * c), self.sides.get(2 * c + 1)) {
                let shift = (lo - b[0]).max(0.0) + (hi - b[2]).min(0.0);
                if hi - lo >= b[2] - b[0] - 0.5 {
                    b[0] += shift;
                    b[2] += shift;
                }
            }
            boxes[c] = b;
            if let Some(p) = frame.parent {
                let q = &mut boxes[p];
                *q = [
                    q[0].min(b[0]),
                    q[1].min(b[1]),
                    q[2].max(b[2]),
                    q[3].max(b[3]),
                ];
            }
        }
        boxes
    }

    /// The bands real nodes occupy, top to bottom.
    fn levels(&self, n: usize) -> Vec<Level> {
        let mut bands: std::collections::BTreeMap<usize, f32> = std::collections::BTreeMap::new();
        for cell in &self.cells[..n] {
            let h = bands.entry(cell.rank).or_insert(0.0);
            *h = h.max(cell.size[1]);
        }
        bands
            .into_iter()
            .map(|(r, h)| Level {
                top: self.y[r] - h / 2.0,
                bottom: self.y[r] + h / 2.0,
            })
            .collect()
    }
}

/// `x[b] >= x[a] + gap`.
struct Rule {
    a: usize,
    b: usize,
    gap: f32,
}

/// The nearest positions that satisfy every rule (Hildreth's method).
fn project(x: &mut [f32], weight: &[f32], rules: &[Rule], pull: &mut [f32], sweeps: usize) {
    for sweep in 0..sweeps {
        let mut worst = 0.0f32;
        let mut fix = |i: usize| {
            let rule = &rules[i];
            let (wa, wb) = (weight[rule.a], weight[rule.b]);
            let short = rule.gap - (x[rule.b] - x[rule.a]);
            let next = (pull[i] + short / (1.0 / wa + 1.0 / wb)).max(0.0);
            let change = next - pull[i];
            if change != 0.0 {
                pull[i] = next;
                x[rule.a] -= change / wa;
                x[rule.b] += change / wb;
                worst = worst.max(short.abs());
            }
        };
        if sweep % 2 == 0 {
            (0..rules.len()).for_each(&mut fix);
        } else {
            (0..rules.len()).rev().for_each(&mut fix);
        }
        if worst < 0.05 {
            break;
        }
    }
}

/// Moves what still breaks a rule the rest of the way, left to right.
fn push(x: &mut [f32], rules: &[Rule]) {
    let mut out: Vec<Vec<usize>> = vec![vec![]; x.len()];
    let mut waiting = vec![0usize; x.len()];
    for (i, r) in rules.iter().enumerate() {
        out[r.a].push(i);
        waiting[r.b] += 1;
    }
    let mut ready: Vec<usize> = (0..x.len()).filter(|&v| waiting[v] == 0).collect();
    while let Some(v) = ready.pop() {
        for &i in &out[v] {
            let r = &rules[i];
            x[r.b] = x[r.b].max(x[r.a] + r.gap);
            waiting[r.b] -= 1;
            if waiting[r.b] == 0 {
                ready.push(r.b);
            }
        }
    }
}

fn positions(layers: &[Vec<usize>], len: usize) -> Vec<usize> {
    let mut at = vec![0; len];
    for layer in layers {
        for (i, &v) in layer.iter().enumerate() {
            at[v] = i;
        }
    }
    at
}

/// Pairs out of order by their second value, in a list sorted by the first.
fn inversions(edges: &[(usize, usize)], len: usize) -> usize {
    let mut tree = vec![0usize; len + 2];
    let mut total = 0;
    let mut done = 0;
    let mut i = 0;
    while i < edges.len() {
        let mut j = i;
        while j < edges.len() && edges[j].0 == edges[i].0 {
            let mut below = 0;
            let mut k = edges[j].1 + 1;
            while k > 0 {
                below += tree[k];
                k -= k.isolate_lowest_one();
            }
            total += done - below;
            j += 1;
        }
        for e in &edges[i..j] {
            let mut k = e.1 + 1;
            while k < tree.len() {
                tree[k] += 1;
                k += k.isolate_lowest_one();
            }
            done += 1;
        }
        i = j;
    }
    total
}

/// The positions nearest `want` that keep neighbours `sep` apart, in order.
pub fn isotonic(want: &[f32], weight: &[f32], sep: &[f32]) -> Vec<f32> {
    let mut offset = Vec::with_capacity(want.len());
    let mut at = 0.0;
    for i in 0..want.len() {
        if i > 0 {
            at += sep[i - 1];
        }
        offset.push(at);
    }
    let mut blocks: Vec<(f32, f32, usize)> = Vec::new();
    for i in 0..want.len() {
        let mut b = (want[i] - offset[i], weight[i].max(1e-3), 1);
        while let Some(&last) = blocks.last() {
            if last.0 <= b.0 {
                break;
            }
            blocks.pop();
            let total = last.1 + b.1;
            b = ((last.0 * last.1 + b.0 * b.1) / total, total, last.2 + b.2);
        }
        blocks.push(b);
    }
    let mut out = Vec::with_capacity(want.len());
    for (mean, _, count) in blocks {
        for _ in 0..count {
            out.push(mean + offset[out.len()]);
        }
    }
    out
}
