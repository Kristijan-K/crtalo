use crate::canvas_api::auto_layout::is_layout_box;
use crate::geometry;
use crate::render::text::visual_bounds;
use crate::scene::{Document, Element};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// How an enclosing element participates in Tidy and Auto-layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContainmentRole {
    /// A single logical node carrying inner content (standalone text, pins,
    /// marks, decorative strokes, or a small unlinked badge/icon).
    CompoundNode,

    /// A structural container holding a layoutable sub-diagram or explicit
    /// container (`frame`, `lane`, or an enclosing shape with >= 2 layout boxes,
    /// internal edges, or a nested structural container).
    StructuralContainer,
}

#[derive(Clone, Debug)]
pub struct ContainmentNode {
    #[allow(dead_code)]
    pub id: String,
    pub parent: Option<String>,
    pub parent_is_explicit: bool,
    pub children: Vec<String>,
    pub role: Option<ContainmentRole>,
}

#[derive(Clone, Debug)]
pub struct ContainmentTree {
    nodes: BTreeMap<String, ContainmentNode>,
    roots: Vec<String>,
    doc_index: HashMap<String, usize>,
}

impl ContainmentTree {
    /// Builds the full deterministic containment tree for all non-hidden, non-scene elements.
    pub fn build(doc: &Document) -> Self {
        let mut index: HashMap<&str, usize> = HashMap::with_capacity(doc.elements.len());
        for (i, e) in doc.elements.iter().enumerate() {
            index.insert(e.id.as_str(), i);
        }

        let geo_index = geometry::Index::new(doc);
        let eff_bounds: Vec<[f32; 4]> = doc
            .elements
            .iter()
            .map(|e| effective_bounds(&geo_index, e))
            .collect();

        let mut direct_edges: BTreeSet<(&str, &str)> = BTreeSet::new();
        let mut connectors: Vec<(&str, &str)> = Vec::new();
        for e in &doc.elements {
            if e.hidden || !geometry::is_connector(e) {
                continue;
            }
            if let Some(b) = &e.bindings {
                if let (Some(a), Some(c)) = (&b.start_id, &b.end_id) {
                    direct_edges.insert((a.as_str(), c.as_str()));
                    direct_edges.insert((c.as_str(), a.as_str()));
                    connectors.push((a.as_str(), c.as_str()));
                }
            }
        }

        let mut group_bounds: HashMap<&str, [f32; 4]> = HashMap::new();
        for (i, e) in doc.elements.iter().enumerate() {
            if e.hidden || e.kind == "scene" {
                continue;
            }
            if let Some(g) = &e.group {
                let b = eff_bounds[i];
                group_bounds
                    .entry(g.as_str())
                    .and_modify(|acc| {
                        acc[0] = acc[0].min(b[0]);
                        acc[1] = acc[1].min(b[1]);
                        acc[2] = acc[2].max(b[2]);
                        acc[3] = acc[3].max(b[3]);
                    })
                    .or_insert(b);
            }
        }

        let mut nodes: BTreeMap<String, ContainmentNode> = BTreeMap::new();
        let mut doc_index: HashMap<String, usize> = HashMap::new();

        for (i, e) in doc.elements.iter().enumerate() {
            if e.hidden || e.kind == "scene" {
                continue;
            }
            doc_index.insert(e.id.clone(), i);

            let (parent, parent_is_explicit) = if let Some(p) = &e.parent {
                if is_valid_explicit_parent(doc, &index, &e.id, p) {
                    (Some(p.clone()), true)
                } else {
                    (None, false)
                }
            } else if can_be_spatially_enclosed(e) {
                let inferred =
                    infer_spatial_parent(doc, &eff_bounds, &direct_edges, &group_bounds, i, e);
                (inferred, false)
            } else {
                (None, false)
            };

            nodes.insert(
                e.id.clone(),
                ContainmentNode {
                    id: e.id.clone(),
                    parent,
                    parent_is_explicit,
                    children: Vec::new(),
                    role: None,
                },
            );
        }

        let mut roots = Vec::new();
        for e in &doc.elements {
            if e.hidden || e.kind == "scene" {
                continue;
            }
            let parent = nodes.get(&e.id).and_then(|n| n.parent.clone());
            if let Some(p) = parent {
                if let Some(pnode) = nodes.get_mut(&p) {
                    pnode.children.push(e.id.clone());
                } else {
                    roots.push(e.id.clone());
                }
            } else {
                roots.push(e.id.clone());
            }
        }

        let mut tree = Self {
            nodes,
            roots,
            doc_index,
        };

        let mut visited = HashSet::new();
        let root_ids = tree.roots.clone();
        for r in root_ids {
            tree.classify_postorder(doc, &index, &connectors, &r, &mut visited);
        }

        tree
    }

    fn classify_postorder(
        &mut self,
        doc: &Document,
        index: &HashMap<&str, usize>,
        connectors: &[(&str, &str)],
        id: &str,
        visited: &mut HashSet<String>,
    ) {
        if !visited.insert(id.to_owned()) {
            return;
        }
        let children = self
            .nodes
            .get(id)
            .map(|n| n.children.clone())
            .unwrap_or_default();

        for c in &children {
            self.classify_postorder(doc, index, connectors, c, visited);
        }

        let Some(&elem_idx) = index.get(id) else {
            return;
        };
        let e = &doc.elements[elem_idx];

        let role = if matches!(e.kind.as_str(), "frame" | "lane") {
            Some(ContainmentRole::StructuralContainer)
        } else if children.is_empty() {
            None
        } else {
            let has_structural_child = children
                .iter()
                .any(|c| self.role_of(c) == Some(ContainmentRole::StructuralContainer));

            let layout_box_children = children
                .iter()
                .filter(|c| {
                    index.get(c.as_str()).is_some_and(|&ci| {
                        let ce = &doc.elements[ci];
                        is_layout_box(&ce.kind) && ce.kind != "text" && !ce.pin
                    })
                })
                .count();

            let has_internal_edge = has_internal_connector(&self.nodes, &children, connectors);

            if has_structural_child || layout_box_children >= 2 || has_internal_edge {
                Some(ContainmentRole::StructuralContainer)
            } else {
                Some(ContainmentRole::CompoundNode)
            }
        };

        if let Some(node) = self.nodes.get_mut(id) {
            node.role = role;
        }
    }

    /// Direct effective parent (explicit or spatially inferred).
    pub fn parent_of(&self, id: &str) -> Option<&str> {
        self.nodes.get(id).and_then(|n| n.parent.as_deref())
    }

    /// Whether the parent came from `Element::parent`.
    pub fn parent_is_explicit(&self, id: &str) -> bool {
        self.nodes.get(id).is_some_and(|n| n.parent_is_explicit)
    }

    /// Direct children in document order.
    pub fn children_of(&self, id: &str) -> &[String] {
        self.nodes
            .get(id)
            .map(|n| n.children.as_slice())
            .unwrap_or(&[])
    }

    /// `Some(CompoundNode)`, `Some(StructuralContainer)`, or `None` (leaf).
    pub fn role_of(&self, id: &str) -> Option<ContainmentRole> {
        self.nodes.get(id).and_then(|n| n.role)
    }

    pub fn is_structural_container(&self, id: &str) -> bool {
        self.role_of(id) == Some(ContainmentRole::StructuralContainer)
    }

    pub fn is_compound_node(&self, id: &str) -> bool {
        self.role_of(id) == Some(ContainmentRole::CompoundNode)
    }

    /// Nearest ancestor whose role is `StructuralContainer` (returns `None` at top level).
    pub fn structural_parent_of(&self, id: &str) -> Option<&str> {
        let mut seen = HashSet::new();
        let mut cur = self.parent_of(id);
        while let Some(p) = cur {
            if !seen.insert(p) {
                break;
            }
            if self.is_structural_container(p) {
                return Some(p);
            }
            cur = self.parent_of(p);
        }
        None
    }

    /// Walks upward while the parent's role is `CompoundNode`, stopping at the
    /// outermost `CompoundNode` (never crosses into a `StructuralContainer`).
    pub fn effective_unit_root<'a>(&'a self, id: &'a str) -> &'a str {
        let mut seen = HashSet::new();
        let mut cur = id;
        while let Some(p) = self.parent_of(cur) {
            if !seen.insert(p) {
                break;
            }
            if self.role_of(p) == Some(ContainmentRole::CompoundNode) {
                cur = p;
            } else {
                break;
            }
        }
        cur
    }

    /// All descendants of a `CompoundNode` (recursively through nested compound
    /// children, never entering a `StructuralContainer`), in document order.
    pub fn compound_descendants(&self, id: &str) -> Vec<String> {
        if !self.is_compound_node(id) {
            return Vec::new();
        }
        let mut out = Vec::new();
        let mut stack: Vec<&str> = self.children_of(id).iter().map(String::as_str).collect();
        let mut seen = HashSet::new();
        seen.insert(id);
        while let Some(c) = stack.pop() {
            if !seen.insert(c) || self.is_structural_container(c) {
                continue;
            }
            out.push(c.to_owned());
            for gc in self.children_of(c) {
                stack.push(gc.as_str());
            }
        }
        out.sort_by_key(|k| self.doc_index.get(k).copied().unwrap_or(usize::MAX));
        out
    }

    /// All descendants recursively in document order.
    pub fn all_descendants(&self, id: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut stack: Vec<&str> = self.children_of(id).iter().map(String::as_str).collect();
        let mut seen = HashSet::new();
        seen.insert(id);
        while let Some(c) = stack.pop() {
            if !seen.insert(c) {
                continue;
            }
            out.push(c.to_owned());
            for gc in self.children_of(c) {
                stack.push(gc.as_str());
            }
        }
        out.sort_by_key(|k| self.doc_index.get(k).copied().unwrap_or(usize::MAX));
        out
    }

    /// Ancestor chain `[parent, grandparent, ...]` (cycle-safe).
    pub fn ancestors(&self, id: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        seen.insert(id);
        let mut cur = self.parent_of(id);
        while let Some(p) = cur {
            if !seen.insert(p) {
                break;
            }
            out.push(p.to_owned());
            cur = self.parent_of(p);
        }
        out
    }

    /// Returns trimmed `e.label` if non-empty; otherwise, for a `CompoundNode`,
    /// returns the trimmed label of its first `"text"` compound child in document order.
    pub fn display_label(&self, doc: &Document, id: &str) -> Option<String> {
        let elem = doc.elements.iter().find(|e| e.id == id)?;
        if let Some(label) = &elem.label {
            let trimmed = label.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_owned());
            }
        }
        if self.is_compound_node(id) {
            for desc_id in self.compound_descendants(id) {
                if let Some(&idx) = self.doc_index.get(&desc_id) {
                    let child = &doc.elements[idx];
                    if child.kind == "text" {
                        if let Some(label) = &child.label {
                            let trimmed = label.trim();
                            if !trimmed.is_empty() {
                                return Some(trimmed.to_owned());
                            }
                        }
                    }
                }
            }
        }
        None
    }

    /// Looks for a single direct `"text"` child `t` (with no connectors bound to it)
    /// whose visual bottom lies above the top of all non-text layout children in `container_id`.
    /// Applies when `container_id` is a `StructuralContainer` with `kind != "lane"`.
    pub fn container_header_text(&self, doc: &Document, container_id: &str) -> Option<String> {
        if !self.is_structural_container(container_id) {
            return None;
        }
        let &c_idx = self.doc_index.get(container_id)?;
        let container = &doc.elements[c_idx];
        if container.kind == "lane" {
            return None;
        }

        let children = self.children_of(container_id);
        let geo_index = geometry::Index::new(doc);

        let mut min_box_top = f32::INFINITY;
        let mut has_non_text_box = false;
        for cid in children {
            let Some(&idx) = self.doc_index.get(cid) else {
                continue;
            };
            let ce = &doc.elements[idx];
            if (is_layout_box(&ce.kind) && ce.kind != "text" && !ce.pin)
                || self.is_structural_container(&ce.id)
            {
                let b = effective_bounds(&geo_index, ce);
                min_box_top = min_box_top.min(b[1]);
                has_non_text_box = true;
            }
        }
        if !has_non_text_box {
            return None;
        }

        let mut bound_ids: HashSet<&str> = HashSet::new();
        for e in &doc.elements {
            if e.hidden || !geometry::is_connector(e) {
                continue;
            }
            if let Some(b) = &e.bindings {
                if let Some(s) = &b.start_id {
                    bound_ids.insert(s.as_str());
                }
                if let Some(end) = &b.end_id {
                    bound_ids.insert(end.as_str());
                }
            }
        }

        let mut header_candidates: Vec<&str> = Vec::new();
        for cid in children {
            let Some(&idx) = self.doc_index.get(cid) else {
                continue;
            };
            let ce = &doc.elements[idx];
            if ce.kind == "text" && !bound_ids.contains(ce.id.as_str()) {
                let vb = visual_bounds(ce);
                if vb[3] <= min_box_top + 4.0 {
                    header_candidates.push(ce.id.as_str());
                }
            }
        }

        if header_candidates.len() == 1 {
            Some(header_candidates[0].to_owned())
        } else {
            None
        }
    }
}

fn effective_bounds(geo_index: &geometry::Index<'_>, e: &Element) -> [f32; 4] {
    if e.kind == "text" {
        visual_bounds(e)
    } else if e.rotation == 0.0 && !geometry::is_connector(e) && e.kind != "freehand" {
        [e.x, e.y, e.x + e.w, e.y + e.h]
    } else {
        geometry::bounds(geo_index, e)
    }
}

fn is_valid_explicit_parent(
    doc: &Document,
    index: &HashMap<&str, usize>,
    elem_id: &str,
    parent_id: &str,
) -> bool {
    if elem_id == parent_id {
        return false;
    }
    let Some(&p_idx) = index.get(parent_id) else {
        return false;
    };
    let p_elem = &doc.elements[p_idx];
    if p_elem.hidden || p_elem.kind == "scene" {
        return false;
    }
    let mut seen = HashSet::new();
    seen.insert(elem_id);
    let mut cur = Some(parent_id);
    while let Some(c) = cur {
        if !seen.insert(c) {
            return false;
        }
        cur = index
            .get(c)
            .and_then(|&ci| doc.elements[ci].parent.as_deref());
    }
    true
}

fn can_enclose(e: &Element) -> bool {
    !e.hidden
        && e.rotation == 0.0
        && e.w > 1.0
        && e.h > 1.0
        && matches!(
            e.kind.as_str(),
            "frame"
                | "lane"
                | "rect"
                | "ellipse"
                | "diamond"
                | "sticky"
                | "ui_card"
                | "ui_modal"
                | "ui_navbar"
        )
}

fn can_be_spatially_enclosed(e: &Element) -> bool {
    if e.hidden || matches!(e.kind.as_str(), "scene" | "lane") {
        return false;
    }
    if geometry::is_connector(e) {
        return e
            .bindings
            .as_ref()
            .is_none_or(|b| b.start_id.is_none() && b.end_id.is_none());
    }
    true
}

fn point_in_shape(outer: &Element, p: [f32; 2]) -> bool {
    match outer.kind.as_str() {
        "ellipse" => {
            let rx = outer.w / 2.0;
            let ry = outer.h / 2.0;
            if rx <= 0.0 || ry <= 0.0 {
                return false;
            }
            let cx = outer.x + rx;
            let cy = outer.y + ry;
            let dx = (p[0] - cx) / rx;
            let dy = (p[1] - cy) / ry;
            dx * dx + dy * dy <= 1.001
        }
        "diamond" => {
            let rx = outer.w / 2.0;
            let ry = outer.h / 2.0;
            if rx <= 0.0 || ry <= 0.0 {
                return false;
            }
            let cx = outer.x + rx;
            let cy = outer.y + ry;
            (p[0] - cx).abs() / rx + (p[1] - cy).abs() / ry <= 1.001
        }
        _ => {
            p[0] >= outer.x
                && p[0] <= outer.x + outer.w
                && p[1] >= outer.y
                && p[1] <= outer.y + outer.h
        }
    }
}

fn intersection_area(a: [f32; 4], b: [f32; 4]) -> f32 {
    let w = (a[2].min(b[2]) - a[0].max(b[0])).max(0.0);
    let h = (a[3].min(b[3]) - a[1].max(b[1])).max(0.0);
    w * h
}

fn infer_spatial_parent(
    doc: &Document,
    eff_bounds: &[[f32; 4]],
    direct_edges: &BTreeSet<(&str, &str)>,
    group_bounds: &HashMap<&str, [f32; 4]>,
    elem_idx: usize,
    e: &Element,
) -> Option<String> {
    let ir = eff_bounds[elem_idx];
    let iw = (ir[2] - ir[0]).max(0.0);
    let ih = (ir[3] - ir[1]).max(0.0);
    let iarea = iw * ih;
    let ic = [(ir[0] + ir[2]) / 2.0, (ir[1] + ir[3]) / 2.0];

    let mut best: Option<(u32, u8, Reverse<usize>, String)> = None;

    for (j, outer) in doc.elements.iter().enumerate() {
        if !can_enclose(outer) || outer.id == e.id {
            continue;
        }
        if direct_edges.contains(&(outer.id.as_str(), e.id.as_str())) {
            continue;
        }

        let is_frame_or_lane = matches!(outer.kind.as_str(), "frame" | "lane");
        if let Some(g) = &e.group {
            if outer.group.as_deref() != Some(g.as_str()) && !is_frame_or_lane {
                if let Some(&gb) = group_bounds.get(g.as_str()) {
                    let gc = [(gb[0] + gb[2]) / 2.0, (gb[1] + gb[3]) / 2.0];
                    let garea = (gb[2] - gb[0]).max(0.0) * (gb[3] - gb[1]).max(0.0);
                    let or = [outer.x, outer.y, outer.x + outer.w, outer.y + outer.h];
                    let oarea = outer.w * outer.h;
                    let goverlap = intersection_area(or, gb);
                    if !point_in_shape(outer, gc)
                        || oarea < garea * 1.10
                        || (garea >= 1.0 && goverlap < garea * 0.85)
                    {
                        continue;
                    }
                }
            }
        }

        if !point_in_shape(outer, ic) {
            continue;
        }

        let or = [outer.x, outer.y, outer.x + outer.w, outer.y + outer.h];
        let oarea = outer.w * outer.h;
        let overlap = intersection_area(or, ir);

        let matches_thresholds = if e.kind == "text" {
            outer.w >= iw * 0.85 && outer.h >= ih * 0.85 && (iarea < 1.0 || overlap >= iarea * 0.75)
        } else if is_frame_or_lane {
            oarea > iarea * 1.05 && (iarea < 1.0 || overlap >= iarea * 0.50)
        } else if e.kind == "freehand" || e.pin || geometry::is_connector(e) {
            oarea >= iarea * 1.10 && (iarea < 1.0 || overlap >= iarea * 0.75)
        } else {
            oarea >= iarea * 1.50 && overlap >= iarea * 0.85
        };

        if !matches_thresholds {
            continue;
        }

        let kind_rank: u8 = if is_frame_or_lane { 0 } else { 1 };
        let key = (oarea.to_bits(), kind_rank, Reverse(j));
        if best.as_ref().is_none_or(|b| key < (b.0, b.1, b.2)) {
            best = Some((key.0, key.1, key.2, outer.id.clone()));
        }
    }

    best.map(|b| b.3)
}

fn has_internal_connector(
    nodes: &BTreeMap<String, ContainmentNode>,
    children: &[String],
    connectors: &[(&str, &str)],
) -> bool {
    if children.len() < 2 || connectors.is_empty() {
        return false;
    }
    let mut subtree_owner: HashMap<&str, usize> = HashMap::new();
    for (ci, child_id) in children.iter().enumerate() {
        let mut stack = vec![child_id.as_str()];
        let mut seen = HashSet::new();
        while let Some(cur) = stack.pop() {
            if !seen.insert(cur) {
                continue;
            }
            subtree_owner.insert(cur, ci);
            if let Some(node) = nodes.get(cur) {
                for gc in &node.children {
                    stack.push(gc.as_str());
                }
            }
        }
    }

    connectors.iter().any(|&(a, b)| {
        matches!(
            (subtree_owner.get(a), subtree_owner.get(b)),
            (Some(oa), Some(ob)) if oa != ob
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{Bindings, Document, Element};

    fn elem(id: &str, kind: &str, x: f32, y: f32, w: f32, h: f32) -> Element {
        Element {
            id: id.into(),
            kind: kind.into(),
            x,
            y,
            w,
            h,
            ..Default::default()
        }
    }

    fn text_elem(id: &str, label: &str, x: f32, y: f32, w: f32, h: f32) -> Element {
        let mut e = elem(id, "text", x, y, w, h);
        e.label = Some(label.into());
        e
    }

    fn bound_arrow(id: &str, from: &str, to: &str) -> Element {
        let mut e = elem(id, "arrow", 0.0, 0.0, 10.0, 10.0);
        e.bindings = Some(Bindings {
            start_id: Some(from.into()),
            end_id: Some(to.into()),
            ..Default::default()
        });
        e
    }

    #[test]
    fn overhanging_text_in_rect_is_compound_node_with_display_label() {
        let doc = Document {
            elements: vec![
                elem("r1", "rect", 100.0, 100.0, 140.0, 70.0),
                // Default 160x36 text box overhanging r1 on left & right, centered on (170, 135)
                text_elem("t1", "A", 90.0, 117.0, 160.0, 36.0),
            ],
            ..Document::default()
        };

        let tree = ContainmentTree::build(&doc);
        assert_eq!(tree.parent_of("t1"), Some("r1"));
        assert!(!tree.parent_is_explicit("t1"));
        assert_eq!(tree.role_of("r1"), Some(ContainmentRole::CompoundNode));
        assert_eq!(tree.role_of("t1"), None);
        assert_eq!(tree.effective_unit_root("t1"), "r1");
        assert_eq!(tree.display_label(&doc, "r1").as_deref(), Some("A"));
        assert_eq!(tree.compound_descendants("r1"), vec!["t1"]);
    }

    #[test]
    fn ellipse_and_diamond_point_in_shape_rejects_corner_text() {
        let doc = Document {
            elements: vec![
                // Ellipse at (0,0)..(200,200), center (100,100), rx=100, ry=100
                elem("el", "ellipse", 0.0, 0.0, 200.0, 200.0),
                // Text near top-left corner (10,10) -> dx=-0.9, dy=-0.9 => 0.81+0.81=1.62 > 1.001
                text_elem("t_el_out", "X", 2.0, 2.0, 16.0, 16.0),
                // Text near center (100,100)
                text_elem("t_el_in", "In", 90.0, 90.0, 20.0, 20.0),
                // Diamond at (300,0)..(500,200), center (400,100), rx=100, ry=100
                elem("di", "diamond", 300.0, 0.0, 200.0, 200.0),
                // Text near top-left corner (315,15) -> |dx|=0.85, |dy|=0.85 => 1.7 > 1.001
                text_elem("t_di_out", "Y", 307.0, 7.0, 16.0, 16.0),
                text_elem("t_di_in", "Yes", 385.0, 90.0, 30.0, 20.0),
            ],
            ..Document::default()
        };

        let tree = ContainmentTree::build(&doc);
        assert_eq!(tree.parent_of("t_el_out"), None);
        assert_eq!(tree.parent_of("t_el_in"), Some("el"));
        assert_eq!(tree.parent_of("t_di_out"), None);
        assert_eq!(tree.parent_of("t_di_in"), Some("di"));
    }

    #[test]
    fn same_size_overlapping_boxes_do_not_swallow_each_other() {
        let doc = Document {
            elements: vec![
                elem("b1", "rect", 0.0, 0.0, 120.0, 80.0),
                elem("b2", "rect", 20.0, 10.0, 120.0, 80.0),
            ],
            ..Document::default()
        };

        let tree = ContainmentTree::build(&doc);
        assert_eq!(tree.parent_of("b1"), None);
        assert_eq!(tree.parent_of("b2"), None);
        assert_eq!(tree.role_of("b1"), None);
        assert_eq!(tree.role_of("b2"), None);
    }

    #[test]
    fn overlapping_boxes_connected_by_arrow_do_not_swallow() {
        let doc = Document {
            elements: vec![
                elem("big", "rect", 0.0, 0.0, 300.0, 300.0),
                elem("small", "rect", 50.0, 50.0, 80.0, 60.0),
                bound_arrow("a1", "big", "small"),
            ],
            ..Document::default()
        };

        let tree = ContainmentTree::build(&doc);
        assert_eq!(tree.parent_of("small"), None);
        assert_eq!(tree.parent_of("big"), None);
    }

    #[test]
    fn big_rect_with_header_text_and_connected_boxes_is_structural_container() {
        let doc = Document {
            elements: vec![
                elem("vpc", "rect", 0.0, 0.0, 400.0, 300.0),
                text_elem("vpc_hdr", "VPC", 16.0, 12.0, 80.0, 24.0),
                elem("api", "rect", 40.0, 80.0, 120.0, 60.0),
                elem("db", "rect", 220.0, 80.0, 120.0, 60.0),
                bound_arrow("e1", "api", "db"),
            ],
            ..Document::default()
        };

        let tree = ContainmentTree::build(&doc);
        assert_eq!(
            tree.role_of("vpc"),
            Some(ContainmentRole::StructuralContainer)
        );
        assert_eq!(tree.parent_of("vpc_hdr"), Some("vpc"));
        assert_eq!(tree.parent_of("api"), Some("vpc"));
        assert_eq!(tree.parent_of("db"), Some("vpc"));
        assert_eq!(
            tree.container_header_text(&doc, "vpc").as_deref(),
            Some("vpc_hdr")
        );
        assert_eq!(tree.structural_parent_of("api"), Some("vpc"));
    }

    #[test]
    fn nested_frame_rect_text_three_levels() {
        let doc = Document {
            elements: vec![
                elem("f1", "frame", 0.0, 0.0, 500.0, 400.0),
                elem("r1", "rect", 50.0, 50.0, 140.0, 70.0),
                text_elem("t1", "Node", 80.0, 70.0, 80.0, 30.0),
            ],
            ..Document::default()
        };

        let tree = ContainmentTree::build(&doc);
        assert_eq!(tree.parent_of("r1"), Some("f1"));
        assert_eq!(tree.parent_of("t1"), Some("r1"));
        assert_eq!(
            tree.role_of("f1"),
            Some(ContainmentRole::StructuralContainer)
        );
        assert_eq!(tree.role_of("r1"), Some(ContainmentRole::CompoundNode));
        assert_eq!(tree.effective_unit_root("t1"), "r1");
        assert_eq!(tree.structural_parent_of("t1"), Some("f1"));
        assert_eq!(tree.ancestors("t1"), vec!["r1", "f1"]);
        assert_eq!(tree.all_descendants("f1"), vec!["r1", "t1"]);
    }

    #[test]
    fn explicit_parent_precedence_and_image_with_pins() {
        let mut pin1 = elem("p1", "rect", 20.0, 20.0, 24.0, 24.0);
        pin1.pin = true;
        pin1.parent = Some("img1".into());

        let mut note = text_elem("n1", "Callout", 300.0, 300.0, 80.0, 24.0);
        note.parent = Some("img1".into());

        let doc = Document {
            elements: vec![elem("img1", "image", 0.0, 0.0, 200.0, 150.0), pin1, note],
            ..Document::default()
        };

        let tree = ContainmentTree::build(&doc);
        assert_eq!(tree.parent_of("p1"), Some("img1"));
        assert!(tree.parent_is_explicit("p1"));
        assert_eq!(tree.parent_of("n1"), Some("img1"));
        assert!(tree.parent_is_explicit("n1"));
        assert_eq!(tree.role_of("img1"), Some(ContainmentRole::CompoundNode));
        assert_eq!(tree.compound_descendants("img1"), vec!["p1", "n1"]);
    }

    #[test]
    fn unbound_decorative_line_inside_card_vs_bound_arrow() {
        let mut div_line = elem("div", "line", 20.0, 50.0, 160.0, 2.0);
        div_line.points = vec![[0.0, 0.0], [160.0, 0.0]];

        let mut bound = elem("arr", "arrow", 20.0, 80.0, 100.0, 2.0);
        bound.points = vec![[0.0, 0.0], [100.0, 0.0]];
        bound.bindings = Some(Bindings {
            start_id: Some("a".into()),
            end_id: None,
            ..Default::default()
        });

        let doc = Document {
            elements: vec![
                elem("card", "rect", 0.0, 0.0, 200.0, 150.0),
                elem("a", "rect", 10.0, 70.0, 30.0, 20.0),
                div_line,
                bound,
            ],
            ..Document::default()
        };

        let tree = ContainmentTree::build(&doc);
        assert_eq!(tree.parent_of("div"), Some("card"));
        assert_eq!(tree.parent_of("arr"), None);
    }

    #[test]
    fn group_boundary_guard_prevents_splitting_group_across_plain_rect() {
        let mut g1 = elem("g1", "rect", 20.0, 20.0, 60.0, 40.0);
        g1.group = Some("grp".into());
        let mut g2 = elem("g2", "rect", 150.0, 20.0, 60.0, 40.0);
        g2.group = Some("grp".into());

        let doc = Document {
            elements: vec![
                // Outer rect encloses g1 (20..80) but NOT g2 (150..210)
                elem("outer", "rect", 0.0, 0.0, 120.0, 120.0),
                g1,
                g2,
            ],
            ..Document::default()
        };

        let tree = ContainmentTree::build(&doc);
        assert_eq!(tree.parent_of("g1"), None);
        assert_eq!(tree.parent_of("g2"), None);
    }
}
