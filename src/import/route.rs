//! Orthogonal edge routes through a finished layered layout.
//!
//! Each edge tries a handful of shapes (straight, one bend run, side exits, a loop around the
//! side, its own column through the ranks) and keeps the cheapest against what is drawn already.
//! Points are in layout axes: ranks run down the second axis.
use super::layout::isotonic;

/// How far a self link reaches out of its node.
pub const LOOP: f32 = 30.0;
/// Clearance between an edge and a node it passes.
const CLEAR: f32 = 8.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Outline {
    #[default]
    Box,
    /// Round ends.
    Pill,
    Ellipse,
    Diamond,
}

pub struct End {
    pub item: usize,
    pub outline: Outline,
    /// A fixed place along the side, as a fraction.
    pub at: Option<f32>,
    /// Stops at this frame's border.
    pub frame: Option<usize>,
}

pub struct Job {
    pub from: End,
    pub to: End,
    pub label: Option<[f32; 2]>,
    pub reversed: bool,
    /// The edge's reserved column on each rank it passes, from its upper end to its lower.
    pub columns: Vec<[f32; 2]>,
    pub hidden: bool,
}

pub struct Level {
    pub top: f32,
    pub bottom: f32,
}

/// Rectangles are `[x0, y0, x1, y1]`.
pub struct Scene<'a> {
    pub rects: &'a [[f32; 4]],
    pub frames: &'a [[f32; 4]],
    pub titles: &'a [[f32; 4]],
    pub levels: &'a [Level],
}

type Path = Vec<[f32; 2]>;

impl Job {
    fn ends(&self) -> [&End; 2] {
        if self.reversed {
            [&self.to, &self.from]
        } else {
            [&self.from, &self.to]
        }
    }
    fn is_loop(&self) -> bool {
        self.from.item == self.to.item
    }
    fn adjacent(&self) -> bool {
        self.columns.len() <= 1
    }
}

pub fn routes(scene: &Scene, jobs: &[Job]) -> Vec<Path> {
    let mut router = Router {
        scene,
        jobs,
        paths: vec![Vec::new(); jobs.len()],
        sides: vec![[false; 2]; jobs.len()],
        ports: vec![[0.0; 2]; jobs.len()],
        outs: vec![0; scene.rects.len()],
    };
    router.run();
    jobs.iter()
        .zip(router.paths)
        .map(|(job, mut path)| {
            // Paths run from the upper end to the lower.
            let ends = job.ends();
            if let Some(f) = ends[0].frame {
                clip_start(&mut path, scene.frames[f]);
            }
            if let Some(f) = ends[1].frame {
                path.reverse();
                clip_start(&mut path, scene.frames[f]);
                path.reverse();
            }
            if job.reversed {
                path.reverse();
            }
            path
        })
        .collect()
}

struct Router<'a> {
    scene: &'a Scene<'a>,
    jobs: &'a [Job],
    paths: Vec<Path>,
    /// Which ends leave from their node's side, `[upper, lower]`.
    sides: Vec<[bool; 2]>,
    /// Where each end meets its node's facing side.
    ports: Vec<[f32; 2]>,
    /// How many edges leave each node downward.
    outs: Vec<usize>,
}

fn center(r: [f32; 4]) -> [f32; 2] {
    [(r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0]
}

impl Router<'_> {
    fn run(&mut self) {
        let drawn: Vec<usize> = (0..self.jobs.len())
            .filter(|&j| !self.jobs[j].hidden && !self.jobs[j].is_loop())
            .collect();
        for &j in &drawn {
            self.outs[self.jobs[j].ends()[0].item] += 1;
        }
        self.assign_ports(&drawn);
        self.loops();
        // Short and straight edges settle first; the rest find their way around them.
        let mut order = drawn.clone();
        let cost = |j: usize| {
            let p = self.ports[j];
            (p[0] - p[1]).abs() + 300.0 * self.jobs[j].columns.len() as f32
        };
        order.sort_by(|&a, &b| cost(a).total_cmp(&cost(b)).then(a.cmp(&b)));
        let passes = if drawn.len() > 250 { 2 } else { 4 };
        for pass in 0..passes {
            for &j in &order {
                let (path, sides) = self.best(j);
                self.paths[j] = path;
                self.sides[j] = sides;
            }
            if pass + 2 < passes {
                self.assign_ports(&drawn);
            }
        }
    }

    fn loops(&mut self) {
        for (j, job) in self.jobs.iter().enumerate() {
            if !job.is_loop() || job.hidden {
                continue;
            }
            let r = self.scene.rects[job.from.item];
            let c = center(r);
            let nth = self.jobs[..j]
                .iter()
                .filter(|o| o.is_loop() && o.from.item == job.from.item)
                .count();
            let reach = (r[2] - c[0]) + LOOP + 12.0 * nth as f32;
            let half = ((r[3] - r[1]) * 0.25).clamp(6.0, 18.0);
            let at = |dy: f32| [r[2] - inset(job.from.outline, r, dy), c[1] + dy];
            let (a, b) = match job.from.at {
                Some(f) if job.to.at != Some(f) => {
                    let g = job.to.at.unwrap_or(f);
                    (r[1] + (r[3] - r[1]) * f, r[1] + (r[3] - r[1]) * g)
                }
                _ => (c[1] - half, c[1] + half),
            };
            let (a, b) = (at(a - c[1]), at(b - c[1]));
            self.paths[j] = vec![a, [c[0] + reach, a[1]], [c[0] + reach, b[1]], b];
        }
    }

    /// How far along its side a node may be met.
    fn reach(&self, end: &End, many: bool) -> (f32, f32) {
        let r = self.scene.rects[end.item];
        let (c, w, h) = (center(r)[0], r[2] - r[0], r[3] - r[1]);
        let half = match end.outline {
            Outline::Box => (w / 2.0 - 14.0).max(w * 0.2),
            Outline::Pill => (w / 2.0 - h / 2.0).max(w * 0.15),
            Outline::Ellipse | Outline::Diamond if !many => 0.0,
            Outline::Ellipse => w * 0.3,
            Outline::Diamond => w * 0.2,
        };
        (c - half, c + half)
    }

    /// The point on a node's outline at `x`, on its lower or upper side.
    fn meet(&self, end: &End, x: f32, lower: bool) -> [f32; 2] {
        let r = self.scene.rects[end.item];
        let c = center(r);
        let (hw, hh) = ((r[2] - r[0]) / 2.0, (r[3] - r[1]) / 2.0);
        let t = if hw > 0.0 {
            ((x - c[0]) / hw).clamp(-1.0, 1.0)
        } else {
            0.0
        };
        let depth = match end.outline {
            Outline::Box | Outline::Pill => hh,
            Outline::Ellipse => hh * (1.0 - t * t).max(0.0).sqrt(),
            Outline::Diamond => hh * (1.0 - t.abs()),
        };
        [x, if lower { c[1] + depth } else { c[1] - depth }]
    }

    fn assign_ports(&mut self, drawn: &[usize]) {
        let n = self.scene.rects.len();
        // Per node and side: the ends that meet it there.
        let mut sides: Vec<[Vec<usize>; 2]> = vec![[vec![], vec![]]; n];
        for &j in drawn {
            let ends = self.jobs[j].ends();
            for k in 0..2 {
                let r = self.scene.rects[ends[k].item];
                self.ports[j][k] = match ends[k].at {
                    Some(f) => r[0] + (r[2] - r[0]) * f,
                    None => center(r)[0],
                };
                if ends[k].at.is_none() && !self.sides[j][k] {
                    sides[ends[k].item][k].push(j);
                }
            }
        }
        for _ in 0..4 {
            for k in 0..2 {
                for lists in &mut sides {
                    let list = &mut lists[k];
                    if list.is_empty() {
                        continue;
                    }
                    let aim = |j: usize| {
                        let job = &self.jobs[j];
                        let column = if k == 0 {
                            job.columns.first()
                        } else {
                            job.columns.last()
                        };
                        match column {
                            Some(c) if !job.adjacent() => c[0],
                            _ => self.ports[j][1 - k],
                        }
                    };
                    let rank = |j: usize| {
                        let column = if k == 0 {
                            self.jobs[j].columns.first()
                        } else {
                            self.jobs[j].columns.last()
                        };
                        (aim(j), column.map_or(0.0, |c| c[0]))
                    };
                    list.sort_by(|&a, &b| {
                        let (p, q) = (rank(a), rank(b));
                        let first = if (p.0 - q.0).abs() < 1.0 {
                            std::cmp::Ordering::Equal
                        } else {
                            p.0.total_cmp(&q.0)
                        };
                        first.then(p.1.total_cmp(&q.1)).then(a.cmp(&b))
                    });
                    let end = self.jobs[list[0]].ends()[k];
                    let (lo, hi) = self.reach(end, list.len() > 1);
                    let middle = (lo + hi) / 2.0;
                    let gap = if list.len() > 1 {
                        ((hi - lo) / (list.len() - 1) as f32).min(18.0)
                    } else {
                        0.0
                    };
                    let mut want = Vec::new();
                    let mut weight = Vec::new();
                    for &j in list.iter() {
                        let a = aim(j);
                        let straight = (lo..=hi).contains(&a);
                        want.push(if straight { a } else { middle });
                        weight.push(if straight { 4.0 } else { 1.0 });
                    }
                    let mut placed = isotonic(&want, &weight, &vec![gap; list.len() - 1]);
                    let last = placed.len() - 1;
                    for (i, position) in placed.iter_mut().enumerate() {
                        *position = position.max(lo + i as f32 * gap);
                    }
                    for (i, position) in placed.iter_mut().enumerate().rev() {
                        *position = position.min(hi - (last - i) as f32 * gap);
                    }
                    for (&j, x) in list.iter().zip(placed) {
                        self.ports[j][k] = x;
                    }
                }
            }
        }
    }

    fn level_of(&self, y: f32) -> usize {
        self.scene
            .levels
            .iter()
            .position(|l| y <= l.bottom + 0.5)
            .unwrap_or(self.scene.levels.len().max(1) - 1)
    }

    /// Heights in the gaps between two nodes where a sideways run may lie, per gap.
    fn slots(&self, top: f32, bottom: f32, from: usize, to: usize) -> Vec<Vec<f32>> {
        let coarse = self.jobs.len() > 250;
        let mut out = Vec::new();
        for z in from..to {
            let (a, b) = (self.scene.levels[z].bottom, self.scene.levels[z + 1].top);
            let (a, b) = (a.max(top), b.min(bottom));
            let room = (b - a - 32.0).max(0.0);
            let count = ((room / 11.0) as usize + 1).min(if coarse { 3 } else { 9 });
            let middle = (a + b) / 2.0;
            let step = if count > 1 {
                (room / (count - 1) as f32).min(16.0)
            } else {
                0.0
            };
            let mut list: Vec<f32> = (0..count)
                .map(|i| middle + (i as f32 - (count - 1) as f32 / 2.0) * step)
                .collect();
            list.sort_by(|p, q| (p - middle).abs().total_cmp(&(q - middle).abs()));
            out.push(list);
        }
        out
    }

    fn best(&self, j: usize) -> (Path, [bool; 2]) {
        let job = &self.jobs[j];
        let ends = job.ends();
        let rects = [
            self.scene.rects[ends[0].item],
            self.scene.rects[ends[1].item],
        ];
        let start = self.meet(ends[0], self.ports[j][0], true);
        let stop = self.meet(ends[1], self.ports[j][1], false);
        let centers = [center(rects[0]), center(rects[1])];
        let levels = [self.level_of(centers[0][1]), self.level_of(centers[1][1])];
        let mut tries: Vec<(Path, [bool; 2], f32)> = Vec::new();
        let mut add =
            |path: Path, sides: [bool; 2], extra: f32| tries.push((tidy(path), sides, extra));
        let slots = self.slots(start[1], stop[1], levels[0], levels[1].max(levels[0]));
        // Straight, or one sideways run in any gap.
        if (start[0] - stop[0]).abs() < 0.5 {
            add(vec![start, [start[0], stop[1]]], [false; 2], 0.0);
        } else {
            for y in slots.iter().flatten() {
                add(
                    vec![start, [start[0], *y], [stop[0], *y], stop],
                    [false; 2],
                    0.0,
                );
            }
        }
        if job.adjacent() && slots.is_empty() {
            add(vec![start, stop], [false; 2], 0.0);
        }
        // Through the edge's own column.
        if !job.adjacent() && slots.len() > 1 {
            let mut columns: Vec<f32> = job.columns.iter().map(|c| c[0]).collect();
            columns.sort_by(f32::total_cmp);
            columns.dedup_by(|a, b| (*a - *b).abs() < 4.0);
            if columns.len() > 3 {
                columns = vec![
                    columns[0],
                    columns[columns.len() / 2],
                    columns[columns.len() - 1],
                ];
            }
            for &x in &columns {
                for a in slots[0].iter().take(4) {
                    for b in slots[slots.len() - 1].iter().take(4) {
                        add(
                            vec![start, [start[0], *a], [x, *a], [x, *b], [stop[0], *b], stop],
                            [false; 2],
                            0.0,
                        );
                    }
                }
            }
            // Every column as laid out.
            let mut path = vec![start];
            let mut x = start[0];
            for (z, list) in slots.iter().enumerate() {
                let y = list[0];
                let next = if z + 1 == slots.len() {
                    stop[0]
                } else {
                    let level = &self.scene.levels[levels[0] + z + 1];
                    let middle = (level.top + level.bottom) / 2.0;
                    job.columns
                        .iter()
                        .min_by(|a, b| (a[1] - middle).abs().total_cmp(&(b[1] - middle).abs()))
                        .map_or(stop[0], |c| c[0])
                };
                path.extend([[x, y], [next, y]]);
                x = next;
            }
            path.push(stop);
            add(path, [false; 2], 0.0);
        }
        let free = |k: usize| ends[k].at.is_none() && ends[k].frame.is_none();
        let side_cost = |k: usize| match ends[k].outline {
            Outline::Diamond if k == 0 && self.outs[ends[k].item] > 1 => -10.0,
            _ if job.reversed => -2.0,
            Outline::Diamond => 8.0,
            _ => 16.0,
        };
        let side = |k: usize, right: bool, dy: f32| {
            let (r, c) = (rects[k], centers[k]);
            let x = inset(ends[k].outline, r, dy);
            [if right { r[2] - x } else { r[0] + x }, c[1] + dy]
        };
        let nudges = |k: usize| -> &'static [f32] {
            if ends[k].outline != Outline::Diamond && rects[k][3] - rects[k][1] >= 40.0 {
                &[0.0, -10.0, 10.0]
            } else {
                &[0.0]
            }
        };
        for right in [false, true] {
            let beyond = |x: f32, k: usize| {
                if right {
                    x - rects[k][2]
                } else {
                    rects[k][0] - x
                }
            };
            if free(0) && beyond(stop[0], 0) >= 18.0 {
                for &dy in nudges(0) {
                    let a = side(0, right, dy);
                    add(
                        vec![a, [stop[0], a[1]], stop],
                        [true, false],
                        side_cost(0) + dy.abs() * 0.2,
                    );
                }
            }
            if free(1) && beyond(start[0], 1) >= 18.0 {
                for &dy in nudges(1) {
                    let b = side(1, right, dy);
                    add(
                        vec![start, [start[0], b[1]], b],
                        [false, true],
                        side_cost(1) + dy.abs() * 0.2,
                    );
                }
            }
            if !free(0) && !free(1) {
                continue;
            }
            let mut columns: Vec<f32> = job.columns.iter().map(|c| c[0]).collect();
            let outer = if right {
                rects[0][2].max(rects[1][2]) + 26.0
            } else {
                rects[0][0].min(rects[1][0]) - 26.0
            };
            columns.extend([outer, if right { outer + 14.0 } else { outer - 14.0 }]);
            for &x in &columns {
                if free(0) && free(1) && beyond(x, 0) >= 16.0 && beyond(x, 1) >= 16.0 {
                    for &dy in nudges(0) {
                        for &dz in nudges(1) {
                            let (a, b) = (side(0, right, dy), side(1, right, dz));
                            let extra = side_cost(0) + side_cost(1) + (dy.abs() + dz.abs()) * 0.2;
                            add(vec![a, [x, a[1]], [x, b[1]], b], [true; 2], extra);
                        }
                    }
                }
                if free(0) && beyond(x, 0) >= 16.0 && !job.adjacent() {
                    let a = side(0, right, 0.0);
                    for y in slots.last().into_iter().flatten().take(3) {
                        add(
                            vec![a, [x, a[1]], [x, *y], [stop[0], *y], stop],
                            [true, false],
                            side_cost(0),
                        );
                    }
                }
                if free(1) && beyond(x, 1) >= 16.0 && !job.adjacent() {
                    let b = side(1, right, 0.0);
                    for y in slots.first().into_iter().flatten().take(3) {
                        add(
                            vec![start, [start[0], *y], [x, *y], [x, b[1]], b],
                            [false, true],
                            side_cost(1),
                        );
                    }
                }
            }
        }

        // What each try could touch.
        let mut area = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
        for p in tries.iter().flat_map(|t| &t.0) {
            area = [
                area[0].min(p[0]),
                area[1].min(p[1]),
                area[2].max(p[0]),
                area[3].max(p[1]),
            ];
        }
        let label = job.label.unwrap_or([0.0, 0.0]);
        let margin = [label[0] / 2.0 + 12.0, label[1] / 2.0 + 12.0];
        let area = [
            area[0] - margin[0],
            area[1] - margin[1],
            area[2] + margin[0],
            area[3] + margin[1],
        ];
        let near =
            |r: &[f32; 4]| r[0] <= area[2] && r[2] >= area[0] && r[1] <= area[3] && r[3] >= area[1];
        let blocks: Vec<(usize, [f32; 4])> = self
            .scene
            .rects
            .iter()
            .copied()
            .enumerate()
            .filter(|(_, r)| near(r))
            .collect();
        let titles: Vec<[f32; 4]> = self.scene.titles.iter().copied().filter(near).collect();
        let frames: Vec<[f32; 4]> = self
            .scene
            .frames
            .iter()
            .copied()
            .filter(|r| r[0] <= r[2] && near(r))
            .collect();
        let mut lines = Vec::new();
        let mut labels = Vec::new();
        for (i, path) in self.paths.iter().enumerate() {
            if i == j || path.len() < 2 {
                continue;
            }
            lines.extend(path.windows(2).map(|w| (w[0], w[1])).filter(|(a, b)| {
                near(&[
                    a[0].min(b[0]),
                    a[1].min(b[1]),
                    a[0].max(b[0]),
                    a[1].max(b[1]),
                ])
            }));
            if let Some(size) = self.jobs[i].label {
                labels.push(around(middle(path), size));
            }
        }
        let held = Held {
            blocks,
            titles,
            frames,
            lines,
            labels,
            skip: [ends[0].item, ends[1].item],
            own: [
                ends[0].frame.map(|f| self.scene.frames[f]),
                ends[1].frame.map(|f| self.scene.frames[f]),
            ],
        };
        let mut best: Option<(f32, usize)> = None;
        for (i, (path, _, extra)) in tries.iter().enumerate() {
            let limit = best.map_or(f32::MAX, |b| b.0);
            let cost = held.cost(path, job.label, limit - extra) + extra;
            if cost < limit - 0.01 {
                best = Some((cost, i));
            }
        }
        match best {
            Some((_, i)) => {
                let (path, sides, _) = tries.swap_remove(i);
                (path, sides)
            }
            None => (vec![start, stop], [false; 2]),
        }
    }
}

/// How far inside its box a node's side is, `dy` from the middle.
fn inset(outline: Outline, r: [f32; 4], dy: f32) -> f32 {
    let (hw, hh) = ((r[2] - r[0]) / 2.0, ((r[3] - r[1]) / 2.0).max(0.01));
    let t = (dy / hh).clamp(-1.0, 1.0);
    match outline {
        Outline::Box => 0.0,
        Outline::Pill => {
            let radius = hh.min(hw);
            radius * (1.0 - (1.0 - t * t).max(0.0).sqrt())
        }
        Outline::Ellipse => hw * (1.0 - (1.0 - t * t).max(0.0).sqrt()),
        Outline::Diamond => hw * t.abs(),
    }
}

/// What an edge must get along with.
struct Held {
    blocks: Vec<(usize, [f32; 4])>,
    titles: Vec<[f32; 4]>,
    frames: Vec<[f32; 4]>,
    lines: Vec<([f32; 2], [f32; 2])>,
    labels: Vec<[f32; 4]>,
    skip: [usize; 2],
    own: [Option<[f32; 4]>; 2],
}

impl Held {
    fn cost(&self, path: &[[f32; 2]], label: Option<[f32; 2]>, limit: f32) -> f32 {
        let mut cost = 7.0 * path.len().saturating_sub(2) as f32;
        let last = path.len().saturating_sub(2);
        for (i, w) in path.windows(2).enumerate() {
            let (a, b) = (w[0], w[1]);
            let length = (a[0] - b[0]).abs() + (a[1] - b[1]).abs();
            cost += length * 0.03;
            if (i == 0 || i == last) && length < 14.0 {
                cost += 14.0 - length;
            }
            for (v, r) in &self.blocks {
                if *v == self.skip[0] || *v == self.skip[1] {
                    // The ends may only be touched by the pieces that reach them.
                    let touching =
                        (*v == self.skip[0] && i == 0) || (*v == self.skip[1] && i == last);
                    let inner = [r[0] + 1.0, r[1] + 1.0, r[2] - 1.0, r[3] - 1.0];
                    if !touching && hits(a, b, inner) {
                        cost += 500.0;
                    }
                } else if !self.own.iter().flatten().any(|f| inside(*r, *f))
                    && hits(
                        a,
                        b,
                        [r[0] - CLEAR, r[1] - CLEAR, r[2] + CLEAR, r[3] + CLEAR],
                    )
                {
                    cost += if hits(a, b, *r) { 500.0 } else { 120.0 };
                }
            }
            for r in &self.titles {
                if hits(a, b, *r) {
                    cost += 30.0;
                }
            }
            for f in &self.frames {
                cost += border(a, b, *f);
            }
            for (c, d) in &self.lines {
                cost += meet(a, b, *c, *d);
            }
            for r in &self.labels {
                if hits(a, b, *r) {
                    cost += 12.0;
                }
            }
            if cost > limit {
                return cost;
            }
        }
        if let Some(size) = label {
            let r = around(middle(path), size);
            for (_, b) in &self.blocks {
                if overlaps(r, *b) {
                    cost += 260.0;
                }
            }
            for b in self.labels.iter().chain(&self.titles) {
                if overlaps(r, [b[0] - 3.0, b[1] - 3.0, b[2] + 3.0, b[3] + 3.0]) {
                    cost += 90.0;
                }
            }
            for (a, b) in &self.lines {
                if hits(*a, *b, r) {
                    cost += 14.0;
                }
            }
            for f in &self.frames {
                if overlaps(r, *f) && !inside(r, *f) {
                    cost += 5.0;
                }
            }
        }
        cost
    }
}

/// The cost of two pieces meeting: crossing is cheap, running on top of each other is not.
fn meet(a: [f32; 2], b: [f32; 2], c: [f32; 2], d: [f32; 2]) -> f32 {
    let flat = |p: [f32; 2], q: [f32; 2]| (p[1] - q[1]).abs() < 0.5;
    match (flat(a, b), flat(c, d)) {
        (true, true) | (false, false) => {
            let k = usize::from(!flat(a, b));
            if (a[1 - k] - c[1 - k]).abs() > 7.0 {
                return 0.0;
            }
            let lo = a[k].min(b[k]).max(c[k].min(d[k]));
            let hi = a[k].max(b[k]).min(c[k].max(d[k]));
            if hi - lo > 1.0 {
                16.0 + (hi - lo) * 0.25
            } else {
                0.0
            }
        }
        (first, _) => {
            let (h, v) = if first {
                ((a, b), (c, d))
            } else {
                ((c, d), (a, b))
            };
            let (x, y) = (v.0[0], h.0[1]);
            let within = |t: f32, p: f32, q: f32| t > p.min(q) + 0.5 && t < p.max(q) - 0.5;
            if within(x, h.0[0], h.1[0]) && within(y, v.0[1], v.1[1]) {
                9.0
            } else {
                0.0
            }
        }
    }
}

/// Running along a frame's border reads as part of it.
fn border(a: [f32; 2], b: [f32; 2], f: [f32; 4]) -> f32 {
    for k in 0..2 {
        if (a[1 - k] - b[1 - k]).abs() > 0.5 {
            continue;
        }
        for edge in [f[1 - k], f[3 - k]] {
            if (a[1 - k] - edge).abs() < 5.0 {
                let lo = a[k].min(b[k]).max(f[k]);
                let hi = a[k].max(b[k]).min(f[k + 2]);
                if hi - lo > 8.0 {
                    return 14.0;
                }
            }
        }
    }
    0.0
}

/// Whether a piece, usually along an axis, enters a rectangle.
pub fn hits(a: [f32; 2], b: [f32; 2], r: [f32; 4]) -> bool {
    let (mut t0, mut t1) = (0.0f32, 1.0f32);
    for k in 0..2 {
        let d = b[k] - a[k];
        if d.abs() < 1e-6 {
            if a[k] <= r[k] || a[k] >= r[k + 2] {
                return false;
            }
        } else {
            let (u, v) = ((r[k] - a[k]) / d, (r[k + 2] - a[k]) / d);
            t0 = t0.max(u.min(v));
            t1 = t1.min(u.max(v));
            if t0 >= t1 {
                return false;
            }
        }
    }
    true
}

pub fn overlaps(a: [f32; 4], b: [f32; 4]) -> bool {
    a[0] < b[2] && a[2] > b[0] && a[1] < b[3] && a[3] > b[1]
}

fn inside(a: [f32; 4], b: [f32; 4]) -> bool {
    a[0] >= b[0] && a[2] <= b[2] && a[1] >= b[1] && a[3] <= b[3]
}

pub fn around(p: [f32; 2], size: [f32; 2]) -> [f32; 4] {
    [
        p[0] - size[0] / 2.0,
        p[1] - size[1] / 2.0,
        p[0] + size[0] / 2.0,
        p[1] + size[1] / 2.0,
    ]
}

/// The point half way along a path, where labels sit.
pub fn middle(path: &[[f32; 2]]) -> [f32; 2] {
    let dist = |a: [f32; 2], b: [f32; 2]| (a[0] - b[0]).hypot(a[1] - b[1]);
    let total: f32 = path.windows(2).map(|w| dist(w[0], w[1])).sum();
    let mut left = total / 2.0;
    for w in path.windows(2) {
        let d = dist(w[0], w[1]);
        if d >= left && d > 0.0 {
            let t = left / d;
            return [
                w[0][0] + (w[1][0] - w[0][0]) * t,
                w[0][1] + (w[1][1] - w[0][1]) * t,
            ];
        }
        left -= d;
    }
    path.last().copied().unwrap_or([0.0, 0.0])
}

/// Drops repeated points and points in the middle of a straight run.
pub fn tidy(path: Path) -> Path {
    let mut out: Path = Vec::with_capacity(path.len());
    for p in path {
        if out
            .last()
            .is_some_and(|q| (q[0] - p[0]).abs() < 0.25 && (q[1] - p[1]).abs() < 0.25)
        {
            continue;
        }
        while out.len() >= 2 {
            let (a, b) = (out[out.len() - 2], out[out.len() - 1]);
            let along = |k: usize| {
                (a[k] - b[k]).abs() < 0.25
                    && (b[k] - p[k]).abs() < 0.25
                    && (b[1 - k] - a[1 - k]) * (p[1 - k] - b[1 - k]) >= 0.0
            };
            if along(0) || along(1) {
                out.pop();
            } else {
                break;
            }
        }
        out.push(p);
    }
    if out.len() == 1 {
        out.push(out[0]);
    }
    out
}

/// Removes the part of a path inside a frame it starts in.
fn clip_start(path: &mut Path, f: [f32; 4]) {
    let within = |p: [f32; 2]| p[0] > f[0] && p[0] < f[2] && p[1] > f[1] && p[1] < f[3];
    if path.len() < 2 || !within(path[0]) {
        return;
    }
    let Some(out) = path.iter().position(|p| !within(*p)) else {
        return;
    };
    let (a, b) = (path[out - 1], path[out]);
    let mut t = 1.0f32;
    for k in 0..2 {
        let d = b[k] - a[k];
        if d > 1e-6 {
            t = t.min((f[k + 2] - a[k]) / d);
        } else if d < -1e-6 {
            t = t.min((f[k] - a[k]) / d);
        }
    }
    let cut = [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
    path.drain(..out);
    if (path[0][0] - cut[0]).abs() + (path[0][1] - cut[1]).abs() > 0.5 || path.len() < 2 {
        path.insert(0, cut);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_middle_is_half_the_length() {
        assert_eq!(
            middle(&[[0.0, 0.0], [0.0, 10.0], [30.0, 10.0]]),
            [10.0, 10.0]
        );
        assert_eq!(middle(&[]), [0.0, 0.0]);
    }

    #[test]
    fn tidying_keeps_corners() {
        let p = tidy(vec![
            [0.0, 0.0],
            [0.0, 5.0],
            [0.0, 9.0],
            [4.0, 9.0],
            [4.0, 9.0],
        ]);
        assert_eq!(p, vec![[0.0, 0.0], [0.0, 9.0], [4.0, 9.0]]);
    }

    #[test]
    fn clipping_starts_at_the_border() {
        let mut p = vec![[5.0, 5.0], [5.0, 8.0], [5.0, 30.0]];
        clip_start(&mut p, [0.0, 0.0, 10.0, 10.0]);
        assert_eq!(p, vec![[5.0, 10.0], [5.0, 30.0]]);
    }

    #[test]
    fn crossing_costs_less_than_running_together() {
        let cross = meet([0.0, 5.0], [10.0, 5.0], [5.0, 0.0], [5.0, 10.0]);
        let along = meet([0.0, 5.0], [10.0, 5.0], [0.0, 6.0], [10.0, 6.0]);
        assert!(cross > 0.0 && along > cross);
        assert_eq!(
            meet([0.0, 5.0], [10.0, 5.0], [20.0, 0.0], [20.0, 10.0]),
            0.0
        );
    }
}
