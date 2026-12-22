//! Deterministic smart-grid orthogonal routing for connectors.
//!
//! The router searches a bounded, grid-aligned graph around obstacles with an A*
//! search that accounts for length, bends, crossings, parallel-track spacing and
//! overlaps with existing/locked connectors. Automatic connectors pick ports
//! along the sides of their targets, while explicit anchors (ERD rows, named
//! ports, marks and spots) stay exactly where the binding puts them. A pinned
//! world segment is kept verbatim when present.
//!
//! Every tie is broken by deterministic path/grid order (plus a tiny preference
//! for the connector's previous route), so rerunning over its own output is a
//! fixed point. Search size is bounded by [`MAX_GRID_NODES`]; when a window is
//! too large for the selected step the grid coarsens by an integer multiple of
//! that step, keeping every internal bend on a multiple of the requested step.

use super::{
    Point, Rect, connector_endpoint, is_layout_box, nearest_out, route_orthogonal, simplify_points,
    stub_point,
};
use crate::canvas_api::containment::ContainmentTree;
use crate::geometry;
use crate::scene::{Document, Element, Route};
use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap, HashMap, VecDeque};
use std::hash::{DefaultHasher, Hash, Hasher};

/// Upper bound on grid intersections for one search window.
const MAX_GRID_NODES: usize = 24_000;
/// Upper bound on A* state expansions for one search.
const MAX_EXPANSIONS: usize = MAX_GRID_NODES * 4 + 64;
const EPS: f64 = 1e-6;
const LINE_EPS: f64 = 0.05;
const TOUCH_EPS: f64 = 0.25;

// Search cost weights. Length is in world units; these are deliberately large
// enough that avoiding an overlap/crossing is preferred over a reasonable
// detour, while still being finite so an unavoidable crossing can happen.
const OVERLAP_PER_UNIT: f64 = 1_200.0;
const OVERLAP_BASE: f64 = 400.0;
const PARALLEL_PER_UNIT: f64 = 220.0;
const CROSS_PENALTY: f64 = 8_000.0;
const SAME_PORT_PENALTY: f64 = 5_000.0;
const NEAR_PORT_PENALTY: f64 = 1_000.0;
const STABILITY_BIAS: f64 = 0.001;
const PORT_STABILITY_BIAS: f64 = 0.02;

const DIR_E: u8 = 0;
const DIR_W: u8 = 1;
const DIR_S: u8 = 2;
const DIR_N: u8 = 3;
const DIR_NONE: u8 = 4;

type P = [f64; 2];
type Ltrb = [f64; 4];

#[derive(Clone, Copy, Debug)]
struct Seg {
    a: P,
    b: P,
}

impl Seg {
    fn new(a: P, b: P) -> Option<Self> {
        if (b[0] - a[0]).abs() <= EPS && (b[1] - a[1]).abs() <= EPS {
            None
        } else {
            Some(Self { a, b })
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Config {
    base_step: f64,
    line_spacing: f64,
    clearance: f64,
    avoid_crossings: bool,
    bend: f64,
    cross_pen: f64,
}

impl Config {
    fn new(style: &crate::scene::Style, document_grid: f32) -> Self {
        let requested = style.effective_grid_step(document_grid);
        let base_step = if requested.is_finite() && requested > 0.0 {
            (requested as f64).clamp(0.05, 1_000_000.0)
        } else {
            16.0
        };
        let line_spacing = if style.line_spacing.is_finite() && style.line_spacing > 0.0 {
            style.line_spacing as f64
        } else {
            16.0
        };
        let clearance = if style.clearance.is_finite() && style.clearance >= 0.0 {
            style.clearance as f64
        } else {
            24.0
        };
        let bend = (base_step * 1.5).clamp(12.0, 96.0);
        Self {
            base_step,
            line_spacing,
            clearance,
            avoid_crossings: style.avoid_crossings,
            bend,
            cross_pen: CROSS_PENALTY,
        }
    }
}

fn route_spacing(cfg: &Config) -> f64 {
    cfg.line_spacing
        .max(cfg.clearance)
        .max(cfg.base_step)
        .max(1.0)
}

/// An obstacle box in document coordinates, `[x, y, w, h]`.
#[derive(Clone, Debug)]
struct BoxObs {
    id: String,
    rect: [f64; 4],
}

impl BoxObs {
    fn ltrb(&self, clearance: f64) -> Ltrb {
        let [x, y, w, h] = self.rect;
        [
            x - clearance,
            y - clearance,
            x + w + clearance,
            y + h + clearance,
        ]
    }
}

/// One possible connector attach point on a target (or a fixed free endpoint).
#[derive(Clone, Debug)]
struct PortOption {
    point: P,
    out_dir: u8,
    target_id: Option<String>,
    /// Axis-aligned target box for positioning the outward dock outside clearance.
    box_rect: Option<[f64; 4]>,
    /// True for automatically selected ports (so port occupancy is penalised).
    candidate: bool,
    bias: f64,
}

#[derive(Clone, Debug)]
struct Occupied {
    point: P,
    target: Option<String>,
}

#[derive(Clone, Debug)]
struct Connection {
    port_idx: usize,
    ix: usize,
    iy: usize,
    /// World polyline from the port to the grid dock.
    stub: Vec<P>,
    /// Directions of the stub's segments, travelling port -> dock.
    dirs: Vec<u8>,
    cost: f64,
}

#[derive(Clone, Copy, Debug)]
struct Grid {
    ix0: i64,
    iy0: i64,
    nx: usize,
    ny: usize,
    step: f64,
}

impl Grid {
    fn gx(&self, ix: usize) -> f64 {
        (self.ix0 + ix as i64) as f64 * self.step
    }

    fn gy(&self, iy: usize) -> f64 {
        (self.iy0 + iy as i64) as f64 * self.step
    }

    fn local_x(&self, global: i64) -> Option<usize> {
        let local = global - self.ix0;
        (0..self.nx as i64)
            .contains(&local)
            .then_some(local as usize)
    }

    fn local_y(&self, global: i64) -> Option<usize> {
        let local = global - self.iy0;
        (0..self.ny as i64)
            .contains(&local)
            .then_some(local as usize)
    }
}

#[derive(Clone, Debug)]
struct SearchFound {
    route: Vec<P>,
    start: PortOption,
    end: PortOption,
    cost: f64,
}

#[derive(Clone, Debug)]
struct RouteFound {
    route: Vec<P>,
    start: PortOption,
    end: PortOption,
}

/// Result of routing a set of smart connectors.
pub(super) struct SmartRouted {
    pub(super) rerouted: Vec<String>,
    pub(super) routes: BTreeMap<String, Vec<Point>>,
    pub(super) warnings: Vec<String>,
}

/// Routes every eligible smart connector in `eligible` in document order,
/// treating all other visible connectors (including locked ones) as existing
/// edges to avoid. Only connectors are mutated; bindings, anchors, ports,
/// styles and every non-connector element stay untouched.
pub(super) fn route_smart_selected(
    doc: &mut Document,
    eligible: &BTreeSet<String>,
    tree: &ContainmentTree,
) -> SmartRouted {
    let index: BTreeMap<String, usize> = doc
        .elements
        .iter()
        .enumerate()
        .map(|(i, e)| (e.id.clone(), i))
        .collect();
    let mut eligible_ids: Vec<String> = Vec::new();
    for e in &doc.elements {
        if eligible.contains(&e.id)
            && matches!(e.kind.as_str(), "line" | "arrow")
            && !e.hidden
            && !e.locked
            && e.rotation == 0.0
            && e.style.smart_grid
        {
            eligible_ids.push(e.id.clone());
        }
    }
    if eligible_ids.is_empty() {
        return SmartRouted {
            rerouted: Vec::new(),
            routes: BTreeMap::new(),
            warnings: Vec::new(),
        };
    }
    let eligible_set: BTreeSet<String> = eligible_ids.iter().cloned().collect();

    // Existing edges start as all visible non-eligible connectors, including
    // locked and non-smart ones. Routed smart connectors are appended in
    // document order so later routes coordinate around earlier ones.
    let mut existing: Vec<Seg> = Vec::new();
    let mut occupied: Vec<Occupied> = Vec::new();
    let mut ordered_ids: Vec<String> = Vec::new();
    {
        for e in &doc.elements {
            if e.hidden || !geometry::is_connector(e) {
                continue;
            }
            if eligible_set.contains(&e.id) {
                ordered_ids.push(e.id.clone());
                continue;
            }
            let pts = geometry::connector_vertices(doc, e);
            if pts.len() < 2 {
                continue;
            }
            append_polyline_segments(&pts, &mut existing);
            let bindings = e.bindings.as_ref();
            occupied.push(Occupied {
                point: p64(pts[0]),
                target: bindings.and_then(|b| b.start_id.clone()),
            });
            occupied.push(Occupied {
                point: p64(pts[pts.len() - 1]),
                target: bindings.and_then(|b| b.end_id.clone()),
            });
        }
    }

    let mut rerouted = Vec::new();
    let mut routes = BTreeMap::new();
    let mut warnings = Vec::new();
    let mut skipped = 0usize;

    for id in ordered_ids {
        let Some(&ci) = index.get(&id) else {
            continue;
        };
        let (conn, drawn) = {
            let e = &doc.elements[ci];
            (
                e.clone(),
                geometry::connector_vertices(doc, e)
                    .into_iter()
                    .collect::<Vec<Point>>(),
            )
        };
        if drawn.len() < 2 {
            skipped += 1;
            continue;
        }
        let cfg = Config::new(&conn.style, doc.meta.grid_size);
        let index_for_helpers = &index;
        let obstacles = connector_obstacles(doc, tree, &conn);
        let prev_points: Vec<P> = drawn.iter().map(|p| p64(*p)).collect();
        let mut start_opts = endpoint_options(
            doc,
            index_for_helpers,
            &conn,
            true,
            &drawn,
            &cfg,
            prev_points.first().copied(),
        );
        let mut end_opts = endpoint_options(
            doc,
            index_for_helpers,
            &conn,
            false,
            &drawn,
            &cfg,
            prev_points.last().copied(),
        );
        if start_opts.is_empty() {
            let (at, out) = connector_endpoint(doc, index_for_helpers, &conn, true, &drawn);
            start_opts.push(fixed_option(
                &conn,
                true,
                at,
                out,
                &drawn,
                index_for_helpers,
                doc,
            ));
        }
        if end_opts.is_empty() {
            let (at, out) = connector_endpoint(doc, index_for_helpers, &conn, false, &drawn);
            end_opts.push(fixed_option(
                &conn,
                false,
                at,
                out,
                &drawn,
                index_for_helpers,
                doc,
            ));
        }
        let pinned = parse_pinned(&conn.style.pinned_segment);
        let fallback_start_target = conn.bindings.as_ref().and_then(|b| b.start_id.as_deref());
        let fallback_end_target = conn.bindings.as_ref().and_then(|b| b.end_id.as_deref());
        let cache_key = smart_route_key(
            &cfg,
            &start_opts,
            &end_opts,
            &obstacles,
            &existing,
            &occupied,
            &prev_points,
            pinned,
            fallback_start_target,
            fallback_end_target,
        );
        let cached = SMART_ROUTE_CACHE.with_borrow(|c| c.map.get(&cache_key).cloned());
        let (route32, occ_pair) = if let Some(hit) = cached {
            (hit.route, Some(hit.occupied))
        } else {
            #[cfg(test)]
            SMART_ROUTE_SEARCHES.set(SMART_ROUTE_SEARCHES.get() + 1);
            let found = route_connector_search(
                &start_opts,
                &end_opts,
                &obstacles.body,
                &existing,
                &occupied,
                &cfg,
                &prev_points,
                pinned,
            );
            let (route_pts, chosen) = match found {
                Some(found) => (found.route, Some((found.start, found.end))),
                None => {
                    let (start, start_out) =
                        connector_endpoint(doc, index_for_helpers, &conn, true, &drawn);
                    let (end, end_out) =
                        connector_endpoint(doc, index_for_helpers, &conn, false, &drawn);
                    let fallback = fallback_route(
                        start,
                        start_out,
                        end,
                        end_out,
                        &obstacles.fallback,
                        cfg.clearance as f32,
                        pinned,
                    );
                    let route: Vec<Point> = fallback;
                    let start_target = conn.bindings.as_ref().and_then(|b| b.start_id.clone());
                    let end_target = conn.bindings.as_ref().and_then(|b| b.end_id.clone());
                    (
                        route.iter().map(|p| p64(*p)).collect::<Vec<P>>(),
                        Some((
                            PortOption {
                                point: p64(start),
                                out_dir: axis_from_vec64([
                                    start_out.unwrap_or([1.0, 0.0])[0] as f64,
                                    start_out.unwrap_or([1.0, 0.0])[1] as f64,
                                ]),
                                target_id: start_target,
                                box_rect: None,
                                candidate: false,
                                bias: 0.0,
                            },
                            PortOption {
                                point: p64(end),
                                out_dir: axis_from_vec64([
                                    end_out.unwrap_or([1.0, 0.0])[0] as f64,
                                    end_out.unwrap_or([1.0, 0.0])[1] as f64,
                                ]),
                                target_id: end_target,
                                box_rect: None,
                                candidate: false,
                                bias: 0.0,
                            },
                        )),
                    )
                }
            };
            let route32: Vec<Point> = route_pts.iter().map(|p| p32(*p)).collect();
            let route32 = finish_route(route32, pinned);
            let occ_pair = (route32.len() >= 2).then(|| match chosen {
                Some((start, end)) => [
                    Occupied {
                        point: start.point,
                        target: start.target_id,
                    },
                    Occupied {
                        point: end.point,
                        target: end.target_id,
                    },
                ],
                None => [
                    Occupied {
                        point: p64(route32[0]),
                        target: conn.bindings.as_ref().and_then(|b| b.start_id.clone()),
                    },
                    Occupied {
                        point: p64(route32[route32.len() - 1]),
                        target: conn.bindings.as_ref().and_then(|b| b.end_id.clone()),
                    },
                ],
            });
            if let Some(ref occ) = occ_pair {
                SMART_ROUTE_CACHE.with_borrow_mut(|c| {
                    if !c.map.contains_key(&cache_key) {
                        if c.map.len() >= SMART_ROUTE_CACHE_LIMIT {
                            let drop_n = SMART_ROUTE_CACHE_LIMIT / 2;
                            for _ in 0..drop_n {
                                if let Some(old) = c.order.pop_front() {
                                    c.map.remove(&old);
                                }
                            }
                        }
                        c.order.push_back(cache_key);
                        c.map.insert(
                            cache_key,
                            CachedSmartRoute {
                                route: route32.clone(),
                                occupied: occ.clone(),
                            },
                        );
                    }
                });
            }
            (route32, occ_pair)
        };
        if let Some([occ_start, occ_end]) = occ_pair {
            let changed = apply_smart_route(&mut doc.elements[ci], &route32);
            append_polyline_segments(&route32, &mut existing);
            occupied.push(occ_start);
            occupied.push(occ_end);
            if changed {
                rerouted.push(id.clone());
                routes.insert(id, route32);
            }
        } else {
            skipped += 1;
        }
    }
    rerouted.sort_by_key(|id| index.get(id).copied().unwrap_or(usize::MAX));
    if skipped > 0 {
        warnings.push(format!(
            "{skipped} smart connector(s) could not be routed and were left as they are"
        ));
    }
    SmartRouted {
        rerouted,
        routes,
        warnings,
    }
}

const SMART_ROUTE_CACHE_LIMIT: usize = 512;

#[derive(Clone)]
struct CachedSmartRoute {
    route: Vec<Point>,
    occupied: [Occupied; 2],
}

#[derive(Default)]
struct SmartRouteCache {
    map: HashMap<u64, CachedSmartRoute>,
    order: VecDeque<u64>,
}

thread_local! {
    static SMART_ROUTE_CACHE: RefCell<SmartRouteCache> = RefCell::default();
}

#[cfg(test)]
thread_local! {
    static SMART_ROUTE_SEARCHES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn hash_port_option(opt: &PortOption, h: &mut DefaultHasher) {
    opt.point.map(f64::to_bits).hash(h);
    opt.out_dir.hash(h);
    opt.target_id.hash(h);
    opt.box_rect.map(|r| r.map(f64::to_bits)).hash(h);
    opt.candidate.hash(h);
    opt.bias.to_bits().hash(h);
}

#[allow(clippy::too_many_arguments)]
fn smart_route_key(
    cfg: &Config,
    start_opts: &[PortOption],
    end_opts: &[PortOption],
    obstacles: &ConnectorObstacles,
    existing: &[Seg],
    occupied: &[Occupied],
    prev_points: &[P],
    pinned: Option<[P; 2]>,
    fallback_start_target: Option<&str>,
    fallback_end_target: Option<&str>,
) -> u64 {
    let mut h = DefaultHasher::new();
    [
        cfg.base_step,
        cfg.line_spacing,
        cfg.clearance,
        cfg.bend,
        cfg.cross_pen,
    ]
    .map(f64::to_bits)
    .hash(&mut h);
    cfg.avoid_crossings.hash(&mut h);
    start_opts.len().hash(&mut h);
    for o in start_opts {
        hash_port_option(o, &mut h);
    }
    end_opts.len().hash(&mut h);
    for o in end_opts {
        hash_port_option(o, &mut h);
    }
    obstacles.body.len().hash(&mut h);
    for b in &obstacles.body {
        b.id.hash(&mut h);
        b.rect.map(f64::to_bits).hash(&mut h);
    }
    obstacles.fallback.len().hash(&mut h);
    for r in &obstacles.fallback {
        r.map(f32::to_bits).hash(&mut h);
    }
    existing.len().hash(&mut h);
    for s in existing {
        s.a.map(f64::to_bits).hash(&mut h);
        s.b.map(f64::to_bits).hash(&mut h);
    }
    occupied.len().hash(&mut h);
    for o in occupied {
        o.point.map(f64::to_bits).hash(&mut h);
        o.target.hash(&mut h);
    }
    prev_points.len().hash(&mut h);
    for p in prev_points {
        p.map(f64::to_bits).hash(&mut h);
    }
    pinned
        .map(|[a, b]| [a.map(f64::to_bits), b.map(f64::to_bits)])
        .hash(&mut h);
    fallback_start_target.hash(&mut h);
    fallback_end_target.hash(&mut h);
    h.finish()
}

/// Automatically recomputes every unlocked smart elbow connector in `doc`
/// without moving any shape. Locked, hidden, non-elbow and non-smart
/// connectors are left untouched (and visible ones are still avoided).
pub fn reroute_smart(doc: &mut Document) {
    let eligible: BTreeSet<String> = doc
        .elements
        .iter()
        .filter(|e| {
            matches!(e.kind.as_str(), "line" | "arrow")
                && !e.hidden
                && !e.locked
                && e.rotation == 0.0
                && e.style.smart_grid
                && e.style.route == Route::Elbow
        })
        .map(|e| e.id.clone())
        .collect();
    if eligible.is_empty() {
        return;
    }
    let tree = ContainmentTree::build(doc);
    let _ = route_smart_selected(doc, &eligible, &tree);
}

struct ConnectorObstacles {
    body: Vec<BoxObs>,
    fallback: Vec<Rect>,
}

fn connector_obstacles(
    doc: &Document,
    tree: &ContainmentTree,
    conn: &Element,
) -> ConnectorObstacles {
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
    let mut excluded: BTreeSet<String> = BTreeSet::new();
    for id in &end_ids {
        excluded.insert(id.clone());
        for a in tree.ancestors(id) {
            excluded.insert(a);
        }
        for d in tree.all_descendants(id) {
            excluded.insert(d);
        }
    }
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut other: Vec<BoxObs> = Vec::new();
    let mut fallback: Vec<Rect> = Vec::new();
    for e in &doc.elements {
        if e.hidden || e.pin || !is_layout_box(&e.kind) || e.id == conn.id {
            continue;
        }
        if tree.effective_unit_root(&e.id) != e.id {
            continue;
        }
        if excluded.contains(&e.id) {
            continue;
        }
        seen.insert(e.id.clone());
        let r = [e.x, e.y, e.w, e.h];
        fallback.push(r);
        other.push(BoxObs {
            id: e.id.clone(),
            rect: [e.x as f64, e.y as f64, e.w as f64, e.h as f64],
        });
    }
    // Endpoint boxes are kept as body obstacles so a route never cuts through
    // the shape it attaches to, but the port stub may cross its own clearance.
    for id in &end_ids {
        let Some(target) = doc.elements.iter().find(|e| &e.id == id) else {
            continue;
        };
        if target.rotation != 0.0 || target.w <= 0.0 || target.h <= 0.0 {
            continue;
        }
        if seen.insert(target.id.clone()) {
            other.push(BoxObs {
                id: target.id.clone(),
                rect: [
                    target.x as f64,
                    target.y as f64,
                    target.w as f64,
                    target.h as f64,
                ],
            });
        }
    }
    ConnectorObstacles {
        body: other,
        fallback,
    }
}

fn parse_pinned(segment: &Option<[[f32; 2]; 2]>) -> Option<[P; 2]> {
    let seg = (*segment)?;
    let a = p64(seg[0]);
    let b = p64(seg[1]);
    let finite = a.iter().chain(b.iter()).all(|v| v.is_finite());
    if finite && ((b[0] - a[0]).abs() > 0.01 || (b[1] - a[1]).abs() > 0.01) {
        Some([a, b])
    } else {
        None
    }
}

fn endpoint_options(
    doc: &Document,
    index: &BTreeMap<String, usize>,
    conn: &Element,
    start: bool,
    drawn: &[Point],
    cfg: &Config,
    previous_point: Option<P>,
) -> Vec<PortOption> {
    let binding = conn.bindings.as_ref();
    let (target_id, anchor) = if start {
        (
            binding.and_then(|b| b.start_id.clone()),
            binding.and_then(|b| b.start_anchor.clone()),
        )
    } else {
        (
            binding.and_then(|b| b.end_id.clone()),
            binding.and_then(|b| b.end_anchor.clone()),
        )
    };
    let target_idx = target_id
        .as_deref()
        .filter(|id| *id != conn.id)
        .and_then(|id| index.get(id).copied());
    if let Some(ti) = target_idx {
        let target = &doc.elements[ti];
        let axis_aligned = target.rotation == 0.0 && target.w > 0.0 && target.h > 0.0;
        if anchor.is_some() || !axis_aligned {
            let (at, out) = connector_endpoint(doc, index, conn, start, drawn);
            let mut option = fixed_option(conn, start, at, out, drawn, index, doc);
            if axis_aligned && target.rotation == 0.0 {
                option.box_rect = Some([
                    target.x as f64,
                    target.y as f64,
                    target.w as f64,
                    target.h as f64,
                ]);
            } else {
                option.box_rect = None;
            }
            option.target_id = Some(target.id.clone());
            return vec![option];
        }
        // No explicit anchor on an axis-aligned target: choose ports along all sides.
        // Each side offers its midpoint plus grid-aligned positions inside the
        // straight part of the side, so several connectors can leave the same
        // side at distinct ports without manual anchors.
        let [x, y, w, h] = [
            target.x as f64,
            target.y as f64,
            target.w as f64,
            target.h as f64,
        ];
        let center = [x + w * 0.5, y + h * 0.5];
        let circle = if target.style.corner_radius.is_finite() {
            (target.style.corner_radius as f64).max(0.0)
        } else {
            0.0
        };
        let step = cfg.base_step.max(0.01);
        // Keep automatic ports off rounded corners; small shapes fall back to
        // their midpoint if no grid position fits inside the straight edge.
        let inset_x = circle.min(w * 0.5 - 1e-3).max(0.0);
        let inset_y = circle.min(h * 0.5 - 1e-3).max(0.0);
        // Curved or pointed shapes only have safe automatic ports at side
        // midpoints; rectangular boxes can spread connectors along each side.
        let curved = matches!(
            target.kind.as_str(),
            "ellipse" | "diamond" | "triangle" | "database"
        );
        let axis_positions = |lo: f64, hi: f64, center: f64, inset: f64| -> Vec<f64> {
            let mut out = vec![center];
            if curved {
                return out;
            }
            let a = (lo + inset).min(center);
            let b = (hi - inset).max(center);
            let first = ceil_idx(a, step);
            let end = floor_idx(b, step);
            if first > end {
                return out;
            }
            // Keep the search bounded on very large shapes or very fine grids
            // without iterating every grid point, while still offering ports
            // spread over the whole side deterministically.
            const MAX_SIDE_PORTS: usize = 24;
            let keep = MAX_SIDE_PORTS - 1;
            // Grid values must stay at least 0.25 apart, like the midpoint test.
            let stride = if step < 0.25 {
                (0.25 / step).floor() as i64 + 1
            } else {
                1
            };
            let count = (end - first) / stride + 1;
            let mut sampled = Vec::new();
            for k in 0..keep.min(count as usize) {
                let slot = if count > keep as i64 {
                    k as i64 * (count - 1) / (keep as i64 - 1)
                } else {
                    k as i64
                };
                let idx = first + slot * stride;
                if idx > end {
                    continue;
                }
                let v = idx as f64 * step;
                if v >= lo - EPS
                    && v <= hi + EPS
                    && (v - center).abs() > 0.25
                    && sampled.last().is_none_or(|q: &f64| (q - v).abs() > 0.25)
                {
                    sampled.push(v);
                }
            }
            out.extend(sampled);
            out
        };
        // Horizontal sides (E/W) vary y, vertical sides (S/N) vary x.
        let y_positions = axis_positions(y, y + h, center[1], inset_y);
        let x_positions = axis_positions(x, x + w, center[0], inset_x);
        let mut ports: Vec<PortOption> = Vec::new();
        let mut push_port = |dir: u8, point: P| {
            let mut bias = 0.0;
            if let Some(prev) = previous_point
                && ((point[0] - prev[0]).abs() > 0.25 || (point[1] - prev[1]).abs() > 0.25)
            {
                bias += PORT_STABILITY_BIAS;
            }
            ports.push(PortOption {
                point,
                out_dir: dir,
                target_id: Some(target.id.clone()),
                box_rect: Some([x, y, w, h]),
                candidate: true,
                bias,
            });
        };
        for &py in &y_positions {
            push_port(DIR_E, [x + w, py]);
        }
        for &py in &y_positions {
            push_port(DIR_W, [x, py]);
        }
        for &px in &x_positions {
            push_port(DIR_S, [px, y + h]);
        }
        for &px in &x_positions {
            push_port(DIR_N, [px, y]);
        }
        if !ports.is_empty() {
            return ports;
        }
    }
    // Unbound or unresolvable end: route from the drawn endpoint outward.
    let drawn_at = if start {
        drawn[0]
    } else {
        drawn[drawn.len() - 1]
    };
    let neighbor = if start {
        drawn[1]
    } else {
        drawn[drawn.len() - 2]
    };
    let out_vec = [neighbor[0] - drawn_at[0], neighbor[1] - drawn_at[1]];
    let out_dir = axis_from_vec64([out_vec[0] as f64, out_vec[1] as f64]);
    vec![PortOption {
        point: p64(drawn_at),
        out_dir,
        target_id: None,
        box_rect: None,
        candidate: false,
        bias: 0.0,
    }]
}

fn fixed_option(
    conn: &Element,
    start: bool,
    at: Point,
    out: Option<Point>,
    drawn: &[Point],
    index: &BTreeMap<String, usize>,
    doc: &Document,
) -> PortOption {
    let binding = conn.bindings.as_ref();
    let target_id = if start {
        binding.and_then(|b| b.start_id.clone())
    } else {
        binding.and_then(|b| b.end_id.clone())
    };
    let valid_target = target_id
        .as_deref()
        .filter(|id| *id != conn.id)
        .and_then(|id| index.get(id).copied())
        .map(|i| &doc.elements[i]);
    let out_dir = out
        .map(|o| axis_from_vec64([o[0] as f64, o[1] as f64]))
        .or_else(|| {
            valid_target.map(|t| {
                let n = nearest_out(t, at);
                axis_from_vec64([n[0] as f64, n[1] as f64])
            })
        })
        .unwrap_or_else(|| {
            let other = if start {
                drawn[drawn.len() - 1]
            } else {
                drawn[0]
            };
            axis_from_vec64([
                other[0] as f64 - at[0] as f64,
                other[1] as f64 - at[1] as f64,
            ])
        });
    PortOption {
        point: p64(at),
        out_dir,
        target_id: valid_target.map(|t| t.id.clone()),
        box_rect: None,
        candidate: false,
        bias: 0.0,
    }
}

fn p64(p: Point) -> P {
    [p[0] as f64, p[1] as f64]
}

fn p32(p: P) -> Point {
    [p[0] as f32, p[1] as f32]
}

fn axis_from_vec64(v: [f64; 2]) -> u8 {
    if v[0].abs() >= v[1].abs() {
        if v[0] >= 0.0 { DIR_E } else { DIR_W }
    } else if v[1] >= 0.0 {
        DIR_S
    } else {
        DIR_N
    }
}

fn dir_vec(dir: u8) -> (i64, i64) {
    match dir {
        DIR_E => (1, 0),
        DIR_W => (-1, 0),
        DIR_S => (0, 1),
        DIR_N => (0, -1),
        _ => (0, 0),
    }
}

fn opp_dir(dir: u8) -> u8 {
    match dir {
        DIR_E => DIR_W,
        DIR_W => DIR_E,
        DIR_S => DIR_N,
        DIR_N => DIR_S,
        _ => DIR_NONE,
    }
}

fn dir_of(a: P, b: P) -> Option<u8> {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    if dx.abs() <= 1e-4 && dy.abs() <= 1e-4 {
        return None;
    }
    if dy.abs() <= 1e-3 && dx.abs() > 0.0 {
        Some(if dx > 0.0 { DIR_E } else { DIR_W })
    } else if dx.abs() <= 1e-3 && dy.abs() > 0.0 {
        Some(if dy > 0.0 { DIR_S } else { DIR_N })
    } else {
        None
    }
}

fn simplify_f64(points: &[P]) -> Vec<P> {
    let mut out: Vec<P> = Vec::new();
    for &p in points {
        if out
            .last()
            .is_some_and(|q| (q[0] - p[0]).abs() <= 1e-5 && (q[1] - p[1]).abs() <= 1e-5)
        {
            continue;
        }
        out.push(p);
        while out.len() >= 3 {
            let n = out.len();
            let (a, b, c) = (out[n - 3], out[n - 2], out[n - 1]);
            let collinear = ((a[0] - b[0]).abs() <= 1e-5
                && (b[0] - c[0]).abs() <= 1e-5
                && (a[1] - b[1]) * (c[1] - b[1]) <= 0.0)
                || ((a[1] - b[1]).abs() <= 1e-5
                    && (b[1] - c[1]).abs() <= 1e-5
                    && (a[0] - b[0]) * (c[0] - b[0]) <= 0.0);
            if collinear {
                out.remove(n - 2);
            } else {
                break;
            }
        }
    }
    out
}

/// Collapses redundant off-grid stub stair-steps at the start or end of an orthogonal route
/// (e.g. `right -> short up -> right -> up` becomes `right -> up`), keeping obstacle clearance,
/// avoiding new crossings/overlaps with existing tracks, and never moving the route endpoints.
fn straighten_end_jogs(
    mut route: Vec<P>,
    start: &PortOption,
    end: &PortOption,
    obstacles: &[(String, Ltrb)],
    existing: &[Seg],
    cfg: &Config,
) -> Vec<P> {
    let max_jog = cfg.base_step.max(1.0) * 2.0 + 1.0;
    loop {
        let mut changed = straighten_start_jog(&mut route, start, obstacles, existing, cfg, max_jog);
        route.reverse();
        if straighten_start_jog(&mut route, end, obstacles, existing, cfg, max_jog) {
            changed = true;
        }
        route.reverse();
        if !changed {
            break;
        }
    }
    route
}

fn straighten_start_jog(
    route: &mut Vec<P>,
    port: &PortOption,
    obstacles: &[(String, Ltrb)],
    existing: &[Seg],
    cfg: &Config,
    max_jog: f64,
) -> bool {
    if route.len() < 5 {
        return false;
    }
    let (p0, p1, p2, p3, p4) = (route[0], route[1], route[2], route[3], route[4]);
    let eq = |a: f64, b: f64| (a - b).abs() <= 1e-4;
    let horiz = eq(p0[1], p1[1]) && eq(p1[0], p2[0]) && eq(p2[1], p3[1]) && eq(p3[0], p4[0]);
    let vert = eq(p0[0], p1[0]) && eq(p1[1], p2[1]) && eq(p2[0], p3[0]) && eq(p3[1], p4[1]);
    let corner = if horiz {
        // Must continue in the same horizontal direction and only jump a short vertical stub.
        if (p1[0] - p0[0]) * (p3[0] - p2[0]) <= 0.0 || (p2[1] - p1[1]).abs() > max_jog {
            return false;
        }
        [p3[0], p0[1]]
    } else if vert {
        if (p1[1] - p0[1]) * (p3[1] - p2[1]) <= 0.0 || (p2[0] - p1[0]).abs() > max_jog {
            return false;
        }
        [p0[0], p3[1]]
    } else {
        return false;
    };
    let free_port = port.box_rect.is_none();
    let own_target = port.target_id.as_deref();
    let containing: Vec<usize> = if free_port {
        obstacles
            .iter()
            .enumerate()
            .filter(|(_, (_, rect))| point_strictly_inside_rect(p0, *rect))
            .map(|(i, _)| i)
            .collect()
    } else {
        Vec::new()
    };
    let blocked = |a: P, b: P, allow_own: bool| {
        obstacles.iter().enumerate().any(|(oi, (id, rect))| {
            if (allow_own && own_target.is_some_and(|t| t == id.as_str()))
                || (free_port && containing.contains(&oi))
            {
                return false;
            }
            segment_hits_rect_interior(a, b, *rect)
        })
    };
    if blocked(p0, corner, true) || blocked(corner, p4, false) {
        return false;
    }
    let old_pen = segment_penalty(p0, p1, existing, cfg)
        + segment_penalty(p1, p2, existing, cfg)
        + segment_penalty(p2, p3, existing, cfg)
        + segment_penalty(p3, p4, existing, cfg);
    let new_pen =
        segment_penalty(p0, corner, existing, cfg) + segment_penalty(corner, p4, existing, cfg);
    if new_pen > old_pen + 1e-6 {
        return false;
    }
    route.splice(1..4, [corner]);
    *route = simplify_f64(route);
    true
}

fn finish_route(route: Vec<Point>, pinned: Option<[P; 2]>) -> Vec<Point> {
    let Some([a, b]) = pinned else {
        return simplify_points(route);
    };
    let a32 = p32(a);
    let b32 = p32(b);
    let eq = |p: Point, q: Point| (p[0] - q[0]).abs() <= 0.05 && (p[1] - q[1]).abs() <= 0.05;
    let Some(ia) = route.iter().position(|p| eq(*p, a32)) else {
        return simplify_points(route);
    };
    let Some(ib) = route.iter().position(|p| eq(*p, b32)) else {
        return simplify_points(route);
    };
    let (lo, hi) = if ia <= ib { (ia, ib) } else { (ib, ia) };
    let prefix = simplify_points(route[..=lo].to_vec());
    let mut out = prefix;
    for &p in &route[lo..=hi] {
        if out.last().is_none_or(|q: &Point| !eq(*q, p)) {
            out.push(p);
        }
    }
    let suffix = simplify_points(route[hi..].to_vec());
    for p in suffix {
        if out.last().is_none_or(|q: &Point| !eq(*q, p)) {
            out.push(p);
        }
    }
    out
}

fn append_polyline_segments(points: &[Point], out: &mut Vec<Seg>) {
    for w in points.windows(2) {
        if let Some(s) = Seg::new(p64(w[0]), p64(w[1])) {
            out.push(s);
        }
    }
}

fn apply_smart_route(e: &mut Element, route: &[Point]) -> bool {
    let min_x = route.iter().map(|p| p[0]).fold(f32::INFINITY, f32::min);
    let min_y = route.iter().map(|p| p[1]).fold(f32::INFINITY, f32::min);
    let max_x = route.iter().map(|p| p[0]).fold(f32::NEG_INFINITY, f32::max);
    let max_y = route.iter().map(|p| p[1]).fold(f32::NEG_INFINITY, f32::max);
    let local: Vec<Point> = route.iter().map(|p| [p[0] - min_x, p[1] - min_y]).collect();
    let close = |a: f32, b: f32| (a - b).abs() <= 0.01;
    let same_points = e.points.len() == local.len()
        && e.points
            .iter()
            .zip(&local)
            .all(|(a, b)| close(a[0], b[0]) && close(a[1], b[1]));
    let same_box = close(e.x, min_x)
        && close(e.y, min_y)
        && close(e.w, max_x - min_x)
        && close(e.h, max_y - min_y);
    if same_points && same_box && e.style.route == Route::Elbow {
        return false;
    }
    e.x = min_x;
    e.y = min_y;
    e.w = max_x - min_x;
    e.h = max_y - min_y;
    e.points = local;
    e.d = None;
    e.pressure.clear();
    e.time_ms.clear();
    e.tilt.clear();
    e.style.route = Route::Elbow;
    true
}

fn fallback_route(
    start: Point,
    start_out: Option<Point>,
    end: Point,
    end_out: Option<Point>,
    obstacles: &[Rect],
    clearance: f32,
    pinned: Option<[P; 2]>,
) -> Vec<Point> {
    if let Some([a, b]) = pinned {
        let a32 = p32(a);
        let b32 = p32(b);
        let a_first = distance(start, a32) + distance(b32, end);
        let b_first = distance(start, b32) + distance(a32, end);
        let (p1, p2) = if a_first <= b_first {
            (a32, b32)
        } else {
            (b32, a32)
        };
        let first = route_orthogonal(start, p1, obstacles, clearance);
        let second = route_orthogonal(p2, end, obstacles, clearance);
        let mut out: Vec<Point> = Vec::new();
        for p in first {
            if out.last().is_none_or(|q: &Point| *q != p) {
                out.push(p);
            }
        }
        if out.last().is_none_or(|q: &Point| *q != p1) {
            out.push(p1);
        }
        if out.last().is_none_or(|q: &Point| *q != p2) {
            out.push(p2);
        }
        for p in second.into_iter().skip(1) {
            if out.last().is_none_or(|q: &Point| *q != p) {
                out.push(p);
            }
        }
        return out;
    }
    let start_stub = stub_point(start, start_out);
    let end_stub = stub_point(end, end_out);
    let routed = route_orthogonal(start_stub, end_stub, obstacles, clearance);
    let mut full = Vec::with_capacity(routed.len() + 2);
    full.push(start);
    full.extend(routed);
    full.push(end);
    simplify_points(full)
}

fn distance(a: Point, b: Point) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

fn route_connector_search(
    start_opts: &[PortOption],
    end_opts: &[PortOption],
    obstacles: &[BoxObs],
    existing: &[Seg],
    occupied: &[Occupied],
    cfg: &Config,
    previous: &[P],
    pinned: Option<[P; 2]>,
) -> Option<RouteFound> {
    if let Some([a, b]) = pinned {
        let mut with_pin = existing.to_vec();
        if let Some(s) = Seg::new(a, b) {
            with_pin.push(s);
        }
        let pin_options = |point: P| -> Vec<PortOption> {
            [DIR_E, DIR_W, DIR_S, DIR_N]
                .into_iter()
                .map(|dir| PortOption {
                    point,
                    out_dir: dir,
                    target_id: None,
                    box_rect: None,
                    candidate: false,
                    bias: 0.0,
                })
                .collect()
        };
        let pa = pin_options(a);
        let pb = pin_options(b);
        let pin_len = (b[0] - a[0]).abs() + (b[1] - a[1]).abs();
        let mut best: Option<(f64, RouteFound)> = None;
        for (p_first, p_second) in [(a, b), (b, a)] {
            let first_pin = if p_first == a { &pa } else { &pb };
            let second_pin = if p_second == b { &pb } else { &pa };
            let Some(one) = search_once(
                start_opts, first_pin, obstacles, &with_pin, occupied, cfg, previous,
            ) else {
                continue;
            };
            let Some(two) = search_once(
                second_pin, end_opts, obstacles, &with_pin, occupied, cfg, previous,
            ) else {
                continue;
            };
            let mut joined: Vec<P> = Vec::new();
            for &p in &one.route {
                if joined
                    .last()
                    .is_none_or(|q: &P| (q[0] - p[0]).abs() > 1e-5 || (q[1] - p[1]).abs() > 1e-5)
                {
                    joined.push(p);
                }
            }
            if joined.last().is_none_or(|q: &P| {
                (q[0] - p_first[0]).abs() > 1e-4 || (q[1] - p_first[1]).abs() > 1e-4
            }) {
                joined.push(p_first);
            }
            if joined.last().is_none_or(|q: &P| {
                (q[0] - p_second[0]).abs() > 1e-4 || (q[1] - p_second[1]).abs() > 1e-4
            }) {
                joined.push(p_second);
            }
            for &p in &two.route {
                if (p[0] - p_second[0]).abs() <= 1e-4 && (p[1] - p_second[1]).abs() <= 1e-4 {
                    continue;
                }
                if joined
                    .last()
                    .is_none_or(|q: &P| (q[0] - p[0]).abs() > 1e-5 || (q[1] - p[1]).abs() > 1e-5)
                {
                    joined.push(p);
                }
            }
            let total = one.cost + two.cost + pin_len;
            let candidate = RouteFound {
                route: joined,
                start: one.start,
                end: two.end,
            };
            if best.as_ref().is_none_or(|(cost, _)| total < *cost - 1e-9) {
                best = Some((total, candidate));
            }
        }
        return best.map(|(_, found)| found);
    }
    let found = search_once(
        start_opts, end_opts, obstacles, existing, occupied, cfg, previous,
    )?;
    Some(RouteFound {
        route: found.route,
        start: found.start,
        end: found.end,
    })
}

fn compute_window(points: &[P], obstacles: &[BoxObs], existing: &[Seg], cfg: &Config) -> Ltrb {
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for p in points {
        min_x = min_x.min(p[0]);
        min_y = min_y.min(p[1]);
        max_x = max_x.max(p[0]);
        max_y = max_y.max(p[1]);
    }
    if !min_x.is_finite() {
        return [0.0, 0.0, 1.0, 1.0];
    }
    let margin = cfg.clearance + cfg.base_step * 4.0 + cfg.line_spacing.max(cfg.base_step) * 2.0;
    let mut win = [
        min_x - margin,
        min_y - margin,
        max_x + margin,
        max_y + margin,
    ];
    let mut extras: Vec<Ltrb> = obstacles.iter().map(|o| o.ltrb(cfg.clearance)).collect();
    for seg in existing {
        extras.push([
            seg.a[0].min(seg.b[0]),
            seg.a[1].min(seg.b[1]),
            seg.a[0].max(seg.b[0]),
            seg.a[1].max(seg.b[1]),
        ]);
    }
    for _ in 0..3 {
        let grown = [
            win[0] - margin,
            win[1] - margin,
            win[2] + margin,
            win[3] + margin,
        ];
        let mut next = win;
        for r in &extras {
            if r[0] <= grown[2] && r[2] >= grown[0] && r[1] <= grown[3] && r[3] >= grown[1] {
                next[0] = next[0].min(r[0] - margin);
                next[1] = next[1].min(r[1] - margin);
                next[2] = next[2].max(r[2] + margin);
                next[3] = next[3].max(r[3] + margin);
            }
        }
        if next == win {
            break;
        }
        win = next;
    }
    win
}

fn floor_idx(v: f64, step: f64) -> i64 {
    let q = v / step;
    let r = q.round();
    if (q - r).abs() <= 1e-9 {
        r as i64
    } else {
        q.floor() as i64
    }
}

fn ceil_idx(v: f64, step: f64) -> i64 {
    let q = v / step;
    let r = q.round();
    if (q - r).abs() <= 1e-9 {
        r as i64
    } else {
        q.ceil() as i64
    }
}

fn round_idx(v: f64, step: f64) -> i64 {
    (v / step).round() as i64
}

fn choose_grid(win: Ltrb, base_step: f64) -> Grid {
    let base = base_step.max(0.01);
    // Keep global indices representable even for extreme world coordinates.
    let extent = win.iter().copied().map(f64::abs).fold(0.0, f64::max);
    let mut mult = (extent / base / 1e12).ceil().max(1.0);
    loop {
        let step = base * mult;
        let gx0 = floor_idx(win[0], step);
        let gx1 = ceil_idx(win[2], step);
        let gy0 = floor_idx(win[1], step);
        let gy1 = ceil_idx(win[3], step);
        let nx_f = (gx1 - gx0 + 1).max(2) as f64;
        let ny_f = (gy1 - gy0 + 1).max(2) as f64;
        if nx_f * ny_f <= MAX_GRID_NODES as f64 {
            let nx = (gx1 - gx0 + 1).max(2) as usize;
            let ny = (gy1 - gy0 + 1).max(2) as usize;
            return Grid {
                ix0: gx0,
                iy0: gy0,
                nx,
                ny,
                step,
            };
        }
        let ratio = (nx_f * ny_f / MAX_GRID_NODES as f64).sqrt();
        mult = (mult * ratio.max(1.01)).ceil();
    }
}

#[test]
fn large_windows_respect_the_search_budget() {
    for window in [[-1e12, 0., 1e12, 1.], [-1e28, -1e28, 1e28, 1e28]] {
        let grid = choose_grid(window, 0.05);
        assert!(grid.nx * grid.ny <= MAX_GRID_NODES);
    }
}

fn point_strictly_inside_rect(p: P, r: Ltrb) -> bool {
    p[0] > r[0] + EPS && p[0] < r[2] - EPS && p[1] > r[1] + EPS && p[1] < r[3] - EPS
}

fn segment_hits_rect_interior(a: P, b: P, r: Ltrb) -> bool {
    let dx = (b[0] - a[0]).abs();
    let dy = (b[1] - a[1]).abs();
    if dy <= EPS && dx > EPS {
        let y = a[1];
        if !(y > r[1] + EPS && y < r[3] - EPS) {
            return false;
        }
        let xlo = a[0].min(b[0]);
        let xhi = a[0].max(b[0]);
        (xhi.min(r[2]) - xlo.max(r[0])) > EPS
    } else if dx <= EPS && dy > EPS {
        let x = a[0];
        if !(x > r[0] + EPS && x < r[2] - EPS) {
            return false;
        }
        let ylo = a[1].min(b[1]);
        let yhi = a[1].max(b[1]);
        (yhi.min(r[3]) - ylo.max(r[1])) > EPS
    } else if dx <= EPS && dy <= EPS {
        point_strictly_inside_rect(a, r)
    } else {
        // Conservative for diagonal stub segments (stubs should be orthogonal).
        point_strictly_inside_rect(a, r) || point_strictly_inside_rect(b, r)
    }
}

fn segment_penalty(a: P, b: P, existing: &[Seg], cfg: &Config) -> f64 {
    let mut cost = 0.0;
    for seg in existing {
        cost += segment_penalty_one(a, b, seg, cfg);
    }
    cost
}

fn segment_penalty_one(a: P, b: P, seg: &Seg, cfg: &Config) -> f64 {
    let (c, d) = (seg.a, seg.b);
    let cand_h = (a[1] - b[1]).abs() <= EPS;
    let cand_v = (a[0] - b[0]).abs() <= EPS;
    let ex_h = (c[1] - d[1]).abs() <= EPS;
    let ex_v = (c[0] - d[0]).abs() <= EPS;
    let mut cost = 0.0;
    if cand_h && ex_h {
        let dist = (a[1] - c[1]).abs();
        let xlo = a[0].min(b[0]).max(c[0].min(d[0]));
        let xhi = a[0].max(b[0]).min(c[0].max(d[0]));
        let ov = (xhi - xlo).max(0.0);
        if ov > EPS {
            if dist <= LINE_EPS {
                cost += OVERLAP_BASE + ov * OVERLAP_PER_UNIT;
            } else if dist < route_spacing(cfg) - EPS {
                cost += ov * PARALLEL_PER_UNIT;
            }
        }
    } else if cand_v && ex_v {
        let dist = (a[0] - c[0]).abs();
        let ylo = a[1].min(b[1]).max(c[1].min(d[1]));
        let yhi = a[1].max(b[1]).min(c[1].max(d[1]));
        let ov = (yhi - ylo).max(0.0);
        if ov > EPS {
            if dist <= LINE_EPS {
                cost += OVERLAP_BASE + ov * OVERLAP_PER_UNIT;
            } else if dist < route_spacing(cfg) - EPS {
                cost += ov * PARALLEL_PER_UNIT;
            }
        }
    } else if cand_h && ex_v {
        if cfg.avoid_crossings {
            let y = a[1];
            let x = c[0];
            let (xlo, xhi) = (a[0].min(b[0]), a[0].max(b[0]));
            let (ylo, yhi) = (c[1].min(d[1]), c[1].max(d[1]));
            if x >= xlo - EPS && x <= xhi + EPS && y >= ylo - EPS && y <= yhi + EPS {
                let x_int = x > xlo + TOUCH_EPS && x < xhi - TOUCH_EPS;
                let y_int = y > ylo + TOUCH_EPS && y < yhi - TOUCH_EPS;
                let x_end = (x - xlo).abs() <= TOUCH_EPS || (x - xhi).abs() <= TOUCH_EPS;
                let y_end = (y - ylo).abs() <= TOUCH_EPS || (y - yhi).abs() <= TOUCH_EPS;
                // Proper crossings and T-touches (a corner landing on another
                // line) are penalised; only two exact shared endpoints are a
                // junction.
                if x_int || y_int || (!x_end && !y_end) {
                    cost += cfg.cross_pen;
                }
            }
        }
    } else if cand_v && ex_h {
        if cfg.avoid_crossings {
            let x = a[0];
            let y = c[1];
            let (ylo, yhi) = (a[1].min(b[1]), a[1].max(b[1]));
            let (xlo, xhi) = (c[0].min(d[0]), c[0].max(d[0]));
            if x >= xlo - EPS && x <= xhi + EPS && y >= ylo - EPS && y <= yhi + EPS {
                let x_int = x > xlo + TOUCH_EPS && x < xhi - TOUCH_EPS;
                let y_int = y > ylo + TOUCH_EPS && y < yhi - TOUCH_EPS;
                let x_end = (x - xlo).abs() <= TOUCH_EPS || (x - xhi).abs() <= TOUCH_EPS;
                let y_end = (y - ylo).abs() <= TOUCH_EPS || (y - yhi).abs() <= TOUCH_EPS;
                if x_int || y_int || (!x_end && !y_end) {
                    cost += cfg.cross_pen;
                }
            }
        }
    } else if ((!ex_h && !ex_v) || cand_h || cand_v)
        && cfg.avoid_crossings
        && proper_intersection(a, b, c, d)
    {
        cost += cfg.cross_pen;
    }
    cost
}

fn orient(a: P, b: P, c: P) -> f64 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}

fn proper_intersection(a: P, b: P, c: P, d: P) -> bool {
    let ab_c = orient(a, b, c);
    let ab_d = orient(a, b, d);
    let cd_a = orient(c, d, a);
    let cd_b = orient(c, d, b);
    ((ab_c > TOUCH_EPS && ab_d < -TOUCH_EPS) || (ab_c < -TOUCH_EPS && ab_d > TOUCH_EPS))
        && ((cd_a > TOUCH_EPS && cd_b < -TOUCH_EPS) || (cd_a < -TOUCH_EPS && cd_b > TOUCH_EPS))
}

fn build_connections(
    grid: &Grid,
    options: &[PortOption],
    obstacles: &[(String, Ltrb)],
    existing: &[Seg],
    occupied: &[Occupied],
    cfg: &Config,
) -> Vec<Connection> {
    let mut out = Vec::new();
    for (pidx, port) in options.iter().enumerate() {
        let free_port = port.box_rect.is_none();
        let containing: Vec<usize> = if free_port {
            obstacles
                .iter()
                .enumerate()
                .filter(|(_, (_, rect))| point_strictly_inside_rect(port.point, *rect))
                .map(|(i, _)| i)
                .collect()
        } else {
            Vec::new()
        };
        let mut docks: Vec<(i64, i64)> = Vec::new();
        if let Some(rect) = port.box_rect {
            let [x, y, w, h] = rect;
            let clearance = cfg.clearance;
            if port.out_dir == DIR_E || port.out_dir == DIR_W {
                let boundary = if port.out_dir == DIR_E { x + w } else { x };
                let target = if port.out_dir == DIR_E {
                    boundary + clearance
                } else {
                    boundary - clearance
                };
                let mut gix = if port.out_dir == DIR_E {
                    ceil_idx(target, grid.step)
                } else {
                    floor_idx(target, grid.step)
                };
                if (gix as f64 * grid.step - boundary).abs() <= EPS {
                    gix += if port.out_dir == DIR_E { 1 } else { -1 };
                }
                let base = round_idx(port.point[1], grid.step);
                for dj in [0i64, -1, 1, -2, 2] {
                    docks.push((gix, base + dj));
                }
            } else {
                let boundary = if port.out_dir == DIR_S { y + h } else { y };
                let target = if port.out_dir == DIR_S {
                    boundary + clearance
                } else {
                    boundary - clearance
                };
                let mut giy = if port.out_dir == DIR_S {
                    ceil_idx(target, grid.step)
                } else {
                    floor_idx(target, grid.step)
                };
                if (giy as f64 * grid.step - boundary).abs() <= EPS {
                    giy += if port.out_dir == DIR_S { 1 } else { -1 };
                }
                let base = round_idx(port.point[0], grid.step);
                for di in [0i64, -1, 1, -2, 2] {
                    docks.push((base + di, giy));
                }
            }
        } else {
            let p = port.point;
            if port.out_dir == DIR_E || port.out_dir == DIR_W {
                let mut gix = if port.out_dir == DIR_E {
                    floor_idx(p[0], grid.step) + 1
                } else {
                    ceil_idx(p[0], grid.step) - 1
                };
                for &idx in &containing {
                    let rect = obstacles[idx].1;
                    if port.out_dir == DIR_E {
                        gix = gix.max(ceil_idx(rect[2], grid.step));
                    } else {
                        gix = gix.min(floor_idx(rect[0], grid.step));
                    }
                }
                let base = round_idx(p[1], grid.step);
                for dj in [0i64, -1, 1, -2, 2] {
                    docks.push((gix, base + dj));
                }
            } else {
                let mut giy = if port.out_dir == DIR_S {
                    floor_idx(p[1], grid.step) + 1
                } else {
                    ceil_idx(p[1], grid.step) - 1
                };
                for &idx in &containing {
                    let rect = obstacles[idx].1;
                    if port.out_dir == DIR_S {
                        giy = giy.max(ceil_idx(rect[3], grid.step));
                    } else {
                        giy = giy.min(floor_idx(rect[1], grid.step));
                    }
                }
                let base = round_idx(p[0], grid.step);
                for di in [0i64, -1, 1, -2, 2] {
                    docks.push((base + di, giy));
                }
            }
        }
        let mut seen_docks: BTreeSet<(usize, usize)> = BTreeSet::new();
        let mut added = 0usize;
        for (gix, giy) in docks {
            let Some(ix) = grid.local_x(gix) else {
                continue;
            };
            let Some(iy) = grid.local_y(giy) else {
                continue;
            };
            if !seen_docks.insert((ix, iy)) {
                continue;
            }
            let dock = [grid.gx(ix), grid.gy(iy)];
            let p = port.point;
            let elbow = if port.out_dir == DIR_E || port.out_dir == DIR_W {
                [dock[0], p[1]]
            } else {
                [p[0], dock[1]]
            };
            let stub = simplify_f64(&[p, elbow, dock]);
            if stub.len() < 2 {
                // Port exactly on the dock; allow a zero-length stub.
            }
            let mut dirs = Vec::new();
            let mut valid_dirs = true;
            for w in stub.windows(2) {
                if let Some(d) = dir_of(w[0], w[1]) {
                    dirs.push(d);
                } else {
                    valid_dirs = false;
                    break;
                }
            }
            if !valid_dirs {
                continue;
            }
            let own_target = port.target_id.as_deref();
            let mut blocked = false;
            for w in stub.windows(2) {
                for (oi, (id, rect)) in obstacles.iter().enumerate() {
                    if own_target.is_some_and(|t| t == id.as_str())
                        || (free_port && containing.contains(&oi))
                    {
                        continue;
                    }
                    if segment_hits_rect_interior(w[0], w[1], *rect) {
                        blocked = true;
                        break;
                    }
                }
                if blocked {
                    break;
                }
            }
            if blocked {
                continue;
            }
            for (oi, (_id, rect)) in obstacles.iter().enumerate() {
                if free_port && containing.contains(&oi) {
                    continue;
                }
                if point_strictly_inside_rect(dock, *rect) {
                    blocked = true;
                    break;
                }
            }
            if blocked {
                continue;
            }
            let mut cost = port.bias;
            for w in stub.windows(2) {
                let len = (w[1][0] - w[0][0]).abs() + (w[1][1] - w[0][1]).abs();
                cost += len;
                cost += segment_penalty(w[0], w[1], existing, cfg);
            }
            let bends = dirs.windows(2).filter(|w| w[0] != w[1]).count() as f64;
            cost += bends * cfg.bend;
            if port.candidate {
                cost += occupancy_penalty(p, &port.target_id, occupied, cfg);
            }
            out.push(Connection {
                port_idx: pidx,
                ix,
                iy,
                stub,
                dirs,
                cost,
            });
            added += 1;
            if added >= 3 {
                break;
            }
        }
    }
    out
}

fn occupancy_penalty(
    point: P,
    target: &Option<String>,
    occupied: &[Occupied],
    cfg: &Config,
) -> f64 {
    let spacing = route_spacing(cfg);
    let mut cost = 0.0;
    for o in occupied {
        let same_target = match (target, &o.target) {
            (Some(a), Some(b)) => a == b,
            _ => true,
        };
        if !same_target {
            continue;
        }
        let dist = (o.point[0] - point[0]).hypot(o.point[1] - point[1]);
        if dist <= 0.5 {
            cost += SAME_PORT_PENALTY;
        } else if dist < spacing {
            cost += NEAR_PORT_PENALTY * (1.0 - dist / spacing);
        }
    }
    cost
}

#[derive(Clone, Copy, Debug)]
struct HeapItem {
    f: f64,
    g: f64,
    turns: u32,
    ix: usize,
    iy: usize,
    dir: u8,
    seq: u64,
}

impl PartialEq for HeapItem {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}
impl Eq for HeapItem {}
impl PartialOrd for HeapItem {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for HeapItem {
    fn cmp(&self, other: &Self) -> Ordering {
        self.f
            .total_cmp(&other.f)
            .then_with(|| other.g.total_cmp(&self.g))
            .then_with(|| self.turns.cmp(&other.turns))
            .then_with(|| self.iy.cmp(&other.iy))
            .then_with(|| self.ix.cmp(&other.ix))
            .then_with(|| self.dir.cmp(&other.dir))
            .then_with(|| self.seq.cmp(&other.seq))
    }
}

struct CostGrid {
    blocked_h: Vec<bool>,
    blocked_v: Vec<bool>,
    h_pen: Vec<f64>,
    v_pen: Vec<f64>,
    prev_h: Vec<bool>,
    prev_v: Vec<bool>,
    /// Grid nodes lying on an existing horizontal/vertical segment. A path that
    /// crosses (or turns on) such a node pays the crossing penalty even when the
    /// intersection lands exactly on a grid vertex.
    h_nodes: Vec<bool>,
    v_nodes: Vec<bool>,
    /// Grid nodes on a diagonal existing segment (exact vertex crossings).
    cross_nodes: Vec<bool>,
}

impl CostGrid {
    fn new(
        grid: &Grid,
        obstacles: &[(String, Ltrb)],
        existing: &[Seg],
        previous: &[P],
        cfg: &Config,
    ) -> Self {
        let hlen = grid.nx.saturating_sub(1) * grid.ny;
        let vlen = grid.nx * grid.ny.saturating_sub(1);
        let nodes = grid.nx * grid.ny;
        let mut out = Self {
            blocked_h: vec![false; hlen],
            blocked_v: vec![false; vlen],
            h_pen: vec![0.0; hlen],
            v_pen: vec![0.0; vlen],
            prev_h: vec![false; hlen],
            prev_v: vec![false; vlen],
            h_nodes: vec![false; nodes],
            v_nodes: vec![false; nodes],
            cross_nodes: vec![false; nodes],
        };
        for (_id, rect) in obstacles {
            out.mark_blocked(grid, *rect);
        }
        for seg in existing {
            out.mark_segment_penalty(grid, *seg, cfg);
        }
        for w in previous.windows(2) {
            out.mark_previous(grid, Seg { a: w[0], b: w[1] });
        }
        out
    }

    fn hidx(&self, grid: &Grid, ix: usize, iy: usize) -> usize {
        iy * (grid.nx - 1) + ix
    }

    fn vidx(&self, grid: &Grid, ix: usize, iy: usize) -> usize {
        iy * grid.nx + ix
    }

    fn mark_blocked(&mut self, grid: &Grid, r: Ltrb) {
        let [l, t, right, bottom] = r;
        if right <= l + EPS || bottom <= t + EPS {
            return;
        }
        // Horizontal edges.
        let j0 = floor_idx(t, grid.step) - grid.iy0 - 1;
        let j1 = ceil_idx(bottom, grid.step) - grid.iy0 + 1;
        let i0 = floor_idx(l, grid.step) - grid.ix0 - 1;
        let i1 = ceil_idx(right, grid.step) - grid.ix0 + 1;
        for j in j0.max(0)..=j1.min(grid.ny as i64 - 1) {
            let j = j as usize;
            let y = grid.gy(j);
            if !(y > t + EPS && y < bottom - EPS) {
                continue;
            }
            for i in i0.max(0)..=i1.min(grid.nx as i64 - 2) {
                let i = i as usize;
                let x0 = grid.gx(i);
                let x1 = grid.gx(i + 1);
                if (x1.min(right) - x0.max(l)) > EPS {
                    let idx = self.hidx(grid, i, j);
                    self.blocked_h[idx] = true;
                }
            }
        }
        // Vertical edges.
        for i in i0.max(0)..=i1.min(grid.nx as i64 - 1) {
            let i = i as usize;
            let x = grid.gx(i);
            if !(x > l + EPS && x < right - EPS) {
                continue;
            }
            for j in j0.max(0)..=j1.min(grid.ny as i64 - 2) {
                let j = j as usize;
                let y0 = grid.gy(j);
                let y1 = grid.gy(j + 1);
                if (y1.min(bottom) - y0.max(t)) > EPS {
                    let idx = self.vidx(grid, i, j);
                    self.blocked_v[idx] = true;
                }
            }
        }
    }

    fn mark_segment_penalty(&mut self, grid: &Grid, seg: Seg, cfg: &Config) {
        let a = seg.a;
        let b = seg.b;
        let dx = (b[0] - a[0]).abs();
        let dy = (b[1] - a[1]).abs();
        if dy <= LINE_EPS && dx > EPS {
            self.mark_horizontal(grid, a[1], a[0].min(b[0]), a[0].max(b[0]), cfg);
        } else if dx <= LINE_EPS && dy > EPS {
            self.mark_vertical(grid, a[0], a[1].min(b[1]), a[1].max(b[1]), cfg);
        } else if dx > EPS && dy > EPS {
            self.mark_diagonal(grid, seg, cfg);
        }
    }

    fn mark_horizontal(&mut self, grid: &Grid, y: f64, xlo: f64, xhi: f64, cfg: &Config) {
        if xhi <= xlo + EPS {
            return;
        }
        let i0 = floor_idx(xlo, grid.step) - grid.ix0 - 1;
        let i1 = ceil_idx(xhi, grid.step) - grid.ix0 + 1;
        let imin = i0.max(0);
        let imax = i1.min(grid.nx as i64 - 2);
        if imin > imax {
            return;
        }
        let jround = round_idx(y, grid.step) - grid.iy0;
        let mut collinear_j: Option<usize> = None;
        if (0..grid.ny as i64).contains(&jround) {
            let j = jround as usize;
            if (grid.gy(j) - y).abs() <= LINE_EPS {
                collinear_j = Some(j);
            }
        }
        if let Some(j) = collinear_j {
            for i in imin..=imax {
                let i = i as usize;
                let x0 = grid.gx(i);
                let x1 = grid.gx(i + 1);
                let ov = (x1.min(xhi) - x0.max(xlo)).max(0.0);
                if ov > EPS {
                    let idx = self.hidx(grid, i, j);
                    self.h_pen[idx] += OVERLAP_BASE + ov * OVERLAP_PER_UNIT;
                }
            }
        }
        if cfg.avoid_crossings {
            // Vertical grid edges crossing this horizontal existing segment.
            let exact_row = ((y / grid.step).round() * grid.step - y).abs() <= LINE_EPS;
            let c0 = floor_idx(xlo, grid.step) - grid.ix0 - 1;
            let c1 = ceil_idx(xhi, grid.step) - grid.ix0 + 1;
            if exact_row {
                let jr = round_idx(y, grid.step) - grid.iy0;
                if (0..grid.ny as i64).contains(&jr) {
                    let j = jr as usize;
                    for i in c0.max(0)..=c1.min(grid.nx as i64 - 1) {
                        let i = i as usize;
                        let x = grid.gx(i);
                        if x >= xlo - EPS && x <= xhi + EPS {
                            self.h_nodes[j * grid.nx + i] = true;
                        }
                    }
                }
            } else {
                let jmin = floor_idx(y, grid.step) - grid.iy0 - 1;
                let jmax = ceil_idx(y, grid.step) - grid.iy0 + 1;
                for i in c0.max(0)..=c1.min(grid.nx as i64 - 1) {
                    let i = i as usize;
                    let x = grid.gx(i);
                    if x < xlo - EPS || x > xhi + EPS {
                        continue;
                    }
                    for j in jmin.max(0)..=jmax.min(grid.ny as i64 - 2) {
                        let j = j as usize;
                        let y0 = grid.gy(j);
                        let y1 = grid.gy(j + 1);
                        if y > y0 + TOUCH_EPS && y < y1 - TOUCH_EPS {
                            let idx = self.vidx(grid, i, j);
                            self.v_pen[idx] += cfg.cross_pen;
                        }
                    }
                }
            }
        }
        // Parallel tracks within line/safety spacing.
        let keep = route_spacing(cfg);
        if keep > 0.0 {
            let jlo = floor_idx(y - keep, grid.step) - grid.iy0;
            let jhi = ceil_idx(y + keep, grid.step) - grid.iy0;
            for j in jlo.max(0)..=jhi.min(grid.ny as i64 - 1) {
                let j = j as usize;
                let d = (grid.gy(j) - y).abs();
                if d <= LINE_EPS || d >= keep - EPS {
                    continue;
                }
                for i in imin..=imax {
                    let i = i as usize;
                    let x0 = grid.gx(i);
                    let x1 = grid.gx(i + 1);
                    let ov = (x1.min(xhi) - x0.max(xlo)).max(0.0);
                    if ov > EPS {
                        let idx = self.hidx(grid, i, j);
                        self.h_pen[idx] += ov * PARALLEL_PER_UNIT;
                    }
                }
            }
        }
    }

    fn mark_vertical(&mut self, grid: &Grid, x: f64, ylo: f64, yhi: f64, cfg: &Config) {
        if yhi <= ylo + EPS {
            return;
        }
        let j0 = floor_idx(ylo, grid.step) - grid.iy0 - 1;
        let j1 = ceil_idx(yhi, grid.step) - grid.iy0 + 1;
        let jmin = j0.max(0);
        let jmax = j1.min(grid.ny as i64 - 2);
        if jmin > jmax {
            return;
        }
        let iround = round_idx(x, grid.step) - grid.ix0;
        let mut collinear_i: Option<usize> = None;
        if (0..grid.nx as i64).contains(&iround) {
            let i = iround as usize;
            if (grid.gx(i) - x).abs() <= LINE_EPS {
                collinear_i = Some(i);
            }
        }
        if let Some(i) = collinear_i {
            for j in jmin..=jmax {
                let j = j as usize;
                let y0 = grid.gy(j);
                let y1 = grid.gy(j + 1);
                let ov = (y1.min(yhi) - y0.max(ylo)).max(0.0);
                if ov > EPS {
                    let idx = self.vidx(grid, i, j);
                    self.v_pen[idx] += OVERLAP_BASE + ov * OVERLAP_PER_UNIT;
                }
            }
        }
        if cfg.avoid_crossings {
            let exact_col = ((x / grid.step).round() * grid.step - x).abs() <= LINE_EPS;
            let r0 = floor_idx(ylo, grid.step) - grid.iy0 - 1;
            let r1 = ceil_idx(yhi, grid.step) - grid.iy0 + 1;
            if exact_col {
                let ic = round_idx(x, grid.step) - grid.ix0;
                if (0..grid.nx as i64).contains(&ic) {
                    let i = ic as usize;
                    for j in r0.max(0)..=r1.min(grid.ny as i64 - 1) {
                        let j = j as usize;
                        let y = grid.gy(j);
                        if y >= ylo - EPS && y <= yhi + EPS {
                            self.v_nodes[j * grid.nx + i] = true;
                        }
                    }
                }
            } else {
                let imin = floor_idx(x, grid.step) - grid.ix0 - 1;
                let imax = ceil_idx(x, grid.step) - grid.ix0 + 1;
                for j in r0.max(0)..=r1.min(grid.ny as i64 - 1) {
                    let j = j as usize;
                    let y = grid.gy(j);
                    if y < ylo - EPS || y > yhi + EPS {
                        continue;
                    }
                    for i in imin.max(0)..=imax.min(grid.nx as i64 - 2) {
                        let i = i as usize;
                        let x0 = grid.gx(i);
                        let x1 = grid.gx(i + 1);
                        if x > x0 + TOUCH_EPS && x < x1 - TOUCH_EPS {
                            let idx = self.hidx(grid, i, j);
                            self.h_pen[idx] += cfg.cross_pen;
                        }
                    }
                }
            }
        }
        let keep = route_spacing(cfg);
        if keep > 0.0 {
            let ilo = floor_idx(x - keep, grid.step) - grid.ix0;
            let ihi = ceil_idx(x + keep, grid.step) - grid.ix0;
            for i in ilo.max(0)..=ihi.min(grid.nx as i64 - 1) {
                let i = i as usize;
                let d = (grid.gx(i) - x).abs();
                if d <= LINE_EPS || d >= keep - EPS {
                    continue;
                }
                for j in jmin..=jmax {
                    let j = j as usize;
                    let y0 = grid.gy(j);
                    let y1 = grid.gy(j + 1);
                    let ov = (y1.min(yhi) - y0.max(ylo)).max(0.0);
                    if ov > EPS {
                        let idx = self.vidx(grid, i, j);
                        self.v_pen[idx] += ov * PARALLEL_PER_UNIT;
                    }
                }
            }
        }
    }

    fn mark_diagonal(&mut self, grid: &Grid, seg: Seg, cfg: &Config) {
        if !cfg.avoid_crossings {
            return;
        }
        let a = seg.a;
        let b = seg.b;
        let xlo = a[0].min(b[0]);
        let xhi = a[0].max(b[0]);
        let ylo = a[1].min(b[1]);
        let yhi = a[1].max(b[1]);
        let dx = b[0] - a[0];
        let dy = b[1] - a[1];
        let exact_node = |v: f64| ((v / grid.step).round() * grid.step - v).abs() <= LINE_EPS;
        // Vertical grid edges crossed by the diagonal (path moving vertically).
        let i0 = floor_idx(xlo, grid.step) - grid.ix0 - 1;
        let i1 = ceil_idx(xhi, grid.step) - grid.ix0 + 1;
        for i in i0.max(0)..=i1.min(grid.nx as i64 - 1) {
            let i = i as usize;
            let x = grid.gx(i);
            if x <= xlo + EPS || x >= xhi - EPS {
                continue;
            }
            let t = if dx.abs() <= EPS {
                0.0
            } else {
                (x - a[0]) / dx
            };
            if t <= 0.001 || t >= 0.999 {
                continue;
            }
            let y = a[1] + dy * t;
            if exact_node(y) {
                let jr = round_idx(y, grid.step) - grid.iy0;
                if (0..grid.ny as i64).contains(&jr) {
                    self.cross_nodes[jr as usize * grid.nx + i] = true;
                }
                continue;
            }
            let j = floor_idx(y, grid.step) - grid.iy0;
            if (0..grid.ny as i64 - 1).contains(&j) {
                let idx = self.vidx(grid, i, j as usize);
                self.v_pen[idx] += cfg.cross_pen;
            }
        }
        // Horizontal grid edges crossed by the diagonal (path moving horizontally).
        let j0 = floor_idx(ylo, grid.step) - grid.iy0 - 1;
        let j1 = ceil_idx(yhi, grid.step) - grid.iy0 + 1;
        for j in j0.max(0)..=j1.min(grid.ny as i64 - 1) {
            let j = j as usize;
            let y = grid.gy(j);
            if y <= ylo + EPS || y >= yhi - EPS {
                continue;
            }
            let t = if dy.abs() <= EPS {
                0.0
            } else {
                (y - a[1]) / dy
            };
            if t <= 0.001 || t >= 0.999 {
                continue;
            }
            let x = a[0] + dx * t;
            if exact_node(x) {
                // Exact vertex crossings are stored once in cross_nodes above.
                continue;
            }
            let i = floor_idx(x, grid.step) - grid.ix0;
            if (0..grid.nx as i64 - 1).contains(&i) {
                let idx = self.hidx(grid, i as usize, j);
                self.h_pen[idx] += cfg.cross_pen;
            }
        }
    }

    fn mark_previous(&mut self, grid: &Grid, seg: Seg) {
        let a = seg.a;
        let b = seg.b;
        if (a[1] - b[1]).abs() <= LINE_EPS && (b[0] - a[0]).abs() > EPS {
            let y = (a[1] + b[1]) / 2.0;
            let jr = round_idx(y, grid.step) - grid.iy0;
            if (0..grid.ny as i64).contains(&jr) {
                let j = jr as usize;
                if (grid.gy(j) - y).abs() <= LINE_EPS {
                    let xlo = a[0].min(b[0]);
                    let xhi = a[0].max(b[0]);
                    let i0 = floor_idx(xlo, grid.step) - grid.ix0 - 1;
                    let i1 = ceil_idx(xhi, grid.step) - grid.ix0 + 1;
                    for i in i0.max(0)..=i1.min(grid.nx as i64 - 2) {
                        let i = i as usize;
                        let x0 = grid.gx(i);
                        let x1 = grid.gx(i + 1);
                        if (x1.min(xhi) - x0.max(xlo)) > EPS {
                            let idx = self.hidx(grid, i, j);
                            self.prev_h[idx] = true;
                        }
                    }
                }
            }
        } else if (a[0] - b[0]).abs() <= LINE_EPS && (b[1] - a[1]).abs() > EPS {
            let x = (a[0] + b[0]) / 2.0;
            let ir = round_idx(x, grid.step) - grid.ix0;
            if (0..grid.nx as i64).contains(&ir) {
                let i = ir as usize;
                if (grid.gx(i) - x).abs() <= LINE_EPS {
                    let ylo = a[1].min(b[1]);
                    let yhi = a[1].max(b[1]);
                    let j0 = floor_idx(ylo, grid.step) - grid.iy0 - 1;
                    let j1 = ceil_idx(yhi, grid.step) - grid.iy0 + 1;
                    for j in j0.max(0)..=j1.min(grid.ny as i64 - 2) {
                        let j = j as usize;
                        let y0 = grid.gy(j);
                        let y1 = grid.gy(j + 1);
                        if (y1.min(yhi) - y0.max(ylo)) > EPS {
                            let idx = self.vidx(grid, i, j);
                            self.prev_v[idx] = true;
                        }
                    }
                }
            }
        }
    }
}

fn search_once(
    start_opts: &[PortOption],
    end_opts: &[PortOption],
    obstacles: &[BoxObs],
    existing: &[Seg],
    occupied: &[Occupied],
    cfg: &Config,
    previous: &[P],
) -> Option<SearchFound> {
    if start_opts.is_empty() || end_opts.is_empty() {
        return None;
    }
    let mut all_points: Vec<P> = Vec::new();
    for p in start_opts.iter().chain(end_opts.iter()) {
        all_points.push(p.point);
    }
    let win = compute_window(&all_points, obstacles, existing, cfg);
    let mut effective = *cfg;
    let span = (win[2] - win[0]).abs() + (win[3] - win[1]).abs();
    effective.cross_pen = CROSS_PENALTY.max(span * 200.0);
    let cfg = &effective;
    let grid = choose_grid(win, cfg.base_step);
    let body: Vec<(String, Ltrb)> = obstacles
        .iter()
        .map(|o| (o.id.clone(), o.ltrb(cfg.clearance)))
        .collect();
    let starts = build_connections(&grid, start_opts, &body, existing, occupied, cfg);
    let ends = build_connections(&grid, end_opts, &body, existing, occupied, cfg);
    if starts.is_empty() || ends.is_empty() {
        return None;
    }
    let costs = CostGrid::new(&grid, &body, existing, previous, cfg);
    let nx = grid.nx;
    let ny = grid.ny;
    let nodes = nx * ny;
    let states = nodes * 5;
    let mut dist = vec![f64::INFINITY; states];
    let mut parent: Vec<i32> = vec![-2; states];
    let mut root_conn: Vec<i32> = vec![-1; states];
    let mut heap: BinaryHeap<std::cmp::Reverse<HeapItem>> = BinaryHeap::new();
    let mut seq = 0u64;

    let mut end_map: HashMap<usize, Vec<usize>> = HashMap::new();
    let mut end_min_ix = usize::MAX;
    let mut end_max_ix = 0usize;
    let mut end_min_iy = usize::MAX;
    let mut end_max_iy = 0usize;
    for (ei, conn) in ends.iter().enumerate() {
        let node = conn.iy * nx + conn.ix;
        end_map.entry(node).or_default().push(ei);
        end_min_ix = end_min_ix.min(conn.ix);
        end_max_ix = end_max_ix.max(conn.ix);
        end_min_iy = end_min_iy.min(conn.iy);
        end_max_iy = end_max_iy.max(conn.iy);
    }
    let heuristic = |ix: usize, iy: usize| -> f64 {
        let dx = end_min_ix.saturating_sub(ix) + ix.saturating_sub(end_max_ix);
        let dy = end_min_iy.saturating_sub(iy) + iy.saturating_sub(end_max_iy);
        (dx + dy) as f64 * grid.step
    };
    let state_idx =
        |ix: usize, iy: usize, dir: u8| -> usize { ((iy * nx + ix) * 5) + dir as usize };
    for (si, conn) in starts.iter().enumerate() {
        let dir = conn.dirs.last().copied().unwrap_or(DIR_NONE);
        let sidx = state_idx(conn.ix, conn.iy, dir);
        let h = heuristic(conn.ix, conn.iy);
        if conn.cost < dist[sidx] - 1e-9 {
            dist[sidx] = conn.cost;
            parent[sidx] = -1;
            root_conn[sidx] = si as i32;
            heap.push(std::cmp::Reverse(HeapItem {
                f: conn.cost + h,
                g: conn.cost,
                turns: 0,
                ix: conn.ix,
                iy: conn.iy,
                dir,
                seq,
            }));
            seq += 1;
        }
    }
    let mut best_total = f64::INFINITY;
    let mut best_end: Option<(usize, usize)> = None;
    let mut expansions = 0usize;
    while let Some(std::cmp::Reverse(item)) = heap.pop() {
        if best_total.is_finite() && item.f >= best_total - 1e-9 {
            break;
        }
        let sidx = state_idx(item.ix, item.iy, item.dir);
        if item.g > dist[sidx] + 1e-9 {
            continue;
        }
        expansions += 1;
        if expansions > MAX_EXPANSIONS {
            break;
        }
        if let Some(eis) = end_map.get(&(item.iy * nx + item.ix)) {
            for &ei in eis {
                let conn = &ends[ei];
                let mut terminal = item.g + conn.cost;
                if item.dir != DIR_NONE
                    && let Some(last_stub_dir) = conn.dirs.last().copied()
                {
                    let leaving_dock = opp_dir(last_stub_dir);
                    if item.dir != leaving_dock {
                        terminal += cfg.bend;
                    }
                }
                if terminal < best_total - 1e-9 {
                    best_total = terminal;
                    best_end = Some((ei, sidx));
                }
            }
        }
        for dir in [DIR_E, DIR_W, DIR_S, DIR_N] {
            let (dx, dy) = dir_vec(dir);
            let nxi = item.ix as i64 + dx;
            let nyi = item.iy as i64 + dy;
            if nxi < 0 || nyi < 0 || nxi >= nx as i64 || nyi >= ny as i64 {
                continue;
            }
            let (nix, niy) = (nxi as usize, nyi as usize);
            let (blocked, pen, prev_edge) = match dir {
                DIR_E => {
                    let idx = item.iy * (nx - 1) + item.ix;
                    (costs.blocked_h[idx], costs.h_pen[idx], costs.prev_h[idx])
                }
                DIR_W => {
                    let idx = item.iy * (nx - 1) + (item.ix - 1);
                    (costs.blocked_h[idx], costs.h_pen[idx], costs.prev_h[idx])
                }
                DIR_S => {
                    let idx = item.iy * nx + item.ix;
                    (costs.blocked_v[idx], costs.v_pen[idx], costs.prev_v[idx])
                }
                DIR_N => {
                    let idx = (item.iy - 1) * nx + item.ix;
                    (costs.blocked_v[idx], costs.v_pen[idx], costs.prev_v[idx])
                }
                _ => unreachable!(),
            };
            if blocked {
                continue;
            }
            let turn = if item.dir != DIR_NONE && item.dir != dir {
                cfg.bend
            } else {
                0.0
            };
            let stability = if prev_edge {
                0.0
            } else {
                grid.step * STABILITY_BIAS
            };
            let vertical = matches!(dir, DIR_N | DIR_S);
            let horizontal = matches!(dir, DIR_E | DIR_W);
            let mut cross = 0.0;
            let new_node = niy * nx + nix;
            if costs.cross_nodes[new_node] {
                cross += cfg.cross_pen;
            }
            if vertical && costs.h_nodes[new_node] {
                cross += cfg.cross_pen;
            }
            if horizontal && costs.v_nodes[new_node] {
                cross += cfg.cross_pen;
            }
            // Turning off an existing segment at its grid vertex is a touch even
            // though the arrival edge ran parallel to the line.
            let old_node = item.iy * nx + item.ix;
            let prev_vertical = matches!(item.dir, DIR_N | DIR_S);
            let prev_horizontal = matches!(item.dir, DIR_E | DIR_W);
            if vertical && !prev_vertical && costs.h_nodes[old_node] {
                cross += cfg.cross_pen;
            }
            if horizontal && !prev_horizontal && costs.v_nodes[old_node] {
                cross += cfg.cross_pen;
            }
            let ng = item.g + grid.step + pen + turn + stability + cross;
            let nsidx = state_idx(nix, niy, dir);
            if ng < dist[nsidx] - 1e-9 {
                dist[nsidx] = ng;
                parent[nsidx] = sidx as i32;
                root_conn[nsidx] = root_conn[sidx];
                heap.push(std::cmp::Reverse(HeapItem {
                    f: ng + heuristic(nix, niy),
                    g: ng,
                    turns: item.turns + u32::from(item.dir != DIR_NONE && item.dir != dir),
                    ix: nix,
                    iy: niy,
                    dir,
                    seq,
                }));
                seq += 1;
            }
        }
    }
    let (ei, goal_state) = best_end?;
    let start_conn_idx = root_conn[goal_state];
    if start_conn_idx < 0 {
        return None;
    }
    let start_conn = &starts[start_conn_idx as usize];
    let end_conn = &ends[ei];
    let mut cells: Vec<(usize, usize)> = Vec::new();
    let mut cur = goal_state;
    loop {
        let node = cur / 5;
        let iy = node / nx;
        let ix = node % nx;
        cells.push((ix, iy));
        let p = parent[cur];
        if p == -1 {
            break;
        }
        if p < 0 {
            return None;
        }
        cur = p as usize;
        if cells.len() > states + 16 {
            return None;
        }
    }
    cells.reverse();
    let mut full: Vec<P> = Vec::new();
    for &p in &start_conn.stub {
        if full
            .last()
            .is_none_or(|q: &P| (q[0] - p[0]).abs() > 1e-5 || (q[1] - p[1]).abs() > 1e-5)
        {
            full.push(p);
        }
    }
    for (k, &(ix, iy)) in cells.iter().enumerate() {
        if k == 0 {
            continue;
        }
        let q = [grid.gx(ix), grid.gy(iy)];
        if full
            .last()
            .is_none_or(|p: &P| (p[0] - q[0]).abs() > 1e-5 || (p[1] - q[1]).abs() > 1e-5)
        {
            full.push(q);
        }
    }
    // If cells had a single node equal to start dock, ensure it is present.
    if cells.len() == 1 {
        let (ix, iy) = cells[0];
        let q = [grid.gx(ix), grid.gy(iy)];
        if full
            .last()
            .is_none_or(|p: &P| (p[0] - q[0]).abs() > 1e-5 || (p[1] - q[1]).abs() > 1e-5)
        {
            full.push(q);
        }
    }
    for &p in end_conn.stub.iter().rev().skip(1) {
        if full
            .last()
            .is_none_or(|q: &P| (q[0] - p[0]).abs() > 1e-5 || (q[1] - p[1]).abs() > 1e-5)
        {
            full.push(p);
        }
    }
    let route = simplify_f64(&full);
    if route.len() < 2 {
        return None;
    }
    let start = start_opts[start_conn.port_idx].clone();
    let end = end_opts[end_conn.port_idx].clone();
    let route = straighten_end_jogs(route, &start, &end, &body, existing, cfg);
    Some(SearchFound {
        route,
        start,
        end,
        cost: best_total,
    })
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod cache_tests {
    use super::*;
    use crate::scene::{Bindings, Style};

    #[test]
    fn reroute_smart_reuses_cached_route_when_inputs_are_unchanged() {
        let mut a = Element::new("rect", 0.0, 0.0);
        a.id = "a".into();
        a.w = 80.0;
        a.h = 60.0;
        let mut b = Element::new("rect", 240.0, 120.0);
        b.id = "b".into();
        b.w = 80.0;
        b.h = 60.0;
        let mut arrow = Element::new("arrow", 0.0, 0.0);
        arrow.id = "ab".into();
        arrow.points = vec![[80.0, 30.0], [240.0, 150.0]];
        arrow.style = Style {
            route: Route::Elbow,
            smart_grid: true,
            grid_step: 16.0,
            ..Style::default()
        };
        arrow.bindings = Some(Bindings {
            start_id: Some("a".into()),
            end_id: Some("b".into()),
            ..Bindings::default()
        });
        let mut doc = Document {
            elements: vec![a, b, arrow],
            ..Document::default()
        };
        let before = SMART_ROUTE_SEARCHES.with(|s| s.get());
        reroute_smart(&mut doc);
        let after_first = SMART_ROUTE_SEARCHES.with(|s| s.get());
        assert_eq!(after_first - before, 1, "first route runs A* search");
        let snapshot = doc.clone();
        // Second pass uses the newly routed polyline as `prev_points` (fixed point).
        reroute_smart(&mut doc);
        assert_eq!(doc, snapshot, "rerouting over its own output is a fixed point");
        let after_settled = SMART_ROUTE_SEARCHES.with(|s| s.get());
        // Third pass with unchanged settled inputs hits the deterministic route cache.
        reroute_smart(&mut doc);
        let after_cached = SMART_ROUTE_SEARCHES.with(|s| s.get());
        assert_eq!(
            after_cached, after_settled,
            "unchanged settled connector hits the deterministic route cache"
        );
        assert_eq!(doc, snapshot);
    }
}
