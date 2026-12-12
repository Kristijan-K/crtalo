//! Deterministic Tidy: the engine behind the editor's Region Tidy and the MCP `tidy` tool.
//!
//! It needs no model: snapping, alignment, spacing and straightening are plain geometry, so the
//! same document and ids give the same result wherever it is called. This is deliberately not the
//! AI Tidy: that can redraw a sketch or change what a drawing says; this only regularises what is
//! already there and never moves anything outside its ids.
use super::args::{Object, Problems};
use super::draw::receipt;
use super::{Draft, Host, Outcome, ToolResult, review};
use crate::geometry;
use crate::scene::{Document, Element};
use serde_json::{Value, json};
use std::collections::HashSet;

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
            let b = geometry::bounds(&index, e);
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
    let grid = document.meta.grid_size.max(4.0);
    let tolerance = grid * 1.5;
    let wanted: HashSet<&str> = ids.iter().map(String::as_str).collect();
    let mut next = document.clone();
    let movable =
        |e: &Element| wanted.contains(e.id.as_str()) && !e.locked && !e.hidden && e.rotation == 0.0;

    // 1. Grid.
    for e in next
        .elements
        .iter_mut()
        .filter(|e| movable(e) && is_box(&e.kind))
    {
        e.w = ((e.w / grid).round() * grid).max(grid);
        e.h = ((e.h / grid).round() * grid).max(grid);
        e.x = (e.x / grid).round() * grid;
        e.y = (e.y / grid).round() * grid;
    }

    // 2 and 3. Rows, then columns. Each axis is independent of the other.
    for horizontal in [true, false] {
        let members: Vec<usize> = next
            .elements
            .iter()
            .enumerate()
            .filter(|(_, e)| movable(e) && is_box(&e.kind))
            .map(|(i, _)| i)
            .collect();
        for cluster in clusters(&next, &members, horizontal, tolerance) {
            if cluster.len() < 2 {
                continue;
            }
            align(&mut next, &cluster, horizontal);
            if cluster.len() >= 3 {
                space(&mut next, &cluster, horizontal, grid);
            }
        }
    }

    // 4. Loose connectors.
    for e in next
        .elements
        .iter_mut()
        .filter(|e| movable(e) && matches!(e.kind.as_str(), "line" | "arrow"))
    {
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
}
