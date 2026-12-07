use super::*;
use crate::scene::{Arrowhead, Bindings, Brush, FillStyle, Hand, Route};
use rune::{Cx, Env, Runtime, TextEdit};

#[test]
fn replay_cursor_is_painted_above_existing_filled_shapes() {
    let mut doc = Document::default();
    let mut shape = Element::new("ellipse", 0.0, 0.0);
    shape.id = "opaque-shape".into();
    let mut nib = Element::new("freehand", 20.0, 20.0);
    nib.id = "opendraw-replay-tool-1".into();
    nib.closed = true;
    nib.style.fill = "#000000".into();
    nib.style.stroke = "transparent".into();
    nib.source = Some(crate::scene::SourceData {
        format: "opendraw-replay-cursor".into(),
        text: String::new(),
    });
    doc.elements = vec![shape, nib];
    assert_eq!(paint_order(&doc), [0, 1]);
}

#[test]
fn ordinary_user_ids_do_not_turn_into_replay_cursors() {
    let mut doc = Document::default();
    let mut e = Element::new("rect", 100.0, 100.0);
    e.id = "opendraw-replay-tool-1".into();
    doc.elements.push(e);
    let mut canvas = Canvas::new(doc);
    canvas.only = Some(["different".to_owned()].into());
    assert!(shown(&canvas.runtime()).is_empty());
}

#[test]
fn only_filter_keeps_the_selected_partial_stroke_and_replay_cursor() {
    let mut doc = Document::default();
    let mut stroke = Element::new("freehand", 100.0, 100.0);
    stroke.id = "wanted".into();
    stroke.points = vec![[0.0, 0.0], [250.0, 120.0]];
    doc.elements.push(stroke);
    let frame = (1..40)
        .map(|t| crate::replay::moment(&doc, t as f32 / 10.0, Some(4.0), true))
        .find(|f| {
            f.elements
                .iter()
                .any(|e| e.id.starts_with("opendraw-replay-0-"))
        })
        .expect("a progressive frame");
    let mut canvas = Canvas::new(frame);
    canvas.only = Some(["wanted".to_owned()].into());
    let shown = shown(&canvas.runtime());
    assert!(
        shown.iter().any(|s| s.starts_with("opendraw-replay-0-")),
        "{shown:?}"
    );
    assert!(
        shown.iter().any(|s| s.starts_with("opendraw-replay-tool-")),
        "{shown:?}"
    );
}

fn theme(paper: Option<&str>, dark: bool) -> Theme {
    Theme::on_paper(paper, dark)
}

#[test]
fn only_auto_follows_the_theme() {
    let (light, dark) = (theme(None, false), theme(None, true));
    for colour in [
        "#000000",
        "#111111",
        "#3a241a",
        "#5541bf",
        "#fff",
        "#12345680",
    ] {
        assert_eq!(light.color(colour), dark.color(colour), "{colour}");
        assert_eq!(dark.color(colour), rune::color::hex(colour).unwrap());
    }
    assert!(light.color("auto").luminance() < 0.1);
    assert!(dark.color("auto").luminance() > 0.7);
    assert_eq!(dark.color("transparent").a, 0.0);
}

#[test]
fn paper_decides_what_auto_means() {
    assert!(
        theme(Some("#fbf8f1"), true).ink.luminance() < 0.1,
        "dark ink on light paper"
    );
    assert!(
        theme(Some("#1b2a22"), false).ink.luminance() > 0.7,
        "light ink on dark paper"
    );
    assert_eq!(
        theme(Some("#fbf8f1"), true).paper,
        rune::color::hex("#fbf8f1").unwrap()
    );
    assert_eq!(theme(Some("transparent"), false).paper.a, 0.0);
    assert!(
        theme(Some("transparent"), true).dark,
        "clear paper follows the app"
    );
    assert_eq!(theme(Some("auto"), true), theme(None, true));
}

#[test]
fn text_colour_wins_then_contrast_then_auto() {
    let dark = theme(None, true);
    let mut e = Element::new("rect", 0.0, 0.0);
    assert!(
        dark.label(&e).luminance() < 0.1,
        "dark on a pale fill, in any theme"
    );
    e.style.fill = "#282839".into();
    assert_eq!(dark.label(&e), Color::WHITE);
    e.style.fill = "transparent".into();
    assert_eq!(dark.label(&e), dark.ink);
    e.style.text_color = Some("#c2255c".into());
    assert_eq!(dark.label(&e), rune::color::hex("#c2255c").unwrap());
    let mut text = Element::new("text", 0.0, 0.0);
    assert_eq!(dark.label(&text), dark.ink);
    text.style.stroke = Style::default().stroke;
    assert_eq!(dark.label(&text), rune::color::hex("#5541bf").unwrap());
    text.style.stroke = "#0b7285".into();
    assert_eq!(dark.label(&text), rune::color::hex("#0b7285").unwrap());
    // A barely there fill does not decide.
    let mut faint = Element::new("rect", 0.0, 0.0);
    faint.style.fill = "#ffffff08".into();
    assert_eq!(dark.label(&faint), dark.ink);
    faint.style.fill = "#ffffff40".into();
    assert_eq!(
        dark.label(&faint),
        Color::WHITE,
        "a faint white on dark paper is still dark"
    );
}

#[test]
fn new_strokes_and_text_are_auto() {
    for kind in ["freehand", "arrow", "line", "text"] {
        let e = Element::new(kind, 0.0, 0.0);
        assert_eq!(
            (e.style.stroke.as_str(), e.style.fill.as_str()),
            ("auto", "transparent")
        );
    }
    for kind in crate::scene::KINDS.iter().filter(|k| **k != "image") {
        let mut d = Document::default();
        d.elements.push(Element::new(kind, 0.0, 0.0));
        d.validate().unwrap();
    }
}

struct Canvas {
    document: Document,
    viewport: Viewport,
    only: Option<HashSet<String>>,
    assets: Assets,
    note: TextEdit,
    /// The window's Markdown scroll, when the test is drawing the live window.
    scroll: Option<HashMap<String, f32>>,
    /// The interactive canvas's camera, when the test is drawing the live window.
    camera: Option<layer::Camera>,
    /// The time the view is drawn at. Tests move it on to let a zoom settle.
    clock: std::time::Instant,
}

impl Canvas {
    fn new(document: Document) -> Self {
        Self {
            document,
            viewport: Viewport::default(),
            only: None,
            assets: Assets::at("/nonexistent/opendraw.assets".into()).blocking(),
            note: TextEdit::new(""),
            scroll: None,
            camera: None,
            clock: std::time::Instant::now(),
        }
    }
    /// A canvas drawn through the live window's camera.
    fn with_camera(document: Document) -> Self {
        let mut canvas = Self::new(document);
        canvas.camera = Some(layer::Camera::new());
        canvas
    }
    fn runtime(self) -> Runtime<Canvas> {
        let env = Env {
            system_dark: false,
            scale: 1.0,
        };
        let mut rt = Runtime::new(self, view, (1200.0, 800.0), env);
        rt.frame(0.0);
        rt.frame(0.016);
        rt
    }
}

fn view(s: &Canvas, cx: &mut Cx<Canvas>) -> El {
    let mut context = RenderContext::new(
        &s.viewport,
        [1200.0, 800.0],
        cx.env().system_dark,
        &s.assets,
    );
    context.only = s.only.as_ref();
    context.scroll = s.scroll.as_ref();
    if let Some(camera) = &s.camera {
        camera.sync(s.viewport.zoom, s.clock);
        context.camera = Some(camera);
    }
    let root = el().key("root").w_full().h_full().instant_changes();
    super::document(root, &s.document, &context).child(rune::text(s.note.text.clone()).key("note"))
}

fn shown(rt: &Runtime<Canvas>) -> Vec<String> {
    rt.elements()
        .into_iter()
        .filter_map(|e| e.key)
        .filter_map(|k| k.strip_prefix("element-").map(str::to_owned))
        .collect()
}

fn showcase() -> Document {
    serde_json::from_str(include_str!("../../tests/fixtures/showcase.json")).unwrap()
}

#[test]
fn the_showcase_draws_in_both_themes_at_any_zoom() {
    let mut rt = Canvas::new(showcase()).runtime();
    assert_eq!(shown(&rt).len(), showcase().elements.len() - 1);
    assert!(!shown(&rt).contains(&"hidden".to_string()));
    for (zoom, dark) in [
        (0.02, false),
        (0.3, true),
        (1.0, true),
        (4.0, false),
        (40.0, true),
    ] {
        rt.set_system_dark(dark);
        rt.update(move |s, _| s.viewport.zoom = zoom);
        rt.frame(0.016);
    }
}

#[test]
fn offscreen_hidden_and_filtered_elements_are_not_built() {
    let mut d = Document::default();
    for (id, x) in [("near", 100.0), ("far", 5_000.0)] {
        let mut e = Element::new("rect", x, 100.0);
        e.id = id.into();
        d.elements.push(e);
    }
    // A bound arrow is where its targets are, whatever its stored box says.
    let mut arrow = Element::new("arrow", -9_000.0, -9_000.0);
    arrow.id = "arrow".into();
    arrow.bindings = Some(Bindings {
        start_id: Some("near".into()),
        end_id: Some("far".into()),
        ..Bindings::default()
    });
    d.elements.push(arrow);
    let mut rt = Canvas::new(d).runtime();
    assert_eq!(shown(&rt), ["near", "arrow"]);
    rt.update(|s, _| s.viewport.pan_x = -4_800.0);
    rt.frame(0.016);
    assert_eq!(shown(&rt), ["far", "arrow"]);
    rt.update(|s, _| s.only = Some(["far".to_string()].into()));
    rt.frame(0.016);
    assert_eq!(shown(&rt), ["far"]);
}

#[test]
fn fingerprints_change_with_anything_drawn_but_not_with_place() {
    let hash = |e: &Element| {
        let mut h = DefaultHasher::new();
        fingerprint(e, &mut h);
        h.finish()
    };
    let base = Element::new("rect", 100.0, 100.0);
    let same = |change: fn(&mut Element)| {
        let mut e = base.clone();
        change(&mut e);
        hash(&e) == hash(&base)
    };
    assert!(same(|e| (e.x, e.y) = (5.0, 7.0)));
    assert!(same(|e| e.group = Some("g".into())));
    assert!(
        same(|e| e.style.opacity = 0.4),
        "applied outside the cached drawing"
    );
    assert!(!same(|e| e.w += 1.0));
    assert!(!same(|e| e.rotation = 3.0));
    assert!(!same(|e| e.label = Some("x".into())));
    assert!(!same(|e| e.style.text_color = Some("auto".into())));
    assert!(!same(|e| e.style.arrow_end = Some(Arrowhead::Bar)));
    assert!(!same(|e| e.style.arrow_size = Some(12.0)));
    assert!(!same(|e| e.style.route = Route::Elbow));
    assert!(!same(|e| e.style.font_size = Some(20.0)));
    assert!(!same(|e| e.points.push([1.0, 2.0])));
    assert!(!same(|e| e.style.fill_angle = Some(0.0)));
}

#[test]
fn hostile_sizes_draw_without_panicking() {
    let mut d = Document::default();
    for kind in crate::scene::KINDS {
        for (w, h) in [(0.0, 0.0), (1e6, 1e6), (0.001, 900_000.0)] {
            let mut e = Element::new(kind, 0.0, 0.0);
            (e.w, e.h) = (w, h);
            e.label = Some("A label\n\twith  odd   spacing ".into());
            e.style.font_size = Some(2_000.0);
            e.rotation = 1e9;
            if *kind == "image" {
                e.image = Some(crate::scene::ImageData {
                    asset: format!("sha256-{}.png", "0".repeat(64)),
                    natural: [1.0, 1.0],
                    crop: Some([0.5, 0.5, 0.0, 0.0]),
                    ..Default::default()
                });
            }
            if let Some(code) = &mut e.code {
                code.text = "x\n".repeat(5_000);
                code.highlight = vec![0, 1, 99_999];
            }
            if let Some(table) = &mut e.table {
                table.rows.push(Vec::new());
                table.rows.push(vec!["long ".repeat(200); 40]);
            }
            d.elements.push(e);
        }
    }
    d.validate().unwrap();
    let mut rt = Canvas::new(d).runtime();
    rt.update(|s, _| s.viewport.zoom = 4.0);
    rt.frame(0.016);
}

#[test]
fn unrelated_changes_reuse_every_drawing() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static DRAWN: AtomicUsize = AtomicUsize::new(0);
    fn counted(s: &Canvas, cx: &mut Cx<Canvas>) -> El {
        let before = super::DRAWN.get();
        let out = view(s, cx);
        DRAWN.fetch_add(super::DRAWN.get() - before, Ordering::SeqCst);
        out
    }
    let env = Env {
        system_dark: false,
        scale: 1.0,
    };
    let mut rt = Runtime::new(Canvas::new(showcase()), counted, (1200.0, 800.0), env);
    rt.frame(0.0);
    rt.frame(0.016);
    let settled = DRAWN.load(Ordering::SeqCst);
    assert!(settled >= 60);
    rt.update(|s, _| s.note = TextEdit::new("typing"));
    rt.frame(0.016);
    rt.update(|s, _| s.viewport.pan_x += 3.0);
    rt.frame(0.016);
    assert_eq!(
        DRAWN.load(Ordering::SeqCst),
        settled,
        "panning and typing redraw nothing"
    );
    rt.update(|s, _| s.document.elements[0].style.fill = "#ffffff".into());
    rt.frame(0.016);
    assert_eq!(
        DRAWN.load(Ordering::SeqCst),
        settled + 1,
        "one change redraws one element"
    );
}

#[test]
fn flat_fills_and_colour_stage_go_under_the_ink() {
    use crate::scene::Stage;
    let mut d = Document::default();
    let mut outline = Element::new("freehand", 0.0, 0.0);
    outline.id = "tail-outline".into();
    outline.closed = true;
    outline.brush = Some(Brush::Ink);
    outline.style.stroke = "#000000".into();
    outline.style.stroke_width = 2.0;
    d.elements.push(outline);
    // What the fill tool makes: closed, no stroke, a solid colour.
    let mut fill = Element::new("freehand", 0.0, 0.0);
    fill.id = "tail-fill".into();
    fill.closed = true;
    fill.style.stroke = "transparent".into();
    fill.style.stroke_width = 1.0;
    fill.style.fill = "#ff8800".into();
    fill.style.fill_style = FillStyle::Solid;
    d.elements.push(fill);
    // A closed stroke with a clear line and its own colour: a fill, not an outline.
    let mut area = Element::new("freehand", 0.0, 0.0);
    area.id = "area".into();
    area.closed = true;
    area.style.stroke_width = 0.0;
    area.style.fill = "#ff8800".into();
    area.style.fill_style = FillStyle::Solid;
    d.elements.push(area);
    // Colour and shade stage ink is colour too.
    let mut shade = Element::new("freehand", 0.0, 0.0);
    shade.id = "shade".into();
    shade.stage = Some(Stage::Shade);
    shade.brush = Some(Brush::Ink);
    d.elements.push(shade);
    // Ink with a visible outline and a fill stays with the ink.
    let mut outlined = Element::new("freehand", 0.0, 0.0);
    outlined.id = "outlined".into();
    outlined.closed = true;
    outlined.style.stroke = "#000000".into();
    outlined.style.stroke_width = 2.0;
    outlined.style.fill = "#ff8800".into();
    outlined.style.fill_style = FillStyle::Solid;
    d.elements.push(outlined);
    let ids: Vec<&str> = paint_order(&d)
        .into_iter()
        .map(|i| d.elements[i].id.as_str())
        .collect();
    assert_eq!(
        ids,
        ["tail-fill", "area", "shade", "tail-outline", "outlined"]
    );
}

#[test]
fn washes_are_painted_before_ink_and_keep_document_order() {
    let mut d = Document::default();
    let mut push = |id: &str, kind: &str, brush: Option<Brush>, fill: FillStyle| {
        let mut e = Element::new(kind, 0.0, 0.0);
        e.id = id.into();
        e.brush = brush;
        e.style.fill_style = fill;
        d.elements.push(e);
    };
    push("ink-1", "freehand", Some(Brush::Ink), FillStyle::Solid);
    push(
        "marker-1",
        "freehand",
        Some(Brush::Marker),
        FillStyle::Solid,
    );
    push("ink-2", "freehand", None, FillStyle::Solid);
    push("hatch", "freehand", Some(Brush::Ink), FillStyle::Hatch);
    push(
        "highlight",
        "freehand",
        Some(Brush::Highlighter),
        FillStyle::Solid,
    );
    push("fill", "freehand", None, FillStyle::Marker);
    push("frame", "frame", None, FillStyle::Solid);
    let ids: Vec<&str> = paint_order(&d)
        .into_iter()
        .map(|i| d.elements[i].id.as_str())
        .collect();
    assert_eq!(
        ids,
        [
            "marker-1",
            "hatch",
            "highlight",
            "fill",
            "frame",
            "ink-1",
            "ink-2"
        ]
    );
}

#[test]
fn elevated_cards_and_modals_cast_the_exports_shadow_in_both_themes() {
    let mut d = Document::default();
    for (id, kind, rotation, opacity) in [
        ("card", "ui_card", 0.0, 1.0),
        ("modal", "ui_modal", 5.0, 0.6),
        ("sketch", "ui_card", 0.0, 1.0),
        ("flat", "rect", 0.0, 1.0),
    ] {
        let mut e = Element::new(kind, 100.0, 100.0);
        e.id = id.into();
        e.rotation = rotation;
        e.style.opacity = opacity;
        // A hand-drawn outline draws its box differently, and casts the same shadow.
        e.hand = (id == "sketch").then_some(Hand::Sketch);
        d.elements.push(e);
    }
    let mut rt = Canvas::new(d).runtime();
    for dark in [false, true] {
        rt.set_system_dark(dark);
        rt.frame(0.016);
        assert!(
            rt.presented_pose("shadow-flat").is_none(),
            "a plain rect casts no card shadow"
        );
        for (id, rotation) in [("card", 0.0_f32), ("modal", 5.0), ("sketch", 0.0)] {
            let pose = rt
                .presented_pose(&format!("shadow-{id}"))
                .unwrap_or_else(|| panic!("{id} casts no shadow (dark: {dark})"));
            let shadows = pose.shadows();
            assert_eq!(shadows.len(), 1, "{id} has one card shadow");
            let s = &shadows[0];
            // The export's card shadow: 2 points down, a blur of 10 and 12% black, in both themes.
            assert!(
                s.x.abs() < 1e-3 && (s.y - 2.0).abs() < 1e-3 && (s.blur - 10.0).abs() < 1e-3,
                "{id}: {s:?}"
            );
            assert!(
                s.spread == 0.0 && !s.inset && s.color.r == 0.0 && (s.color.a - 0.12).abs() < 1e-3,
                "{id}: {s:?}"
            );
            assert!(
                (pose.rotation() - rotation.to_radians()).abs() < 1e-4,
                "{id} turns with its box"
            );
            // Drawn inside the element's own layer, which fades it with the element's opacity.
            let elements = rt.elements();
            let find = |key: String| {
                elements
                    .iter()
                    .find(|e| e.key.as_deref() == Some(key.as_str()))
                    .unwrap()
            };
            let (layer, shadow) = (find(format!("element-{id}")), find(format!("shadow-{id}")));
            assert!(
                shadow.path.starts_with(&format!("{}/", layer.path)),
                "{id}'s shadow is outside its layer: {} in {}",
                shadow.path,
                layer.path
            );
        }
    }
}

#[test]
fn a_timeline_draws_its_lanes_tracks_and_events_and_its_errors() {
    let mut good = Element::new("timeline", 100.0, 100.0);
    good.id = "life".into();
    let mut bad = Element::new("timeline", 900.0, 100.0);
    bad.id = "broken".into();
    if let Some(timeline) = bad.timeline.as_mut() {
        timeline.text = "lane a A\nnonsense".into();
    }
    let doc = Document {
        elements: vec![good, bad],
        ..Default::default()
    };
    let drawn = shown(&Canvas::new(doc).runtime());
    assert!(drawn.contains(&"life".to_string()), "{drawn:?}");
    assert!(drawn.contains(&"broken".to_string()), "{drawn:?}");
}

#[test]
fn the_replay_cut_reaches_the_timeline_fingerprint() {
    let hash = |e: &Element| {
        let mut h = DefaultHasher::new();
        fingerprint(e, &mut h);
        h.finish()
    };
    let mut e = Element::new("timeline", 0.0, 0.0);
    let whole = hash(&e);
    if let Some(timeline) = e.timeline.as_mut() {
        timeline.until = Some(1995.0);
    }
    let early = hash(&e);
    if let Some(timeline) = e.timeline.as_mut() {
        timeline.until = Some(2000.0);
    }
    assert_ne!(whole, early);
    assert_ne!(early, hash(&e));
}

/// Each text the runtime lays out, with the colour it is drawn in.
fn texts(rt: &Runtime<Canvas>) -> Vec<(String, Option<Color>)> {
    rt.elements()
        .into_iter()
        .filter_map(|e| Some((e.text?, e.text_color)))
        .collect()
}

/// Asserts each word is laid out as text in a colour that shows on the paper.
fn assert_visible_text(drawn: &[(String, Option<Color>)], words: &[&str]) {
    for word in words {
        let found = drawn.iter().find(|(text, _)| text == word);
        let Some((_, colour)) = found else {
            panic!("{word} is not drawn: {drawn:?}");
        };
        assert!(
            colour.is_some_and(|c| c.a > 0.0),
            "{word} is drawn in a transparent colour"
        );
    }
}

#[test]
fn the_children_of_a_timeline_draw_their_text_when_they_stand_alone() {
    let doc = Document {
        elements: crate::timeline::expand(&timeline_at_origin(), None),
        ..Default::default()
    };
    let drawn = texts(&Canvas::new(doc).runtime());
    assert_visible_text(&drawn, &["Home", "Born", "Retires", "1990"]);
}

#[test]
fn a_timeline_draws_its_lane_titles_event_labels_and_ticks_in_visible_ink() {
    let doc = Document {
        elements: vec![timeline_at_origin()],
        ..Default::default()
    };
    let drawn = texts(&Canvas::new(doc).runtime());
    assert_visible_text(&drawn, &["Home", "Born", "Retires", "1990"]);
}

fn timeline_at_origin() -> Element {
    let mut e = Element::new("timeline", 380.0, 260.0);
    e.id = "life".into();
    e
}

/// A Markdown card whose text is about four times as tall as the card.
fn long_card(id: &str, x: f32, y: f32) -> Element {
    let mut e = Element::new("markdown", 0.0, 0.0);
    e.id = id.into();
    (e.x, e.y, e.w, e.h) = (x, y, 420.0, 200.0);
    let text = (0..40)
        .map(|i| format!("Line {i} of the note.\n\n"))
        .collect();
    e.markdown = Some(crate::scene::MarkdownData { text, plain: false });
    e
}

#[test]
fn only_the_live_window_asks_a_markdown_card_to_scroll() {
    let viewport = Viewport::default();
    let assets = Assets::at("/nonexistent/opendraw.assets".into()).blocking();
    let card = long_card("md", 0.0, 0.0);
    let plain = context_for(&viewport, &assets, None);
    assert!(
        plain.scroll.is_none(),
        "exports and replay start at the top"
    );
    assert_eq!(markdown_scroll(&plain, &card), None);
    let mut map = HashMap::new();
    map.insert("md".to_owned(), 60.0);
    map.insert("huge".to_owned(), 1.0e9);
    let windowed = context_for(&viewport, &assets, Some(&map));
    assert_eq!(markdown_scroll(&windowed, &card), Some(60.0));
    let mut huge = card.clone();
    huge.id = "huge".into();
    let max = geometry::markdown_max_scroll(&huge);
    assert_eq!(
        markdown_scroll(&windowed, &huge),
        Some(max),
        "clamped to the content"
    );
    let rect = Element::new("rect", 0.0, 0.0);
    assert_eq!(markdown_scroll(&windowed, &rect), None);
}

fn context_for<'a>(
    viewport: &'a Viewport,
    assets: &'a Assets,
    scroll: Option<&'a HashMap<String, f32>>,
) -> RenderContext<'a> {
    let mut context = RenderContext::new(viewport, [1200.0, 800.0], false, assets);
    context.scroll = scroll;
    context
}

#[test]
fn a_scrolled_card_shows_a_thumb_and_fades_only_while_it_can_move() {
    let theme = theme(None, false);
    let card = long_card("md", 0.0, 0.0);
    let max = geometry::markdown_max_scroll(&card);
    assert!(max > 0.0);
    let fill = Color::WHITE;
    assert_eq!(
        cards::markdown_overlay(&card, 0.0, fill, &theme, 1.0).len(),
        7,
        "a thumb and the fade"
    );
    assert_eq!(
        cards::markdown_overlay(&card, max, fill, &theme, 1.0).len(),
        1,
        "only the thumb at the end"
    );
    let mut short = card.clone();
    short.markdown.as_mut().unwrap().text = "Short".into();
    assert!(cards::markdown_overlay(&short, 0.0, fill, &theme, 1.0).is_empty());
}

#[test]
fn scrolling_a_card_redraws_that_card_and_nothing_else() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static DRAWN: AtomicUsize = AtomicUsize::new(0);
    fn counted(s: &Canvas, cx: &mut Cx<Canvas>) -> El {
        let before = super::DRAWN.get();
        let out = view(s, cx);
        DRAWN.fetch_add(super::DRAWN.get() - before, Ordering::SeqCst);
        out
    }
    let mut doc = Document::default();
    doc.elements.push(long_card("md", 0.0, 0.0));
    doc.elements.push(Element::new("rect", 700.0, 100.0));
    let mut canvas = Canvas::new(doc);
    canvas.scroll = Some(HashMap::from([("md".to_owned(), 0.0)]));
    let env = Env {
        system_dark: false,
        scale: 1.0,
    };
    let mut rt = Runtime::new(canvas, counted, (1200.0, 800.0), env);
    rt.frame(0.0);
    rt.frame(0.016);
    let settled = DRAWN.load(Ordering::SeqCst);
    rt.update(|s, _| {
        s.scroll
            .get_or_insert_with(HashMap::new)
            .insert("md".into(), 40.0);
    });
    rt.frame(0.016);
    assert_eq!(
        DRAWN.load(Ordering::SeqCst),
        settled + 1,
        "one card redraws, the rest are reused"
    );
}

#[test]
fn the_window_theme_colours_the_canvas_only_when_the_paper_is_unset() {
    use crate::themes::{Chrome, ThemeColors};
    let doc = Document::default();
    let viewport = Viewport::default();
    let assets = Assets::at("/nonexistent/opendraw.assets".into()).blocking();
    let mut context = RenderContext::new(&viewport, [1200.0, 800.0], true, &assets);

    // Headless and export renders set no window theme, so the canvas is exactly as it was.
    assert_eq!(Theme::new(&doc, &context), Theme::on_paper(None, true));
    assert!(!context.follows_theme(&doc));

    // The window with OpenDraw's dark palette: the same colours as before the theme system.
    context.canvas = Some(Chrome::opendraw(true));
    assert_eq!(Theme::new(&doc, &context), Theme::on_paper(None, true));
    assert!(context.follows_theme(&doc));

    // A theme takes its paper, ink and panel from itself.
    let nord_text = include_str!("../../assets/themes/omarchy/nord.toml");
    let nord = Chrome::derive(&ThemeColors::parse(nord_text).expect("nord parses"));
    context.canvas = Some(nord);
    let themed = Theme::new(&doc, &context);
    assert!(themed.dark);
    assert_eq!(themed.paper, nord.paper.color());
    assert_eq!(themed.ink, nord.ink.color());
    assert_eq!(themed.panel, nord.panel.color());
    let mut auto_doc = doc.clone();
    auto_doc.meta.paper = Some("auto".into());
    assert_eq!(Theme::new(&auto_doc, &context), themed);

    // An explicit paper keeps today's logic, whatever the window's theme.
    let mut paper_doc = doc.clone();
    paper_doc.meta.paper = Some("#fbf8f1".into());
    assert_eq!(
        Theme::new(&paper_doc, &context),
        Theme::on_paper(Some("#fbf8f1"), true)
    );
    assert!(!context.follows_theme(&paper_doc));
}

#[test]
fn a_pan_rebuilds_no_drawing_with_a_camera() {
    let mut rt = Canvas::with_camera(showcase()).runtime();
    let settled = super::DRAWN.get();
    assert!(settled > 0);
    rt.update(|s, _| s.viewport.pan_x += 40.0);
    rt.frame(0.016);
    rt.update(|s, _| s.viewport.pan_y -= 25.0);
    rt.frame(0.016);
    assert_eq!(super::DRAWN.get(), settled, "panning redraws no element");
}

#[test]
fn a_zoom_rebuilds_nothing_until_it_settles_then_rebuilds_what_is_visible() {
    let mut rt = Canvas::with_camera(showcase()).runtime();
    rt.update(|s, _| s.viewport.zoom = 2.0);
    let before = super::DRAWN.get();
    rt.frame(0.016);
    assert_eq!(
        super::DRAWN.get(),
        before,
        "a zoom step redraws nothing yet"
    );
    rt.update(|s, _| s.clock += std::time::Duration::from_millis(200));
    rt.frame(0.016);
    assert_eq!(super::DRAWN.get(), before, "one view still is not settled");
    rt.update(|s, _| s.clock += std::time::Duration::from_millis(1));
    rt.frame(0.016);
    let built = super::DRAWN.get() - before;
    assert!(built > 0);
    assert_eq!(
        built,
        shown(&rt).len(),
        "every visible element is rebuilt once"
    );
    rt.update(|s, _| s.viewport.zoom = 2.5);
    rt.frame(0.016);
    assert_eq!(
        super::DRAWN.get(),
        before + built,
        "a zoom step after settling is a camera step"
    );
}

#[test]
fn elements_in_the_margin_around_the_window_are_built_with_a_camera() {
    let mut d = Document::default();
    for (id, x) in [("inside", 100.0), ("margin", 1_600.0), ("far", 5_000.0)] {
        let mut e = Element::new("rect", x, 100.0);
        e.id = id.into();
        d.elements.push(e);
    }
    let with = shown(&Canvas::with_camera(d.clone()).runtime());
    assert!(with.contains(&"inside".to_string()), "{with:?}");
    assert!(with.contains(&"margin".to_string()), "{with:?}");
    assert!(!with.contains(&"far".to_string()), "{with:?}");
    let without = shown(&Canvas::new(d).runtime());
    assert_eq!(without, ["inside"]);
}

#[test]
fn the_camera_waits_for_a_zoom_to_be_still_before_it_moves_the_drawings() {
    let camera = layer::Camera::new();
    let t0 = std::time::Instant::now();
    let at = |ms: u64| t0 + std::time::Duration::from_millis(ms);
    camera.sync(1.0, t0);
    camera.sync(1.5, at(10));
    camera.sync(1.6, at(100));
    assert_eq!(camera.draw_zoom(), 1.0);
    camera.sync(1.6, at(120));
    assert_eq!(camera.draw_zoom(), 1.0, "one view still is not enough");
    camera.sync(1.6, at(130));
    assert_eq!(
        camera.draw_zoom(),
        1.0,
        "two views are not enough before SETTLE"
    );
    assert!((camera.scale().get() - 1.6).abs() < 1e-6);
    assert!(camera.scaling());
    camera.sync(1.6, at(260));
    assert_eq!(camera.draw_zoom(), 1.6);
    assert_eq!(camera.scale().get(), 1.0);
    assert!(!camera.scaling());
}

#[test]
fn a_long_zoom_gesture_rebuilds_once_it_has_moved_far() {
    let camera = layer::Camera::new();
    let t0 = std::time::Instant::now();
    camera.sync(1.0, t0);
    camera.sync(5.0, t0 + std::time::Duration::from_millis(1));
    assert_eq!(camera.draw_zoom(), 5.0);
    assert_eq!(camera.scale().get(), 1.0);
}
