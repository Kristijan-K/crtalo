//! Deterministic Tidy: the engine behind the editor's Region Tidy and the MCP `tidy` tool.
//!
//! It needs no model: snapping, alignment, spacing and straightening are plain geometry, so the
//! same document and ids give the same result wherever it is called. This is deliberately not the
//! AI Tidy: that can redraw a sketch or change what a drawing says; this only regularises what is
//! already there and never moves anything outside its ids.
use super::args::{Object, Problems};
use super::containment::ContainmentTree;
use super::draw::receipt;
use super::{Draft, Host, Outcome, ToolResult, review};
use crate::geometry;
use crate::scene::{Document, Element};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

/// An element belongs to a region when at least this share of it lies inside.
const INSIDE_SHARE: f32 = 0.5;
/// Connectors within this angle of an axis are made straight.
const STRAIGHTEN_DEGREES: f32 = 12.0;

/// The kinds Tidy snaps, aligns and spaces. Frames, lanes and pictures keep their own geometry.
pub(crate) fn is_box(kind: &str) -> bool {
    matches!(
        kind,
        "rect"
            | "ellipse"
            | "diamond"
            | "triangle"
            | "sticky"
            | "ui_button"
            | "ui_input"
            | "ui_card"
            | "ui_navbar"
            | "ui_modal"
    )
}

/// The elements of `document` that belong to `rect` (`[left, top, right, bottom]`): at least half
/// of each lies inside it, or its centre does when it has no area. Hidden and locked elements are
/// left out, and a group comes whole.
pub fn ids_in(document: &Document, rect: [f32; 4]) -> Vec<String> {
    let index = geometry::Index::new(document);
    let mut hit: Vec<String> = document
        .elements
        .iter()
        .filter(|e| !e.hidden && !e.locked)
        .filter(|e| {
            let b = if e.kind == "text" {
                crate::render::text::visual_bounds(e)
            } else {
                geometry::bounds(&index, e)
            };
            let area = (b[2] - b[0]).max(0.0) * (b[3] - b[1]).max(0.0);
            if area < 1.0 {
                let c = [(b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0];
                return c[0] >= rect[0] && c[0] <= rect[2] && c[1] >= rect[1] && c[1] <= rect[3];
            }
            let w = (b[2].min(rect[2]) - b[0].max(rect[0])).max(0.0);
            let h = (b[3].min(rect[3]) - b[1].max(rect[1])).max(0.0);
            w * h >= area * INSIDE_SHARE
        })
        .map(|e| e.id.clone())
        .collect();
    drop(index);
    let groups: HashSet<String> = document
        .elements
        .iter()
        .filter(|e| hit.contains(&e.id))
        .filter_map(|e| e.group.clone())
        .collect();
    if !groups.is_empty() {
        for e in &document.elements {
            if !e.hidden
                && !e.locked
                && e.group.as_ref().is_some_and(|g| groups.contains(g))
                && !hit.contains(&e.id)
            {
                hit.push(e.id.clone());
            }
        }
    }
    hit
}

/// A result of tidying: the new document and how many elements actually changed.
pub struct Tidied {
    pub document: Document,
    pub changed: usize,
}

/// Snaps, aligns and spaces the boxes among `ids`, and straightens their loose connectors.
/// Everything not in `ids` is returned exactly as it was. Deterministic, with no model.
///
/// 1. Sizes and corners snap to the document's grid.
/// 2. Boxes whose centres are nearly level become exactly level (rows); likewise nearly
///    stacked ones share a centre line (columns). Boxes that overlap along the axis are not
///    merged, so a pair stacked closely never collapses into one.
/// 3. Rows and columns of three or more get equal gaps, rounded to the grid.
/// 4. Lines and arrows with no bindings that are nearly horizontal or vertical become exactly so.
///
/// Lanes, frames and pictures are never moved: lanes keep their children, and parents, field ids
/// and bound endpoints are copied unchanged.
pub fn tidy(document: &Document, ids: &[String]) -> Tidied {
    let tree = ContainmentTree::build(document);
    let grid = document.meta.grid_size.max(4.0);
    let tolerance = grid * 1.5;
    let wanted: HashSet<&str> = ids.iter().map(String::as_str).collect();
    let mut next = document.clone();
    let id_to_idx: HashMap<String, usize> = next
        .elements
        .iter()
        .enumerate()
        .map(|(i, e)| (e.id.clone(), i))
        .collect();

    tidy_level(&mut next, &tree, &id_to_idx, None, &wanted, grid, tolerance);

    // Loose connectors (skip unbound decorative lines inside CompoundNodes).
    for e in next.elements.iter_mut().filter(|e| {
        wanted.contains(e.id.as_str())
            && !e.locked
            && !e.hidden
            && e.rotation == 0.0
            && matches!(e.kind.as_str(), "line" | "arrow")
            && !tree
                .parent_of(&e.id)
                .is_some_and(|p| tree.is_compound_node(p))
    }) {
        straighten(e);
    }

    let changed = next
        .elements
        .iter()
        .zip(&document.elements)
        .filter(|(a, b)| a != b)
        .count();
    Tidied {
        document: next,
        changed,
    }
}

fn tidy_level(
    doc: &mut Document,
    tree: &ContainmentTree,
    id_to_idx: &HashMap<String, usize>,
    container: Option<&str>,
    wanted: &HashSet<&str>,
    grid: f32,
    tolerance: f32,
) {
    let peer_boxes: Vec<usize> = doc
        .elements
        .iter()
        .enumerate()
        .filter(|(_, e)| {
            tree.parent_of(&e.id) == container
                && !e.locked
                && !e.hidden
                && e.rotation == 0.0
                && wanted.contains(e.id.as_str())
                && is_box(&e.kind)
        })
        .map(|(i, _)| i)
        .collect();

    let before_pos: HashMap<usize, [f32; 4]> = peer_boxes
        .iter()
        .map(|&i| {
            let e = &doc.elements[i];
            (i, [e.x, e.y, e.w, e.h])
        })
        .collect();

    // 1. Grid.
    for &i in &peer_boxes {
        let e = &mut doc.elements[i];
        e.w = ((e.w / grid).round() * grid).max(grid);
        e.h = ((e.h / grid).round() * grid).max(grid);
        e.x = (e.x / grid).round() * grid;
        e.y = (e.y / grid).round() * grid;
    }

    // 2 and 3. Rows, then columns. Each axis is independent of the other.
    for horizontal in [true, false] {
        for cluster in clusters(doc, &peer_boxes, horizontal, tolerance) {
            if cluster.len() < 2 {
                continue;
            }
            align(doc, &cluster, horizontal);
            if cluster.len() >= 3 {
                space(doc, &cluster, horizontal, grid);
            }
        }
    }

    // Carry subtrees of moved boxes.
    for &i in &peer_boxes {
        let old = before_pos[&i];
        let (dx, dy, changed, id) = {
            let e = &doc.elements[i];
            (
                e.x - old[0],
                e.y - old[1],
                [e.x, e.y, e.w, e.h] != old,
                e.id.clone(),
            )
        };
        if changed && (dx != 0.0 || dy != 0.0) {
            for d_id in tree.all_descendants(&id) {
                if !wanted.contains(d_id.as_str()) {
                    continue;
                }
                if let Some(&d_idx) = id_to_idx.get(&d_id) {
                    let d = &mut doc.elements[d_idx];
                    if !d.locked && !d.hidden {
                        d.x += dx;
                        d.y += dy;
                    }
                }
            }
        }
    }

    // Inner alignment for CompoundNodes at this level.
    let compound_ids: Vec<String> = doc
        .elements
        .iter()
        .filter(|e| {
            tree.parent_of(&e.id) == container
                && tree.is_compound_node(&e.id)
                && wanted.contains(e.id.as_str())
        })
        .map(|e| e.id.clone())
        .collect();
    for cid in &compound_ids {
        align_compound_children(doc, tree, id_to_idx, cid, wanted, grid);
    }

    // Recurse into StructuralContainers at this level.
    let structural_containers: Vec<usize> = doc
        .elements
        .iter()
        .enumerate()
        .filter(|(_, e)| tree.parent_of(&e.id) == container && tree.is_structural_container(&e.id))
        .map(|(i, _)| i)
        .collect();

    for c_idx in structural_containers {
        let (c_id, is_fixed, c_bounds) = {
            let c = &doc.elements[c_idx];
            (
                c.id.clone(),
                matches!(c.kind.as_str(), "frame" | "lane"),
                [c.x, c.y, c.x + c.w, c.y + c.h],
            )
        };
        let was_inside = if is_fixed {
            inner_boxes_union(doc, tree, &c_id, wanted).is_some_and(|u| fits_inside(u, c_bounds))
        } else {
            false
        };

        tidy_level(doc, tree, id_to_idx, Some(&c_id), wanted, grid, tolerance);

        if is_fixed && was_inside {
            if let Some(after) = inner_boxes_union(doc, tree, &c_id, wanted) {
                let over_l = (c_bounds[0] - after[0]).max(0.0);
                let over_t = (c_bounds[1] - after[1]).max(0.0);
                let over_r = (after[2] - c_bounds[2]).max(0.0);
                let over_b = (after[3] - c_bounds[3]).max(0.0);
                let shift_x = if over_l > 0.0 && over_r == 0.0 {
                    over_l
                } else if over_r > 0.0 && over_l == 0.0 {
                    -over_r
                } else {
                    0.0
                };
                let shift_y = if over_t > 0.0 && over_b == 0.0 {
                    over_t
                } else if over_b > 0.0 && over_t == 0.0 {
                    -over_b
                } else {
                    0.0
                };
                if shift_x.abs() > 0.01 || shift_y.abs() > 0.01 {
                    for d_id in tree.all_descendants(&c_id) {
                        if !wanted.contains(d_id.as_str()) {
                            continue;
                        }
                        if let Some(&d_idx) = id_to_idx.get(&d_id) {
                            let d = &mut doc.elements[d_idx];
                            if !d.locked && !d.hidden {
                                d.x += shift_x;
                                d.y += shift_y;
                            }
                        }
                    }
                }
            }
        }
    }
}

fn inner_boxes_union(
    doc: &Document,
    tree: &ContainmentTree,
    container_id: &str,
    wanted: &HashSet<&str>,
) -> Option<[f32; 4]> {
    doc.elements
        .iter()
        .filter(|e| {
            tree.parent_of(&e.id) == Some(container_id)
                && !e.locked
                && !e.hidden
                && e.rotation == 0.0
                && wanted.contains(e.id.as_str())
                && is_box(&e.kind)
        })
        .map(|e| [e.x, e.y, e.x + e.w, e.y + e.h])
        .reduce(geometry::union)
}

fn fits_inside(inner: [f32; 4], outer: [f32; 4]) -> bool {
    inner[0] >= outer[0] - 0.01
        && inner[1] >= outer[1] - 0.01
        && inner[2] <= outer[2] + 0.01
        && inner[3] <= outer[3] + 0.01
}

fn visual_rect(e: &Element) -> [f32; 4] {
    if e.kind == "text" {
        crate::render::text::visual_bounds(e)
    } else {
        [e.x, e.y, e.x + e.w, e.y + e.h]
    }
}

fn align_compound_children(
    doc: &mut Document,
    tree: &ContainmentTree,
    id_to_idx: &HashMap<String, usize>,
    parent_id: &str,
    wanted: &HashSet<&str>,
    grid: f32,
) {
    let Some(&p_idx) = id_to_idx.get(parent_id) else {
        return;
    };
    let (pw, pcx, pcy, p_rot) = {
        let p = &doc.elements[p_idx];
        (p.w, p.x + p.w / 2.0, p.y + p.h / 2.0, p.rotation)
    };
    if p_rot != 0.0 {
        return;
    }

    let kids: Vec<usize> = tree
        .children_of(parent_id)
        .iter()
        .filter_map(|cid| id_to_idx.get(cid).copied())
        .filter(|&idx| {
            let k = &doc.elements[idx];
            wanted.contains(k.id.as_str())
                && !k.locked
                && !k.hidden
                && k.rotation == 0.0
                && !geometry::is_connector(k)
        })
        .collect();

    if kids.is_empty() {
        return;
    }

    if kids.len() == 1 {
        let k_idx = kids[0];
        let vb = visual_rect(&doc.elements[k_idx]);
        let vw = vb[2] - vb[0];
        let vh = vb[3] - vb[1];
        let dx = (pcx - vw / 2.0) - vb[0];
        let dy = (pcy - vh / 2.0) - vb[1];
        if dx.abs() > 0.01 {
            doc.elements[k_idx].x += dx;
        }
        if dy.abs() > 0.01 {
            doc.elements[k_idx].y += dy;
        }

        // Legacy overhanging text-box cleanup.
        let is_overhanging_text = {
            let kid = &doc.elements[k_idx];
            kid.kind == "text" && kid.w > pw && vw + 16.0 <= pw
        };
        if is_overhanging_text {
            let new_w = (vw + 16.0).ceil().max(28.0);
            if (new_w - doc.elements[k_idx].w).abs() > 0.01 {
                doc.elements[k_idx].w = new_w;
                let vb_after = visual_rect(&doc.elements[k_idx]);
                let re_dx = pcx - (vb_after[0] + vb_after[2]) / 2.0;
                if re_dx.abs() > 0.01 {
                    doc.elements[k_idx].x += re_dx;
                }
            }
        }
        return;
    }

    let vbs: Vec<[f32; 4]> = kids
        .iter()
        .map(|&idx| visual_rect(&doc.elements[idx]))
        .collect();

    // Check vertical stack (non-overlapping along Y).
    let mut order: Vec<usize> = (0..kids.len()).collect();
    order.sort_by(|a, b| vbs[*a][1].total_cmp(&vbs[*b][1]));
    let is_v_stack = order.windows(2).all(|w| vbs[w[0]][3] <= vbs[w[1]][1]);

    if is_v_stack {
        for &idx in &order {
            let vb = vbs[idx];
            let vw = vb[2] - vb[0];
            let dx = (pcx - vw / 2.0) - vb[0];
            if dx.abs() > 0.01 {
                doc.elements[kids[idx]].x += dx;
            }
        }
        let mut target_tops = vec![0.0_f32; kids.len()];
        let (col_top, col_bottom) = if kids.len() >= 3 {
            let first = order[0];
            let last = order[order.len() - 1];
            let total_span = vbs[last][3] - vbs[first][1];
            let sum_h: f32 = order.iter().map(|&idx| vbs[idx][3] - vbs[idx][1]).sum();
            let raw_gap = (total_span - sum_h) / (order.len() - 1) as f32;
            let step = (grid / 2.0).max(1.0);
            let gap = ((raw_gap / step).round() * step).max(4.0);
            let mut at = vbs[first][1];
            for &idx in &order {
                target_tops[idx] = at;
                at += (vbs[idx][3] - vbs[idx][1]) + gap;
            }
            (vbs[first][1], at - gap)
        } else {
            for &idx in &order {
                target_tops[idx] = vbs[idx][1];
            }
            (vbs[order[0]][1], vbs[order[order.len() - 1]][3])
        };
        let shift_y = pcy - (col_top + col_bottom) / 2.0;
        for &idx in &order {
            let dy = (target_tops[idx] + shift_y) - vbs[idx][1];
            if dy.abs() > 0.01 {
                doc.elements[kids[idx]].y += dy;
            }
        }
        return;
    }

    // Check horizontal row (non-overlapping along X).
    order.sort_by(|a, b| vbs[*a][0].total_cmp(&vbs[*b][0]));
    let is_h_row = order.windows(2).all(|w| vbs[w[0]][2] <= vbs[w[1]][0]);

    if is_h_row {
        for &idx in &order {
            let vb = vbs[idx];
            let vh = vb[3] - vb[1];
            let dy = (pcy - vh / 2.0) - vb[1];
            if dy.abs() > 0.01 {
                doc.elements[kids[idx]].y += dy;
            }
        }
        let mut target_lefts = vec![0.0_f32; kids.len()];
        let (col_left, col_right) = if kids.len() >= 3 {
            let first = order[0];
            let last = order[order.len() - 1];
            let total_span = vbs[last][2] - vbs[first][0];
            let sum_w: f32 = order.iter().map(|&idx| vbs[idx][2] - vbs[idx][0]).sum();
            let raw_gap = (total_span - sum_w) / (order.len() - 1) as f32;
            let step = (grid / 2.0).max(1.0);
            let gap = ((raw_gap / step).round() * step).max(4.0);
            let mut at = vbs[first][0];
            for &idx in &order {
                target_lefts[idx] = at;
                at += (vbs[idx][2] - vbs[idx][0]) + gap;
            }
            (vbs[first][0], at - gap)
        } else {
            for &idx in &order {
                target_lefts[idx] = vbs[idx][0];
            }
            (vbs[order[0]][0], vbs[order[order.len() - 1]][2])
        };
        let shift_x = pcx - (col_left + col_right) / 2.0;
        for &idx in &order {
            let dx = (target_lefts[idx] + shift_x) - vbs[idx][0];
            if dx.abs() > 0.01 {
                doc.elements[kids[idx]].x += dx;
            }
        }
        return;
    }

    // General 2D / overlapping composition: translate rigidly to center union on (pcx, pcy).
    let u0 = vbs.iter().map(|v| v[0]).fold(f32::INFINITY, f32::min);
    let u1 = vbs.iter().map(|v| v[1]).fold(f32::INFINITY, f32::min);
    let u2 = vbs.iter().map(|v| v[2]).fold(f32::NEG_INFINITY, f32::max);
    let u3 = vbs.iter().map(|v| v[3]).fold(f32::NEG_INFINITY, f32::max);
    let dx = pcx - (u0 + u2) / 2.0;
    let dy = pcy - (u1 + u3) / 2.0;
    for &k_idx in &kids {
        if dx.abs() > 0.01 {
            doc.elements[k_idx].x += dx;
        }
        if dy.abs() > 0.01 {
            doc.elements[k_idx].y += dy;
        }
    }
}

/// Groups `members` (indices into the elements) whose centres share a line: a row when
/// `horizontal` (centres level), else a column. A box joins a cluster when its centre is within
/// `tolerance` of the cluster's mean and it does not overlap any member along the line.
fn clusters(
    document: &Document,
    members: &[usize],
    horizontal: bool,
    tolerance: f32,
) -> Vec<Vec<usize>> {
    let centre = |i: usize| {
        let e = &document.elements[i];
        if horizontal {
            e.y + e.h / 2.0
        } else {
            e.x + e.w / 2.0
        }
    };
    let span = |i: usize| {
        let e = &document.elements[i];
        if horizontal {
            (e.x, e.x + e.w)
        } else {
            (e.y, e.y + e.h)
        }
    };
    let mut order = members.to_vec();
    order.sort_by(|a, b| centre(*a).total_cmp(&centre(*b)));
    let mut out: Vec<Vec<usize>> = Vec::new();
    for i in order {
        let (a0, a1) = span(i);
        let fit = out.iter_mut().find(|cluster| {
            let mean = cluster.iter().map(|m| centre(*m)).sum::<f32>() / cluster.len() as f32;
            (centre(i) - mean).abs() <= tolerance
                && cluster.iter().all(|m| {
                    let (b0, b1) = span(*m);
                    a1 <= b0 || b1 <= a0
                })
        });
        match fit {
            Some(cluster) => cluster.push(i),
            None => out.push(vec![i]),
        }
    }
    out
}

/// Puts every box of the cluster on the cluster's median centre line.
fn align(document: &mut Document, cluster: &[usize], horizontal: bool) {
    let mut centres: Vec<f32> = cluster
        .iter()
        .map(|i| {
            let e = &document.elements[*i];
            if horizontal {
                e.y + e.h / 2.0
            } else {
                e.x + e.w / 2.0
            }
        })
        .collect();
    centres.sort_by(f32::total_cmp);
    let line = centres[centres.len() / 2];
    for i in cluster {
        let e = &mut document.elements[*i];
        if horizontal {
            e.y = line - e.h / 2.0;
        } else {
            e.x = line - e.w / 2.0;
        }
    }
}

/// Gives the boxes of a row (or column) equal gaps, rounded to the grid, from the first box on.
fn space(document: &mut Document, cluster: &[usize], horizontal: bool, grid: f32) {
    let mut order = cluster.to_vec();
    let start = |d: &Document, i: usize| {
        let e = &d.elements[i];
        if horizontal { e.x } else { e.y }
    };
    let size = |d: &Document, i: usize| {
        let e = &d.elements[i];
        if horizontal { e.w } else { e.h }
    };
    order.sort_by(|a, b| start(document, *a).total_cmp(&start(document, *b)));
    let (first, last) = (order[0], order[order.len() - 1]);
    let total = start(document, last) + size(document, last) - start(document, first);
    let boxes: f32 = order.iter().map(|i| size(document, *i)).sum();
    let gap = ((total - boxes) / (order.len() - 1) as f32 / grid).round() * grid;
    let mut at = start(document, first);
    for i in order {
        let e = &mut document.elements[i];
        if horizontal {
            e.x = at;
            at += e.w + gap;
        } else {
            e.y = at;
            at += e.h + gap;
        }
    }
}

/// Makes a nearly horizontal or vertical loose line or arrow exactly so. A connector bound to a
/// shape follows the shape and is left alone.
fn straighten(e: &mut Element) {
    if e.bindings
        .as_ref()
        .is_some_and(|b| b.start_id.is_some() || b.end_id.is_some())
        || e.points.len() < 2
    {
        return;
    }
    let first = e.points[0];
    let last = e.points[e.points.len() - 1];
    let (dx, dy) = (last[0] - first[0], last[1] - first[1]);
    let limit = STRAIGHTEN_DEGREES.to_radians().tan();
    let end = if dy.abs() <= dx.abs() * limit && dy != 0.0 {
        [last[0], first[1]]
    } else if dx.abs() <= dy.abs() * limit && dx != 0.0 {
        [first[0], last[1]]
    } else {
        return;
    };
    let points = [first, end];
    let min = [first[0].min(end[0]), first[1].min(end[1])];
    let max = [first[0].max(end[0]), first[1].max(end[1])];
    e.points = points
        .iter()
        .map(|p| [p[0] - min[0], p[1] - min[1]])
        .collect();
    e.x += min[0];
    e.y += min[1];
    e.w = max[0] - min[0];
    e.h = max[1] - min[1];
}

/// The MCP `tidy` tool. It runs the same engine as the editor's Region Tidy, scoped to exact ids
/// or to an external `region` (`[x, y, w, h]`), and changes nothing when the scope is empty or
/// would reach outside what this run may edit.
pub(super) fn tidy_tool(draft: &mut Draft, arguments: &Value, host: &mut dyn Host) -> Outcome {
    let mut problems = Problems::default();
    let call = Object::read(
        arguments,
        "",
        &[("ids", &["elements"]), ("region", &["area", "rect"])],
        &mut problems,
    );
    let has_ids = call.has("ids");
    let names = call.strings("ids", 500, &mut problems);
    let region = call.rect("region", &mut problems);
    if has_ids && region.is_some() {
        problems.add("region", "give ids or region, not both");
    }
    if !has_ids && region.is_none() && problems.is_empty() {
        problems.add("ids", "required: exact ids or a region");
    }
    if has_ids && names.is_empty() && problems.is_empty() {
        problems.add("ids", "is empty");
    }
    let resolved = if has_ids && region.is_none() {
        draft.resolve(&names, "ids", &mut problems)
    } else {
        Vec::new()
    };
    problems.check()?;
    let ids = match region {
        // get_state and the rest of the MCP use [x, y, w, h]; the engine works in
        // [left, top, right, bottom].
        Some([x, y, w, h]) => ids_in(&draft.document, [x, y, x + w, y + h]),
        None => resolved,
    };
    let path = if region.is_some() { "region" } else { "ids" };
    if let Some(id) = ids.iter().find(|id| !draft.may_edit(id)) {
        problems.add(
            path,
            format!(
                "{id} is outside what this request may change: {}",
                draft.scope.describe()
            ),
        );
    }
    problems.check()?;
    if ids.is_empty() {
        return Ok(ToolResult::ok(json!({
            "revision": draft.revision,
            "changed": 0,
            "ids": [],
            "note": if region.is_some() {
                "Nothing is in this region, so nothing was tidied; the rest of the drawing was left alone."
            } else {
                "Nothing to tidy here."
            },
        })));
    }
    let tidied = tidy(&draft.document, &ids);
    if tidied.changed == 0 {
        return Ok(ToolResult::ok(json!({
            "revision": draft.revision,
            "changed": 0,
            "ids": ids,
            "note": "Already tidy.",
        })));
    }
    let changed_ids: Vec<String> = tidied
        .document
        .elements
        .iter()
        .zip(&draft.document.elements)
        .filter(|(after, before)| after != before)
        .map(|(after, _)| after.id.clone())
        .collect();
    draft.accept(tidied.document, None, host)?;
    let mut answer = receipt(draft, &changed_ids, review::off_canvas(draft, &changed_ids));
    answer.value["changed"] = json!(tidied.changed);
    answer.value["tidy"] = json!({"engine":"deterministic","scope":ids.len()});
    Ok(answer)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas_api::testing::Recorder;
    use crate::canvas_api::{Draft, Mode, Profile, call};
    use crate::scene::{Document, Element, LaneOrientation, Store};

    fn boxed(id: &str, x: f32, y: f32, w: f32, h: f32) -> Element {
        let mut e = Element::new("rect", x, y);
        e.id = id.into();
        e.x = x;
        e.y = y;
        e.w = w;
        e.h = h;
        e
    }

    fn doc(elements: Vec<Element>) -> Document {
        Document {
            elements,
            ..Document::default()
        }
    }

    fn tidy_call(draft: &mut Draft, arguments: Value) -> crate::canvas_api::ToolResult {
        call(draft, "tidy", &arguments, &mut Recorder::default())
    }

    #[test]
    fn the_apps_region_tidy_and_the_mcp_tool_produce_the_same_document() {
        let d = doc(vec![
            boxed("a", 113.0, 101.0, 151.0, 61.0),
            boxed("b", 339.0, 117.0, 151.0, 61.0),
            boxed("c", 613.0, 104.0, 151.0, 61.0),
            boxed("outside", 900.0, 500.0, 151.0, 61.0),
        ]);
        let mut app = crate::app::tests::state();
        app.store = Store::new(d.clone()).unwrap();
        // The editor marks [left, top, right, bottom].
        app.set_region([80.0, 60.0, 800.0, 260.0]);
        assert_eq!(app.region_ids().len(), 3);
        app.tidy_scope();
        assert!(app.store.can_undo(), "the app committed one tidy step");

        // MCP region is [x, y, w, h], the same rectangle.
        let mut draft = Draft::new(d.clone(), 0, Profile::Headless, Mode::Tidy);
        let result = tidy_call(
            &mut draft,
            json!({"revision": 0, "region": [80.0, 60.0, 720.0, 200.0]}),
        );
        assert!(!result.error, "{}", result.value);
        assert_eq!(result.value["changed"], json!(3));
        assert_eq!(
            app.store.document.elements, draft.document.elements,
            "the toolbar Tidy and the MCP tidy share one engine"
        );

        // Exact ids over the same three elements give the same document too.
        let mut named = Draft::new(d, 0, Profile::Headless, Mode::Tidy);
        let result = tidy_call(&mut named, json!({"revision": 0, "ids": ["a", "b", "c"]}));
        assert!(!result.error, "{}", result.value);
        assert_eq!(named.document.elements, draft.document.elements);
    }

    #[test]
    fn an_empty_region_changes_nothing_in_the_mcp_or_the_app() {
        let d = doc(vec![
            boxed("a", 113.0, 101.0, 151.0, 61.0),
            boxed("b", 339.0, 117.0, 151.0, 61.0),
        ]);
        let before = d.clone();

        let mut app = crate::app::tests::state();
        app.store = Store::new(d.clone()).unwrap();
        app.set_region([1_000.0, 1_000.0, 1_100.0, 1_100.0]);
        app.tidy_scope();
        assert_eq!(app.store.document, before, "the app did not fall back");
        assert!(!app.store.can_undo());
        assert_eq!(app.status, "Nothing to tidy here");

        let mut draft = Draft::new(d, 0, Profile::Headless, Mode::Tidy);
        let result = tidy_call(
            &mut draft,
            json!({"revision": 0, "region": [1_000.0, 1_000.0, 100.0, 100.0]}),
        );
        assert!(!result.error, "{}", result.value);
        assert_eq!(result.value["changed"], json!(0));
        assert_eq!(*draft.document, before, "the MCP did not fall back");
        assert_eq!(draft.revision, 0, "a no-op is not a revision");
        assert!(
            result.value["note"].as_str().unwrap().contains("region"),
            "{}",
            result.value
        );
    }

    #[test]
    fn a_scope_error_changes_nothing_and_is_reported_atomically() {
        let d = doc(vec![
            boxed("a", 113.0, 101.0, 151.0, 61.0),
            boxed("b", 339.0, 117.0, 151.0, 61.0),
        ]);
        let mut draft = Draft::new(d.clone(), 4, Profile::Editor, Mode::Tidy);
        let selected = vec!["a".to_owned()];
        draft.selection = selected.clone();
        draft.scope = Mode::Tidy.scope_in(&selected, &[], Some([0.0, 0.0, 800.0, 400.0]));
        let before = draft.document.clone();

        let result = tidy_call(
            &mut draft,
            json!({"revision": 4, "region": [0.0, 0.0, 800.0, 400.0]}),
        );
        assert!(result.error, "b is outside the selection: {}", result.value);
        assert!(
            result
                .value
                .to_string()
                .contains("outside what this request may change"),
            "{}",
            result.value
        );
        assert_eq!(draft.document, before, "no element moved");
        assert_eq!(draft.revision, 4, "no revision was spent");
    }

    #[test]
    fn the_scope_must_be_exactly_ids_or_a_region() {
        let d = doc(vec![boxed("a", 113.0, 101.0, 151.0, 61.0)]);
        let before = d.clone();
        let mut draft = Draft::new(d, 0, Profile::Headless, Mode::Tidy);
        for arguments in [
            json!({"revision": 0}),
            json!({"revision": 0, "ids": []}),
            json!({"revision": 0, "ids": ["a"], "region": [0, 0, 800, 400]}),
        ] {
            let result = tidy_call(&mut draft, arguments.clone());
            assert!(result.error, "{arguments}: {}", result.value);
            assert_eq!(*draft.document, before, "{arguments} changed the draft");
            assert_eq!(draft.revision, 0, "{arguments} spent a revision");
        }
    }

    #[test]
    fn a_stale_revision_is_refused_before_the_engine_runs() {
        let d = doc(vec![boxed("a", 113.0, 101.0, 151.0, 61.0)]);
        let mut draft = Draft::new(d.clone(), 7, Profile::Headless, Mode::Tidy);
        let result = tidy_call(&mut draft, json!({"revision": 6, "ids": ["a"]}));
        assert!(result.error);
        assert!(
            result.value.to_string().contains("revision 7, not 6"),
            "{}",
            result.value
        );
        assert_eq!(*draft.document, d);
        assert_eq!(draft.revision, 7);
    }

    #[test]
    fn locked_rotated_and_lane_elements_keep_their_geometry_and_relationships() {
        let mut lane = crate::architecture::lane(40.0, 40.0, LaneOrientation::Horizontal, "Lane");
        lane.id = "lane".into();
        (lane.x, lane.y, lane.w, lane.h) = (40.0, 40.0, 560.0, 300.0);
        let mut child = boxed("child", 113.0, 101.0, 140.0, 46.0);
        child.parent = Some("lane".into());
        let mut other = boxed("other", 383.0, 111.0, 140.0, 46.0);
        other.parent = Some("lane".into());
        let mut locked = boxed("locked", 113.0, 201.0, 151.0, 61.0);
        locked.locked = true;
        let mut turned = boxed("turned", 113.0, 281.0, 151.0, 61.0);
        turned.rotation = 20.0;
        let d = doc(vec![
            lane.clone(),
            child.clone(),
            other.clone(),
            locked.clone(),
            turned.clone(),
        ]);

        let out = tidy(
            &d,
            &[
                "lane".into(),
                "child".into(),
                "other".into(),
                "locked".into(),
                "turned".into(),
            ],
        );
        let after = |id: &str| out.document.elements.iter().find(|e| e.id == id).unwrap();
        assert_eq!(after("lane"), &lane, "a lane is never moved on its own");
        assert_eq!(after("locked"), &locked);
        assert_eq!(after("turned"), &turned);
        assert_eq!(
            after("child").parent.as_deref(),
            Some("lane"),
            "lane membership survives"
        );
        assert_eq!(after("other").parent.as_deref(), Some("lane"));
        assert_eq!(
            after("child").y + after("child").h / 2.0,
            after("other").y + after("other").h / 2.0,
            "the lane's children are still levelled among themselves"
        );
    }

    fn text_elem(id: &str, label: &str, x: f32, y: f32, w: f32, h: f32) -> Element {
        let mut e = Element::new("text", x, y);
        e.id = id.into();
        e.x = x;
        e.y = y;
        e.w = w;
        e.h = h;
        e.label = Some(label.into());
        e.style.align = Some(crate::scene::Align::Center);
        e
    }

    #[test]
    fn frame_1_reproduction_aligns_boxes_centers_texts_and_is_idempotent() {
        // 3 untidy rects + 3 overhanging 160x36 texts ("A", "B", "C") placed slightly off-center
        let d = doc(vec![
            boxed("r1", 103.0, 105.0, 140.0, 70.0),
            text_elem("t1", "A", 85.0, 128.0, 160.0, 36.0),
            boxed("r2", 315.0, 113.0, 140.0, 70.0),
            text_elem("t2", "B", 310.0, 122.0, 160.0, 36.0),
            boxed("r3", 587.0, 99.0, 140.0, 70.0),
            text_elem("t3", "C", 570.0, 118.0, 160.0, 36.0),
        ]);
        let ids: Vec<String> = ["r1", "t1", "r2", "t2", "r3", "t3"]
            .into_iter()
            .map(str::to_owned)
            .collect();
        let once = tidy(&d, &ids);
        let by_id = |id: &str| once.document.elements.iter().find(|e| e.id == id).unwrap();

        let (r1, r2, r3) = (by_id("r1"), by_id("r2"), by_id("r3"));
        // Boxes snapped, aligned on Y, and equally spaced on X.
        assert_eq!(r1.y, r2.y);
        assert_eq!(r2.y, r3.y);
        assert_eq!(r2.x - (r1.x + r1.w), r3.x - (r2.x + r2.w));

        // Texts are visually centered inside their respective boxes and legacy 160px width trimmed.
        for (rid, tid) in [("r1", "t1"), ("r2", "t2"), ("r3", "t3")] {
            let r = by_id(rid);
            let t = by_id(tid);
            let vb = crate::render::text::visual_bounds(t);
            let vcx = (vb[0] + vb[2]) / 2.0;
            let vcy = (vb[1] + vb[3]) / 2.0;
            let rcx = r.x + r.w / 2.0;
            let rcy = r.y + r.h / 2.0;
            assert!((vcx - rcx).abs() < 0.05, "{tid} vcx={vcx} rcx={rcx}");
            assert!((vcy - rcy).abs() < 0.05, "{tid} vcy={vcy} rcy={rcy}");
            assert!(
                t.w <= r.w,
                "{tid} trimmed width {} <= box width {}",
                t.w,
                r.w
            );
        }

        // Second pass is strictly a no-op.
        let twice = tidy(&once.document, &ids);
        assert_eq!(twice.changed, 0, "second tidy pass must be idempotent");
        assert_eq!(twice.document, once.document);
    }

    #[test]
    fn multi_text_vertical_stack_inside_box_stays_stacked_and_centered() {
        let d = doc(vec![
            boxed("card", 100.0, 100.0, 192.0, 128.0),
            text_elem("title", "Title", 120.0, 115.0, 80.0, 24.0),
            text_elem("sub", "Subtitle", 150.0, 165.0, 100.0, 24.0),
        ]);
        let ids = vec!["card".into(), "title".into(), "sub".into()];
        let once = tidy(&d, &ids);
        let card = once
            .document
            .elements
            .iter()
            .find(|e| e.id == "card")
            .unwrap();
        let title = once
            .document
            .elements
            .iter()
            .find(|e| e.id == "title")
            .unwrap();
        let sub = once
            .document
            .elements
            .iter()
            .find(|e| e.id == "sub")
            .unwrap();

        let vt = crate::render::text::visual_bounds(title);
        let vs = crate::render::text::visual_bounds(sub);
        let pcx = card.x + card.w / 2.0;
        let pcy = card.y + card.h / 2.0;

        assert!(
            vt[3] <= vs[1],
            "title must stay above subtitle, not collapse"
        );
        assert!(
            ((vt[0] + vt[2]) / 2.0 - pcx).abs() < 0.05,
            "vt={vt:?} pcx={pcx} card={card:?} title={title:?}"
        );
        assert!(((vs[0] + vs[2]) / 2.0 - pcx).abs() < 0.05);
        assert!(((vt[1] + vs[3]) / 2.0 - pcy).abs() < 0.05);

        let twice = tidy(&once.document, &ids);
        assert_eq!(twice.changed, 0);
    }

    #[test]
    fn icon_and_label_horizontal_row_inside_box_aligns_cleanly() {
        let mut icon = Element::new("ellipse", 115.0, 120.0);
        icon.id = "icon".into();
        icon.x = 115.0;
        icon.y = 120.0;
        icon.w = 24.0;
        icon.h = 24.0;

        let d = doc(vec![
            boxed("pill", 96.0, 96.0, 192.0, 64.0),
            icon,
            text_elem("lbl", "Service", 160.0, 110.0, 80.0, 24.0),
        ]);
        let ids = vec!["pill".into(), "icon".into(), "lbl".into()];
        let once = tidy(&d, &ids);
        let pill = once
            .document
            .elements
            .iter()
            .find(|e| e.id == "pill")
            .unwrap();
        let icon_after = once
            .document
            .elements
            .iter()
            .find(|e| e.id == "icon")
            .unwrap();
        let lbl = once
            .document
            .elements
            .iter()
            .find(|e| e.id == "lbl")
            .unwrap();

        let vl = crate::render::text::visual_bounds(lbl);
        let pcx = pill.x + pill.w / 2.0;
        let pcy = pill.y + pill.h / 2.0;

        assert!(
            icon_after.x + icon_after.w <= vl[0],
            "icon stays left of label"
        );
        assert!(
            (icon_after.y + icon_after.h / 2.0 - pcy).abs() < 0.05,
            "icon={icon_after:?} pcy={pcy} pill={pill:?}"
        );
        assert!(((vl[1] + vl[3]) / 2.0 - pcy).abs() < 0.05);
        assert!(((icon_after.x + vl[2]) / 2.0 - pcx).abs() < 0.05);

        let twice = tidy(&once.document, &ids);
        assert_eq!(twice.changed, 0);
    }

    #[test]
    fn unparented_frame_stays_fixed_while_inner_boxes_tidy() {
        let mut frame = Element::new("frame", 50.0, 50.0);
        frame.id = "f1".into();
        frame.x = 50.0;
        frame.y = 50.0;
        frame.w = 480.0;
        frame.h = 240.0;

        let d = doc(vec![
            frame.clone(),
            boxed("a", 83.0, 103.0, 112.0, 64.0),
            boxed("b", 263.0, 117.0, 112.0, 64.0),
        ]);
        let ids = vec!["f1".into(), "a".into(), "b".into()];
        let once = tidy(&d, &ids);
        let f_after = once
            .document
            .elements
            .iter()
            .find(|e| e.id == "f1")
            .unwrap();
        let a_after = once.document.elements.iter().find(|e| e.id == "a").unwrap();
        let b_after = once.document.elements.iter().find(|e| e.id == "b").unwrap();

        assert_eq!(f_after, &frame, "frame keeps its exact geometry");
        assert_eq!(a_after.y, b_after.y, "inner boxes align inside frame");
        assert!(
            a_after.x >= frame.x && b_after.x + b_after.w <= frame.x + frame.w,
            "frame={frame:?} a={a_after:?} b={b_after:?}"
        );
    }

    #[test]
    fn peer_grouping_rects_carry_their_children_when_aligned_and_spaced() {
        let d = doc(vec![
            boxed("g1", 103.0, 107.0, 160.0, 160.0),
            boxed("g1_a", 120.0, 125.0, 48.0, 48.0),
            boxed("g1_b", 190.0, 129.0, 48.0, 48.0),
            boxed("g2", 357.0, 119.0, 160.0, 160.0),
            boxed("g2_a", 374.0, 137.0, 48.0, 48.0),
            boxed("g2_b", 444.0, 141.0, 48.0, 48.0),
        ]);
        let ids: Vec<String> = ["g1", "g1_a", "g1_b", "g2", "g2_a", "g2_b"]
            .into_iter()
            .map(str::to_owned)
            .collect();
        let once = tidy(&d, &ids);
        let by_id = |id: &str| once.document.elements.iter().find(|e| e.id == id).unwrap();
        let (g1, g2) = (by_id("g1"), by_id("g2"));
        assert_eq!(g1.y, g2.y, "peer grouping rects align");

        // Inner children stayed inside their respective grouping rects and aligned with each other.
        for (gid, a_id, b_id) in [("g1", "g1_a", "g1_b"), ("g2", "g2_a", "g2_b")] {
            let g = by_id(gid);
            let a = by_id(a_id);
            let b = by_id(b_id);
            assert!(a.x >= g.x && a.x + a.w <= g.x + g.w);
            assert!(b.x >= g.x && b.x + b.w <= g.x + g.w);
            assert_eq!(a.y, b.y);
        }

        let twice = tidy(&once.document, &ids);
        assert_eq!(twice.changed, 0);
    }

    #[test]
    fn ids_in_captures_overhanging_text_inside_region() {
        let d = doc(vec![
            boxed("r1", 100.0, 100.0, 140.0, 70.0),
            // Stored box is 160px wide, overhanging [90..250], but visual glyph "A" is centered at 170.
            // Region [95..245] covers >50% of the visual glyph even if the stored box pokes outside.
            text_elem("t1", "A", 90.0, 117.0, 160.0, 36.0),
            // Text whose visual glyph is outside the region.
            text_elem("t_out", "Z", 350.0, 117.0, 160.0, 36.0),
        ]);
        let ids = ids_in(&d, [95.0, 95.0, 245.0, 175.0]);
        assert!(ids.contains(&"r1".to_owned()));
        assert!(ids.contains(&"t1".to_owned()));
        assert!(!ids.contains(&"t_out".to_owned()));
    }

    #[test]
    fn mcp_tidy_preserves_draft_may_edit_scope_safety() {
        let d = doc(vec![
            boxed("r1", 103.0, 105.0, 140.0, 70.0),
            text_elem("t1", "A", 93.0, 122.0, 160.0, 36.0),
        ]);
        let mut draft = Draft::new(d.clone(), 0, Profile::Editor, Mode::Tidy);
        let selected = vec!["r1".to_owned()];
        draft.selection = selected.clone();
        draft.scope = Mode::Tidy.scope_in(&selected, &[], None);
        let t1_before = d.elements[1].clone();

        // Calling tidy_tool with only ["r1"] must NOT edit "t1" (outside draft.may_edit).
        let ok_res = tidy_call(&mut draft, json!({"revision": 0, "ids": ["r1"]}));
        assert!(!ok_res.error, "{}", ok_res.value);
        assert_eq!(draft.document.elements[1], t1_before, "t1 was not touched");

        // Calling tidy_tool with ["r1", "t1"] must be rejected by draft.may_edit.
        let rev = draft.revision;
        let err_res = tidy_call(&mut draft, json!({"revision": rev, "ids": ["r1", "t1"]}));
        assert!(err_res.error);
        assert!(
            err_res
                .value
                .to_string()
                .contains("outside what this request may change"),
            "err_res={}",
            err_res.value
        );
    }
}
