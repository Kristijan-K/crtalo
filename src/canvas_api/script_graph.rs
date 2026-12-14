//! `canvas.graph()` and `canvas.texts()`: the drawing's structure and its text, read from the draft
//! (docs/next/script-workspaces.md section 5). Both change nothing.

use super::Draft;
use super::geometry;
use super::script_spec::element_text;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};

// --- structure and text --------------------------------------------------------------------------

/// `canvas.graph()`: the diagram as nodes and bound connectors. Open connectors (not bound at both
/// ends) and broken ones (bound to a missing element) are listed apart. Cycles are the strongly
/// connected groups with a loop; components are the groups joined by any connector.
pub(super) fn graph(draft: &Draft) -> Value {
    let mut nodes: Vec<&crate::scene::Element> = Vec::new();
    let mut connectors: Vec<&crate::scene::Element> = Vec::new();
    for e in &draft.document.elements {
        match e.kind.as_str() {
            "scene" => {}
            "arrow" | "line" => connectors.push(e),
            _ => nodes.push(e),
        }
    }
    let at: HashMap<&str, usize> = nodes
        .iter()
        .enumerate()
        .map(|(i, e)| (e.id.as_str(), i))
        .collect();
    let mut edges = Vec::new();
    let mut open = Vec::new();
    let mut broken = Vec::new();
    let mut adjacency: Vec<Vec<usize>> = vec![Vec::new(); nodes.len()];
    let mut incident = vec![0usize; nodes.len()];
    let mut parent: Vec<usize> = (0..nodes.len()).collect();
    for connector in connectors {
        let ends = connector
            .bindings
            .as_ref()
            .and_then(|b| Some((b.start_id.as_deref()?, b.end_id.as_deref()?)));
        let Some((from, to)) = ends else {
            open.push(connector.id.clone());
            continue;
        };
        match (at.get(from), at.get(to)) {
            (Some(&a), Some(&b)) => {
                edges.push(json!({"id": connector.id, "from": from, "to": to}));
                adjacency[a].push(b);
                incident[a] += 1;
                incident[b] += 1;
                let (ra, rb) = (root(&mut parent, a), root(&mut parent, b));
                parent[ra] = rb;
            }
            _ => broken.push(json!({"id": connector.id, "from": from, "to": to})),
        }
    }
    let orphans: Vec<&str> = nodes
        .iter()
        .enumerate()
        .filter(|(i, _)| incident[*i] == 0)
        .map(|(_, e)| e.id.as_str())
        .collect();
    let mut groups: BTreeMap<usize, Vec<&str>> = BTreeMap::new();
    for (i, e) in nodes.iter().enumerate() {
        let r = root(&mut parent, i);
        groups.entry(r).or_default().push(e.id.as_str());
    }
    let cycles: Vec<Vec<&str>> = strongly_connected(&adjacency)
        .into_iter()
        .filter(|group| group.len() > 1 || adjacency[group[0]].contains(&group[0]))
        .map(|mut group| {
            group.sort_unstable();
            group.into_iter().map(|i| nodes[i].id.as_str()).collect()
        })
        .collect();
    json!({
        "nodes": nodes.iter().map(|e| json!({"id": e.id, "kind": e.kind, "label": e.label})).collect::<Vec<_>>(),
        "edges": edges,
        "open": open,
        "broken": broken,
        "orphans": orphans,
        "cycles": cycles,
        "components": groups.into_values().collect::<Vec<_>>(),
    })
}

/// The union-find root of a node.
fn root(parent: &mut [usize], mut node: usize) -> usize {
    while parent[node] != node {
        parent[node] = parent[parent[node]];
        node = parent[node];
    }
    node
}

/// Tarjan's strongly connected components, iterative so a long chain cannot exhaust the stack.
pub(super) fn strongly_connected(adjacency: &[Vec<usize>]) -> Vec<Vec<usize>> {
    let n = adjacency.len();
    let unvisited = usize::MAX;
    let mut index = vec![unvisited; n];
    let mut low = vec![0usize; n];
    let mut on_stack = vec![false; n];
    let mut stack: Vec<usize> = Vec::new();
    let mut out: Vec<Vec<usize>> = Vec::new();
    let mut counter = 0usize;
    for root in 0..n {
        if index[root] != unvisited {
            continue;
        }
        // Each frame: a node and how many of its edges are followed.
        let mut work: Vec<(usize, usize)> = vec![(root, 0)];
        index[root] = counter;
        low[root] = counter;
        counter += 1;
        stack.push(root);
        on_stack[root] = true;
        while let Some(frame) = work.last_mut() {
            let v = frame.0;
            if frame.1 < adjacency[v].len() {
                let w = adjacency[v][frame.1];
                frame.1 += 1;
                if index[w] == unvisited {
                    index[w] = counter;
                    low[w] = counter;
                    counter += 1;
                    stack.push(w);
                    on_stack[w] = true;
                    work.push((w, 0));
                } else if on_stack[w] {
                    low[v] = low[v].min(index[w]);
                }
            } else {
                work.pop();
                if let Some(parent) = work.last() {
                    let p = parent.0;
                    low[p] = low[p].min(low[v]);
                }
                if low[v] == index[v] {
                    let mut component = Vec::new();
                    while let Some(w) = stack.pop() {
                        on_stack[w] = false;
                        component.push(w);
                        if w == v {
                            break;
                        }
                    }
                    out.push(component);
                }
            }
        }
    }
    out
}

/// `canvas.texts()`: every label and text with its element id, kind and box.
pub(super) fn texts(draft: &Draft) -> Value {
    let index = crate::geometry::Index::new(&draft.document);
    let mut out = Vec::new();
    for e in &draft.document.elements {
        let Some(text) = element_text(e) else {
            continue;
        };
        let bounds = draft.bounds_with(&index, e);
        out.push(json!({
            "id": e.id,
            "kind": e.kind,
            "text": text,
            "box": geometry::report(bounds),
        }));
    }
    Value::Array(out)
}
