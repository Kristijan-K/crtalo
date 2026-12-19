//! Central automatic smart-grid recompute after document edits.
//!
//! Smart-grid routing is opted into per connector (`scene::Style::smart_grid`). Whenever an
//! edit to a document could affect a smart connector's route (moving or resizing nodes,
//! creating or editing connectors, style changes, ERD field updates, ...), the central edit
//! paths recompute the smart routes before the edit becomes current. That keeps the automatic
//! work inside the edit's own undo step or revision, lets scoped edits update only connectors
//! their scope allows, and leaves drawings with no smart-grid connectors paying just one
//! allocation-free scan (`enabled`).
use super::Scope;
use super::geometry;
use crate::claims::Claims;
use crate::scene::{Document, Element, Patch, Store};
use std::collections::{HashMap, HashSet};

/// Whether `e` is a connector that opted into smart-grid routing.
pub fn is_smart_connector(e: &Element) -> bool {
    matches!(e.kind.as_str(), "line" | "arrow") && e.style.smart_grid
}

/// Whether the document contains any smart-grid connector.
///
/// This is the cheap guard every edit path checks before allocating a snapshot or running the
/// router: legacy drawings without smart connectors only pay this linear scan and are left
/// byte-for-byte untouched.
pub fn enabled(document: &Document) -> bool {
    document.elements.iter().any(is_smart_connector)
}

#[cfg(test)]
thread_local! {
    static ROUTER_CALLS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn reset_router_calls() {
    ROUTER_CALLS.with(|calls| calls.set(0));
}

#[cfg(test)]
pub(crate) fn router_calls() -> u32 {
    ROUTER_CALLS.with(|calls| calls.get())
}

fn route(document: &mut Document) {
    #[cfg(test)]
    ROUTER_CALLS.with(|calls| calls.set(calls.get() + 1));
    super::auto_layout::reroute_smart(document);
}

/// Recomputes smart-grid routing for a whole-document edit. Cheap and allocation-free when no
/// connector has `smart_grid` on. The router is idempotent, so running it again for an edit
/// that does not move anything is harmless.
pub fn recompute(document: &mut Document) {
    if !enabled(document) {
        return;
    }
    route(document);
}

/// Recomputes smart-grid routing for `document`, keeping a routed element only when `allow`
/// accepts the change. `allow` receives the element before the route, the element after it,
/// and the document after routing (for bounds that depend on other elements).
///
/// Only the router's in-place rerouting of existing connectors is kept; an unexpected
/// structural change is discarded. Returns whether the document changed.
pub fn recompute_filtered(
    document: &mut Document,
    allow: impl Fn(&Element, &Element, &Document) -> bool,
) -> bool {
    if !enabled(document) {
        return false;
    }
    let before = document.elements.clone();
    route(document);
    let same_structure = document.elements.len() == before.len()
        && document
            .elements
            .iter()
            .zip(&before)
            .all(|(after, old)| after.id == old.id);
    if !same_structure {
        document.elements = before;
        return false;
    }
    let mut restore: Vec<usize> = Vec::new();
    for (index, (old, new)) in before.iter().zip(&document.elements).enumerate() {
        if old != new && !allow(old, new, document) {
            restore.push(index);
        }
    }
    for index in restore {
        document.elements[index] = before[index].clone();
    }
    document.elements != before
}

/// Automatic recompute for a draft tool call. The draft's scope decides which existing elements
/// may change, whether new elements are allowed, and whether the recomputed connector stays
/// inside the run's region. Elements locked before the call are left alone (so an unlock-only
/// edit stays a pure unlock), matching the commit-time lock rules.
pub fn recompute_for_draft_edit(
    document: &mut Document,
    base: &Document,
    current: &Document,
    scope: &Scope,
) {
    if !enabled(document) {
        return;
    }
    let base_ids: HashSet<&str> = base.elements.iter().map(|e| e.id.as_str()).collect();
    let locked_before: HashSet<&str> = current
        .elements
        .iter()
        .filter(|e| e.locked)
        .map(|e| e.id.as_str())
        .collect();
    let region_index = scope.region.map(|_| crate::geometry::Index::new(base));
    recompute_filtered(document, |old, new, _document| {
        if old.locked || new.locked || locked_before.contains(new.id.as_str()) {
            return false;
        }
        if base_ids.contains(new.id.as_str()) {
            if !scope.may_edit(&new.id) {
                return false;
            }
        } else if !scope.add {
            return false;
        }
        if let Some(index) = &region_index {
            let bounds = geometry::element_bounds_with(index, new);
            if !scope.allows_bounds(bounds) {
                return false;
            }
        }
        true
    });
}

/// Automatic recompute for a patch applied through `Scope::commit_rebased`. Rebased edits may
/// carry a scope narrower than the whole drawing; only connectors the scope covers and whose
/// resulting bounds stay inside the scope region keep their recomputed route.
pub fn recompute_for_scope_commit(document: &mut Document, base: &Document, scope: &Scope) {
    if !enabled(document) {
        return;
    }
    let base_ids: HashSet<&str> = base.elements.iter().map(|e| e.id.as_str()).collect();
    recompute_filtered(document, |old, new, after| {
        if old.locked || new.locked {
            return false;
        }
        if base_ids.contains(new.id.as_str()) {
            if !scope.may_edit(&new.id) {
                return false;
            }
        } else if !scope.add {
            return false;
        }
        if scope.region.is_some() {
            let bounds = geometry::element_bounds(after, new);
            if !scope.allows_bounds(bounds) {
                return false;
            }
        }
        true
    });
}

/// Automatic recompute for an editor commit. Claims and workspace leases keep their owned
/// elements, their connector bindings and anything whose recomputed bounds touch their
/// footprint untouched, so the person's edit cannot silently move work an AI job, lease or
/// merge review owns.
pub fn recompute_for_claims(document: &mut Document, claims: &Claims) {
    if !enabled(document) {
        return;
    }
    if claims.iter().next().is_none() {
        recompute(document);
        return;
    }
    recompute_filtered(document, |old, new, after| {
        if old.locked || new.locked {
            return false;
        }
        let id = new.id.clone();
        if claims.blocking_ids(std::slice::from_ref(&id)).is_some() {
            return false;
        }
        let [x, y, w, h] = geometry::element_bounds(after, new);
        claims.blocking_rect([x, y, x + w, y + h]).is_none()
    });
}

/// Applies a rebased patch and recomputes smart-grid routing in the same undo step.
///
/// This mirrors `Store::patch_rebased` (same conflict checks and messages), because the
/// recomputed document has to be the single document committed to the store: a second commit
/// would split the user's edit and the automatic reroute into two undo steps.
pub(crate) fn commit_rebased(
    scope: &Scope,
    store: &mut Store,
    base: &Document,
    patch: &Patch,
) -> Result<bool, String> {
    if patch.library_conflict(&store.document, base) {
        return Err(
            "Component masters, tokens or named styles changed while AI was working".into(),
        );
    }
    let current: HashMap<&str, &Element> = store
        .document
        .elements
        .iter()
        .map(|e| (e.id.as_str(), e))
        .collect();
    let original: HashMap<&str, &Element> =
        base.elements.iter().map(|e| (e.id.as_str(), e)).collect();
    let edits = patch
        .delete_ids
        .iter()
        .map(String::as_str)
        .chain(patch.upsert_elements.iter().map(|e| e.id.as_str()));
    for id in edits {
        let before = original.get(id);
        if before != current.get(id) {
            return Err(match before {
                Some(_) => format!("{id} was changed while AI was working"),
                None => format!("{id} collides with an element added while AI was working"),
            });
        }
    }
    drop(current);
    drop(original);
    let mut next = crate::scene::apply_patch(&store.document, patch, &[], false)?;
    if enabled(&next) && next != store.document {
        recompute_for_scope_commit(&mut next, base, scope);
    }
    store.commit(next)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{Bindings, Route};
    use serde_json::json;

    fn card(id: &str, x: f32, y: f32) -> Element {
        let mut e = Element::new("rect", x, y);
        e.id = id.into();
        (e.x, e.y, e.w, e.h) = (x, y, 120.0, 60.0);
        e
    }

    fn smart_arrow(id: &str, from: &str, to: &str) -> Element {
        let mut e = Element::new("arrow", 0.0, 0.0);
        e.id = id.into();
        e.bindings = Some(Bindings {
            start_id: Some(from.into()),
            end_id: Some(to.into()),
            ..Default::default()
        });
        e.style.route = Route::Elbow;
        e.style.smart_grid = true;
        e
    }

    fn drawing() -> Document {
        let mut doc = Document::default();
        doc.elements.push(card("a", 40.0, 40.0));
        doc.elements.push(card("b", 360.0, 260.0));
        doc.elements.push(smart_arrow("rel", "a", "b"));
        doc
    }

    fn moved(mut doc: Document) -> Document {
        doc.elements.iter_mut().find(|e| e.id == "b").unwrap().x = 480.0;
        doc
    }

    fn world_route(doc: &Document, id: &str) -> Vec<[f32; 2]> {
        let e = doc.elements.iter().find(|e| e.id == id).unwrap();
        e.points.iter().map(|p| [e.x + p[0], e.y + p[1]]).collect()
    }

    fn assert_orthogonal(route: &[[f32; 2]]) {
        assert!(route.len() >= 2, "route too short: {route:?}");
        for pair in route.windows(2) {
            let dx = (pair[1][0] - pair[0][0]).abs();
            let dy = (pair[1][1] - pair[0][1]).abs();
            assert!(
                dx <= 0.05 || dy <= 0.05,
                "non-orthogonal smart-grid segment {:?} -> {:?}",
                pair[0],
                pair[1]
            );
        }
    }

    fn erd_fields() -> Vec<crate::architecture::Field> {
        vec![
            crate::architecture::Field {
                id: "id".into(),
                name: "id".into(),
                field_type: "INT".into(),
                key: "PK".into(),
            },
            crate::architecture::Field {
                id: "name".into(),
                name: "name".into(),
                field_type: "TEXT".into(),
                key: String::new(),
            },
            crate::architecture::Field {
                id: "parent".into(),
                name: "parent_id".into(),
                field_type: "INT".into(),
                key: "FK".into(),
            },
        ]
    }

    fn erd_drawing() -> Document {
        let fields = erd_fields();
        let mut a = crate::architecture::erd("A", &fields, 40.0, 140.0).unwrap();
        a.id = "ta".into();
        let mut b = crate::architecture::erd("B", &fields, 520.0, 140.0).unwrap();
        b.id = "tb".into();
        let mut rel = Element::new("arrow", 0.0, 0.0);
        rel.id = "rel".into();
        rel.bindings = Some(Bindings {
            start_id: Some("ta".into()),
            start_anchor: Some(crate::scene::Anchor::Row(1)),
            end_id: Some("tb".into()),
            end_anchor: Some(crate::scene::Anchor::Row(2)),
            ..Default::default()
        });
        rel.style.route = Route::Elbow;
        rel.style.smart_grid = true;
        let mut doc = Document::default();
        doc.elements = vec![a, b, rel];
        crate::canvas_api::auto_layout::reroute_smart(&mut doc);
        doc
    }

    #[test]
    fn off_drawings_skip_the_router_entirely() {
        let mut doc = drawing();
        doc.elements
            .iter_mut()
            .find(|e| e.id == "rel")
            .unwrap()
            .style
            .smart_grid = false;
        let before = doc.clone();
        reset_router_calls();
        recompute(&mut doc);
        assert_eq!(router_calls(), 0, "off must not call the expensive router");
        assert_eq!(doc, before, "off leaves the document untouched");
        assert!(!enabled(&doc));
    }

    #[test]
    fn enabled_drawings_call_the_router_and_are_idempotent() {
        let mut doc = drawing();
        assert!(enabled(&doc));
        reset_router_calls();
        recompute(&mut doc);
        assert_eq!(router_calls(), 1);
        let once = doc.clone();
        recompute(&mut doc);
        assert_eq!(router_calls(), 2);
        assert_eq!(doc, once, "rerouting own output is stable");
    }

    #[test]
    fn filtered_recompute_restores_out_of_scope_connectors() {
        let mut doc = drawing();
        let before = doc.clone();
        let changed = recompute_filtered(&mut doc, |_old, _new, _doc| false);
        assert!(!changed);
        assert_eq!(doc, before, "nothing the filter refused is kept");
    }

    #[test]
    fn app_commit_recomputes_in_one_undo_step_and_undo_restores_everything() {
        let mut s = crate::app::tests::state();
        s.store = Store::new(drawing()).unwrap();
        let before = s.store.document.clone();
        assert!(s.commit(moved(before.clone())));
        let after = s.store.document.clone();
        let rel = after.elements.iter().find(|e| e.id == "rel").unwrap();
        let mut expected = moved(before.clone());
        crate::canvas_api::auto_layout::reroute_smart(&mut expected);
        let expected_rel = expected.elements.iter().find(|e| e.id == "rel").unwrap();
        assert_eq!(
            rel, expected_rel,
            "the app commit runs the central recompute"
        );
        assert_eq!(s.store.revision, 1, "edit and reroute are one commit");
        assert!(s.store.undo());
        assert_eq!(s.store.document, before, "one undo restores the whole step");
        assert!(s.store.redo());
        assert_eq!(s.store.document, after, "redo restores the routed result");
        assert_eq!(s.store.revision, 3);
    }

    #[test]
    fn app_style_change_recomputes_in_the_same_step() {
        let mut s = crate::app::tests::state();
        let mut doc = drawing();
        doc.elements
            .iter_mut()
            .find(|e| e.id == "rel")
            .unwrap()
            .style
            .smart_grid = false;
        s.store = Store::new(doc).unwrap();
        s.selected = vec!["rel".into()];
        let before = s.store.document.clone();
        s.set_smart_grid(true);
        let after = s.store.document.clone();
        assert!(
            after
                .elements
                .iter()
                .find(|e| e.id == "rel")
                .unwrap()
                .style
                .smart_grid
        );
        let mut expected = before.clone();
        let rel = expected
            .elements
            .iter_mut()
            .find(|e| e.id == "rel")
            .unwrap();
        rel.style.smart_grid = true;
        rel.author = Some(crate::scene::Author::User);
        crate::canvas_api::auto_layout::reroute_smart(&mut expected);
        assert_eq!(
            after, expected,
            "toggling smart_grid recomputes in the same step"
        );
        assert!(s.store.undo());
        assert_eq!(s.store.document, before);
    }

    #[test]
    fn app_commit_keeps_a_claimed_connector_route_untouched() {
        let mut s = crate::app::tests::state();
        let doc = drawing();
        s.store = Store::new(doc.clone()).unwrap();
        s.claims
            .request(
                &doc,
                crate::claims::Holder::Run {
                    session: "test".into(),
                },
                crate::claims::Area::Region([0.0, 0.0, 220.0, 160.0]),
                "test",
                false,
            )
            .unwrap();
        let before = s.store.document.clone();
        assert!(s.commit(moved(before.clone())));
        assert_eq!(
            s.store
                .document
                .elements
                .iter()
                .find(|e| e.id == "b")
                .unwrap()
                .x,
            480.0,
            "the edit outside the claim still landed"
        );
        let rel = s
            .store
            .document
            .elements
            .iter()
            .find(|e| e.id == "rel")
            .unwrap();
        let rel_before = before.elements.iter().find(|e| e.id == "rel").unwrap();
        assert_eq!(
            rel, rel_before,
            "a connector owned through its binding stays as the claim had it"
        );
    }

    #[test]
    fn app_erd_update_recomputes_in_one_undo_step() {
        let mut s = crate::app::tests::state();
        s.store = Store::new(erd_drawing()).unwrap();
        let before = s.store.document.clone();
        let reordered = vec![
            erd_fields()[1].clone(),
            erd_fields()[0].clone(),
            erd_fields()[2].clone(),
        ];
        let mut next = before.clone();
        crate::architecture::update_erd(&mut next, "tb", "B", &reordered).unwrap();
        assert!(s.commit(next));
        let mut expected = before.clone();
        crate::architecture::update_erd(&mut expected, "tb", "B", &reordered).unwrap();
        crate::canvas_api::auto_layout::reroute_smart(&mut expected);
        assert_eq!(s.store.document, expected);
        assert_ne!(
            world_route(&s.store.document, "rel"),
            world_route(&before, "rel")
        );
        assert_eq!(s.store.revision, 1);
        assert!(s.store.undo());
        assert_eq!(s.store.document, before);
    }

    #[test]
    fn headless_tool_edit_recomputes_once_in_the_same_revision() {
        let mut draft = crate::canvas_api::Draft::new(
            drawing(),
            0,
            crate::canvas_api::Profile::Headless,
            crate::canvas_api::Mode::Diagram,
        );
        reset_router_calls();
        let answer = crate::canvas_api::testing::run(
            &mut draft,
            "revise",
            json!({"move":[{"ids":["b"],"by":[120,0]}]}),
        );
        assert!(!answer.to_string().contains("error"));
        assert_eq!(draft.revision, 1, "one revision for the move and reroute");
        let rel = draft
            .document
            .elements
            .iter()
            .find(|e| e.id == "rel")
            .unwrap();
        let mut expected = moved(drawing());
        crate::canvas_api::auto_layout::reroute_smart(&mut expected);
        assert_eq!(
            rel,
            expected.elements.iter().find(|e| e.id == "rel").unwrap()
        );
        assert!(router_calls() >= 1);
    }

    #[test]
    fn headless_create_and_style_changes_route_smart_connectors() {
        let mut draft = crate::canvas_api::Draft::new(
            Document::default(),
            0,
            crate::canvas_api::Profile::Headless,
            crate::canvas_api::Mode::Diagram,
        );
        reset_router_calls();
        crate::canvas_api::testing::run(
            &mut draft,
            "shapes",
            json!({
                "shapes":[
                    {"id":"a","kind":"rect","at":[40,40],"box":[120,60]},
                    {"id":"b","kind":"rect","at":[360,260],"box":[120,60]}
                ],
                "arrows":[{"id":"rel","from":"a","to":"b","smart_grid":true}]
            }),
        );
        assert_eq!(draft.revision, 1);
        assert_orthogonal(&world_route(&draft.document, "rel"));
        assert_eq!(
            router_calls(),
            1,
            "creation runs the router once in its revision"
        );

        // A later style change reroutes in its own single revision.
        crate::canvas_api::testing::run(
            &mut draft,
            "revise",
            json!({"style":[{"ids":["rel"],"clearance":48}]}),
        );
        assert_eq!(draft.revision, 2);
        assert_orthogonal(&world_route(&draft.document, "rel"));
        assert_eq!(router_calls(), 2);
    }

    #[test]
    fn headless_diagram_erd_update_recomputes_in_one_revision() {
        let base = erd_drawing();
        let mut draft = crate::canvas_api::Draft::new(
            base.clone(),
            0,
            crate::canvas_api::Profile::Headless,
            crate::canvas_api::Mode::Diagram,
        );
        reset_router_calls();
        let reordered = vec![
            erd_fields()[1].clone(),
            erd_fields()[0].clone(),
            erd_fields()[2].clone(),
        ];
        crate::canvas_api::testing::run(
            &mut draft,
            "diagram",
            json!({"tables":[{"id":"tb","title":"B","fields":reordered}]}),
        );
        assert_eq!(draft.revision, 1);
        let mut expected = base.clone();
        crate::architecture::update_erd(&mut expected, "tb", "B", &reordered).unwrap();
        crate::canvas_api::auto_layout::reroute_smart(&mut expected);
        assert_eq!(*draft.document, expected);
        assert_ne!(
            world_route(&draft.document, "rel"),
            world_route(&base, "rel")
        );
        assert_eq!(router_calls(), 1);
    }

    #[test]
    fn scoped_headless_edit_does_not_touch_connectors_outside_its_scope() {
        let base = drawing();
        let mut draft = crate::canvas_api::Draft::new(
            base.clone(),
            0,
            crate::canvas_api::Profile::Headless,
            crate::canvas_api::Mode::Diagram,
        );
        // Only "b" is in the edit allowlist; the connector bound to it is outside.
        draft.scope = crate::canvas_api::editor_scope(&["b".into()], &[], None);
        crate::canvas_api::testing::run(
            &mut draft,
            "revise",
            json!({"move":[{"ids":["b"],"by":[120,0]}]}),
        );
        let rel = draft
            .document
            .elements
            .iter()
            .find(|e| e.id == "rel")
            .unwrap();
        let base_rel = base.elements.iter().find(|e| e.id == "rel").unwrap();
        assert_eq!(rel, base_rel, "out-of-scope connector route is preserved");
        assert_ne!(
            draft
                .document
                .elements
                .iter()
                .find(|e| e.id == "b")
                .unwrap()
                .x,
            360.0,
            "the in-scope edit still landed"
        );
    }

    #[test]
    fn region_scope_restores_a_recompute_that_leaves_the_region() {
        let base = drawing();
        let mut candidate = base.clone();
        let before = candidate.clone();
        let scope = crate::canvas_api::Scope {
            add: false,
            edit: crate::canvas_api::Edit::Only(["rel".into()].into_iter().collect()),
            region: Some([0.0, 0.0, 200.0, 160.0]),
        };
        recompute_for_draft_edit(&mut candidate, &base, &base, &scope);
        assert_eq!(
            candidate, before,
            "a route reaching the far box outside the region is discarded"
        );
    }

    #[test]
    fn rebased_patch_commit_leaves_out_of_scope_connectors_alone() {
        let base = drawing();
        let mut store = Store::new(base.clone()).unwrap();
        let scope = crate::canvas_api::editor_scope(&["b".into()], &[], None);
        let next = moved(base.clone());
        let patch = Patch {
            base_revision: 0,
            operation_id: "move".into(),
            summary: "Move b".into(),
            delete_ids: Vec::new(),
            upsert_elements: next
                .elements
                .iter()
                .find(|e| e.id == "b")
                .cloned()
                .into_iter()
                .collect(),
            components: None,
            tokens: None,
            named_styles: None,
            lineage: None,
        };
        assert!(scope.commit_rebased(&mut store, &base, &patch).unwrap());
        assert_eq!(store.revision, 1);
        assert_eq!(
            store.document.elements.iter().find(|e| e.id == "rel"),
            base.elements.iter().find(|e| e.id == "rel"),
            "the connector is outside the patch scope"
        );
        assert_eq!(
            store
                .document
                .elements
                .iter()
                .find(|e| e.id == "b")
                .unwrap()
                .x,
            480.0
        );
        assert!(store.undo());
        assert_eq!(store.document, base);
    }

    #[test]
    fn rebased_patch_commit_reroutes_within_scope_in_one_step() {
        let base = drawing();
        let mut store = Store::new(base.clone()).unwrap();
        let scope = crate::canvas_api::editor_scope(&[], &[], None);
        let mut next = moved(base.clone());
        let patch = Patch {
            base_revision: 0,
            operation_id: "move".into(),
            summary: "Move b".into(),
            delete_ids: Vec::new(),
            upsert_elements: next
                .elements
                .iter()
                .find(|e| e.id == "b")
                .cloned()
                .into_iter()
                .collect(),
            components: None,
            tokens: None,
            named_styles: None,
            lineage: None,
        };
        crate::canvas_api::auto_layout::reroute_smart(&mut next);
        assert!(scope.commit_rebased(&mut store, &base, &patch).unwrap());
        assert_eq!(store.document, next);
        assert_eq!(store.revision, 1);
        assert!(store.undo());
        assert_eq!(store.document, base);
    }
}
