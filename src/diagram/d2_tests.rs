//! D2 subset corpus (25 small fresh sources covering the documented features) and feature tests.
use super::*;
use crate::import::build;
use crate::import::graph::{Direction, Shape};
use crate::import::mermaid::sequence::Event;
use crate::scene::{Arrowhead, Dash, DiagramLang, Document, Element, Hand};
use crate::source_element::Ctx;

fn block(id: &str, text: &str) -> Element {
    let mut e = Element::new("diagram", 40.0, 30.0);
    e.id = id.into();
    if let Some(d) = e.diagram.as_mut() {
        d.lang = DiagramLang::D2;
        d.text = text.into();
    }
    e
}

fn graph_of(text: &str) -> crate::import::graph::Graph {
    let (model, _warnings) = d2::parse(text).unwrap_or_else(|e| panic!("{e}\n---\n{text}"));
    match model {
        Model::Graph(g) => g,
        _ => panic!("expected a graph for:\n{text}"),
    }
}

const CORPUS: &[(&str, &str)] = &[
    ("simple_nodes", "client\nserver\nclient -> server\n"),
    (
        "labels_and_quotes",
        "a: First step\n\"b c\": \"Second, quoted\"\na -> \"b c\": goes\n",
    ),
    (
        "arrow_operators",
        "a -> b: forward\nc <- d: backward\ne <-> f: both\ng -- h: plain\n",
    ),
    ("chains", "a -> b -> c -> d: done\n"),
    (
        "containers_block",
        "group: My Group {\n  a: Alpha\n  b: Beta\n  a -> b: talk\n}\n",
    ),
    (
        "containers_dot",
        "cloud.api: API\ncloud.db: DB\ncloud.api -> cloud.db: query\n",
    ),
    (
        "nested_containers",
        "outer: {\n  inner: {\n    a -> b\n  }\n  c -> a\n}\n",
    ),
    ("direction_right", "direction: right\na -> b -> c\n"),
    ("direction_down", "direction: down\na -> b\n"),
    (
        "shapes_basic",
        "a.shape: rectangle\nb.shape: square\nc.shape: circle\nd.shape: oval\ne.shape: diamond\nf.shape: hexagon\na -> b -> c -> d -> e -> f\n",
    ),
    (
        "shapes_data",
        "a.shape: cylinder\nb.shape: queue\nc.shape: page\nd.shape: document\ne.shape: parallelogram\nf.shape: stored_data\na -> b -> c -> d -> e -> f\n",
    ),
    (
        "shapes_misc",
        "a.shape: cloud\nb.shape: person\nc.shape: package\nd.shape: step\ne.shape: callout\nf.shape: text\na -> b -> c -> d -> e -> f\n",
    ),
    ("unknown_shape", "a.shape: pretzel\na -> b\n"),
    (
        "sql_table",
        "users: Users {\n  shape: sql_table\n  id: int {constraint: primary_key}\n  name: varchar\n}\norders: Orders {\n  shape: sql_table\n  id: int {constraint: primary_key}\n  user_id: int {constraint: foreign_key}\n}\norders.user_id -> users.id\n",
    ),
    (
        "sql_table_dot_decl",
        "users.shape: sql_table\nusers: {\n  id: int\n  email: text {constraint: unique}\n}\n",
    ),
    (
        "class_block",
        "Shape: {\n  shape: class\n  name: string\n  area(): float\n}\n",
    ),
    (
        "sequence_root",
        "shape: sequence_diagram\nalice: Alice\nbob: Bob\nalice -> bob: Hello\nbob -> alice: Hi\n",
    ),
    (
        "sequence_block",
        "flow: {\n  shape: sequence_diagram\n  api -> db: read\n  db -> api: rows\n}\n",
    ),
    (
        "sequence_span",
        "shape: sequence_diagram\na -> b: Request {\n  b -> c: forward\n}\nb -> a: Response\n",
    ),
    (
        "node_styles",
        "a: {\n  style.fill: \"#ffcc00\"\n  style.stroke: #202020\n  style.stroke-width: 3\n  style.stroke-dash: 5\n  style.font-color: #101010\n  style.opacity: 0.8\n}\na -> b\n",
    ),
    (
        "style_block",
        "a: {\n  style: {\n    fill: red\n    stroke: blue\n  }\n}\n",
    ),
    (
        "classes_and_shapes",
        "classes: {\n  note: {\n    shape: hexagon\n    style.fill: \"#eef\"\n    style: { stroke: \"#224466\" }\n  }\n}\na: {class: note}\nb.class: note\na -> b\n",
    ),
    (
        "block_strings",
        "a: |md\n  # Heading\n  Some **plain** text\n  |\nb: |short label|\na -> b\n",
    ),
    (
        "comments_semicolons_quotes",
        "# leading comment\na: \"Label # not a comment\" # trailing comment\nb: { c; d -> c }\nstyle.fill: #abc\n",
    ),
    (
        "ignored_constructs",
        "a.tooltip: helpful\na.icon: https://example.test/i.svg\na.near: b\nvars: { d2-config: { pad: 20 } }\nlayers: { x: { a -> b } }\na -> b\n",
    ),
];

#[test]
fn corpus_of_twenty_five_d2_files_parses_and_renders() {
    assert_eq!(CORPUS.len(), 25);
    let ctx = Ctx::new(None, false);
    for (name, source) in CORPUS {
        let (model, warnings) =
            d2::parse(source).unwrap_or_else(|e| panic!("{name}: {e}\n{source}"));
        let _ = &warnings;
        let e = block(name, source);
        let children = expand(&e, &ctx, None)
            .unwrap_or_else(|e| panic!("{name} did not expand: {e}\n{source}"));
        assert!(!children.is_empty(), "{name} drew nothing");
        assert!(
            children
                .iter()
                .any(|c| c.kind != "text" || c.label.is_some()),
            "{name} drew no labelled content"
        );
        match &model {
            Model::Graph(g) => {
                assert!(!g.nodes.is_empty(), "{name} has no nodes");
                let placed = layout(&model, None);
                assert!(placed.size[0] > 0.0 && placed.size[1] > 0.0, "{name}");
                let built = build::build(g, Hand::Clean);
                assert!(!built.elements.is_empty(), "{name}");
                for (i, child) in children.iter().enumerate() {
                    assert!(
                        child.x.is_finite()
                            && child.y.is_finite()
                            && child.w.is_finite()
                            && child.h.is_finite(),
                        "{name}: child {i} has non-finite geometry"
                    );
                }
            }
            Model::Sequence(seq) => {
                assert!(!seq.people.is_empty(), "{name}");
                assert!(!seq.events.is_empty(), "{name}");
            }
            Model::Chart(_) => panic!("{name}: D2 does not produce charts"),
        }
        let doc = Document {
            elements: vec![e],
            ..Document::default()
        };
        doc.validate().unwrap_or_else(|err| panic!("{name}: {err}"));
    }
}

#[test]
fn arrow_operators_and_chains_map_to_heads_and_positions() {
    let g =
        graph_of("a -> b: forward\nc <- d: backward\ne <-> f: both\ng -- h: plain\nx -> y -> z\n");
    let edge = |from: &str, to: &str| {
        g.edges
            .iter()
            .find(|e| g.nodes[e.from].id == from && g.nodes[e.to].id == to)
            .unwrap_or_else(|| panic!("missing edge {from}->{to}"))
    };
    let forward = edge("a", "b");
    assert_eq!(forward.start, None);
    assert_eq!(forward.end, Some(Arrowhead::Arrow));
    assert_eq!(forward.label.as_deref(), Some("forward"));
    let backward = edge("d", "c");
    assert_eq!(backward.start, None);
    assert_eq!(backward.end, Some(Arrowhead::Arrow));
    assert_eq!(backward.label.as_deref(), Some("backward"));
    let both = edge("e", "f");
    assert_eq!(both.start, Some(Arrowhead::Arrow));
    assert_eq!(both.end, Some(Arrowhead::Arrow));
    let plain = edge("g", "h");
    assert_eq!(plain.start, None);
    assert_eq!(plain.end, None);
    assert!(edge("x", "y").label.is_none());
    assert!(edge("y", "z").label.is_none());
    assert_eq!(g.edges.len(), 6);
}

#[test]
fn containers_in_block_and_dot_notation_become_clusters() {
    let g = graph_of(
        "direction: right\ncloud: Providers {\n  web: Web\n  api -> db\n}\nedge.server -> cloud.web\n",
    );
    assert_eq!(g.direction, Direction::Right);
    let cloud = g
        .clusters
        .iter()
        .position(|c| c.title == "Providers")
        .expect("named container");
    let node = |id: &str| g.nodes.iter().position(|n| n.id == id).expect(id);
    let web = node("cloud.web");
    let api = node("cloud.api");
    let db = node("cloud.db");
    assert_eq!(g.nodes[web].cluster, Some(cloud));
    assert_eq!(g.nodes[api].cluster, Some(cloud));
    assert_eq!(g.nodes[db].cluster, Some(cloud));
    assert_eq!(g.nodes[web].label, "Web");
    // Dot notation also creates the container and scopes the node.
    let server = node("edge.server");
    assert!(g.nodes[server].cluster.is_some());
    assert_eq!(g.clusters[g.nodes[server].cluster.unwrap()].title, "edge");
    assert!(g.edges.iter().any(|e| e.from == api && e.to == db));
    assert!(g.edges.iter().any(|e| e.from == server && e.to == web));
}

#[test]
fn nested_containers_keep_parent_links_and_node_scopes() {
    let g = graph_of("outer: {\n  inner: {\n    a -> b\n  }\n  c -> inner.a\n}\n");
    let outer = g.clusters.iter().position(|c| c.title == "outer").unwrap();
    let inner = g.clusters.iter().position(|c| c.title == "inner").unwrap();
    assert_eq!(g.clusters[outer].parent, None);
    assert_eq!(g.clusters[inner].parent, Some(outer));
    let a = g
        .nodes
        .iter()
        .position(|n| n.id == "outer.inner.a")
        .unwrap();
    let c = g.nodes.iter().position(|n| n.id == "outer.c").unwrap();
    assert_eq!(g.nodes[a].cluster, Some(inner));
    assert_eq!(g.nodes[c].cluster, Some(outer));
    assert!(g.edges.iter().any(|e| e.from == c && e.to == a));
}

#[test]
fn every_documented_shape_maps_and_builds_an_outline() {
    let cases = [
        ("rectangle", Shape::Rect),
        ("square", Shape::Square),
        ("circle", Shape::Circle),
        ("oval", Shape::Ellipse),
        ("diamond", Shape::Diamond),
        ("hexagon", Shape::Hexagon),
        ("cylinder", Shape::Cylinder),
        ("queue", Shape::Queue),
        ("page", Shape::Page),
        ("document", Shape::Document),
        ("parallelogram", Shape::LeanRight),
        ("cloud", Shape::Cloud),
        ("person", Shape::Person),
        ("package", Shape::Package),
        ("step", Shape::Step),
        ("callout", Shape::Callout),
        ("stored_data", Shape::Cylinder),
        ("text", Shape::Bare),
    ];
    for (name, expected) in cases {
        let g = graph_of(&format!("a: Node\na.shape: {name}\nb\na -> b\n"));
        assert_eq!(g.nodes[0].shape, expected, "{name}");
        let canvas = build::build(&g, Hand::Clean);
        assert!(canvas.elements.len() >= 2, "{name} drew too little");
        assert!(
            canvas
                .elements
                .iter()
                .any(|e| e.label.as_deref() == Some("Node")),
            "{name} lost its label"
        );
    }
    // New outline shapes draw their label main element plus outline parts.
    let g = graph_of("p: Ada\np.shape: person\n");
    let canvas = build::build(&g, Hand::Clean);
    assert!(canvas.elements.len() >= 3);
    assert!(canvas.elements.iter().any(|e| e.kind == "ellipse"));
}

#[test]
fn sql_table_becomes_erd_table_with_constraints_and_column_bindings() {
    let g = graph_of(
        "users: Users {\n  shape: sql_table\n  id: int {constraint: primary_key}\n  name: varchar {constraint: unique}\n}\norders: Orders {\n  shape: sql_table\n  id: int {constraint: primary_key}\n  user_id: int {constraint: foreign_key}\n}\norders.user_id -> users.id: owns\n",
    );
    let users = g.nodes.iter().position(|n| n.id == "users").unwrap();
    let orders = g.nodes.iter().position(|n| n.id == "orders").unwrap();
    let user_node = &g.nodes[users];
    assert_eq!(user_node.shape, Shape::Table);
    assert!(user_node.erd);
    assert_eq!(user_node.rows[0], vec!["Users"]);
    assert_eq!(user_node.rows[1], vec!["id", "int", "PK"]);
    assert_eq!(user_node.rows[2], vec!["name", "varchar", "UQ"]);
    let order_node = &g.nodes[orders];
    assert_eq!(order_node.rows[2], vec!["user_id", "int", "FK"]);
    let edge = g
        .edges
        .iter()
        .find(|e| e.label.as_deref() == Some("owns"))
        .unwrap();
    assert_eq!(edge.from, orders);
    assert_eq!(edge.to, users);
    assert_eq!(edge.from_row, Some(2));
    assert_eq!(edge.to_row, Some(1));
    let canvas = build::build(&g, Hand::Clean);
    assert_eq!(
        canvas.elements.iter().filter(|e| e.kind == "table").count(),
        2
    );
}

#[test]
fn class_shape_draws_a_two_compartment_table() {
    let g = graph_of("Shape: {\n  shape: class\n  name: string\n  area(): float\n}\n");
    let node = &g.nodes[0];
    assert_eq!(node.shape, Shape::Table);
    assert_eq!(node.rows[0], vec!["Shape"]);
    assert_eq!(node.rows[1], vec!["name: string"]);
    assert_eq!(node.rows[2], vec!["area(): float"]);
    assert!(g.edges.is_empty());
}

#[test]
fn sequence_diagrams_parse_from_root_and_from_a_block() {
    let (model, warnings) = d2::parse(
        "shape: sequence_diagram\nalice: Alice\nbob: Bob\nalice -> bob: Hello\nbob -> alice: Hi\n",
    )
    .unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    let Model::Sequence(seq) = model else {
        panic!("sequence model expected");
    };
    assert_eq!(seq.people.len(), 2);
    assert_eq!(seq.people[0].id, "alice");
    assert_eq!(seq.people[0].label, "Alice");
    assert_eq!(seq.events.len(), 2);
    let texts: Vec<&str> = seq
        .events
        .iter()
        .filter_map(|e| match e {
            Event::Message(m) => Some(m.text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(texts, vec!["Hello", "Hi"]);

    let (model, warnings) = d2::parse(
        "flow: {\n  shape: sequence_diagram\n  api: API\n  db: DB\n  api -> db: read\n  db <- api: write\n}\n",
    )
    .unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    let Model::Sequence(seq) = model else {
        panic!("sequence model expected");
    };
    assert_eq!(seq.people.len(), 2);
    assert_eq!(seq.people[0].label, "API");
    let messages: Vec<_> = seq
        .events
        .iter()
        .filter_map(|e| match e {
            Event::Message(m) => Some((m.from, m.to, m.text.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(
        messages,
        vec![(0, 1, "read".into()), (0, 1, "write".into())]
    );

    let (model, warnings) = d2::parse(
        "shape: sequence_diagram\na -> b: Request {\n  b -> c: forward\n}\nb -> a: Response\n",
    )
    .unwrap();
    assert!(warnings.iter().any(|w| w.contains("span")), "{warnings:?}");
    let Model::Sequence(seq) = model else {
        panic!("sequence model expected");
    };
    assert_eq!(seq.events.len(), 3);
}

#[test]
fn styles_and_classes_reach_paint_and_shape() {
    let (model, warnings) = d2::parse(
        "classes: {\n  note: {\n    shape: hexagon\n    style.fill: \"#eeeeff\"\n    style: { stroke: \"#224466\" }\n  }\n}\na: {\n  class: note\n  style.fill: \"#ffcc00\"\n  style.stroke-width: 3\n  style.stroke-dash: 5\n  style.font-color: \"#101010\"\n  style.opacity: 0.5\n}\na -> b {\n  style.stroke: \"#ff0000\"\n  style.stroke-dash: 3\n  style.stroke-width: 2\n}\n",
    )
    .unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    let Model::Graph(g) = model else {
        panic!("graph expected");
    };
    let a = &g.nodes[0];
    assert_eq!(a.shape, Shape::Hexagon, "class shape applies when unset");
    let fill = a.paint.fill.as_deref().unwrap();
    assert!(
        fill.starts_with("#ffcc00"),
        "direct fill overrides class: {fill}"
    );
    assert!(a.paint.stroke.as_deref().unwrap().starts_with("#224466"));
    assert_eq!(a.paint.width, Some(3.0));
    assert_eq!(a.paint.dash, Some(Dash::Dashed));
    assert!(a.paint.text.as_deref().unwrap().starts_with("#101010"));
    let edge = &g.edges[0];
    assert_eq!(edge.paint.stroke.as_deref(), Some("#ff0000"));
    assert_eq!(edge.paint.width, Some(2.0));
    assert_eq!(edge.dash, Dash::Dotted);
}

#[test]
fn block_strings_quotes_comments_and_colours_are_handled() {
    let (model, warnings) = d2::parse(
        "# comment\n\"my block\": |md\n  # Heading\n  Some **plain** [link](https://x.test) text\n  |\nb: |inline label|\n\"a: b\": Label with colon # tail\nmy block -> b\n",
    )
    .unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    let Model::Graph(g) = model else {
        panic!("graph expected");
    };
    let block_node = g.nodes.iter().find(|n| n.id == "my block").unwrap();
    assert!(
        block_node.label.contains("Heading"),
        "{:?}",
        block_node.label
    );
    assert!(!block_node.label.contains("**"), "{:?}", block_node.label);
    assert!(
        block_node.label.contains("link text"),
        "{:?}",
        block_node.label
    );
    let b = g.nodes.iter().find(|n| n.id == "b").unwrap();
    assert_eq!(b.label, "inline label");
    let a_colon = g.nodes.iter().find(|n| n.id == "a: b").unwrap();
    assert_eq!(a_colon.label, "Label with colon");

    let (model, warnings) =
        d2::parse("a.style.fill: #abc\nb: { style: { stroke: \"#112233\" } }\na -> b\n").unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    let Model::Graph(g) = model else {
        panic!("graph expected");
    };
    assert_eq!(g.nodes[0].paint.fill.as_deref(), Some("#aabbcc"));
    assert_eq!(g.nodes[1].paint.stroke.as_deref(), Some("#112233"));
}

#[test]
fn unsupported_constructs_warn_and_unknown_shapes_fall_back() {
    let (model, warnings) = d2::parse(
        "a.shape: pretzel\na.link: https://example.test\na.tooltip: tip\na.icon: icon\na.near: b\nvars: { d2-config: { pad: 10 } }\nlayers: { one: { a -> b } }\nscenarios: { two: { a -> b } }\nsteps: { three: { a -> b } }\na -> b\n",
    )
    .unwrap();
    assert_eq!(model_graph_nodes(&model), 2);
    assert!(
        warnings
            .iter()
            .any(|w| w.contains("pretzel") && w.contains("rectangle")),
        "{warnings:?}"
    );
    assert!(
        warnings.iter().any(|w| w.contains("links are ignored")),
        "{warnings:?}"
    );
    assert!(
        warnings.iter().filter(|w| w.contains("use scenes")).count() >= 3,
        "{warnings:?}"
    );
}

fn model_graph_nodes(model: &Model) -> usize {
    match model {
        Model::Graph(g) => g.nodes.len(),
        _ => 0,
    }
}

#[test]
fn errors_carry_line_numbers() {
    let err = d2::parse("a: {\n  b\n").unwrap_err();
    assert_eq!(err.line, Some(1));
    assert!(err.message.contains("not closed"), "{err}");

    let err = d2::parse("a: |md\n  text\n").unwrap_err();
    assert_eq!(err.line, Some(1));
    assert!(err.message.contains("block string"), "{err}");

    let err = d2::parse("a\n}\n").unwrap_err();
    assert_eq!(err.line, Some(2));
    assert!(err.message.contains("unexpected"), "{err}");

    let err = d2::parse("a ->\n").unwrap_err();
    assert_eq!(err.line, Some(1));
    assert!(err.message.contains("missing a node"), "{err}");

    let err = d2::parse("\n\n").unwrap_err();
    assert!(err.message.contains("nothing to draw"), "{err}");
}

#[test]
fn d2_diagram_block_expands_marks_searches_and_replays() {
    let source = "cloud: {\n  api: API\n  db: DB\n  api -> db: query\n}\n";
    let e = block("d2block", source);
    let ctx = Ctx::new(None, false);
    let children = expand(&e, &ctx, None).unwrap();
    assert!(children.iter().any(|c| c.id == "d2block/n/cloud.api"));
    assert!(children.iter().any(|c| c.id == "d2block/n/cloud.db"));
    assert!(children.iter().any(|c| c.kind == "arrow"));
    let kind = crate::source_element::of(&e).unwrap();
    let ids = kind.mark_ids(&e, &ctx);
    assert_eq!(ids, vec!["cloud.api", "cloud.db"]);
    let point = kind.mark_point(&e, &ctx, "cloud.api").unwrap();
    assert!(point[0] > e.x && point[0] < e.x + e.w, "{point:?}");
    assert!(point[1] > e.y && point[1] < e.y + e.h, "{point:?}");
    assert_eq!(
        kind.nearest_mark(&e, &ctx, point, 5.0).as_deref(),
        Some("cloud.api")
    );
    let searchable = kind.searchable(&e);
    assert!(searchable.iter().any(|s| s.contains("api -> db")));
    assert!(searchable.iter().any(|s| s == "API"));
    let replay = kind.replay_parts(&e, &ctx);
    assert!(!replay.is_empty());
    assert!(replay.iter().all(|(_, share)| *share > 0.0));
}

#[test]
fn d2_source_edit_relayouts_and_refuses_bound_node_removal() {
    let mut e = block("d2edit", "a: One\nb: Two\na -> b\n");
    let kind = crate::source_element::of(&e).unwrap();
    let (model, _) = parse(DiagramLang::D2, "a: One\nb: Two\na -> b\n").unwrap();
    let natural = layout(&model, None);
    let kind_ctx = Ctx::new(None, false);
    assert!(!kind.expand(&e, &kind_ctx, None).unwrap().is_empty());
    let warnings = kind
        .set_source(&mut e, "a: One\nb: Two\nc: Three\nb -> c\n".into())
        .unwrap();
    assert!(warnings.is_empty());
    assert_eq!(
        e.diagram.as_ref().unwrap().text,
        "a: One\nb: Two\nc: Three\nb -> c\n"
    );
    let (model2, _) = parse(DiagramLang::D2, &e.diagram.as_ref().unwrap().text).unwrap();
    let natural2 = layout(&model2, None);
    assert!(
        (e.h - e.w * natural2.size[1] / natural2.size[0]).abs() < 0.05,
        "box height follows the new aspect"
    );
    let _ = natural;

    let mut arrow = Element::new("arrow", 0.0, 0.0);
    arrow.id = "arrow-d2".into();
    arrow.bindings = Some(crate::scene::Bindings {
        start_id: Some("d2edit".into()),
        start_anchor: Some(crate::scene::Anchor::Mark("a".into())),
        ..crate::scene::Bindings::default()
    });
    let doc = Document {
        elements: vec![e.clone(), arrow],
        ..Document::default()
    };
    let err = super::check_removed_marks(&doc, "d2edit", &["a".into(), "b".into()], &["b".into()])
        .expect_err("removing a mark is refused");
    assert!(err.contains("keep that node"), "{err}");
}

#[test]
fn d2_root_and_container_directions_are_scoped_and_preserve_root_layout() {
    let g = graph_of("direction: left\na -> b\n");
    assert_eq!(g.direction, Direction::Left);

    let (model, warnings) =
        d2::parse("direction: down\nx -> y\ng: {\n  direction: right\n  a -> b\n}\ny -> a\n")
            .unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    let Model::Graph(g) = &model else {
        panic!("graph expected");
    };
    assert_eq!(g.direction, Direction::Down, "root direction is preserved");
    let group = g.clusters.iter().find(|c| c.title == "g").unwrap();
    assert_eq!(group.direction, Some(Direction::Right));
    let placed = layout(&model, None);
    let rect = |id: &str| {
        placed
            .nodes
            .iter()
            .find(|n| n.id == id)
            .map(|n| n.rect)
            .unwrap_or_else(|| panic!("missing {id}"))
    };
    let centre = |r: [f32; 4]| [r[0] + r[2] / 2.0, r[1] + r[3] / 2.0];
    // Root nodes stay top-to-bottom because the root direction is down.
    let (x, y) = (centre(rect("x")), centre(rect("y")));
    assert!(y[1] > x[1] + 20.0, "root should stay down: x={x:?} y={y:?}");
    // Nodes inside the container run left-to-right.
    let (a, b) = (centre(rect("g.a")), centre(rect("g.b")));
    assert!(
        b[0] > a[0] + 20.0,
        "container should be right: a={a:?} b={b:?}"
    );
    assert!(
        (b[1] - a[1]).abs() < 2.0,
        "container should be level: a={a:?} b={b:?}"
    );

    // A root that runs right stays horizontal while its container runs down, and a nested
    // container with its own direction overrides the inherited one only for its own contents.
    let (model, warnings) = d2::parse(
        "direction: right\np -> q\nbox: {\n  direction: down\n  a -> b\n  inner: {\n    direction: left\n    c -> d\n  }\n}\n",
    )
    .unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    let placed = layout(&model, None);
    let rect = |id: &str| {
        placed
            .nodes
            .iter()
            .find(|n| n.id == id)
            .map(|n| n.rect)
            .unwrap_or_else(|| panic!("missing {id}"))
    };
    let centre = |r: [f32; 4]| [r[0] + r[2] / 2.0, r[1] + r[3] / 2.0];
    let (p, q) = (centre(rect("p")), centre(rect("q")));
    assert!(
        q[0] > p[0] + 20.0,
        "root should stay right: p={p:?} q={q:?}"
    );
    let (a, b) = (centre(rect("box.a")), centre(rect("box.b")));
    assert!(b[1] > a[1] + 20.0, "box should run down: a={a:?} b={b:?}");
    assert!(
        (b[0] - a[0]).abs() < 2.0,
        "box should stay level: a={a:?} b={b:?}"
    );
    let (c, d) = (centre(rect("box.inner.c")), centre(rect("box.inner.d")));
    assert!(d[0] < c[0] - 20.0, "inner should run left: c={c:?} d={d:?}");
    assert!(
        (d[1] - c[1]).abs() < 2.0,
        "inner should be level: c={c:?} d={d:?}"
    );
}

#[test]
fn d2_crossing_edge_still_ends_at_the_inner_node() {
    let e = block(
        "cross",
        "direction: down\noutside: Out\nbox: {\n  direction: right\n  a: A\n  b: B\n  a -> b\n}\noutside -> box.b: arrives\n",
    );
    let ctx = Ctx::new(None, false);
    let children = expand(&e, &ctx, None).unwrap();
    let inner = children
        .iter()
        .find(|c| c.id == "cross/n/box.b")
        .expect("inner node");
    let arrow = children
        .iter()
        .find(|c| c.kind == "arrow" && c.label.as_deref() == Some("arrives"))
        .expect("crossing arrow");
    let points: Vec<[f32; 2]> = arrow
        .points
        .iter()
        .map(|p| [arrow.x + p[0], arrow.y + p[1]])
        .collect();
    let end = *points.last().unwrap();
    let pad = 2.0;
    assert!(
        end[0] >= inner.x - pad
            && end[0] <= inner.x + inner.w + pad
            && end[1] >= inner.y - pad
            && end[1] <= inner.y + inner.h + pad,
        "arrow ends at {end:?}, node box is {:?}",
        [inner.x, inner.y, inner.w, inner.h]
    );
}

#[test]
fn d2_style_bold_sets_bold_on_nodes_edges_and_text_weight() {
    let (model, warnings) = d2::parse(
        "classes: { strong: { style.bold: true } }\na: Label {\n  style.bold: true\n}\nb: Strong\nb.class: strong\nc: Light {\n  class: strong\n  style.bold: false\n}\na -> b: edge {\n  style.bold: true\n}\n",
    )
    .unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    let Model::Graph(g) = model else {
        panic!("graph expected");
    };
    let node = |id: &str| g.nodes.iter().find(|n| n.id == id).unwrap();
    assert_eq!(node("a").paint.bold, Some(true));
    assert_eq!(node("b").paint.bold, Some(true));
    assert_eq!(
        node("c").paint.bold,
        Some(false),
        "direct false overrides class"
    );
    assert_eq!(g.edges[0].paint.bold, Some(true));
    let canvas = build::build(&g, Hand::Clean);
    let label = |text: &str| {
        canvas
            .elements
            .iter()
            .find(|e| e.label.as_deref() == Some(text))
            .unwrap_or_else(|| panic!("missing label {text}"))
    };
    let bold = crate::render::text::place(label("Label")).unwrap();
    let plain = crate::render::text::place(label("Light")).unwrap();
    assert_eq!(bold.look.weight, 700.0);
    assert_eq!(plain.look.weight, 550.0);
    let edge_label = canvas
        .elements
        .iter()
        .find(|e| e.kind == "arrow" && e.label.as_deref() == Some("edge"))
        .expect("edge label");
    assert!(edge_label.style.bold);
    assert!(label("Label").style.bold);
    assert!(!label("Light").style.bold);
}

#[test]
fn container_edges_meet_the_cluster_border_with_member_nodes() {
    let g =
        graph_of("group: {\n  a: A\n  b: B\n  a -> b\n}\nout: Out\ngroup -> out\nout -> group\n");
    let group = g.clusters.iter().position(|c| c.title == "group").unwrap();
    let out = g.nodes.iter().position(|n| n.id == "out").unwrap();
    let leaving = g
        .edges
        .iter()
        .find(|e| e.to == out && e.from_cluster == Some(group))
        .expect("edge leaving the container meets its border");
    assert_eq!(g.nodes[leaving.from].id, "group.b");
    let entering = g
        .edges
        .iter()
        .find(|e| e.from == out && e.to_cluster == Some(group))
        .expect("edge entering the container meets its border");
    assert_eq!(g.nodes[entering.to].id, "group.a");
}

#[test]
fn mixed_d2_file_renders_and_round_trips_saved_data() {
    let source = "direction: right\nclient -> cloud.api: HTTPS\ncloud: Backend {\n  style.fill: \"#f8f9fa\"\n  api: API\n  api.shape: hexagon\n  api -> db.id: reads\n}\ndb: Users {\n  shape: sql_table\n  id: int {constraint: primary_key}\n  email: text {constraint: unique}\n}\n";
    let e = block("mixed", source);
    let ctx = Ctx::new(None, false);
    let children = expand(&e, &ctx, None).unwrap();
    assert!(children.iter().any(|c| c.id == "mixed/n/cloud.api"));
    assert!(children.iter().any(|c| c.id == "mixed/n/db"));
    let doc = Document {
        elements: vec![e],
        ..Document::default()
    };
    doc.validate().unwrap();
    let json = serde_json::to_string(&doc).unwrap();
    let back: Document = serde_json::from_str(&json).unwrap();
    back.validate().unwrap();
    let data = back.elements[0].diagram.as_ref().unwrap();
    assert_eq!(data.lang, DiagramLang::D2);
    assert_eq!(data.text, source);
    let (model, _) = d2::parse(source).unwrap();
    let Model::Graph(g) = model else {
        panic!("graph expected");
    };
    let cloud = g.clusters.iter().find(|c| c.title == "Backend").unwrap();
    assert!(cloud.paint.fill.as_deref().unwrap().starts_with("#f8f9fa"));
}
