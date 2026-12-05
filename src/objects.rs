//! Object management shared by the editor's commands and the drawing tools.
//!
//! Duplicating, flipping, aligning, distributing, matching sizes and moving one layer at a time
//! are the same algorithms in both places, so asking for one in a chat and choosing it from the
//! menu behave alike. Everything here is pure: it changes the elements or document it is given
//! and never touches the store, the history or the window.
use crate::geometry;
use crate::scene::{Author, Document, Element};
use std::collections::{HashMap, HashSet};

/// A box as `[x, y, w, h]`.
pub type Rect = [f32; 4];

/// A box as `[left, top, right, bottom]`, the form alignment works in.
pub fn corners([x, y, w, h]: Rect) -> Rect {
    [x, y, x + w, y + h]
}

/// The edge or centre line elements are aligned to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Left,
    Right,
    Top,
    Bottom,
    /// The vertical centre line, so the box's horizontal middle lines up.
    HorizontalCentre,
    /// The horizontal centre line.
    VerticalCentre,
}

/// How far `b` must move to sit on `edge` of `whole`. Both boxes are corners.
pub fn align_offset(whole: Rect, b: Rect, edge: Edge) -> [f32; 2] {
    match edge {
        Edge::Left => [whole[0] - b[0], 0.0],
        Edge::Right => [whole[2] - b[2], 0.0],
        Edge::HorizontalCentre => [(whole[0] + whole[2] - b[0] - b[2]) / 2.0, 0.0],
        Edge::Top => [0.0, whole[1] - b[1]],
        Edge::Bottom => [0.0, whole[3] - b[3]],
        Edge::VerticalCentre => [0.0, (whole[1] + whole[3] - b[1] - b[3]) / 2.0],
    }
}

/// The offsets that space the centres of three or more boxes evenly between the first and the
/// last. Only the boxes in between move, and the result is ordered as the boxes are given.
/// Both boxes are corners.
pub fn distribute_offsets(bounds: &[(String, Rect)], horizontal: bool) -> Vec<(String, f32)> {
    if bounds.len() < 3 {
        return Vec::new();
    }
    let centre = |b: &Rect| {
        if horizontal {
            (b[0] + b[2]) / 2.0
        } else {
            (b[1] + b[3]) / 2.0
        }
    };
    let mut sorted: Vec<&(String, Rect)> = bounds.iter().collect();
    sorted.sort_by(|a, b| centre(&a.1).total_cmp(&centre(&b.1)));
    let first = centre(&sorted[0].1);
    let last = centre(&sorted[sorted.len() - 1].1);
    let steps = (sorted.len() - 1) as f32;
    sorted
        .iter()
        .enumerate()
        .skip(1)
        .take(sorted.len().saturating_sub(2))
        .map(|(i, (id, b))| {
            let want = first + (last - first) * i as f32 / steps;
            (id.clone(), want - centre(b))
        })
        .collect()
}

/// Mirrors one element across the vertical line `axis` when `horizontal`, or across the
/// horizontal line `axis` otherwise. Its box, points, path, recorded tilt and rotation are
/// mirrored together, so a flipped stroke is the same stroke seen in a mirror.
pub fn flip_element(e: &mut Element, horizontal: bool, axis: f32) {
    if horizontal {
        let w = e.w;
        e.x = 2.0 * axis - e.x - w;
        for p in &mut e.points {
            p[0] = w - p[0];
        }
        let flipped = e.d.as_deref().and_then(|d| {
            geometry::transform_svg_path(
                d,
                kurbo::Affine::new([-1.0, 0.0, 0.0, 1.0, f64::from(w), 0.0]),
            )
        });
        if let Some(path) = flipped {
            e.d = Some(path);
        }
        for tilt in &mut e.tilt {
            tilt[0] = -tilt[0];
        }
    } else {
        let h = e.h;
        e.y = 2.0 * axis - e.y - h;
        for p in &mut e.points {
            p[1] = h - p[1];
        }
        let flipped = e.d.as_deref().and_then(|d| {
            geometry::transform_svg_path(
                d,
                kurbo::Affine::new([1.0, 0.0, 0.0, -1.0, 0.0, f64::from(h)]),
            )
        });
        if let Some(path) = flipped {
            e.d = Some(path);
        }
        for tilt in &mut e.tilt {
            tilt[1] = -tilt[1];
        }
    }
    e.rotation = (360.0 - e.rotation).rem_euclid(360.0);
}

/// Every element reachable from `ids` by following `parent`: a frame's children and the marks
/// over a picture or code card. The ids come first, then descendants in document order.
pub fn descendants(document: &Document, ids: &[String]) -> Vec<String> {
    let mut all: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for id in ids {
        if seen.insert(id.clone()) {
            all.push(id.clone());
        }
    }
    let mut i = 0;
    while i < all.len() {
        let parent = all[i].clone();
        for e in &document.elements {
            if e.parent.as_deref() == Some(parent.as_str()) && seen.insert(e.id.clone()) {
                all.push(e.id.clone());
            }
        }
        i += 1;
    }
    all
}

/// Moves every selected element one place up (forward) or down the stack. `from` is the first
/// index that may move: the editor keeps what was already on the canvas before a run in place,
/// so its new elements form one block after them. Returns whether the order changed.
pub fn raise(
    elements: &mut [Element],
    selected: &HashSet<String>,
    forward: bool,
    from: usize,
) -> bool {
    let n = elements.len();
    let from = from.min(n);
    let mut changed = false;
    if forward {
        for i in (from..n.saturating_sub(1)).rev() {
            if selected.contains(&elements[i].id) && !selected.contains(&elements[i + 1].id) {
                elements.swap(i, i + 1);
                changed = true;
            }
        }
    } else {
        for i in (from + 1)..n {
            if selected.contains(&elements[i].id) && !selected.contains(&elements[i - 1].id) {
                elements.swap(i, i - 1);
                changed = true;
            }
        }
    }
    changed
}

/// Moves elements by the offsets given for them, and unselected descendants by the offset of
/// their nearest moved ancestor (a lane's members, a frame's contents). Refuses an element that
/// is moved both in its own right and through an ancestor, which would apply two offsets.
pub fn move_carrying(
    document: &Document,
    next: &mut Document,
    offsets: &HashMap<String, [f32; 2]>,
) -> Result<Vec<String>, String> {
    let mut effective: Vec<(String, [f32; 2])> = Vec::new();
    for e in &document.elements {
        let mut parent = e.parent.as_deref();
        let mut carried = None;
        let mut seen = HashSet::new();
        while let Some(id) = parent {
            if !seen.insert(id) {
                break;
            }
            if let Some(delta) = offsets.get(id) {
                carried = Some(*delta);
                break;
            }
            parent = document
                .elements
                .iter()
                .find(|p| p.id == id)
                .and_then(|p| p.parent.as_deref());
        }
        match (offsets.get(&e.id), carried) {
            (Some(_), Some(_)) => {
                return Err(format!(
                    "{} and something it belongs to both move here; lay out one or the other",
                    e.id
                ));
            }
            (Some(delta), None) => effective.push((e.id.clone(), *delta)),
            (None, Some(delta)) if delta != [0.0, 0.0] => effective.push((e.id.clone(), delta)),
            _ => {}
        }
    }
    let mut moved = Vec::new();
    for (id, [dx, dy]) in effective {
        if let Some(e) = next.elements.iter_mut().find(|e| e.id == id) {
            e.x += dx;
            e.y += dy;
            moved.push(id);
        }
    }
    Ok(moved)
}

/// Resizes an element to `w` by `h`, scaling its points and path with its box. Pressure,
/// tilt and time stay matched to the points, and a path keeps its curves.
pub fn resize(e: &mut Element, w: f32, h: f32) {
    let (old_w, old_h) = (e.w, e.h);
    let (w, h) = (w.max(0.0), h.max(0.0));
    if geometry::is_path(e) {
        let sx = if old_w.abs() > f32::EPSILON {
            w / old_w
        } else {
            1.0
        };
        let sy = if old_h.abs() > f32::EPSILON {
            h / old_h
        } else {
            1.0
        };
        if (sx - 1.0).abs() > f32::EPSILON || (sy - 1.0).abs() > f32::EPSILON {
            let scaled = e.d.as_deref().and_then(|d| {
                geometry::transform_svg_path(
                    d,
                    kurbo::Affine::new([f64::from(sx), 0.0, 0.0, f64::from(sy), 0.0, 0.0]),
                )
            });
            if let Some(path) = scaled {
                e.d = Some(path);
            }
            for p in &mut e.points {
                p[0] *= sx;
                p[1] *= sy;
            }
        }
    }
    e.w = w;
    e.h = h;
}

/// Fresh copies of `elements`, shifted by `shift`: new ids, fresh groups, and parents and
/// bindings pointing at the copies when they were copied too. A parent or connector end left
/// outside the copied set is dropped, so a copy never points back at the original.
pub fn remap(
    elements: &[Element],
    shift: [f32; 2],
    mut new_id: impl FnMut(&Element) -> String,
    mut new_group: impl FnMut(&str) -> String,
    author: Option<Author>,
) -> Vec<Element> {
    let mut out = elements.to_vec();
    let mut ids: HashMap<String, String> = HashMap::new();
    for e in &mut out {
        let fresh = new_id(e);
        let old = std::mem::replace(&mut e.id, fresh.clone());
        ids.insert(old, fresh);
    }
    let mut groups: HashMap<String, String> = HashMap::new();
    for e in &mut out {
        e.x += shift[0];
        e.y += shift[1];
        if let Some(group) = e.group.take() {
            e.group = Some(
                groups
                    .entry(group.clone())
                    .or_insert_with(|| new_group(&group))
                    .clone(),
            );
        }
        e.parent = e.parent.take().and_then(|id| ids.get(&id).cloned());
        if let Some(bindings) = &mut e.bindings {
            bindings.start_id = bindings
                .start_id
                .take()
                .and_then(|id| ids.get(&id).cloned());
            bindings.end_id = bindings.end_id.take().and_then(|id| ids.get(&id).cloned());
            if bindings.start_id.is_none() && bindings.end_id.is_none() {
                e.bindings = None;
            }
        }
        e.author = author;
    }
    out
}
