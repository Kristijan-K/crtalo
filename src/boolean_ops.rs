//! Native boolean shape operations: union, intersect, subtract and xor over the closed
//! outlines on the canvas.
//!
//! This module is pure, like `crate::objects`: it turns a document plus the ids to combine
//! into a new document, and never touches the store, the history or the window. The editor
//! (`app::boolean`) and any future command palette or tool surface call `apply` and commit
//! the outcome as one undo step, exactly like every other edit.
//!
//! The geometry engine is `i_overlay` (pinned in `Cargo.toml`), driven with its `i64` float
//! engine and the non-zero fill rule, so overlapping contours, coincident edges (boxes sharing
//! a side), holes and disjoint pieces all come out as clean rings. A result is a real,
//! editable element: one closed `freehand` compound path per connected piece, outer rings and
//! holes as separate subpaths in `d`, drawn by the same renderer and exports as any other
//! closed freehand. Boolean on a boolean result works because a result is itself a closed
//! freehand operand.

use crate::geometry::{self, Index};
use crate::scene::{Anchor, Document, Element, Route};
use i_overlay::core::{fill_rule::FillRule, overlay_rule::OverlayRule};
use i_overlay::float::single::SingleFloatOverlay;
use std::collections::HashSet;

/// One closed ring in world coordinates, without a repeated closing point.
pub type Ring = Vec<[f64; 2]>;
/// A compound region: every ring of one operand or one result piece. Outer rings wind one
/// way, their holes the opposite way (see `normalize_rings`).
pub type Compound = Vec<Ring>;

/// How closely an ellipse or rounded corner is flattened before combining. World units.
const OUTLINE_TOLERANCE: f32 = 0.1;
/// Twice-area below which a ring is a speck, not a shape.
const MIN_AREA2: f64 = 1e-7;
/// The most rings (outer boundary plus holes) one result shape may carry. The fill engine
/// shared by the canvas renderer and the vector exports (`ink::fill::region` and
/// `solid_loops`) reads at most this many loops from a path, so a piece past it would be
/// drawn with rings silently missing. [`apply`] refuses such a result instead.
pub const MAX_RESULT_RINGS: usize = 64;

/// The boolean operation to perform. `Subtract` and the style source follow operand order:
/// the first operand is the subject (for `Subtract`, what the rest cut away from).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BooleanOp {
    Union,
    Intersect,
    Subtract,
    Xor,
}

impl BooleanOp {
    pub const ALL: &'static [BooleanOp] =
        &[Self::Union, Self::Intersect, Self::Subtract, Self::Xor];

    /// The machine name, as a tool or palette entry would pass it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Union => "union",
            Self::Intersect => "intersect",
            Self::Subtract => "subtract",
            Self::Xor => "xor",
        }
    }

    /// The human label for menus and status lines.
    pub fn label(self) -> &'static str {
        match self {
            Self::Union => "Union",
            Self::Intersect => "Intersect",
            Self::Subtract => "Subtract",
            Self::Xor => "XOR",
        }
    }

    // Entry point for text-driven surfaces (palette, tools); the editor uses the enum directly.
    #[allow(dead_code)]
    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|op| op.name() == text)
    }

    fn rule(self) -> OverlayRule {
        match self {
            Self::Union => OverlayRule::Union,
            Self::Intersect => OverlayRule::Intersect,
            Self::Subtract => OverlayRule::Difference,
            Self::Xor => OverlayRule::Xor,
        }
    }
}

/// What `apply` changed: the new document, the elements it made and the ones it consumed.
#[derive(Clone, Debug, PartialEq)]
pub struct Outcome {
    pub document: Document,
    /// The result elements, in output order. Empty when nothing is left (for example the
    /// intersection of disjoint shapes): the operands are still removed.
    pub result_ids: Vec<String>,
    pub removed_ids: Vec<String>,
    /// The net area the result covers (holes subtracted), in square world units.
    pub net_area: f64,
}

/// Whether `e` is the kind of element a boolean operation can consume: an unlocked, visible,
/// non-pin rect, ellipse, diamond or closed freehand with a non-degenerate box. Locked,
/// hidden and every kind without a closed outline are refused.
pub fn is_operand(e: &Element) -> bool {
    !e.locked
        && !e.hidden
        && !e.pin
        && e.w > 0.0
        && e.h > 0.0
        && match e.kind.as_str() {
            "rect" | "ellipse" | "diamond" | "triangle" | "shape" => true,
            "freehand" => e.closed,
            _ => false,
        }
}

/// The world-space rings of one element, normalised so outer rings wind positive (twice-area
/// greater than zero) and holes negative. Shapes flatten their curves at
/// `OUTLINE_TOLERANCE`; a closed freehand contributes every closed stroke it holds, which
/// is what makes a previous boolean result a valid operand.
pub fn region_of(document: &Document, e: &Element) -> Result<Compound, String> {
    let rings: Vec<Ring> = match e.kind.as_str() {
        "rect" | "ellipse" | "diamond" | "triangle" | "shape" => {
            let points = geometry::outline(e, OUTLINE_TOLERANCE);
            vec![
                points
                    .iter()
                    .map(|p| [f64::from(p[0]), f64::from(p[1])])
                    .collect(),
            ]
        }
        "freehand" => {
            if !e.closed {
                return Err(format!(
                    "{} is an open freehand stroke; close its outline to combine it",
                    describe(e)
                ));
            }
            let index = Index::new(document);
            let strokes = geometry::paths(&index, e);
            geometry::regions_of(e, &strokes)
                .iter()
                .map(|s| {
                    s.iter()
                        .map(|p| [f64::from(p[0]), f64::from(p[1])])
                        .collect()
                })
                .collect()
        }
        other => {
            return Err(format!(
                "{} is a {other}, not a closed shape; combine rect, ellipse, diamond or closed freehand shapes",
                describe(e)
            ));
        }
    };
    let cleaned: Vec<Ring> = rings.iter().filter_map(|r| clean_ring(r)).collect();
    if cleaned.is_empty() {
        return Err(format!(
            "{} encloses no area to combine; draw a closed outline first",
            describe(e)
        ));
    }
    Ok(normalize_rings(cleaned))
}

/// Combine compound regions pairwise. `Subtract` keeps the first operand and cuts every later
/// one away; `Xor` keeps what an odd number of operands cover. Returns one compound per
/// connected piece, outer ring first, holes after it.
pub fn combine(op: BooleanOp, operands: &[Compound]) -> Vec<Compound> {
    if operands.is_empty() {
        return Vec::new();
    }
    let mut acc: Vec<Vec<Ring>> = vec![operands[0].clone()];
    for operand in &operands[1..] {
        if matches!(op, BooleanOp::Intersect | BooleanOp::Subtract)
            && acc.iter().all(|shape| shape.is_empty())
        {
            break;
        }
        let clip: Vec<Vec<Ring>> = vec![operand.clone()];
        acc = acc.overlay_as::<i64>(&clip, op.rule(), FillRule::NonZero);
    }
    acc.into_iter()
        .filter_map(|shape| {
            let rings: Vec<Ring> = shape.iter().filter_map(|r| clean_ring(r)).collect();
            (!rings.is_empty()).then(|| orient_component(rings))
        })
        .collect()
}

/// The net area of result pieces: outer rings positive, holes negative, so a donut's hole
/// subtracts. Zero for an empty result.
pub fn net_area(components: &[Compound]) -> f64 {
    components
        .iter()
        .flat_map(|c| c.iter())
        .map(|ring| signed_area2(ring) / 2.0)
        .sum()
}

/// Whether a world point lies in a compound region under the non-zero rule: inside an outer
/// ring and not in one of its holes, or inside an island within a hole.
pub fn contains_point(compound: &Compound, point: [f64; 2]) -> bool {
    compound.iter().map(|r| winding(point, r)).sum::<i32>() != 0
}

/// Combine the elements named by `ids`, in the order given, into a new document.
///
/// Every id must name an unlocked, visible, closed-shape operand (see `is_operand` and
/// `region_of`); the operation is refused as a whole, changing nothing, when one does not.
/// The result takes the first operand's style and label and the earliest operand's place in
/// the stack. One editable element is made per connected piece, so disjoint results stay
/// separate elements and holes stay holes. When nothing is left, no element is made and the
/// operands simply go. A piece carrying more than [`MAX_RESULT_RINGS`] rings is refused
/// before anything changes, because the shared canvas/export fill would draw it wrong.
///
/// Connectors and pins bound to an operand follow the result: they are rebound to the piece
/// covering (else nearest) the point they attached at, keeping a fractional anchor and
/// dropping line/row/mark/spot anchors that mean nothing on a freehand result. Anything
/// parented to an operand (a note, a pin) moves to the result piece over it. When there is
/// no result, bound connectors detach in place exactly as they do on delete.
pub fn apply(
    document: &Document,
    ids: &[String],
    op: BooleanOp,
    new_id: &mut dyn FnMut() -> String,
) -> Result<Outcome, String> {
    let mut unique: Vec<String> = Vec::new();
    for id in ids {
        if !unique.contains(id) {
            unique.push(id.clone());
        }
    }
    if unique.len() < 2 {
        return Err("Select at least two shapes to combine.".to_owned());
    }
    let index = Index::new(document);
    let mut operands: Vec<&Element> = Vec::with_capacity(unique.len());
    let mut regions: Vec<Compound> = Vec::with_capacity(unique.len());
    for id in &unique {
        let Some(e) = index.get(id) else {
            return Err(format!("No element with id {id}"));
        };
        if e.pin {
            return Err(format!(
                "{} is a pin marker, not a shape to combine",
                describe(e)
            ));
        }
        if e.locked {
            return Err(format!(
                "{} is locked; unlock it to combine it",
                describe(e)
            ));
        }
        if e.hidden {
            return Err(format!("{} is hidden; show it to combine it", describe(e)));
        }
        regions.push(region_of(document, e)?);
        operands.push(e);
    }
    let removed: HashSet<&str> = unique.iter().map(String::as_str).collect();
    crate::chart_source::check_unlinks(document, &removed)?;

    let components = combine(op, &regions);
    let subject = operands[0];
    let mut results: Vec<Element> = Vec::new();
    let mut result_ids: Vec<String> = Vec::new();
    let mut kept: Vec<Compound> = Vec::new();
    let mut kept_bounds: Vec<[f64; 4]> = Vec::new();
    for component in &components {
        let Some(outer) = component.first() else {
            continue;
        };
        if signed_area2(outer).abs() < MIN_AREA2 {
            continue;
        }
        let id = new_id();
        let label = results.is_empty().then(|| subject.label.clone()).flatten();
        results.push(component_element(subject, id.clone(), component, label));
        result_ids.push(id);
        kept.push(component.clone());
        kept_bounds.push(bounds_of(component));
    }

    // A piece past the ring budget would render incorrectly (see MAX_RESULT_RINGS): refuse
    // the whole operation before anything is built, leaving every operand as it was.
    if let Some(component) = kept.iter().find(|c| c.len() > MAX_RESULT_RINGS) {
        return Err(format!(
            "That would make one shape with {} rings (holes included); the canvas fill handles at most {} rings per shape and would draw it wrong, so nothing was changed. Combine fewer shapes at a time.",
            component.len(),
            MAX_RESULT_RINGS
        ));
    }

    // Where each bound connector currently ends, for choosing the piece it follows.
    let mut ends: std::collections::HashMap<String, (geometry::Point, geometry::Point)> =
        std::collections::HashMap::new();
    for e in &document.elements {
        let bound_here = e.bindings.as_ref().is_some_and(|b| {
            [&b.start_id, &b.end_id]
                .into_iter()
                .flatten()
                .any(|id| removed.contains(id.as_str()))
        });
        if bound_here && geometry::is_connector(e) {
            let points = geometry::arrow_points(document, e);
            if let (Some(first), Some(last)) = (points.first(), points.last()) {
                ends.insert(e.id.clone(), (*first, *last));
            }
        }
    }

    let mut next_elements: Vec<Element> = Vec::with_capacity(document.elements.len());
    let mut inserted = false;
    for original in &document.elements {
        if removed.contains(original.id.as_str()) {
            if !inserted {
                next_elements.extend(results.iter().cloned());
                inserted = true;
            }
            continue;
        }
        let mut e = original.clone();
        if !result_ids.is_empty() {
            fix_references(
                original,
                &mut e,
                &removed,
                &ends,
                &kept,
                &kept_bounds,
                &result_ids,
            );
        }
        next_elements.push(e);
    }
    if !inserted {
        next_elements.extend(results);
    }
    let mut next = document.clone();
    next.elements = next_elements;
    if result_ids.is_empty() {
        // Nothing left: bound connectors keep the endpoint they were drawn at, as on delete.
        for e in &mut next.elements {
            crate::scene::detach_deleted(document, e, &removed)?;
        }
    }
    next.validate()?;
    let area = net_area(&kept);
    Ok(Outcome {
        document: next,
        result_ids,
        removed_ids: unique,
        net_area: area,
    })
}

/// Rebind one surviving element from consumed operands onto the result pieces: its parent
/// (notes and pins ride their host) and any connector or pin binding.
#[allow(clippy::too_many_arguments)]
fn fix_references(
    original: &Element,
    e: &mut Element,
    removed: &HashSet<&str>,
    ends: &std::collections::HashMap<String, (geometry::Point, geometry::Point)>,
    kept: &[Compound],
    kept_bounds: &[[f64; 4]],
    result_ids: &[String],
) {
    let centre = geometry::centre(original);
    let choose = |p: geometry::Point| -> String {
        let idx = choose_component([f64::from(p[0]), f64::from(p[1])], kept, kept_bounds);
        result_ids[idx].clone()
    };
    if e.parent.as_deref().is_some_and(|id| removed.contains(id)) {
        e.parent = Some(choose(centre));
    }
    let Some(bindings) = &mut e.bindings else {
        return;
    };
    if bindings
        .start_id
        .as_deref()
        .is_some_and(|id| removed.contains(id))
    {
        let point = ends.get(&e.id).map_or(centre, |(first, _)| *first);
        rebind_anchor(
            &mut bindings.start_id,
            &mut bindings.start_anchor,
            &choose(point),
        );
    }
    if bindings
        .end_id
        .as_deref()
        .is_some_and(|id| removed.contains(id))
    {
        let point = ends.get(&e.id).map_or(centre, |(_, last)| *last);
        rebind_anchor(
            &mut bindings.end_id,
            &mut bindings.end_anchor,
            &choose(point),
        );
    }
}

/// Point one binding end at `target`, dropping an anchor that only made sense on the old
/// element kind (a code line, a table row, a timeline mark, a picture spot).
fn rebind_anchor(slot: &mut Option<String>, anchor: &mut Option<Anchor>, target: &str) {
    *slot = Some(target.to_owned());
    if matches!(
        anchor,
        Some(Anchor::Line(_) | Anchor::Row(_) | Anchor::Mark(_) | Anchor::Spot(_))
    ) {
        *anchor = None;
    }
}

/// The index of the piece covering `point`, else the piece whose bounds are nearest it.
fn choose_component(point: [f64; 2], kept: &[Compound], bounds: &[[f64; 4]]) -> usize {
    for (i, component) in kept.iter().enumerate() {
        if contains_point(component, point) {
            return i;
        }
    }
    let mut best = 0;
    let mut best_d2 = f64::INFINITY;
    for (i, [x0, y0, x1, y1]) in bounds.iter().enumerate() {
        let cx = (x0 + x1) / 2.0;
        let cy = (y0 + y1) / 2.0;
        let d2 = (point[0] - cx).powi(2) + (point[1] - cy).powi(2);
        if d2 < best_d2 {
            best_d2 = d2;
            best = i;
        }
    }
    best
}

/// One result piece as an editable element: a closed freehand compound path in local
/// coordinates, wearing the subject's style (exact geometry, so no hand wobble and no corner
/// rounding of its own).
fn component_element(
    subject: &Element,
    id: String,
    rings: &[Ring],
    label: Option<String>,
) -> Element {
    let [min_x, min_y, max_x, max_y] = bounds_of(rings);
    let mut e = subject.clone();
    e.id = id;
    e.kind = "freehand".into();
    e.x = min_x as f32;
    e.y = min_y as f32;
    e.w = (max_x - min_x).max(0.0) as f32;
    e.h = (max_y - min_y).max(0.0) as f32;
    e.label = label;
    e.rotation = 0.0;
    e.closed = true;
    e.d = Some(path_data(rings, min_x, min_y));
    e.points.clear();
    e.pressure.clear();
    e.time_ms.clear();
    e.tilt.clear();
    e.brush = None;
    e.hand = None;
    e.bindings = None;
    e.group = None;
    e.pin = false;
    e.locked = false;
    e.hidden = false;
    e.image = None;
    e.code = None;
    e.table = None;
    e.markdown = None;
    e.lane = None;
    e.source = None;
    e.ports.clear();
    e.stencil = None;
    crate::source_element::clear(&mut e);
    e.scene = None;
    e.style.corner_radius = 0.0;
    e.style.route = Route::Straight;
    e.style.arrow_start = None;
    e.style.arrow_end = None;
    e.style.arrow_size = None;
    e
}

/// SVG path data for the rings in local coordinates: one closed subpath per ring.
fn path_data(rings: &[Ring], min_x: f64, min_y: f64) -> String {
    rings
        .iter()
        .map(|ring| {
            let mut out = String::new();
            for (i, p) in ring.iter().enumerate() {
                out.push(if i == 0 { 'M' } else { 'L' });
                out.push_str(&num(p[0] - min_x));
                out.push(' ');
                out.push_str(&num(p[1] - min_y));
                out.push(' ');
            }
            out.push('Z');
            out
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn num(v: f64) -> String {
    let mut s = format!("{v:.4}");
    if s.contains('.') {
        while s.ends_with('0') {
            s.pop();
        }
        if s.ends_with('.') {
            s.pop();
        }
    }
    if s == "-0" { "0".to_owned() } else { s }
}

fn describe(e: &Element) -> String {
    match e.label.as_deref().filter(|l| !l.is_empty()) {
        Some(label) => format!("\"{label}\" ({})", e.id),
        None => e.id.clone(),
    }
}

/// Twice the signed area of a ring. Positive is the winding outer rings carry here.
fn signed_area2(ring: &[[f64; 2]]) -> f64 {
    ring.iter()
        .enumerate()
        .map(|(i, a)| {
            let b = ring[(i + 1) % ring.len()];
            a[0] * b[1] - b[0] * a[1]
        })
        .sum()
}

fn bounds_of(rings: &[Ring]) -> [f64; 4] {
    let mut b = [
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    ];
    for p in rings.iter().flatten() {
        b = [
            b[0].min(p[0]),
            b[1].min(p[1]),
            b[2].max(p[0]),
            b[3].max(p[1]),
        ];
    }
    b
}

/// Drop repeated neighbours and a closing repeat; `None` for a speck or a non-finite point.
fn clean_ring(points: &[[f64; 2]]) -> Option<Ring> {
    let mut ring: Ring = Vec::with_capacity(points.len());
    for &p in points {
        if !p[0].is_finite() || !p[1].is_finite() {
            return None;
        }
        if ring
            .last()
            .is_some_and(|q: &[f64; 2]| (p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2) < 1e-18)
        {
            continue;
        }
        ring.push(p);
    }
    while ring.len() > 1 {
        let first = ring[0];
        let last = ring[ring.len() - 1];
        if (first[0] - last[0]).powi(2) + (first[1] - last[1]).powi(2) < 1e-18 {
            ring.pop();
        } else {
            break;
        }
    }
    (ring.len() >= 3 && signed_area2(&ring).abs() >= MIN_AREA2).then_some(ring)
}

/// Orient rings by containment depth: even depth (outers and islands) positive, odd depth
/// (holes) negative, which is the convention the fill renderer and the ink engine read.
/// Outermost rings come first, largest first within a depth parity.
fn normalize_rings(rings: Vec<Ring>) -> Compound {
    let depths: Vec<usize> = (0..rings.len()).map(|i| depth_of(&rings, i)).collect();
    let mut paired: Vec<(usize, Ring)> = depths.into_iter().zip(rings).collect();
    for (depth, ring) in &mut paired {
        let want_positive = *depth % 2 == 0;
        if (signed_area2(ring) > 0.0) != want_positive {
            ring.reverse();
        }
    }
    paired.sort_by(|a, b| {
        (a.0 % 2).cmp(&(b.0 % 2)).then_with(|| {
            signed_area2(&b.1)
                .abs()
                .total_cmp(&signed_area2(&a.1).abs())
        })
    });
    paired.into_iter().map(|(_, ring)| ring).collect()
}

/// How many other rings enclose this one. A vertex on another ring's edge does not decide;
/// the first vertex clear of it does.
fn depth_of(rings: &[Ring], i: usize) -> usize {
    let mut depth = 0;
    for (j, other) in rings.iter().enumerate() {
        if j == i {
            continue;
        }
        for &p in &rings[i] {
            if distance_to_ring(p, other) <= 1e-7 {
                continue;
            }
            if winding(p, other) != 0 {
                depth += 1;
            }
            break;
        }
    }
    depth
}

/// The winding number of a point around a ring: non-zero inside, sign by direction.
fn winding(point: [f64; 2], ring: &[[f64; 2]]) -> i32 {
    let mut winding = 0;
    for (i, a) in ring.iter().enumerate() {
        let b = ring[(i + 1) % ring.len()];
        if (a[1] <= point[1]) != (b[1] <= point[1]) {
            let x = a[0] + (point[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0]);
            if x > point[0] {
                winding += if b[1] > a[1] { 1 } else { -1 };
            }
        }
    }
    winding
}

fn distance_to_ring(point: [f64; 2], ring: &[[f64; 2]]) -> f64 {
    ring.iter()
        .enumerate()
        .map(|(i, a)| {
            let b = ring[(i + 1) % ring.len()];
            segment_distance(point, *a, b)
        })
        .fold(f64::INFINITY, f64::min)
}

fn segment_distance(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let len2 = dx * dx + dy * dy;
    let t = if len2 <= 0.0 {
        0.0
    } else {
        (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len2).clamp(0.0, 1.0)
    };
    let (x, y) = (a[0] + dx * t, a[1] + dy * t);
    (p[0] - x).hypot(p[1] - y)
}

/// Orient one engine piece: its first ring is the outer boundary, the rest holes.
fn orient_component(mut rings: Vec<Ring>) -> Compound {
    for (i, ring) in rings.iter_mut().enumerate() {
        if (signed_area2(ring) > 0.0) != (i == 0) {
            ring.reverse();
        }
    }
    rings
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{Bindings, Style};
    use std::collections::HashSet;

    fn rect(id: &str, x: f64, y: f64, w: f64, h: f64) -> Element {
        let mut e = Element::new("rect", (x + w / 2.0) as f32, (y + h / 2.0) as f32);
        e.id = id.into();
        e.x = x as f32;
        e.y = y as f32;
        e.w = w as f32;
        e.h = h as f32;
        e.style.corner_radius = 0.0;
        e
    }

    fn document(elements: Vec<Element>) -> Document {
        Document {
            elements,
            ..Document::default()
        }
    }

    fn apply_ok(doc: &Document, ids: &[&str], op: BooleanOp) -> Outcome {
        let owned: Vec<String> = ids.iter().map(|s| s.to_string()).collect();
        let mut n = 0;
        apply(doc, &owned, op, &mut || {
            n += 1;
            format!("bool{n}")
        })
        .expect("boolean applies")
    }

    fn regions(doc: &Document, ids: &[&str]) -> Vec<Compound> {
        let index = Index::new(doc);
        ids.iter()
            .map(|id| region_of(doc, index.get(id).unwrap()).unwrap())
            .collect()
    }

    fn area_is(components: &[Compound], want: f64, tol: f64) {
        let got = net_area(components);
        assert!(
            (got - want).abs() <= tol,
            "area {got} should be {want} ±{tol} (components: {components:?})"
        );
    }

    #[test]
    fn union_of_overlapping_rectangles_is_their_sum_minus_the_overlap() {
        let doc = document(vec![
            rect("a", 0.0, 0.0, 100.0, 100.0),
            rect("b", 50.0, 0.0, 100.0, 100.0),
        ]);
        let out = combine(BooleanOp::Union, &regions(&doc, &["a", "b"]));
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].len(), 1, "one outer ring, no holes");
        area_is(&out, 15_000.0, 0.01);
        assert!(contains_point(&out[0], [25.0, 50.0]));
        assert!(contains_point(&out[0], [125.0, 50.0]));
        assert!(!contains_point(&out[0], [175.0, 50.0]));
    }

    #[test]
    fn intersect_of_overlapping_rectangles_is_the_overlap_only() {
        let doc = document(vec![
            rect("a", 0.0, 0.0, 100.0, 100.0),
            rect("b", 50.0, 0.0, 100.0, 100.0),
        ]);
        let out = combine(BooleanOp::Intersect, &regions(&doc, &["a", "b"]));
        assert_eq!(out.len(), 1);
        area_is(&out, 5_000.0, 0.01);
        assert!(!contains_point(&out[0], [25.0, 50.0]));
        assert!(contains_point(&out[0], [75.0, 50.0]));
    }

    #[test]
    fn subtract_cuts_later_operands_from_the_first_in_order() {
        let doc = document(vec![
            rect("a", 0.0, 0.0, 100.0, 100.0),
            rect("b", 50.0, 0.0, 100.0, 100.0),
        ]);
        let forward = combine(BooleanOp::Subtract, &regions(&doc, &["a", "b"]));
        area_is(&forward, 5_000.0, 0.01);
        assert!(
            contains_point(&forward[0], [25.0, 50.0]),
            "a minus b keeps a's left half"
        );
        let backward = combine(BooleanOp::Subtract, &regions(&doc, &["b", "a"]));
        area_is(&backward, 5_000.0, 0.01);
        assert!(
            contains_point(&backward[0], [125.0, 50.0]),
            "b minus a keeps b's right half"
        );
    }

    #[test]
    fn xor_of_overlapping_rectangles_is_both_non_overlapping_parts() {
        let doc = document(vec![
            rect("a", 0.0, 0.0, 100.0, 100.0),
            rect("b", 50.0, 0.0, 100.0, 100.0),
        ]);
        let out = combine(BooleanOp::Xor, &regions(&doc, &["a", "b"]));
        assert_eq!(out.len(), 2, "two disjoint pieces: {out:?}");
        area_is(&out, 10_000.0, 0.01);
        assert!(!out.iter().any(|c| contains_point(c, [75.0, 50.0])));
    }

    #[test]
    fn subtract_an_interior_rectangle_leaves_a_donut_with_a_real_hole() {
        let doc = document(vec![
            rect("a", 0.0, 0.0, 100.0, 100.0),
            rect("b", 30.0, 30.0, 40.0, 40.0),
        ]);
        let out = combine(BooleanOp::Subtract, &regions(&doc, &["a", "b"]));
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].len(), 2, "outer ring plus hole");
        assert!(signed_area2(&out[0][0]) > 0.0, "outer winds positive");
        assert!(signed_area2(&out[0][1]) < 0.0, "hole winds negative");
        area_is(&out, 10_000.0 - 1_600.0, 0.01);
        assert!(!contains_point(&out[0], [50.0, 50.0]), "the hole is empty");
        assert!(
            contains_point(&out[0], [15.0, 50.0]),
            "the ring material is solid"
        );
    }

    #[test]
    fn disjoint_shapes_union_to_pieces_and_intersect_to_nothing() {
        let doc = document(vec![
            rect("a", 0.0, 0.0, 50.0, 50.0),
            rect("b", 200.0, 0.0, 50.0, 50.0),
        ]);
        let union = combine(BooleanOp::Union, &regions(&doc, &["a", "b"]));
        assert_eq!(union.len(), 2);
        area_is(&union, 5_000.0, 0.01);
        let both = combine(BooleanOp::Intersect, &regions(&doc, &["a", "b"]));
        assert!(both.is_empty(), "disjoint intersection is empty: {both:?}");
    }

    #[test]
    fn rectangles_sharing_a_side_union_without_a_seam() {
        let doc = document(vec![
            rect("a", 0.0, 0.0, 50.0, 100.0),
            rect("b", 50.0, 0.0, 50.0, 100.0),
        ]);
        let out = combine(BooleanOp::Union, &regions(&doc, &["a", "b"]));
        assert_eq!(out.len(), 1, "coincident edges merge: {out:?}");
        area_is(&out, 10_000.0, 0.01);
    }

    #[test]
    fn three_operands_subtract_two_cutters_and_xor_the_odd_parts() {
        let doc = document(vec![
            rect("a", 0.0, 0.0, 100.0, 100.0),
            rect("b", 0.0, 0.0, 50.0, 100.0),
            rect("c", 50.0, 0.0, 50.0, 100.0),
        ]);
        let cut = combine(BooleanOp::Subtract, &regions(&doc, &["a", "b", "c"]));
        assert!(cut.is_empty(), "a covered by b and c is gone: {cut:?}");
        let xor = combine(BooleanOp::Xor, &regions(&doc, &["a", "b", "c"]));
        // a's right half is covered by a and c (even), left by a and b (even): nothing odd.
        assert!(xor.is_empty(), "every point covered twice: {xor:?}");
        let doc2 = document(vec![
            rect("a", 0.0, 0.0, 100.0, 100.0),
            rect("b", 50.0, 0.0, 100.0, 100.0),
            rect("c", 100.0, 0.0, 100.0, 100.0),
        ]);
        let three = combine(BooleanOp::Union, &regions(&doc2, &["a", "b", "c"]));
        assert_eq!(three.len(), 1);
        area_is(&three, 20_000.0, 0.01);
    }

    #[test]
    fn ellipse_intersection_matches_the_circle_lens_area() {
        let mut a = rect("a", 0.0, 0.0, 10.0, 10.0);
        a.kind = "ellipse".into();
        a.x = 50.0;
        a.y = 50.0;
        a.w = 100.0;
        a.h = 100.0;
        let mut b = a.clone();
        b.id = "b".into();
        b.x = 80.0;
        let doc = document(vec![a, b]);
        let out = combine(BooleanOp::Intersect, &regions(&doc, &["a", "b"]));
        // Lens of two r=50 circles 30 apart: about 4899.
        area_is(&out, 4_899.0, 300.0);
    }

    #[test]
    fn a_rotated_rectangle_combines_by_its_turned_outline() {
        let mut a = rect("a", 50.0, 70.0, 100.0, 60.0);
        a.rotation = 45.0;
        let b = rect("b", 50.0, 50.0, 100.0, 100.0);
        let doc = document(vec![a, b]);
        let out = combine(BooleanOp::Union, &regions(&doc, &["a", "b"]));
        assert_eq!(out.len(), 1);
        // The turned corners poke out of the axis-aligned box: more than the box alone.
        let area = net_area(&out);
        assert!(area > 10_050.0 && area < 11_000.0, "area {area}");
        assert!(contains_point(&out[0], [100.0, 100.0]));
    }

    #[test]
    fn a_closed_freehand_triangle_subtracts_by_its_stroke() {
        let mut tri = Element::new("freehand", 0.0, 0.0);
        tri.id = "tri".into();
        tri.x = 0.0;
        tri.y = 0.0;
        tri.w = 100.0;
        tri.h = 100.0;
        tri.points = vec![[0.0, 0.0], [100.0, 0.0], [0.0, 100.0]];
        tri.closed = true;
        let doc = document(vec![tri, rect("cut", 0.0, 0.0, 50.0, 100.0)]);
        let region = region_of(&doc, &doc.elements[0]).unwrap();
        area_is(&[region], 5_000.0, 0.01);
        let out = combine(BooleanOp::Subtract, &regions(&doc, &["tri", "cut"]));
        area_is(&out, 1_250.0, 0.01);
    }

    #[test]
    fn normalize_orients_nested_rings_by_depth() {
        let square = |n: f64| vec![[0.0, 0.0], [n, 0.0], [n, n], [0.0, n]];
        let shifted = |n: f64, off: f64| {
            square(n)
                .into_iter()
                .map(|[x, y]| [x + off, y + off])
                .collect::<Vec<_>>()
        };
        // All three wind the same way going in; depth must flip the middle one only.
        let rings = vec![square(100.0), shifted(60.0, 20.0), shifted(20.0, 40.0)];
        let out = normalize_rings(rings);
        let signs: Vec<bool> = out.iter().map(|r| signed_area2(r) > 0.0).collect();
        assert_eq!(
            signs,
            vec![true, true, false],
            "outer +, island +, hole -: {out:?}"
        );
        // Areas confirm which is which: largest outer first, then the island, then the hole.
        let areas: Vec<f64> = out.iter().map(|r| signed_area2(r).abs()).collect();
        assert_eq!(areas, vec![20_000.0, 800.0, 7_200.0], "outer, island, hole");
    }

    fn arrow_bound_to(end: &str) -> Element {
        let mut e = Element::new("arrow", 0.0, 0.0);
        e.id = "arrow".into();
        e.x = 0.0;
        e.y = 0.0;
        e.w = 160.0;
        e.h = 100.0;
        e.points = vec![[0.0, 50.0], [160.0, 50.0]];
        e.bindings = Some(Bindings {
            start_id: None,
            end_id: Some(end.into()),
            start_anchor: None,
            end_anchor: Some(Anchor::At([0.5, 0.5])),
            ..Bindings::default()
        });
        e
    }

    #[test]
    fn apply_replaces_operands_with_one_editable_styled_result_in_place() {
        let mut a = rect("a", 0.0, 0.0, 100.0, 100.0);
        a.label = Some("Subject".into());
        a.style = Style {
            stroke: "#aa0000".into(),
            fill: "#00aa00".into(),
            stroke_width: 3.0,
            ..Style::default()
        };
        let mut b = rect("b", 50.0, 0.0, 100.0, 100.0);
        b.label = Some("Cutter".into());
        let doc = document(vec![
            rect("before", 400.0, 0.0, 20.0, 20.0),
            a,
            b,
            rect("after", 500.0, 0.0, 20.0, 20.0),
        ]);
        let out = apply_ok(&doc, &["a", "b"], BooleanOp::Union);
        let ids: Vec<&str> = out
            .document
            .elements
            .iter()
            .map(|e| e.id.as_str())
            .collect();
        assert_eq!(ids.len(), 3);
        assert_eq!(ids[0], "before");
        assert_eq!(
            ids[2], "after",
            "result sits where the first operand was: {ids:?}"
        );
        let result = &out.document.elements[1];
        assert_eq!(result.id, out.result_ids[0]);
        assert_eq!(result.kind, "freehand");
        assert!(result.closed);
        assert_eq!(result.style.stroke, "#aa0000", "subject style wins");
        assert_eq!(result.style.fill, "#00aa00");
        assert_eq!(result.style.stroke_width, 3.0);
        assert_eq!(result.label.as_deref(), Some("Subject"));
        assert_eq!(
            [result.x, result.y, result.w, result.h],
            [0.0, 0.0, 150.0, 100.0]
        );
        let index = Index::new(&out.document);
        let strokes = geometry::paths(&index, result);
        assert_eq!(strokes.len(), 1, "one ring in the saved path");
        assert_eq!(out.removed_ids, vec!["a".to_string(), "b".to_string()]);
        assert!(out.document.validate().is_ok());
    }

    #[test]
    fn apply_rebinds_a_connector_to_the_result_and_keeps_its_anchor() {
        let doc = document(vec![
            rect("a", 0.0, 0.0, 100.0, 100.0),
            rect("b", 50.0, 0.0, 100.0, 100.0),
            arrow_bound_to("b"),
        ]);
        let out = apply_ok(&doc, &["a", "b"], BooleanOp::Union);
        let arrow = out
            .document
            .elements
            .iter()
            .find(|e| e.id == "arrow")
            .unwrap();
        let bindings = arrow.bindings.as_ref().unwrap();
        assert_eq!(bindings.end_id.as_deref(), Some(out.result_ids[0].as_str()));
        assert_eq!(bindings.end_anchor, Some(Anchor::At([0.5, 0.5])));
        assert!(out.document.validate().is_ok());
    }

    #[test]
    fn apply_with_no_result_detaches_bound_connectors_in_place() {
        let doc = document(vec![
            rect("a", 0.0, 0.0, 50.0, 50.0),
            rect("b", 200.0, 0.0, 50.0, 50.0),
            arrow_bound_to("b"),
        ]);
        let out = apply_ok(&doc, &["a", "b"], BooleanOp::Intersect);
        assert!(out.result_ids.is_empty());
        let ids: HashSet<&str> = out
            .document
            .elements
            .iter()
            .map(|e| e.id.as_str())
            .collect();
        assert_eq!(ids, HashSet::from(["arrow"]));
        let arrow = &out.document.elements[0];
        let bindings = arrow.bindings.as_ref().unwrap();
        assert_eq!(bindings.end_id, None, "the end detached: {bindings:?}");
        assert!(
            arrow.points.len() >= 2,
            "the drawn route is kept: {:?}",
            arrow.points
        );
        let end = arrow.points.last().copied().unwrap();
        let world_end = [arrow.x + end[0], arrow.y + end[1]];
        assert!(
            (200.0..=250.0).contains(&world_end[0]),
            "the kept endpoint stays on b's old edge: {world_end:?}"
        );
        assert!(out.document.validate().is_ok());
    }

    #[test]
    fn result_parent_and_single_label_follow_the_subject() {
        let mut frame = rect("frame", 0.0, 0.0, 400.0, 400.0);
        frame.kind = "frame".into();
        let mut a = rect("a", 10.0, 10.0, 50.0, 50.0);
        a.parent = Some("frame".into());
        a.label = Some("Only".into());
        let mut b = rect("b", 200.0, 10.0, 50.0, 50.0);
        b.label = Some("Other".into());
        let doc = document(vec![frame, a, b]);
        let out = apply_ok(&doc, &["a", "b"], BooleanOp::Union);
        assert_eq!(
            out.result_ids.len(),
            2,
            "disjoint pieces stay separate elements"
        );
        for id in &out.result_ids {
            let e = out.document.elements.iter().find(|e| &e.id == id).unwrap();
            assert_eq!(
                e.parent.as_deref(),
                Some("frame"),
                "result keeps the subject's parent"
            );
        }
        let labelled: Vec<_> = out
            .document
            .elements
            .iter()
            .filter(|e| e.label.as_deref() == Some("Only"))
            .collect();
        assert_eq!(
            labelled.len(),
            1,
            "the subject label lands on one piece only"
        );
    }

    #[test]
    fn a_boolean_result_is_itself_an_operand() {
        let doc = document(vec![
            rect("a", 0.0, 0.0, 100.0, 100.0),
            rect("b", 30.0, 30.0, 40.0, 40.0),
        ]);
        let donut = apply_ok(&doc, &["a", "b"], BooleanOp::Subtract);
        let mut doc2 = donut.document.clone();
        doc2.elements.push(rect("plug", 30.0, 30.0, 40.0, 40.0));
        let filled = apply_ok(
            &doc2,
            &[donut.result_ids[0].as_str(), "plug"],
            BooleanOp::Union,
        );
        assert_eq!(filled.result_ids.len(), 1);
        let result = &filled.document.elements[0];
        let index = Index::new(&filled.document);
        let strokes = geometry::paths(&index, result);
        assert_eq!(strokes.len(), 1, "the hole is plugged: one ring");
        let region = region_of(&filled.document, result).unwrap();
        area_is(&[region], 10_000.0, 0.01);
    }

    #[test]
    fn apply_refuses_locked_hidden_open_and_foreign_operands_atomically() {
        let mut locked = rect("locked", 0.0, 0.0, 50.0, 50.0);
        locked.locked = true;
        let mut hidden = rect("hidden", 100.0, 0.0, 50.0, 50.0);
        hidden.hidden = true;
        let mut open = Element::new("freehand", 0.0, 0.0);
        open.id = "open".into();
        open.x = 300.0;
        open.y = 0.0;
        open.w = 50.0;
        open.h = 50.0;
        open.points = vec![[0.0, 0.0], [50.0, 50.0]];
        let mut text = Element::new("text", 0.0, 0.0);
        text.id = "words".into();
        let doc = document(vec![
            rect("a", 0.0, 0.0, 50.0, 50.0),
            locked,
            hidden,
            open,
            text,
        ]);
        let attempt = |ids: &[&str]| {
            let owned: Vec<String> = ids.iter().map(|s| s.to_string()).collect();
            let mut n = 0;
            apply(&doc, &owned, BooleanOp::Union, &mut || {
                n += 1;
                format!("bool{n}")
            })
        };
        assert!(attempt(&["a"]).unwrap_err().contains("at least two"));
        let err = attempt(&["a", "locked"]).unwrap_err();
        assert!(err.contains("locked"), "{err}");
        assert!(attempt(&["a", "hidden"]).unwrap_err().contains("hidden"));
        let err = attempt(&["a", "open"]).unwrap_err();
        assert!(err.contains("open freehand"), "{err}");
        assert!(
            attempt(&["a", "words"])
                .unwrap_err()
                .contains("not a closed shape")
        );
        assert!(
            attempt(&["a", "missing"])
                .unwrap_err()
                .contains("No element")
        );
        assert_eq!(doc.elements.len(), 5, "refusals changed nothing");
    }

    #[test]
    fn a_donut_result_is_not_hit_inside_its_hole() {
        let doc = document(vec![
            rect("a", 0.0, 0.0, 200.0, 200.0),
            rect("b", 70.0, 70.0, 60.0, 60.0),
        ]);
        let out = apply_ok(&doc, &["a", "b"], BooleanOp::Subtract);
        let index = Index::new(&out.document);
        let result = &out.document.elements[0];
        assert!(
            geometry::touches(&index, result, [20.0, 100.0], 0.0),
            "the ring material is hit"
        );
        assert!(
            !geometry::touches(&index, result, [100.0, 100.0], 0.0),
            "the hole is not hit"
        );
        assert!(
            geometry::touches(&index, result, [100.0, 2.0], 0.0),
            "the outline is hit"
        );
    }

    #[test]
    fn a_donut_exports_to_svg_with_the_hole_left_empty() {
        use crate::export::{self, Options};
        use crate::scene::{FillStyle, Viewport};
        let mut a = rect("a", 0.0, 0.0, 200.0, 200.0);
        a.style.fill = "#cc3300".into();
        a.style.fill_style = FillStyle::Solid;
        a.style.stroke = "#111111".into();
        a.style.stroke_width = 2.0;
        let doc = document(vec![a, rect("b", 70.0, 70.0, 60.0, 60.0)]);
        let out = apply_ok(&doc, &["a", "b"], BooleanOp::Subtract);
        let viewport = Viewport::default();
        let svg = export::svg(
            &out.document,
            &Options {
                viewport: &viewport,
                size: [400.0, 320.0],
                dark: false,
                paper: Some("#ffffff"),
                only: None,
                assets: &[],
                mine: None,
            },
        );
        let xml = roxmltree::Document::parse(&svg).unwrap();
        let mut filled: Vec<Vec<geometry::Point>> = Vec::new();
        for node in xml.descendants().filter(|n| n.has_tag_name("path")) {
            if node.attribute("fill") != Some("#cc3300") {
                continue;
            }
            let d = node.attribute("d").unwrap();
            for stroke in geometry::svg_path(d) {
                if stroke.len() >= 3 {
                    filled.push(stroke);
                }
            }
        }
        assert!(!filled.is_empty(), "the fill is exported: {svg}");
        for piece in &filled {
            assert!(
                !geometry::inside([100.0, 100.0], piece),
                "no filled piece covers the hole centre: {piece:?}"
            );
        }
        let total: f32 = filled
            .iter()
            .map(|piece| {
                piece
                    .iter()
                    .enumerate()
                    .map(|(i, a)| {
                        let b = piece[(i + 1) % piece.len()];
                        a[0] * b[1] - b[0] * a[1]
                    })
                    .sum::<f32>()
                    .abs()
                    / 2.0
            })
            .sum();
        let want = 40_000.0f32 - 3_600.0;
        assert!(
            (total - want).abs() / want < 0.05,
            "filled area {total} should be about {want} (pieces overlap slightly at cuts)"
        );
        assert!(
            svg.contains("#111111"),
            "the outline stroke is exported too"
        );
        // The PDF is built from the same SVG, so it converts without losing the piece.
        let pdf = crate::export::pdf::from_svg(&svg).unwrap();
        assert!(pdf.starts_with(b"%PDF"), "a PDF comes out");
        assert!(!crate::export::pdf::inflated(&pdf).is_empty());
    }

    #[test]
    fn a_result_with_more_rings_than_the_fill_budget_is_refused_unchanged() {
        // One big rectangle minus N small disjoint cutters inside it: one piece with
        // N+1 rings. At the budget (63 holes = 64 rings) it applies; past it, refused.
        let holed = |cutters: usize| {
            let mut elements = vec![rect("big", 0.0, 0.0, 900.0, 100.0)];
            let mut ids = vec!["big".to_string()];
            for i in 0..cutters {
                let id = format!("cut{i}");
                elements.push(rect(&id, 10.0 + i as f64 * 13.0, 40.0, 10.0, 10.0));
                ids.push(id);
            }
            (document(elements), ids)
        };

        let (doc, ids) = holed(MAX_RESULT_RINGS - 1);
        let mut n = 0;
        let out = apply(&doc, &ids, BooleanOp::Subtract, &mut || {
            n += 1;
            format!("bool{n}")
        })
        .expect("64 rings applies");
        assert_eq!(out.result_ids.len(), 1);
        let index = Index::new(&out.document);
        let strokes = geometry::paths(&index, &out.document.elements[0]);
        assert_eq!(strokes.len(), MAX_RESULT_RINGS);

        let (doc, ids) = holed(MAX_RESULT_RINGS);
        let before = doc.clone();
        let mut n = 0;
        let err = apply(&doc, &ids, BooleanOp::Subtract, &mut || {
            n += 1;
            format!("bool{n}")
        })
        .unwrap_err();
        assert!(err.contains("64 rings"), "{err}");
        assert!(err.contains("nothing was changed"), "{err}");
        assert_eq!(doc, before, "the refusal leaves the document untouched");
    }

    #[test]
    fn op_names_round_trip() {
        for op in BooleanOp::ALL {
            assert_eq!(BooleanOp::parse(op.name()), Some(*op));
        }
        assert_eq!(BooleanOp::parse("union "), None);
        assert_eq!(BooleanOp::Xor.label(), "XOR");
    }

    #[test]
    fn winding_handles_slanted_edges_and_contains_point() {
        // Diamond centered at (50, 50) with half-diagonals 50: vertices (50,0), (100,50), (50,100), (0,50).
        let diamond = vec![[50.0, 0.0], [100.0, 50.0], [50.0, 100.0], [0.0, 50.0]];
        assert_ne!(winding([50.0, 50.0], &diamond), 0, "center is inside");
        assert_ne!(
            winding([70.0, 50.0], &diamond),
            0,
            "right-of-center is inside"
        );
        assert_ne!(
            winding([30.0, 50.0], &diamond),
            0,
            "left-of-center is inside"
        );
        assert_eq!(
            winding([10.0, 10.0], &diamond),
            0,
            "top-left corner is outside"
        );
        assert_eq!(
            winding([90.0, 10.0], &diamond),
            0,
            "top-right corner is outside"
        );
        assert_eq!(
            winding([90.0, 90.0], &diamond),
            0,
            "bottom-right corner is outside"
        );
        assert_eq!(
            winding([10.0, 90.0], &diamond),
            0,
            "bottom-left corner is outside"
        );
    }

    #[test]
    fn xor_of_three_operands_keeps_third_when_first_two_cancel() {
        let a = vec![vec![[0.0, 0.0], [40.0, 0.0], [40.0, 40.0], [0.0, 40.0]]];
        let b = a.clone();
        let c = vec![vec![
            [100.0, 0.0],
            [140.0, 0.0],
            [140.0, 40.0],
            [100.0, 40.0],
        ]];
        let result = combine(BooleanOp::Xor, &[a, b, c]);
        assert_eq!(result.len(), 1);
        assert!((net_area(&result) - 1600.0).abs() < 1.0);
    }
}
