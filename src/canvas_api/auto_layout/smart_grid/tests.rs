use super::*;
use crate::architecture::{Field, erd};
use crate::scene::{Anchor, Bindings, Document, Element, Route, Style};

fn smart_style(step: f32) -> Style {
    let mut s = Style::default();
    s.smart_grid = true;
    s.route = Route::Elbow;
    s.grid_step = step;
    s
}

fn rect(id: &str, x: f32, y: f32, w: f32, h: f32) -> Element {
    let mut e = Element::new("rect", x, y);
    e.id = id.into();
    (e.x, e.y, e.w, e.h) = (x, y, w, h);
    e
}

fn bound_arrow(id: &str, from: &str, to: &str, style: Style) -> Element {
    let mut e = Element::new("arrow", 0.0, 0.0);
    e.id = id.into();
    e.style = style;
    e.points = vec![[0.0, 0.0], [10.0, 0.0]];
    e.bindings = Some(Bindings {
        start_id: Some(from.into()),
        end_id: Some(to.into()),
        ..Default::default()
    });
    e
}

fn free_connector(id: &str, kind: &str, points: &[Point], style: Style) -> Element {
    let min_x = points.iter().map(|p| p[0]).fold(f32::INFINITY, f32::min);
    let min_y = points.iter().map(|p| p[1]).fold(f32::INFINITY, f32::min);
    let max_x = points
        .iter()
        .map(|p| p[0])
        .fold(f32::NEG_INFINITY, f32::max);
    let max_y = points
        .iter()
        .map(|p| p[1])
        .fold(f32::NEG_INFINITY, f32::max);
    let mut e = Element::new(kind, 0.0, 0.0);
    e.id = id.into();
    e.style = style;
    (e.x, e.y, e.w, e.h) = (min_x, min_y, max_x - min_x, max_y - min_y);
    e.points = points
        .iter()
        .map(|p| [p[0] - min_x, p[1] - min_y])
        .collect();
    e
}

fn doc_of(elements: Vec<Element>) -> Document {
    Document {
        elements,
        ..Document::default()
    }
}

fn element<'a>(doc: &'a Document, id: &str) -> &'a Element {
    doc.elements.iter().find(|e| e.id == id).unwrap()
}

fn route_of(doc: &Document, id: &str) -> Vec<Point> {
    let e = element(doc, id);
    e.points.iter().map(|p| [e.x + p[0], e.y + p[1]]).collect()
}

fn assert_geometry_matches_stored(doc: &Document, id: &str) {
    let e = element(doc, id);
    let stored = route_of(doc, id);
    let drawn = crate::geometry::connector_vertices(doc, e);
    assert_eq!(
        drawn.len(),
        stored.len(),
        "{id}: geometry vertices differ from stored route: stored={stored:?} drawn={drawn:?}"
    );
    for (a, b) in drawn.iter().zip(&stored) {
        assert!(
            (a[0] - b[0]).abs() <= 0.1 && (a[1] - b[1]).abs() <= 0.1,
            "{id}: geometry endpoint/vertex drifted: stored={stored:?} drawn={drawn:?}"
        );
    }
}

fn assert_orthogonal(route: &[Point]) {
    assert!(route.len() >= 2, "route: {route:?}");
    for w in route.windows(2) {
        let dx = (w[1][0] - w[0][0]).abs();
        let dy = (w[1][1] - w[0][1]).abs();
        assert!(
            dx <= 0.02 || dy <= 0.02,
            "non-orthogonal segment {:?} -> {:?}",
            w[0],
            w[1]
        );
        assert!(dx + dy > 0.001, "zero segment in {route:?}");
    }
}

fn on_boundary(p: Point, e: &Element) -> bool {
    let near_x = (p[0] - e.x).abs() <= 0.2 || (p[0] - (e.x + e.w)).abs() <= 0.2;
    let near_y = (p[1] - e.y).abs() <= 0.2 || (p[1] - (e.y + e.h)).abs() <= 0.2;
    let in_x = p[0] >= e.x - 0.2 && p[0] <= e.x + e.w + 0.2;
    let in_y = p[1] >= e.y - 0.2 && p[1] <= e.y + e.h + 0.2;
    (near_x && in_y) || (near_y && in_x)
}

/// Whether an axis-aligned segment enters the interior of an [x,y,w,h] rectangle.
fn segment_hits_rect(a: Point, b: Point, rect: Rect) -> bool {
    let [x, y, w, h] = rect;
    let (l, t, r, bt) = (x, y, x + w, y + h);
    let eps = 0.05;
    if (a[1] - b[1]).abs() <= 0.01 {
        let y = a[1];
        if !(y > t + eps && y < bt - eps) {
            return false;
        }
        let x1 = a[0].min(b[0]);
        let x2 = a[0].max(b[0]);
        (x2.min(r) - x1.max(l)) > eps
    } else if (a[0] - b[0]).abs() <= 0.01 {
        let x = a[0];
        if !(x > l + eps && x < r - eps) {
            return false;
        }
        let y1 = a[1].min(b[1]);
        let y2 = a[1].max(b[1]);
        (y2.min(bt) - y1.max(t)) > eps
    } else {
        true
    }
}

fn route_hits_rect(route: &[Point], rect: Rect) -> bool {
    route
        .windows(2)
        .any(|w| segment_hits_rect(w[0], w[1], rect))
}

fn segments_intersect(a: Point, b: Point, c: Point, d: Point) -> bool {
    let ab_h = (a[1] - b[1]).abs() <= 0.01;
    let cd_h = (c[1] - d[1]).abs() <= 0.01;
    if ab_h && cd_h {
        (a[1] - c[1]).abs() <= 0.01
            && a[0].max(b[0]).min(c[0].max(d[0])) - a[0].min(b[0]).max(c[0].min(d[0])) >= -0.01
    } else if !ab_h && !cd_h {
        (a[0] - c[0]).abs() <= 0.01
            && a[1].max(b[1]).min(c[1].max(d[1])) - a[1].min(b[1]).max(c[1].min(d[1])) >= -0.01
    } else {
        let (h1, h2, v1, v2) = if ab_h { (a, b, c, d) } else { (c, d, a, b) };
        let x = v1[0];
        let y = h1[1];
        x >= h1[0].min(h2[0]) - 0.01
            && x <= h1[0].max(h2[0]) + 0.01
            && y >= v1[1].min(v2[1]) - 0.01
            && y <= v1[1].max(v2[1]) + 0.01
    }
}

fn routes_share_segment(a: &[Point], b: &[Point]) -> bool {
    for wa in a.windows(2) {
        for wb in b.windows(2) {
            let ah = (wa[0][1] - wa[1][1]).abs() <= 0.05;
            let bh = (wb[0][1] - wb[1][1]).abs() <= 0.05;
            if ah && bh && (wa[0][1] - wb[0][1]).abs() <= 0.05 {
                let lo = wa[0][0].min(wa[1][0]).max(wb[0][0].min(wb[1][0]));
                let hi = wa[0][0].max(wa[1][0]).min(wb[0][0].max(wb[1][0]));
                if hi - lo > 0.5 {
                    return true;
                }
            }
            if !ah && !bh && (wa[0][0] - wb[0][0]).abs() <= 0.05 {
                let lo = wa[0][1].min(wa[1][1]).max(wb[0][1].min(wb[1][1]));
                let hi = wa[0][1].max(wa[1][1]).min(wb[0][1].max(wb[1][1]));
                if hi - lo > 0.5 {
                    return true;
                }
            }
        }
    }
    false
}

#[test]
fn smart_routes_snap_to_document_and_connector_grid_steps() {
    // grid_step 0 follows the document grid (20).
    let mut d = doc_of(vec![
        rect("a", 0.0, 0.0, 80.0, 80.0),
        rect("b", 320.0, 0.0, 80.0, 80.0),
        rect("block", 160.0, -40.0, 80.0, 160.0),
        bound_arrow("ab", "a", "b", smart_style(0.0)),
    ]);
    d.meta.grid_size = 20.0;
    reroute_smart(&mut d);
    let route = route_of(&d, "ab");
    assert_orthogonal(&route);
    for p in &route {
        assert!(
            (p[0] / 20.0 - (p[0] / 20.0).round()).abs() <= 1e-3,
            "x not on 20 grid: {p:?}"
        );
        assert!(
            (p[1] / 20.0 - (p[1] / 20.0).round()).abs() <= 1e-3,
            "y not on 20 grid: {p:?}"
        );
    }
    assert!(route.len() > 2, "detours: {route:?}");
    assert!(!route_hits_rect(
        &route,
        [160.0 - 23.5, -40.0 - 23.5, 80.0 + 47.0, 160.0 + 47.0]
    ));

    // Explicit grid_step 32 uses 32 multiples even when the document grid is 16.
    let mut d = doc_of(vec![
        rect("a", 0.0, 0.0, 64.0, 64.0),
        rect("b", 384.0, 0.0, 64.0, 64.0),
        rect("block", 192.0, -32.0, 64.0, 128.0),
        bound_arrow("ab", "a", "b", smart_style(32.0)),
    ]);
    d.meta.grid_size = 16.0;
    reroute_smart(&mut d);
    let route = route_of(&d, "ab");
    assert_orthogonal(&route);
    for p in &route {
        assert!(
            (p[0] / 32.0 - (p[0] / 32.0).round()).abs() <= 1e-3,
            "x not on 32 grid: {p:?}"
        );
        assert!(
            (p[1] / 32.0 - (p[1] / 32.0).round()).abs() <= 1e-3,
            "y not on 32 grid: {p:?}"
        );
    }
}

#[test]
fn smart_route_avoids_obstacles_with_clearance() {
    let mut d = doc_of(vec![
        rect("a", 0.0, 0.0, 80.0, 80.0),
        rect("b", 480.0, 0.0, 80.0, 80.0),
        rect("block", 240.0, -40.0, 80.0, 200.0),
        bound_arrow("ab", "a", "b", smart_style(16.0)),
    ]);
    reroute_smart(&mut d);
    let route = route_of(&d, "ab");
    assert_orthogonal(&route);
    assert_geometry_matches_stored(&d, "ab");
    let a = element(&d, "a");
    let b = element(&d, "b");
    assert!(on_boundary(route[0], a), "start {:?} not on a", route[0]);
    assert!(
        on_boundary(route[route.len() - 1], b),
        "end {:?} not on b",
        route[route.len() - 1]
    );
    // The expanded block interior (clearance 24) must not be crossed.
    let expanded_inner = [240.0 - 23.5, -40.0 - 23.5, 80.0 + 47.0, 200.0 + 47.0];
    assert!(
        !route_hits_rect(&route, expanded_inner),
        "route violated clearance: {route:?}"
    );
    assert!(route.len() > 2);
}

#[test]
fn crossing_and_overlap_penalties_avoid_locked_edges() {
    let make = |avoid: bool| {
        let mut style = smart_style(16.0);
        style.avoid_crossings = avoid;
        let mut locked = free_connector(
            "locked",
            "arrow",
            &[[64.0, 192.0], [576.0, 192.0]],
            Style::default(),
        );
        locked.locked = true;
        doc_of(vec![
            rect("top", 280.0, 0.0, 80.0, 80.0),
            rect("bottom", 280.0, 360.0, 80.0, 80.0),
            locked,
            bound_arrow("down", "top", "bottom", style),
        ])
    };
    let mut dodge = make(true);
    reroute_smart(&mut dodge);
    let dodge_route = route_of(&dodge, "down");
    assert_orthogonal(&dodge_route);
    let locked = route_of(&dodge, "locked");
    let locked_seg = locked.windows(2).next().unwrap();
    assert!(
        !dodge_route.windows(2).any(|w| segments_intersect(
            w[0],
            w[1],
            locked_seg[0],
            locked_seg[1]
        )),
        "avoid_crossings route crossed locked edge: {dodge_route:?}"
    );
    assert!(dodge_route.len() > 2);

    let mut allow = make(false);
    reroute_smart(&mut allow);
    let allow_route = route_of(&allow, "down");
    assert_orthogonal(&allow_route);
    assert!(
        allow_route.windows(2).any(|w| segments_intersect(
            w[0],
            w[1],
            locked_seg[0],
            locked_seg[1]
        )),
        "crossing-off route should take the shorter crossing: {allow_route:?}"
    );
    let len = |r: &[Point]| -> f32 {
        r.windows(2)
            .map(|w| (w[1][0] - w[0][0]).abs() + (w[1][1] - w[0][1]).abs())
            .sum()
    };
    assert!(
        len(&dodge_route) > len(&allow_route),
        "the dodge should be longer"
    );
}

#[test]
fn parallel_smart_connectors_coordinate_ports_and_tracks() {
    let mut style = smart_style(16.0);
    style.line_spacing = 16.0;
    let d0 = doc_of(vec![
        rect("a", 0.0, 96.0, 80.0, 80.0),
        rect("b", 400.0, 96.0, 80.0, 80.0),
        bound_arrow("e1", "a", "b", style.clone()),
        bound_arrow("e2", "a", "b", style),
    ]);
    let mut d = d0.clone();
    reroute_smart(&mut d);
    let r1 = route_of(&d, "e1");
    let r2 = route_of(&d, "e2");
    assert_orthogonal(&r1);
    assert_orthogonal(&r2);
    assert_geometry_matches_stored(&d, "e1");
    assert_geometry_matches_stored(&d, "e2");
    assert!(
        !routes_share_segment(&r1, &r2),
        "parallel smart routes overlap: {r1:?} {r2:?}"
    );
    let a = element(&d, "a");
    let b = element(&d, "b");
    assert_ne!(r1[0], r2[0], "connectors should pick distinct source ports");
    assert_ne!(
        r1[r1.len() - 1],
        r2[r2.len() - 1],
        "connectors should pick distinct target ports"
    );
    assert!(on_boundary(r1[0], a) && on_boundary(r2[0], a));
    assert!(on_boundary(r1[r1.len() - 1], b) && on_boundary(r2[r2.len() - 1], b));
    // Deterministic and idempotent.
    let mut same = d0;
    reroute_smart(&mut same);
    assert_eq!(d, same);
    let before = d.clone();
    reroute_smart(&mut d);
    assert_eq!(
        d, before,
        "rerouting over its own output must be a fixed point"
    );
}

#[test]
fn erd_row_anchors_survive_smart_routing() {
    let fields = vec![
        Field {
            id: "id".into(),
            name: "id".into(),
            field_type: "INT".into(),
            key: "PK".into(),
        },
        Field {
            id: "name".into(),
            name: "name".into(),
            field_type: "TEXT".into(),
            key: String::new(),
        },
        Field {
            id: "parent".into(),
            name: "parent_id".into(),
            field_type: "INT".into(),
            key: "FK".into(),
        },
    ];
    let mut a = erd("A", &fields, 40.0, 140.0).unwrap();
    a.id = "ta".into();
    let mut b = erd("B", &fields, 520.0, 140.0).unwrap();
    b.id = "tb".into();
    let mut conn = bound_arrow("rel", "ta", "tb", smart_style(16.0));
    conn.bindings.as_mut().unwrap().start_anchor = Some(Anchor::Row(1));
    conn.bindings.as_mut().unwrap().end_anchor = Some(Anchor::Row(2));
    let table_a = a.clone();
    let table_b = b.clone();
    let mut d = doc_of(vec![a, b, conn]);
    reroute_smart(&mut d);
    let got_a = element(&d, "ta");
    let got_b = element(&d, "tb");
    assert_eq!(got_a, &table_a, "ERD table A geometry/data preserved");
    assert_eq!(got_b, &table_b, "ERD table B geometry/data preserved");
    let rel = element(&d, "rel");
    let bnd = rel.bindings.as_ref().unwrap();
    assert_eq!(bnd.start_id.as_deref(), Some("ta"));
    assert_eq!(bnd.end_id.as_deref(), Some("tb"));
    assert_eq!(bnd.start_anchor, Some(Anchor::Row(1)));
    assert_eq!(bnd.end_anchor, Some(Anchor::Row(2)));
    let ca = [table_a.x + table_a.w / 2.0, table_a.y + table_a.h / 2.0];
    let cb = [table_b.x + table_b.w / 2.0, table_b.y + table_b.h / 2.0];
    let start = crate::geometry::anchor_point(&table_a, Some(Anchor::Row(1)), Some(cb)).unwrap();
    let end = crate::geometry::anchor_point(&table_b, Some(Anchor::Row(2)), Some(ca)).unwrap();
    let route = route_of(&d, "rel");
    assert_orthogonal(&route);
    assert_geometry_matches_stored(&d, "rel");
    assert!((route[0][0] - start[0]).abs() <= 0.1 && (route[0][1] - start[1]).abs() <= 0.1);
    assert!(
        (route[route.len() - 1][0] - end[0]).abs() <= 0.1
            && (route[route.len() - 1][1] - end[1]).abs() <= 0.1
    );
    // ERD connectors leave/enter from the facing table sides.
    assert!((route[0][0] - (table_a.x + table_a.w)).abs() <= 0.1);
    assert!((route[route.len() - 1][0] - table_b.x).abs() <= 0.1);
    let before = d.clone();
    reroute_smart(&mut d);
    assert_eq!(d, before, "ERD route is stable");
}

#[test]
fn pinned_segment_is_kept_and_pins_are_untouched() {
    let mut style = smart_style(16.0);
    let pin_seg = [[192.0, 64.0], [192.0, 192.0]];
    style.pinned_segment = Some(pin_seg);
    let mut d = doc_of(vec![
        rect("a", 0.0, 80.0, 80.0, 80.0),
        rect("b", 400.0, 80.0, 80.0, 80.0),
        bound_arrow("ab", "a", "b", style),
    ]);
    // A pin marker near the route is not an obstacle and must stay unchanged.
    let mut pin = Element::new("ellipse", 260.0, 120.0);
    pin.id = "pin".into();
    pin.pin = true;
    let pin_before = pin.clone();
    d.elements.push(pin);
    reroute_smart(&mut d);
    let route = route_of(&d, "ab");
    assert_orthogonal(&route);
    assert_geometry_matches_stored(&d, "ab");
    let a = [pin_seg[0][0], pin_seg[0][1]];
    let b = [pin_seg[1][0], pin_seg[1][1]];
    let has_pin = route.windows(2).any(|w| {
        ((w[0][0] - a[0]).abs() <= 0.05
            && (w[0][1] - a[1]).abs() <= 0.05
            && (w[1][0] - b[0]).abs() <= 0.05
            && (w[1][1] - b[1]).abs() <= 0.05)
            || ((w[0][0] - b[0]).abs() <= 0.05
                && (w[0][1] - b[1]).abs() <= 0.05
                && (w[1][0] - a[0]).abs() <= 0.05
                && (w[1][1] - a[1]).abs() <= 0.05)
    });
    assert!(has_pin, "pinned segment missing from route: {route:?}");
    assert_eq!(element(&d, "pin"), &pin_before);
    let before = d.clone();
    reroute_smart(&mut d);
    assert_eq!(d, before, "pinned route is stable");
}

#[test]
fn reroute_smart_only_touches_unlocked_smart_elbow_connectors() {
    let mut smart = smart_style(16.0);
    smart.line_spacing = 16.0;
    let mut locked = smart.clone();
    locked.clearance = 24.0;
    let mut curved = smart.clone();
    curved.route = Route::Curved;
    let mut legacy_style = Style::default();
    legacy_style.route = Route::Elbow;
    let mut locked_el = bound_arrow("locked", "a", "b", locked);
    locked_el.locked = true;
    let curved_el = bound_arrow("curved", "a", "b", curved);
    let legacy_el = bound_arrow("legacy", "a", "b", legacy_style);
    let locked_before = locked_el.clone();
    let curved_before = curved_el.clone();
    let legacy_before = legacy_el.clone();
    let mut d = doc_of(vec![
        rect("a", 0.0, 0.0, 80.0, 80.0),
        rect("b", 320.0, 0.0, 80.0, 80.0),
        rect("block", 180.0, -40.0, 40.0, 80.0),
        bound_arrow("smart", "a", "b", smart),
        locked_el,
        curved_el,
        legacy_el,
    ]);
    let shapes_before: Vec<Element> = ["a", "b", "block"]
        .into_iter()
        .map(|id| element(&d, id).clone())
        .collect();
    reroute_smart(&mut d);
    for before in &shapes_before {
        assert_eq!(element(&d, &before.id), before, "shape moved");
    }
    assert_eq!(element(&d, "locked"), &locked_before);
    assert_eq!(element(&d, "curved"), &curved_before);
    assert_eq!(element(&d, "legacy"), &legacy_before);
    let smart_route = route_of(&d, "smart");
    assert_orthogonal(&smart_route);
    assert!(smart_route.len() > 2);
    // The free smart connector keeps its ends and avoids the block.
    let mut free_doc = doc_of(vec![
        rect("block", 180.0, -40.0, 40.0, 80.0),
        free_connector(
            "free",
            "line",
            &[[0.0, 0.0], [400.0, 0.0]],
            smart_style(16.0),
        ),
    ]);
    reroute_smart(&mut free_doc);
    let free_route = route_of(&free_doc, "free");
    assert_orthogonal(&free_route);
    assert_eq!(free_route[0], [0.0, 0.0]);
    assert_eq!(free_route[free_route.len() - 1], [400.0, 0.0]);
    assert!(!route_hits_rect(
        &free_route,
        [180.0 - 23.5, -40.0 - 23.5, 40.0 + 47.0, 80.0 + 47.0]
    ));
    // Bindings are never rewritten.
    assert_eq!(
        element(&d, "smart")
            .bindings
            .as_ref()
            .unwrap()
            .start_id
            .as_deref(),
        Some("a")
    );
    assert_eq!(
        element(&d, "smart")
            .bindings
            .as_ref()
            .unwrap()
            .end_id
            .as_deref(),
        Some("b")
    );
    let before = d.clone();
    reroute_smart(&mut d);
    assert_eq!(d, before);
}

#[test]
fn overlapping_locked_track_is_avoided_from_shared_endpoint_boxes() {
    let mut locked = free_connector(
        "locked",
        "arrow",
        &[[80.0, 40.0], [400.0, 40.0]],
        Style::default(),
    );
    locked.locked = true;
    let mut d = doc_of(vec![
        rect("a", 0.0, 0.0, 80.0, 80.0),
        rect("b", 400.0, 0.0, 80.0, 80.0),
        locked,
        bound_arrow("smart", "a", "b", smart_style(16.0)),
    ]);
    reroute_smart(&mut d);
    let route = route_of(&d, "smart");
    assert_orthogonal(&route);
    assert_geometry_matches_stored(&d, "smart");
    let locked_route = route_of(&d, "locked");
    let seg = locked_route.windows(2).next().unwrap();
    assert!(
        !route
            .windows(2)
            .any(|w| segments_intersect(w[0], w[1], seg[0], seg[1])),
        "smart route overlapped or crossed the locked connector: {route:?}"
    );
    // The locked connector is untouched.
    assert_eq!(element(&d, "locked").locked, true);
}

#[test]
fn layout_document_uses_smart_routing_for_smart_connectors() {
    use super::super::{Direction, LayoutKind, LayoutOptions};
    let mut style = smart_style(16.0);
    style.route = Route::Elbow;
    let d = doc_of(vec![
        rect("a", 0.0, 0.0, 80.0, 80.0),
        rect("b", 400.0, 300.0, 80.0, 80.0),
        bound_arrow("ab", "a", "b", style),
    ]);
    let options = LayoutOptions {
        kind: LayoutKind::Flow,
        direction: Some(Direction::LeftRight),
        route_connectors: true,
        ..LayoutOptions::default()
    };
    let laid = super::super::layout_document(&d, &["a".into(), "b".into()], &options);
    assert!(laid.rerouted.contains(&"ab".to_string()));
    let route = route_of(&laid.document, "ab");
    assert_orthogonal(&route);
    assert_geometry_matches_stored(&laid.document, "ab");
    assert!(element(&laid.document, "ab").style.smart_grid);
    let mut after = laid.document.clone();
    reroute_smart(&mut after);
    assert_eq!(
        after, laid.document,
        "layout output is a smart-router fixed point"
    );
}

#[test]
fn routing_coordinates_and_search_are_bounded_on_large_canvases() {
    let mut style = smart_style(1.0);
    style.clearance = 24.0;
    let mut d = doc_of(vec![
        rect("a", 0.0, 0.0, 80.0, 80.0),
        rect("b", 400_000.0, 300_000.0, 80.0, 80.0),
        rect("block", 200_000.0, 150_000.0, 100.0, 100.0),
        bound_arrow("ab", "a", "b", style),
    ]);
    reroute_smart(&mut d);
    let route = route_of(&d, "ab");
    assert_orthogonal(&route);
    assert!(
        route.len() < 200,
        "grid adaptation should keep the route compact: {}",
        route.len()
    );
    for p in &route {
        assert!(p[0].is_finite() && p[1].is_finite());
    }
    assert!(on_boundary(route[0], element(&d, "a")));
    assert!(on_boundary(route[route.len() - 1], element(&d, "b")));
}

fn route_hits_segment(route: &[Point], a: Point, b: Point) -> bool {
    route
        .windows(2)
        .any(|w| segments_intersect(w[0], w[1], a, b))
}

fn routes_collide(a: &[Point], b: &[Point]) -> bool {
    a.windows(2).any(|wa| {
        b.windows(2)
            .any(|wb| segments_intersect(wa[0], wa[1], wb[0], wb[1]))
    })
}

#[test]
fn automatic_ports_route_checkout_and_billing_without_crossings_or_overlaps() {
    use crate::scene::Arrowhead;
    let mk = |id: &str, x: f32, y: f32| rect(id, x, y, 240.0, 104.0);
    let mut style = smart_style(0.0); // follow the document grid (16)
    style.stroke_width = 4.0;
    style.corner_radius = 16.0;
    style.arrow_end = Some(Arrowhead::Triangle);
    let build = || {
        let mut d = doc_of(vec![
            mk("Checkout", 368.0, 272.0),
            mk("Billing", 368.0, 560.0),
            mk("Queue", 752.0, 416.0),
            mk("Email", 1136.0, 272.0),
            mk("Audit", 1136.0, 560.0),
            bound_arrow("e0", "Checkout", "Email", style.clone()),
            bound_arrow("e1", "Checkout", "Queue", style.clone()),
            bound_arrow("e2", "Queue", "Audit", style.clone()),
            bound_arrow("e3", "Checkout", "Audit", style.clone()),
            bound_arrow("e4", "Billing", "Email", style.clone()),
        ]);
        d.meta.grid_size = 16.0;
        d
    };
    let mut d = build();
    reroute_smart(&mut d);
    let ids = ["e0", "e1", "e2", "e3", "e4"];
    let boxes = [
        ("Checkout", [368.0, 272.0, 240.0, 104.0]),
        ("Billing", [368.0, 560.0, 240.0, 104.0]),
        ("Queue", [752.0, 416.0, 240.0, 104.0]),
        ("Email", [1136.0, 272.0, 240.0, 104.0]),
        ("Audit", [1136.0, 560.0, 240.0, 104.0]),
    ];
    let endpoints = [
        ("Checkout", "Email"),
        ("Checkout", "Queue"),
        ("Queue", "Audit"),
        ("Checkout", "Audit"),
        ("Billing", "Email"),
    ];
    let mut routes: Vec<Vec<Point>> = Vec::new();
    let mut used_ports: Vec<(String, Point)> = Vec::new();
    for (i, id) in ids.iter().enumerate() {
        let route = route_of(&d, id);
        assert_orthogonal(&route);
        assert_geometry_matches_stored(&d, id);
        let (from, to) = endpoints[i];
        assert!(
            on_boundary(route[0], element(&d, from)),
            "{id} starts off {from}: {route:?}"
        );
        assert!(
            on_boundary(route[route.len() - 1], element(&d, to)),
            "{id} ends off {to}: {route:?}"
        );
        // No automatic route enters a shape box it is not attached to (or its own).
        for (name, rect) in &boxes {
            assert!(
                !route_hits_rect(&route, *rect),
                "{id} passes through {name}: {route:?}"
            );
        }
        for (target, point) in [(from, route[0]), (to, route[route.len() - 1])] {
            assert!(
                used_ports
                    .iter()
                    .all(|(t, p)| t != target
                        || ((*p)[0] - point[0]).hypot((*p)[1] - point[1]) > 0.5),
                "{id} reuses the automatic port {point:?} on {target}"
            );
            used_ports.push((target.to_string(), point));
        }
        routes.push(route);
    }
    for i in 0..routes.len() {
        for j in i + 1..routes.len() {
            assert!(
                !routes_collide(&routes[i], &routes[j]),
                "{} and {} cross or overlap: {:?} / {:?}",
                ids[i],
                ids[j],
                routes[i],
                routes[j]
            );
        }
    }
    // Deterministic from the same input and a fixed point over its own output.
    let mut again = build();
    reroute_smart(&mut again);
    assert_eq!(d, again);
    let before = d.clone();
    reroute_smart(&mut d);
    assert_eq!(d, before, "rerouting over its own output must be stable");
}

#[test]
fn explicit_at_anchors_stay_fixed_while_automatic_ports_choose_around_them() {
    use crate::scene::Anchor;
    let mut style = smart_style(16.0);
    style.corner_radius = 16.0;
    let mut explicit = bound_arrow("explicit", "a", "b", style.clone());
    explicit.bindings.as_mut().unwrap().start_anchor = Some(Anchor::At([1.0, 0.8]));
    explicit.bindings.as_mut().unwrap().end_anchor = Some(Anchor::At([0.0, 0.2]));
    let mut d = doc_of(vec![
        rect("a", 0.0, 0.0, 240.0, 104.0),
        rect("b", 480.0, 0.0, 240.0, 104.0),
        explicit,
        bound_arrow("auto", "a", "b", style),
    ]);
    reroute_smart(&mut d);
    let route = route_of(&d, "explicit");
    assert_orthogonal(&route);
    assert_geometry_matches_stored(&d, "explicit");
    assert!((route[0][0] - 240.0).abs() <= 0.1 && (route[0][1] - 83.2).abs() <= 0.1);
    assert!((route[route.len() - 1][0] - 480.0).abs() <= 0.1);
    assert!((route[route.len() - 1][1] - 20.8).abs() <= 0.1);
    let b = element(&d, "explicit").bindings.as_ref().unwrap();
    assert_eq!(b.start_anchor, Some(Anchor::At([1.0, 0.8])));
    assert_eq!(b.end_anchor, Some(Anchor::At([0.0, 0.2])));
    let auto = route_of(&d, "auto");
    assert_orthogonal(&auto);
    assert_geometry_matches_stored(&d, "auto");
    assert!(
        !routes_collide(&route, &auto),
        "auto connector collides with the explicit one: {route:?} / {auto:?}"
    );
    let before = d.clone();
    reroute_smart(&mut d);
    assert_eq!(d, before);
}

#[test]
fn stub_penalties_cover_grid_vertex_touches_and_overlaps() {
    let cfg = Config::new(&smart_style(16.0), 16.0);
    let vertical = Seg {
        a: [336.0, 324.0],
        b: [336.0, 688.0],
    };
    // A horizontal stub ending at a corner on an existing vertical line is a
    // T-touch at a grid vertex, not a free junction.
    let touch = segment_penalty_one([368.0, 612.0], [336.0, 612.0], &vertical, &cfg);
    assert!(
        touch >= cfg.cross_pen - 1e-6,
        "corner touching an existing vertical line must be penalised: {touch}"
    );
    let horizontal = Seg {
        a: [64.0, 192.0],
        b: [576.0, 192.0],
    };
    let touch_h = segment_penalty_one([288.0, 176.0], [288.0, 192.0], &horizontal, &cfg);
    assert!(
        touch_h >= cfg.cross_pen - 1e-6,
        "grid-vertex touch on a horizontal line must be penalised: {touch_h}"
    );
    // A short collinear overlap with an existing vertical line is penalised
    // more than an ordinary crossing.
    let overlap = segment_penalty_one([336.0, 612.0], [336.0, 608.0], &vertical, &cfg);
    assert!(
        overlap >= OVERLAP_BASE + 4.0 * OVERLAP_PER_UNIT - 1e-6,
        "overlap penalty: {overlap}"
    );
}

#[test]
fn smart_route_avoids_locked_tracks_at_grid_vertices_and_collinear_overlaps() {
    // Top and bottom are centred on grid column 320: the tempting shortest
    // path crosses the locked horizontal track at the grid vertex (320, 192).
    let mut locked = free_connector(
        "locked",
        "arrow",
        &[[64.0, 192.0], [576.0, 192.0]],
        Style::default(),
    );
    locked.locked = true;
    let mut d = doc_of(vec![
        rect("top", 280.0, 0.0, 80.0, 80.0),
        rect("bottom", 280.0, 360.0, 80.0, 80.0),
        locked.clone(),
        bound_arrow("down", "top", "bottom", smart_style(16.0)),
    ]);
    reroute_smart(&mut d);
    let route = route_of(&d, "down");
    assert_orthogonal(&route);
    assert_geometry_matches_stored(&d, "down");
    assert!(
        !route_hits_segment(&route, [64.0, 192.0], [576.0, 192.0]),
        "route crossed the locked track at a grid vertex: {route:?}"
    );

    // Collinear locked track through the middle: the automatic route must
    // step aside instead of overlapping it.
    let mut d = doc_of(vec![
        rect("top", 280.0, 0.0, 80.0, 80.0),
        rect("bottom", 280.0, 360.0, 80.0, 80.0),
        {
            let mut l = locked;
            l.points = vec![[320.0, 160.0], [320.0, 240.0]];
            l.x = 0.0;
            l.y = 0.0;
            l.w = 320.0;
            l.h = 240.0;
            l
        },
        bound_arrow("down", "top", "bottom", smart_style(16.0)),
    ]);
    reroute_smart(&mut d);
    let route = route_of(&d, "down");
    assert_orthogonal(&route);
    assert_geometry_matches_stored(&d, "down");
    assert!(
        !route_hits_segment(&route, [320.0, 160.0], [320.0, 240.0]),
        "route overlapped the locked track: {route:?}"
    );
    assert!(route.len() > 2, "expected a detour: {route:?}");
}

#[test]
fn off_grid_stub_jog_is_straightened_to_a_single_elbow() {
    let port = |point: P, out_dir: u8, target: Option<&str>| PortOption {
        point,
        out_dir,
        target_id: target.map(str::to_string),
        box_rect: None,
        candidate: false,
        bias: 0.0,
    };
    let start = port([100.0, 206.0], DIR_E, None);
    let end = port([260.0, 80.0], DIR_W, None);
    let cfg = Config::new(&smart_style(16.0), 16.0);
    // Right -> short up stub jog (14px) -> right -> up -> left.
    let route = vec![
        [100.0, 206.0],
        [128.0, 206.0],
        [128.0, 192.0],
        [288.0, 192.0],
        [288.0, 80.0],
        [260.0, 80.0],
    ];
    let clean = straighten_end_jogs(route, &start, &end, &[], &[], &cfg);
    assert_eq!(
        clean,
        vec![
            [100.0, 206.0],
            [288.0, 206.0],
            [288.0, 80.0],
            [260.0, 80.0],
        ]
    );
    // Forward collinear points are collapsed by simplify_f64.
    assert_eq!(
        simplify_f64(&[[0.0, 0.0], [16.0, 0.0], [48.0, 0.0]]),
        vec![[0.0, 0.0], [48.0, 0.0]]
    );
}
