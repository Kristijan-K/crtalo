use super::*;
use crate::scene::{Bindings, CodeData, TableData, detach_deleted};

fn shape(id: &str, kind: &str, x: f32, y: f32, w: f32, h: f32) -> Element {
    let mut e = Element::new(kind, 0.0, 0.0);
    e.id = id.into();
    (e.x, e.y, e.w, e.h) = (x, y, w, h);
    e
}

fn arrow(id: &str, from: Option<&str>, to: Option<&str>) -> Element {
    let mut e = shape(id, "arrow", 0.0, 0.0, 100.0, 50.0);
    e.points = vec![[0.0, 0.0], [100.0, 50.0]];
    e.bindings = Some(Bindings {
        start_id: from.map(Into::into),
        end_id: to.map(Into::into),
        ..Bindings::default()
    });
    e
}

fn document(elements: impl IntoIterator<Item = Element>) -> Document {
    Document {
        elements: elements.into_iter().collect(),
        ..Document::default()
    }
}

fn close(a: Point, b: Point) -> bool {
    distance(a, b) < 0.01
}

#[test]
fn ellipses_and_diamonds_are_hit_by_their_outline() {
    let d = document([shape("e", "ellipse", 0.0, 0.0, 300.0, 110.0)]);
    assert_eq!(d.hit(150.0, 55.0).as_deref(), Some("e"));
    assert_eq!(d.hit(2.0, 55.0).as_deref(), Some("e"));
    // Inside the box and inside the old pill, outside the ellipse.
    assert_eq!(d.hit(30.0, 12.0), None);
    let d = document([shape("d", "diamond", 0.0, 0.0, 100.0, 100.0)]);
    assert_eq!(d.hit(50.0, 2.0).as_deref(), Some("d"));
    assert_eq!(d.hit(20.0, 20.0), None);
    let d = document([shape("r", "rect", 0.0, 0.0, 100.0, 100.0)]);
    assert_eq!(d.hit(2.0, 2.0).as_deref(), Some("r"));
}

#[test]
fn rotation_turns_what_is_hit_and_what_is_measured() {
    let mut e = shape("r", "rect", 0.0, 0.0, 200.0, 20.0);
    e.rotation = 90.0;
    let d = document([e.clone()]);
    assert_eq!(d.hit(100.0, 100.0).as_deref(), Some("r"));
    assert_eq!(d.hit(10.0, 10.0), None);
    let index = Index::new(&d);
    let b = bounds(&index, &d.elements[0]);
    for (got, wanted) in b.into_iter().zip([90.0, -90.0, 110.0, 110.0]) {
        assert!((got - wanted).abs() < 0.01, "{b:?}");
    }
    // A stroke turns by its points.
    let mut line = shape("l", "line", 0.0, 0.0, 100.0, 0.0);
    line.points = vec![[0.0, 0.0], [100.0, 0.0]];
    line.rotation = 90.0;
    let d = document([line]);
    let points = arrow_points(&d, &d.elements[0]);
    assert!(close(points[0], [50.0, -50.0]) && close(points[1], [50.0, 50.0]));
    assert_eq!(d.hit(50.0, 40.0).as_deref(), Some("l"));
    assert_eq!(d.hit(90.0, 0.0), None);
}

#[test]
fn connectors_end_on_the_real_outline() {
    let e = shape("e", "ellipse", 0.0, 0.0, 200.0, 100.0);
    let p = edge(&e, [1_000.0, 1_000.0]);
    let (nx, ny) = ((p[0] - 100.0) / 100.0, (p[1] - 50.0) / 50.0);
    assert!((nx * nx + ny * ny - 1.0).abs() < 1e-3);
    let d = shape("d", "diamond", 0.0, 0.0, 200.0, 100.0);
    let p = edge(&d, [1_000.0, 1_000.0]);
    let (nx, ny) = ((p[0] - 100.0) / 100.0, (p[1] - 50.0) / 50.0);
    assert!((nx.abs() + ny.abs() - 1.0).abs() < 1e-3);
    let mut r = shape("r", "rect", 0.0, 0.0, 200.0, 100.0);
    assert!(close(edge(&r, [1_000.0, 50.0]), [200.0, 50.0]));
    r.rotation = 90.0;
    assert!(close(edge(&r, [1_000.0, 50.0]), [150.0, 50.0]));
    // Nothing degenerate escapes.
    r.w = 0.0;
    r.h = 0.0;
    assert!(edge(&r, [0.0, 0.0]).iter().all(|n| n.is_finite()));
}

#[test]
fn routes_run_from_edge_to_edge_and_are_hit_where_drawn() {
    for route in [Route::Straight, Route::Curved, Route::Elbow] {
        for (x, y) in [
            (300.0, 0.0),
            (300.0, 200.0),
            (-300.0, 40.0),
            (20.0, 250.0),
            (60.0, -300.0),
        ] {
            let a = shape("a", "rect", 0.0, 0.0, 100.0, 60.0);
            let b = shape("b", "ellipse", x, y, 120.0, 80.0);
            let mut c = arrow("c", Some("a"), Some("b"));
            c.style.route = route;
            let d = document([a.clone(), b.clone(), c]);
            let index = Index::new(&d);
            let path = &paths(&index, &d.elements[2])[0];
            let (start, end) = (path[0], path[path.len() - 1]);
            assert!(
                contains(&a, start, 0.1) && !contains(&a, start, -0.1),
                "{route:?} {x},{y} {start:?}"
            );
            assert!(
                contains(&b, end, 0.1) && !contains(&b, end, -0.1),
                "{route:?} {x},{y} {end:?}"
            );
            let total = path_length(path);
            for k in [0.35, 0.5, 0.65] {
                let p = along(path, total * k);
                assert!(touches(&index, &d.elements[2], p, 1.0), "{route:?}");
            }
            if route == Route::Elbow {
                assert_eq!(arrow_points(&d, &d.elements[2]), *path);
                let corners = connector_vertices(&d, &d.elements[2]);
                for w in corners.windows(2) {
                    assert!(
                        (w[0][0] - w[1][0]).abs() < 0.01 || (w[0][1] - w[1][1]).abs() < 0.01,
                        "{corners:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn free_curves_and_waypoints_pass_through_their_points() {
    let mut line = shape("l", "line", 10.0, 10.0, 100.0, 60.0);
    line.points = vec![
        [0.0, 60.0],
        [40.0, 0.0],
        [40.0, 0.0],
        [80.0, 60.0],
        [100.0, 10.0],
    ];
    line.style.route = Route::Curved;
    let d = document([line.clone()]);
    let path = arrow_points(&d, &line);
    assert!(path.len() > 20);
    for p in &line.points {
        let p = [p[0] + 10.0, p[1] + 10.0];
        assert!(path.iter().any(|q| close(p, *q)), "{p:?}");
    }
    assert!(path.iter().flatten().all(|n| n.is_finite()));
    // Two points: straight when aligned, an S otherwise.
    let mut s = shape("s", "arrow", 0.0, 0.0, 100.0, 80.0);
    s.points = vec![[0.0, 0.0], [100.0, 80.0]];
    s.style.route = Route::Curved;
    let path = arrow_points(&document([s.clone()]), &s);
    let mid = along(&path, path_length(&path) / 2.0);
    assert!(distance(mid, [50.0, 40.0]) < 0.5);
    assert!(
        path[3][1] < path[3][0] * 0.8 - 1.0,
        "leaves along its longer axis"
    );
}

#[test]
fn anchors_resolve_on_shapes_code_lines_and_table_rows() {
    let mut code = shape("code", "code", 100.0, 100.0, 400.0, 200.0);
    code.code = Some(CodeData {
        text: "a\nb\nc\nd".into(),
        line_numbers: true,
        start_line: 40,
        ..CodeData::default()
    });
    let mut table = shape("table", "table", 100.0, 400.0, 300.0, 120.0);
    table.table = Some(TableData {
        rows: vec![vec!["h".into()], vec!["one".into()], vec!["two".into()]],
        header: true,
        row_ids: Vec::new(),
    });
    let far = shape("far", "rect", 900.0, 100.0, 100.0, 100.0);
    let mut c = arrow("c", Some("code"), Some("far"));
    c.bindings.as_mut().unwrap().start_anchor = Some(Anchor::Line(2));
    c.bindings.as_mut().unwrap().end_anchor = Some(Anchor::At([0.0, 0.25]));
    let mut r = arrow("r", Some("far"), Some("table"));
    r.bindings.as_mut().unwrap().end_anchor = Some(Anchor::Row(2));
    let d = document([code.clone(), table.clone(), far, c, r]);
    let path = arrow_points(&d, &d.elements[3]);
    let layout = code_layout(&code).unwrap();
    assert!(close(
        path[0],
        [500.0, layout.top + 1.5 * layout.line_height]
    ));
    assert!(close(path[1], [900.0, 125.0]));
    let rows = table_layout(&table).unwrap().rows;
    assert_eq!(rows.len(), 4);
    assert!((rows[0] - 400.0).abs() < 0.01 && (rows[3] - 520.0).abs() < 0.01);
    let path = arrow_points(&d, &d.elements[4]);
    assert!(close(path[1], [400.0, (rows[2] + rows[3]) / 2.0]));
    // A line past the end stays on the card, and the card's left side is used from the left.
    let left = anchor_point(&code, Some(Anchor::Line(9_999)), Some([0.0, 0.0])).unwrap();
    assert!(left[0] == 100.0 && left[1] <= 300.0);
    // Anchors that do not fit their target fall back to the edge.
    assert!(anchor_point(&d.elements[2], Some(Anchor::Line(1)), None).is_none());
    assert!(anchor_point(&table, Some(Anchor::Row(99)), None).unwrap()[1] < 520.0);
}

#[test]
fn a_table_drawn_smaller_keeps_its_rows_and_columns_in_proportion() {
    // Padding and the narrowest column scale with the text, so a table at 60% of its size wraps
    // every cell as it does at full size: its rows and columns keep their proportions.
    let rows = || {
        vec![
            vec!["id".into(), "BIGINT".into(), "PK".into()],
            vec!["customer_id".into(), "BIGINT".into(), "FK".into()],
            vec!["status".into(), "VARCHAR(32)".into(), String::new()],
            vec!["total".into(), "DECIMAL(12,2)".into(), String::new()],
        ]
    };
    let layout = |w: f32, h: f32, font: f32| {
        let mut e = shape("t", "table", 0.0, 0.0, w, h);
        e.table = Some(TableData {
            rows: rows(),
            header: true,
            row_ids: Vec::new(),
        });
        e.style.font_size = Some(font);
        table_layout(&e).unwrap()
    };
    let share = |edges: &[f32]| {
        let (first, last) = (edges[0], edges[edges.len() - 1]);
        edges
            .iter()
            .map(|e| (e - first) / (last - first))
            .collect::<Vec<_>>()
    };
    let full = layout(300.0, 150.0, 13.0);
    let small = layout(180.0, 90.0, 7.8);
    for (a, b) in share(&full.rows).iter().zip(share(&small.rows)) {
        assert!((a - b).abs() < 0.01, "rows {a} != {b}");
    }
    for (a, b) in share(&full.columns).iter().zip(share(&small.columns)) {
        assert!((a - b).abs() < 0.01, "columns {a} != {b}");
    }
}

#[test]
fn every_head_ends_at_the_tip_and_survives_tiny_lines() {
    let path = [[0.0, 0.0], [100.0, 0.0]];
    for kind in Arrowhead::ALL {
        let h = head(*kind, &path, 2.0);
        let points: Vec<_> = h.strokes.iter().chain(&h.fills).flatten().collect();
        assert_eq!(points.is_empty(), *kind == Arrowhead::None, "{kind:?}");
        assert!(
            points
                .iter()
                .all(|p| p[0] <= 100.01 && p[0] > 80.0 && p[1].abs() < 10.0)
        );
        assert!(h.trim <= 20.0);
        for tiny in [[[0.0, 0.0], [0.0, 0.0]], [[0.0, 0.0], [0.1, 0.0]]] {
            let h = head(*kind, &tiny, 2.0);
            assert!(
                h.strokes
                    .iter()
                    .chain(&h.fills)
                    .flatten()
                    .flatten()
                    .all(|n| n.is_finite())
            );
        }
    }
    // A jitter at the very end does not turn the head.
    let jitter = head(
        Arrowhead::Triangle,
        &[[0.0, 0.0], [100.0, 0.0], [100.0, 0.5]],
        2.0,
    );
    assert!((jitter.fills[0][1][0] - jitter.fills[0][2][0]).abs() < 1.0);
    let line = shape("l", "line", 0.0, 0.0, 10.0, 0.0);
    assert_eq!(heads(&line), [Arrowhead::None, Arrowhead::None]);
    assert_eq!(
        heads(&arrow("a", None, None)),
        [Arrowhead::None, Arrowhead::Arrow]
    );
}

#[test]
fn optional_cardinalities_are_distinct_hollow_and_keep_legacy_heads() {
    let path = [[0.0, 0.0], [100.0, 0.0]];
    let legacy_one = head(Arrowhead::One, &path, 2.0);
    assert_eq!(legacy_one.strokes, vec![vec![[93.0, 6.0], [93.0, -6.0]]]);
    let legacy_many = head(Arrowhead::Many, &path, 2.0);
    assert_eq!(
        legacy_many.strokes,
        vec![
            vec![[100.0, 6.0], [89.0, 0.0], [100.0, -6.0]],
            vec![[89.0, 0.0], [100.0, 0.0]]
        ]
    );
    let variants = [
        Arrowhead::ZeroOrOne,
        Arrowhead::ExactlyOne,
        Arrowhead::ZeroOrMany,
        Arrowhead::OneOrMany,
    ];
    let heads: Vec<_> = variants
        .iter()
        .map(|&kind| head(kind, &path, 2.0))
        .collect();
    for (i, a) in heads.iter().enumerate() {
        assert!(a.fills.is_empty(), "cardinality circles must be hollow");
        for b in &heads[i + 1..] {
            assert_ne!(a.strokes, b.strokes);
        }
    }
    for i in [0, 2] {
        let h = &heads[i];
        let ring = h.strokes.last().unwrap();
        assert!(ring.len() >= 16 && close(ring[0], *ring.last().unwrap()));
        assert!(h.trim > 0.0, "shaft must stop before the hollow circle");
        let farthest = ring.iter().map(|p| 100.0 - p[0]).fold(0.0_f32, f32::max);
        assert!((h.trim - farthest).abs() < 0.001);
    }
    let short = [[0.0, 0.0], [8.0, 0.0]];
    let optional = head(Arrowhead::ZeroOrOne, &short, 2.0);
    assert!(
        connector_shaft(
            &short,
            [Arrowhead::None, Arrowhead::ZeroOrOne],
            [0.0, optional.trim]
        )
        .is_empty(),
        "a short shaft must not show through a hollow circle"
    );
    let legacy = connector_shaft(&short, [Arrowhead::None, Arrowhead::Triangle], [0.0, 20.0]);
    assert_eq!(
        legacy,
        [[0.0, 0.0], [4.4, 0.0]],
        "legacy short-head trimming stays unchanged"
    );
    let zero = [[0.0, 0.0], [0.0, 0.0]];
    assert_eq!(
        connector_shaft(&zero, [Arrowhead::None, Arrowhead::Many], [0.0, 0.0]),
        zero
    );
}

#[test]
fn arrowhead_shapes_are_hit_at_both_ends() {
    for kind in Arrowhead::ALL
        .iter()
        .copied()
        .filter(|h| *h != Arrowhead::None)
    {
        let mut e = arrow("heads", None, None);
        e.points = vec![[0.0, 0.0], [100.0, 0.0]];
        e.style.arrow_start = Some(kind);
        e.style.arrow_end = Some(kind);
        let d = document([e]);
        let index = Index::new(&d);
        let path = paths(&index, &d.elements[0]).pop().unwrap();
        for path in [path.clone(), path.into_iter().rev().collect()] {
            let head = head(kind, &path, d.elements[0].style.stroke_width);
            let point = head
                .strokes
                .iter()
                .chain(&head.fills)
                .flatten()
                .max_by(|a, b| a[1].abs().total_cmp(&b[1].abs()))
                .copied()
                .unwrap();
            assert!(
                touches(&index, &d.elements[0], point, 0.1),
                "{kind:?} at {point:?}"
            );
        }
    }
}

#[test]
fn closed_strokes_fill_and_open_ones_do_not() {
    let mut e = shape("s", "freehand", 0.0, 0.0, 100.0, 100.0);
    e.points = vec![[0.0, 0.0], [100.0, 0.0], [100.0, 100.0], [0.0, 100.0]];
    e.style.fill = "#ffd43b".into();
    let d = |e: &Element| document([e.clone()]);
    assert_eq!(d(&e).hit(50.0, 50.0), None, "open");
    e.closed = true;
    assert_eq!(d(&e).hit(50.0, 50.0).as_deref(), Some("s"));
    assert_eq!(
        d(&e).hit(0.0, 50.0).as_deref(),
        Some("s"),
        "the closing side is drawn"
    );
    e.style.fill = "transparent".into();
    assert_eq!(d(&e).hit(50.0, 50.0), None, "nothing inside to hit");
    e.closed = false;
    e.style.fill = "#ffd43b".into();
    e.points.push([1.0, 2.0]);
    assert_eq!(d(&e).hit(50.0, 50.0).as_deref(), Some("s"), "its ends meet");
    // The default colour is still an explicit colour in version 2.
    e.style.fill = crate::scene::Style::default().fill;
    assert_eq!(d(&e).hit(50.0, 50.0).as_deref(), Some("s"));
    // Version 1 strokes were never filled, regardless of their stored fill.
    let mut old = d(&e);
    old.version = 1;
    assert_eq!(old.hit(50.0, 50.0), None);
}

#[test]
fn path_data_is_flattened_and_bad_data_falls_back_to_points() {
    let strokes = svg_path("M0 0 C 0 50 100 50 100 0 Z M 10 10 L 20 10");
    assert_eq!(strokes.len(), 2);
    assert_eq!(strokes[0].first(), strokes[0].last());
    assert!(strokes[0].len() > 8);
    assert!(svg_path("M 0 0 L nonsense").is_empty());
    assert!(svg_path("").is_empty());
    assert!(svg_path("M 1e39 0 L 5 5").is_empty());
    assert!(svg_path("M 0 0 C 1e100 0 1e100 1e100 5 5").is_empty());
    assert!(svg_path("M 0 0 Q NaN 5 10 5").is_empty());
    let too_many = format!("M 0 0 {}", "L 1 1 ".repeat(60_000));
    assert!(svg_path(&too_many).iter().map(Vec::len).sum::<usize>() <= MAX_PATH_POINTS);
    let mut e = shape("s", "freehand", 5.0, 5.0, 10.0, 10.0);
    e.d = Some("nonsense".into());
    e.points = vec![[0.0, 0.0], [3.0, 4.0]];
    let d = document([e]);
    assert_eq!(
        paths(&Index::new(&d), &d.elements[0]),
        [[[5.0, 5.0], [8.0, 9.0]]]
    );
}

#[test]
fn frames_are_drawn_behind_their_children_and_cycles_are_safe() {
    let mut child = shape("child", "rect", 0.0, 0.0, 10.0, 10.0);
    child.parent = Some("inner".into());
    let mut inner = shape("inner", "frame", 0.0, 0.0, 50.0, 50.0);
    inner.parent = Some("outer".into());
    let outer = shape("outer", "frame", 0.0, 0.0, 90.0, 90.0);
    let other = shape("other", "rect", 0.0, 0.0, 5.0, 5.0);
    let d = document([other, child, inner, outer]);
    let ids: Vec<&str> = draw_order(&d)
        .into_iter()
        .map(|i| d.elements[i].id.as_str())
        .collect();
    assert_eq!(ids, ["other", "outer", "inner", "child"]);
    assert_eq!(d.hit(2.0, 2.0).as_deref(), Some("child"));
    let mut a = shape("a", "frame", 0.0, 0.0, 5.0, 5.0);
    a.parent = Some("b".into());
    let mut b = shape("b", "frame", 0.0, 0.0, 5.0, 5.0);
    b.parent = Some("a".into());
    let mut own = shape("own", "frame", 0.0, 0.0, 5.0, 5.0);
    own.parent = Some("own".into());
    assert_eq!(draw_order(&document([a, b, own])).len(), 3);
}

#[test]
fn a_deep_frame_chain_is_ordered_once() {
    let count = 10_000;
    let mut elements: Vec<Element> = (0..count)
        .map(|i| {
            let mut frame = shape(&format!("frame-{i}"), "frame", 0.0, 0.0, 10.0, 10.0);
            if i + 1 < count {
                frame.parent = Some(format!("frame-{}", i + 1));
            }
            frame
        })
        .collect();
    elements[0].kind = "rect".into();
    let order = draw_order(&document(elements));
    assert_eq!(order.len(), count);
    assert_eq!(order[0], count - 1);
    assert_eq!(order[count - 1], 0);
}

#[test]
fn hidden_elements_are_not_hit_measured_or_bound() {
    let mut e = shape("r", "rect", 0.0, 0.0, 100.0, 100.0);
    e.hidden = true;
    let d = document([e]);
    assert_eq!(d.hit(50.0, 50.0), None);
    assert_eq!(d.bindable_near(50.0, 50.0, 10.0), None);
    assert!(content_bounds(&d, |_| true).is_none());
}

#[test]
fn connectors_attach_to_a_frame_only_at_its_border() {
    let d = document([shape("f", "frame", 0.0, 0.0, 400.0, 300.0)]);
    assert_eq!(d.bindable_near(200.0, 150.0, 10.0), None);
    assert_eq!(d.bindable_near(4.0, 150.0, 10.0).as_deref(), Some("f"));
}

#[test]
fn content_bounds_hold_everything_painted() {
    let mut blob = shape("s", "freehand", 100.0, 100.0, 1_000.0, 1_000.0);
    blob.points = vec![[0.0, 0.0], [40.0, 30.0]];
    blob.style.stroke_width = 20.0;
    let d = document([blob]);
    // The declared size is larger than the stroke and is not believed.
    let b = content_bounds(&d, |_| true).unwrap();
    assert!(b[0] <= 90.0 && b[2] >= 150.0 && b[2] < 160.0, "{b:?}");
    let frame = shape("f", "frame", 0.0, 0.0, 100.0, 100.0);
    assert!(content_bounds(&document([frame]), |_| true).unwrap()[1] <= -FRAME_TITLE);
}

#[test]
fn elevated_boxes_bound_the_shadow_they_cast() {
    // A UI card's shadow reaches as far as a code card's, so fit and export keep all of it.
    let bounds = |kind: &str| {
        content_bounds(
            &document([shape("e", kind, 100.0, 100.0, 200.0, 100.0)]),
            |_| true,
        )
        .unwrap()
    };
    assert_eq!(bounds("ui_card"), [86.0, 86.0, 314.0, 214.0]);
    assert_eq!(bounds("ui_modal"), bounds("code"));
}

#[test]
fn bounds_include_connector_labels_and_turned_frame_titles() {
    let mut line = shape("line", "line", 0.0, 0.0, 0.0, 200.0);
    line.points = vec![[0.0, 0.0], [0.0, 200.0]];
    line.label = Some("A connector label".into());
    let bounds = content_bounds(&document([line]), |_| true).unwrap();
    assert!(bounds[0] <= -90.0 && bounds[2] >= 90.0);
    let mut frame = shape("frame", "frame", 0.0, 0.0, 200.0, 100.0);
    frame.rotation = 90.0;
    let title_corner = turned(&frame, [frame.x, frame.y - FRAME_TITLE]);
    let bounds = content_bounds(&document([frame]), |_| true).unwrap();
    assert!(title_corner[0] >= bounds[0] && title_corner[0] <= bounds[2]);
    assert!(title_corner[1] >= bounds[1] && title_corner[1] <= bounds[3]);
}

#[test]
fn deleting_a_target_keeps_the_drawn_route() {
    for route in [Route::Straight, Route::Curved, Route::Elbow] {
        let mut c = arrow("c", Some("a"), Some("b"));
        c.style.route = route;
        c.rotation = 30.0;
        let d = document([
            shape("a", "rect", 0.0, 0.0, 100.0, 60.0),
            shape("b", "rect", 300.0, 200.0, 100.0, 60.0),
            c,
        ]);
        let before = arrow_points(&d, &d.elements[2]);
        let mut left = d.elements[2].clone();
        detach_deleted(&d, &mut left, &["a", "b"].into()).unwrap();
        let after = arrow_points(&document([left.clone()]), &left);
        assert!(
            close(before[0], after[0]) && close(before[before.len() - 1], after[after.len() - 1])
        );
        for p in &before {
            let near = after
                .windows(2)
                .map(|w| segment_distance(*p, w[0], w[1]))
                .fold(f32::MAX, f32::min);
            assert!(near < 1.0, "{route:?} {near}");
        }
    }
}

#[test]
fn code_shrinks_to_fit_unless_a_size_is_set() {
    let mut e = shape("c", "code", 0.0, 0.0, 440.0, 200.0);
    e.code = Some(CodeData {
        text: ["let value = compute(something);"; 5].join("\n"),
        line_numbers: true,
        start_line: 1,
        ..CodeData::default()
    });
    assert_eq!(code_layout(&e).unwrap().font_size, 13.0);
    e.w = 200.0;
    let small = code_layout(&e).unwrap();
    assert!(small.font_size < 13.0 && small.font_size >= 6.0);
    assert!(small.left + 31.0 * small.font_size * 0.6 <= 200.0);
    e.style.font_size = Some(20.0);
    assert_eq!(code_layout(&e).unwrap().font_size, 20.0);
    e.h = 1.0;
    assert_eq!(code_layout(&e).unwrap().visible, 0);
}

#[test]
fn the_showcase_is_valid_and_hit_where_it_is_drawn() {
    let text = include_str!("../tests/fixtures/showcase.json");
    let mut d: Document = serde_json::from_str(text).unwrap();
    // Keep the historical showcase stable while also exercising the new diagram kinds.
    d.elements.push(Element::new("lane", 1500.0, 200.0));
    d.elements.push(Element::new("database", 1800.0, 400.0));
    d.elements.push(Element::new("timeline", 2200.0, 200.0));
    d.elements.push(Element::new("chart", 2200.0, 700.0));
    let mut card = Element::new("markdown", 1500.0, 700.0);
    card.markdown.as_mut().unwrap().text = "# Note\n\nA card of **Markdown**.".into();
    d.elements.push(card);
    d.validate().unwrap();
    let index = Index::new(&d);
    for e in d.elements.iter().filter(|e| !e.hidden && is_path(e)) {
        for path in paths(&index, e) {
            let p = along(&path, path_length(&path) * 0.4);
            assert!(touches(&index, e, p, 0.5), "{}", e.id);
        }
    }
    for kind in crate::scene::KINDS {
        let shown = d.elements.iter().any(|e| e.kind == *kind);
        // A scene is a camera target, never painted, so the showcase does not need one.
        assert!(
            shown || kind.starts_with("ui_") || *kind == "scene",
            "{kind} is not in the showcase"
        );
    }
}
#[test]
fn painted_bounds_hold_every_connector_head() {
    use crate::scene::Arrowhead;
    for kind in [
        Arrowhead::Arrow,
        Arrowhead::Triangle,
        Arrowhead::Dot,
        Arrowhead::Bar,
        Arrowhead::Diamond,
        Arrowhead::One,
        Arrowhead::Many,
        Arrowhead::ZeroOrOne,
        Arrowhead::ExactlyOne,
        Arrowhead::ZeroOrMany,
        Arrowhead::OneOrMany,
    ] {
        let mut e = shape("head", "arrow", 100.0, 100.0, 1.0, 0.0);
        e.points = vec![[0.0, 0.0], [1.0, 0.0]];
        e.style.stroke_width = 0.1;
        e.style.arrow_end = Some(kind);
        let d = document([e.clone()]);
        let strokes = paths(&Index::new(&d), &e);
        let b = painted_bounds(&e, &strokes);
        let h = head(kind, &strokes[0], e.style.stroke_width);
        for p in h.strokes.iter().chain(&h.fills).flatten() {
            let r = e.style.stroke_width / 2.0;
            assert!(
                p[0] - r >= b[0] && p[0] + r <= b[2] && p[1] - r >= b[1] && p[1] + r <= b[3],
                "{kind:?} {p:?} outside {b:?}"
            );
        }
    }
}

#[test]
fn painted_bounds_hold_the_actual_brush_and_hand_ink() {
    use crate::ink::{self, StrokeInput};
    use crate::scene::{Brush, Hand};
    for hand in [Hand::Clean, Hand::Sketch, Hand::Loose, Hand::Mine] {
        for brush in [Brush::Ink, Brush::Brush, Brush::Marker] {
            let mut e = Element::new("freehand", 0.0, 0.0);
            (e.x, e.y, e.w, e.h, e.rotation) = (30.0, 50.0, 300.0, 0.0, 37.0);
            e.points = vec![[0.0, 0.0], [300.0, 0.0]];
            e.style.stroke_width = 100.0;
            e.brush = Some(brush);
            e.hand = Some(hand);
            let doc = Document {
                elements: vec![e.clone()],
                ..Document::default()
            };
            let paths = paths(&Index::new(&doc), &e);
            let b = painted_bounds(&e, &paths);
            let profile = if hand == Hand::Mine {
                ink::HandProfile {
                    wobble: 12.0,
                    tremor: 3.0,
                    overshoot: 60.0,
                    ..ink::profile(hand)
                }
            } else {
                ink::profile(hand)
            };
            let stroke = ink::ink(&StrokeInput {
                points: &e.points,
                d: None,
                closed: false,
                brush,
                hand: &profile,
                size: e.style.stroke_width,
                pressure: &[],
                tilt: &[],
                time_ms: &[],
                seed: &e.id,
                natural: false,
            });
            for p in stroke.outlines().iter().flatten() {
                let p = rotate([e.x + p[0], e.y + p[1]], centre(&e), e.rotation);
                assert!(
                    p[0] >= b[0] && p[0] <= b[2] && p[1] >= b[1] && p[1] <= b[3],
                    "{hand:?} {brush:?}: {p:?} outside {b:?}"
                );
            }
        }
    }
}

#[test]
fn a_scaled_connector_is_bounded_by_its_scaled_head() {
    use crate::scene::Arrowhead;
    // `arrow_size` replaces the default head size, so a small head must not inflate the bounds
    // to the size of a default head, while the head as drawn must still be covered.
    let mut e = shape("scaled", "arrow", 100.0, 100.0, 200.0, 0.0);
    e.points = vec![[0.0, 0.0], [200.0, 0.0]];
    e.style.stroke_width = 30.0;
    e.style.arrow_end = Some(Arrowhead::Triangle);
    e.style.arrow_size = Some(4.0);
    let d = document([e.clone()]);
    let strokes = paths(&Index::new(&d), &e);
    let b = painted_bounds(&e, &strokes);
    let nominal = bounds_of(strokes.iter().flatten()).unwrap();
    let reach = e.style.stroke_width + 4.0;
    let allowed = [
        nominal[0] - reach,
        nominal[1] - reach,
        nominal[2] + reach,
        nominal[3] + reach,
    ];
    assert!(
        b[0] >= allowed[0] - 0.01
            && b[1] >= allowed[1] - 0.01
            && b[2] <= allowed[2] + 0.01
            && b[3] <= allowed[3] + 0.01,
        "{b:?} is larger than the scaled head allows: {allowed:?}"
    );
    let head = element_head(&e, Arrowhead::Triangle, &strokes[0]);
    for p in head.strokes.iter().chain(&head.fills).flatten() {
        assert!(
            p[0] >= b[0] && p[0] <= b[2] && p[1] >= b[1] && p[1] <= b[3],
            "{p:?} outside {b:?}"
        );
    }
}

#[test]
fn marker_fill_bounds_follow_the_region_not_the_hands_allowance() {
    use crate::scene::{Brush, FillStyle, Hand};
    // A closed freehand region of about 240 by 180 units, from (40, 60). Its marker fill has no
    // outline (AI and draw areas are transparent-edged), so the only paint is clipped to the
    // region. Its bounds must stay within the region plus antialiasing, whatever hand drew it.
    // The region's own bounds are about [40, 37.5, 280, 210].
    for hand in [Hand::Clean, Hand::Sketch, Hand::Loose, Hand::Mine] {
        let mut e = Element::new("freehand", 0.0, 0.0);
        (e.x, e.y) = (40.0, 60.0);
        e.d = Some("M0 0 C120 -30 240 -30 240 0 L220 150 L20 150 Z".into());
        e.closed = true;
        e.hand = Some(hand);
        e.brush = Some(Brush::Marker);
        e.style.fill = "#ee9833".into();
        e.style.fill_style = FillStyle::Marker;
        e.style.stroke = "transparent".into();
        e.style.stroke_width = 2.0;
        let doc = document([e.clone()]);
        let strokes = paths(&Index::new(&doc), &e);
        let b = painted_bounds(&e, &strokes);
        assert!(
            b[0] <= 40.0 && b[1] <= 37.5 && b[2] >= 280.0 && b[3] >= 210.0,
            "{hand:?}: the region is not inside {b:?}"
        );
        // The region plus one unit of antialiasing and a little for curve fitting. The
        // allowance for the hand's wobble and overshoot is not added to clipped marker paint.
        assert!(
            b[0] >= 40.0 - 1.0 - 2.0
                && b[1] >= 37.5 - 1.0 - 2.0
                && b[2] <= 280.0 + 1.0 + 2.0
                && b[3] <= 210.0 + 1.0 + 2.0,
            "{hand:?}: marker bounds {b:?} reach beyond the region"
        );
    }
}

#[test]
fn markdown_height_estimates_the_lines_the_card_shows() {
    let card = |text: &str, plain: bool| {
        let mut e = Element::new("markdown", 0.0, 0.0);
        e.w = 420.0;
        e.markdown = Some(crate::scene::MarkdownData {
            text: text.into(),
            plain,
        });
        e
    };
    let one = markdown_height(&card("One line", false));
    assert!((one - 21.0).abs() < 0.5, "one body line is 14 × 1.5: {one}");
    assert!(
        markdown_height(&card("# Big", false)) > one * 1.9,
        "headings are taller"
    );
    let gap = markdown_height(&card("a\n\nb", false)) - 2.0 * one;
    assert!(
        (gap - 10.0).abs() < 0.5,
        "a blank line is the paragraph gap: {gap}"
    );
    let fenced = markdown_height(&card("```\nx\ny\n```", false));
    assert!(
        (fenced - (2.0 * 18.75 + 16.0)).abs() < 0.5,
        "two code lines and the block's padding: {fenced}"
    );
    assert!(
        markdown_height(&card("# not a heading", true))
            < markdown_height(&card("# not a heading", false))
    );
    let long = card(&"word ".repeat(2_000), false);
    assert!(markdown_max_scroll(&long) > 0.0);
    assert_eq!(markdown_max_scroll(&card("Short", false)), 0.0);
    assert_eq!(clamp_markdown_scroll(&long, f32::NAN), 0.0);
    assert_eq!(clamp_markdown_scroll(&long, -5.0), 0.0);
    assert_eq!(
        clamp_markdown_scroll(&long, 1.0e12),
        markdown_max_scroll(&long)
    );
}

#[test]
fn a_spot_on_a_picture_stays_on_its_pixel_through_a_crop() {
    // A spot is a fraction of the whole picture, so after a crop it still lands on the same pixel.
    let mut pic = shape("img", "image", 100.0, 100.0, 200.0, 200.0);
    pic.image = Some(crate::scene::ImageData {
        asset: "a.png".into(),
        natural: [200.0, 200.0],
        ..Default::default()
    });
    let spot = Some(Anchor::Spot([0.5, 0.5]));
    assert!(close(
        anchor_point(&pic, spot.clone(), None).unwrap(),
        [200.0, 200.0]
    ));
    // The crop a Crop leaves: the box keeps the middle half of the picture.
    pic.x = 150.0;
    pic.y = 150.0;
    (pic.w, pic.h) = (100.0, 100.0);
    if let Some(data) = pic.image.as_mut() {
        data.crop = Some([0.25, 0.25, 0.5, 0.5]);
    }
    assert!(
        close(
            anchor_point(&pic, spot.clone(), None).unwrap(),
            [200.0, 200.0]
        ),
        "the same pixel after the crop"
    );
    // A spot the crop has cut away sits on the nearest visible edge.
    let left = Some(Anchor::Spot([0.1, 0.1]));
    assert!(close(
        anchor_point(&pic, left, None).unwrap(),
        [150.0, 150.0]
    ));
    let right = Some(Anchor::Spot([0.9, 0.9]));
    assert!(close(
        anchor_point(&pic, right, None).unwrap(),
        [250.0, 250.0]
    ));
}

/// The painted bounds of `e` from the cache, and from the uncached computation.
fn cached_and_plain(e: &Element) -> ([f32; 4], [f32; 4]) {
    let doc = document([e.clone()]);
    let strokes = paths(&Index::new(&doc), e);
    (painted_bounds(e, &strokes), painted(e, &strokes, false))
}

fn same_bits(a: [f32; 4], b: [f32; 4]) -> bool {
    a.map(f32::to_bits) == b.map(f32::to_bits)
}

#[test]
fn cached_ink_bounds_match_the_uncached_ones_bit_for_bit() {
    use crate::scene::{Brush, Hand};
    let text = [
        include_str!("../tests/fixtures/showcase.json"),
        include_str!("../tests/fixtures/legacy-plan-fox.json"),
        include_str!("../tests/fixtures/golden/strokes.json"),
    ];
    let mut elements: Vec<Element> = text
        .into_iter()
        .flat_map(|t| serde_json::from_str::<Document>(t).unwrap().elements)
        .filter(|e| e.kind == "freehand")
        .collect();
    for hand in [Hand::Clean, Hand::Sketch, Hand::Mine] {
        for brush in [Brush::Ink, Brush::Marker] {
            let mut line = Element::new("freehand", 40.0, 60.0);
            line.points = vec![[0.0, 0.0], [120.0, 30.0], [240.0, -10.0]];
            line.style.stroke_width = 3.0;
            (line.brush, line.hand) = (Some(brush), Some(hand));
            let mut curve = line.clone();
            curve.points.clear();
            curve.d = Some("M0 0 C 50 -40 100 40 150 0".into());
            elements.extend([line, curve]);
        }
    }
    assert!(elements.len() > 20, "{} freehand strokes", elements.len());
    for e in &elements {
        let (first, plain) = cached_and_plain(e);
        // The second call is a cache hit.
        let (second, _) = cached_and_plain(e);
        assert!(same_bits(first, plain), "{}: {first:?} != {plain:?}", e.id);
        assert!(
            same_bits(second, plain),
            "{}: {second:?} != {plain:?}",
            e.id
        );
    }
}

#[test]
fn a_cached_ink_outline_is_not_reused_after_an_input_changes() {
    use crate::scene::{Brush, Hand};
    let mut base = Element::new("freehand", 30.0, 50.0);
    base.id = "stale".into();
    base.points = vec![[0.0, 0.0], [200.0, 40.0], [300.0, 0.0]];
    base.style.stroke_width = 4.0;
    base.brush = Some(Brush::Ink);
    base.hand = Some(Hand::Sketch);
    let changes: Vec<(&str, fn(&mut Element))> = vec![
        ("points", |e| e.points[1][1] += 25.0),
        ("d", |e| e.d = Some("M0 0 C 80 -60 160 60 240 0".into())),
        ("stroke_width", |e| e.style.stroke_width = 30.0),
        ("rotation", |e| e.rotation = 45.0),
        ("x", |e| e.x += 90.0),
        ("brush", |e| e.brush = Some(Brush::Marker)),
        ("hand", |e| e.hand = Some(Hand::Loose)),
        ("closed", |e| e.closed = true),
    ];
    // Fill the cache with the original first.
    let (before, plain) = cached_and_plain(&base);
    assert!(same_bits(before, plain));
    for (name, change) in changes {
        let mut e = base.clone();
        change(&mut e);
        let (cached, plain) = cached_and_plain(&e);
        assert!(same_bits(cached, plain), "{name}: {cached:?} != {plain:?}");
        assert!(!same_bits(plain, before), "{name} should move the outline");
    }
    // Going back to the original is still right.
    let (again, _) = cached_and_plain(&base);
    assert!(same_bits(again, before));
}

#[test]
fn the_ink_cache_stays_bounded() {
    let mut cache = HashMap::new();
    let total = INK_CACHE_LIMIT as u64 * 2 + 5;
    for key in 0..total {
        let bounds = [key as f32, 0.0, 1.0, 1.0];
        assert_eq!(remember(&mut cache, key, || Some(bounds)), Some(bounds));
        assert!(cache.len() <= INK_CACHE_LIMIT, "{} entries", cache.len());
    }
    // A key still held is answered without computing it again.
    let last = total - 1;
    assert_eq!(
        remember(&mut cache, last, || unreachable!("cached")),
        Some([last as f32, 0.0, 1.0, 1.0])
    );
}
