use super::*;
use crate::scene::{Arrowhead, Bindings, Brush, Dash, FillStyle, Hand, Route};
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
    /// Whether the test draws the editor's view, which builds past the window's edges.
    overscan: bool,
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
            overscan: false,
        }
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
    context.overscan = s.overscan;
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
fn the_editor_builds_half_a_window_past_its_edges_and_other_callers_do_not() {
    let mut d = Document::default();
    // 1400 is past the right edge of the 1200-wide window but inside its half-window margin.
    for (id, x) in [("inside", 100.0), ("margin", 1_400.0), ("far", 5_000.0)] {
        let mut e = Element::new("rect", x, 100.0);
        e.id = id.into();
        d.elements.push(e);
    }
    let mut editor = Canvas::new(d.clone());
    editor.overscan = true;
    let built = shown(&editor.runtime());
    assert!(built.contains(&"margin".to_string()), "{built:?}");
    assert!(!built.contains(&"far".to_string()), "{built:?}");
    assert_eq!(shown(&Canvas::new(d).runtime()), ["inside"]);
}

/// A tile's local transform for a test that draws at `zoom` from `origin`.
fn test_local(origin: Point, zoom: f32) -> Local {
    batch_local(origin, zoom)
}

#[test]
fn batchable_vectors_are_opaque_shapes_strokes_and_connectors() {
    let mut freehand = Element::new("freehand", 100.0, 100.0);
    freehand.points = vec![[0.0, 0.0], [80.0, 30.0], [160.0, 10.0]];
    freehand.style.stroke = "#000000".into();
    assert!(
        can_batch_vector(&freehand),
        "a plain opaque freehand stroke is vector paint"
    );
    for kind in ["line", "arrow"] {
        let mut e = Element::new(kind, 100.0, 100.0);
        e.points = vec![[0.0, 0.0], [80.0, 30.0]];
        assert!(can_batch_vector(&e), "{kind}");
    }
    for kind in ["ellipse", "diamond"] {
        let e = Element::new(kind, 100.0, 100.0);
        assert!(can_batch_vector(&e), "{kind}");
    }
    // A turned or dashed box draws as an outline, not a Rune box.
    let mut turned = Element::new("rect", 100.0, 100.0);
    turned.rotation = 12.0;
    assert!(can_batch_vector(&turned), "a turned box");
    let mut dashed = Element::new("rect", 100.0, 100.0);
    dashed.style.dash = Dash::Dotted;
    assert!(can_batch_vector(&dashed), "a dashed box");
    let mut open = Element::new("rect", 100.0, 100.0);
    open.style.fill_style = FillStyle::None;
    assert!(can_batch_vector(&open), "an outlined box");
}

#[test]
fn batch_refuses_anything_that_needs_its_own_layer_or_node() {
    let mut image = Element::new("image", 0.0, 0.0);
    image.image = Some(crate::scene::ImageData {
        asset: format!("sha256-{}.png", "0".repeat(64)),
        natural: [10.0, 10.0],
        ..Default::default()
    });
    assert!(is_pixels_element(&image));
    assert!(!can_batch_vector(&image));
    for kind in [
        "table",
        "code",
        "markdown",
        "sticky",
        "frame",
        "lane",
        "text",
        "timeline",
        "chart",
        "database",
        "ui_button",
        "ui_input",
        "ui_card",
        "ui_modal",
        "ui_navbar",
    ] {
        let e = Element::new(kind, 0.0, 0.0);
        assert!(!can_batch_vector(&e), "{kind}");
    }
    // A plain box is a Rune box, whose edges snap to device pixels.
    assert!(!can_batch_vector(&Element::new("rect", 0.0, 0.0)));
    // A label, a pin and a fade each paint outside a single opaque canvas.
    let mut labelled = Element::new("ellipse", 0.0, 0.0);
    labelled.label = Some("x".into());
    assert!(!can_batch_vector(&labelled));
    let mut pin = Element::new("ellipse", 0.0, 0.0);
    pin.pin = true;
    assert!(!can_batch_vector(&pin));
    let mut faded = Element::new("ellipse", 0.0, 0.0);
    faded.style.opacity = 0.5;
    assert!(!can_batch_vector(&faded));
    let mut hidden = Element::new("ellipse", 0.0, 0.0);
    hidden.hidden = true;
    assert!(!can_batch_vector(&hidden));
    // Any partial alpha needs its own layer.
    let mut clear_ink = Element::new("ellipse", 0.0, 0.0);
    clear_ink.style.stroke = "#00000080".into();
    assert!(!can_batch_vector(&clear_ink));
    let mut clear_fill = Element::new("ellipse", 0.0, 0.0);
    clear_fill.style.fill = "#eeebff80".into();
    assert!(!can_batch_vector(&clear_fill));
    // Hatch and marker fills are passes of their own.
    for style in [FillStyle::Hatch, FillStyle::Marker] {
        let mut e = Element::new("ellipse", 0.0, 0.0);
        e.style.fill_style = style;
        assert!(!can_batch_vector(&e), "{style:?}");
    }
    // Ink is translucent and grained, and a hand-drawn outline goes through the brush layer.
    let mut ink = Element::new("freehand", 0.0, 0.0);
    ink.points = vec![[0.0, 0.0], [40.0, 40.0]];
    ink.brush = Some(Brush::Ink);
    assert!(
        !can_batch_vector(&ink),
        "ink paints at 0.97 through a layer"
    );
    let mut hand = Element::new("ellipse", 0.0, 0.0);
    hand.hand = Some(Hand::Sketch);
    assert!(!can_batch_vector(&hand), "a hand-drawn outline");
    // A wash paints under the ink, before the batch.
    let mut wash = Element::new("freehand", 0.0, 0.0);
    wash.points = vec![[0.0, 0.0], [40.0, 40.0]];
    wash.stage = Some(crate::scene::Stage::Colour);
    assert!(!can_batch_vector(&wash));
    let mut marker = Element::new("freehand", 0.0, 0.0);
    marker.points = vec![[0.0, 0.0], [40.0, 40.0]];
    marker.brush = Some(Brush::Marker);
    assert!(!can_batch_vector(&marker));
}

/// The points of every stroke op, in order.
fn stroke_ops(shape: &Shape) -> Vec<Vec<Point>> {
    shape
        .ops
        .iter()
        .filter_map(|op| match op {
            rune::shape::Op::Stroke { points, .. } => Some(points.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn a_batched_vector_draws_the_same_ops_as_the_single_element_path() {
    let theme = theme(None, false);
    let origin = [10.0, 20.0];
    let zoom = 1.0;

    let mut freehand = Element::new("freehand", 0.0, 0.0);
    freehand.id = "batch-freehand".into();
    freehand.points = vec![[0.0, 0.0], [80.0, 30.0], [160.0, 10.0]];
    freehand.style.stroke = "#000000".into();
    freehand.style.stroke_width = 3.0;
    let strokes = geometry::paths(&Index::new(&Document::default()), &freehand);
    let local = test_local(origin, zoom);
    let batched = append_batched_vector(
        Shape::new(),
        &freehand,
        &strokes,
        origin,
        zoom,
        &theme,
        2,
        None,
    );
    let expected = shapes::append_freehand(Shape::new(), &local, &freehand, &theme, &strokes, 2);
    assert!(!batched.is_empty(), "a stroke draws something");
    assert_eq!(batched, expected, "the tile batch is the element's own ops");

    // The same stroke at the origin, unscaled, differs by exactly the tile transform.
    let at_origin = append_batched_vector(
        Shape::new(),
        &freehand,
        &strokes,
        [0.0, 0.0],
        1.0,
        &theme,
        2,
        None,
    );
    let (tiled, world) = (stroke_ops(&batched), stroke_ops(&at_origin));
    assert_eq!(tiled.len(), world.len());
    for (tiled, world) in tiled.iter().zip(&world) {
        assert_eq!(tiled.len(), world.len());
        for (tiled, world) in tiled.iter().zip(world) {
            assert!((tiled[0] - (world[0] - origin[0])).abs() < 0.01);
            assert!((tiled[1] - (world[1] - origin[1])).abs() < 0.01);
        }
    }

    // An arrow's shaft and heads land in the batch, all in opaque ink.
    let mut arrow = Element::new("arrow", 0.0, 0.0);
    arrow.id = "batch-arrow".into();
    arrow.points = vec![[0.0, 0.0], [200.0, 120.0]];
    arrow.style.stroke = "#000000".into();
    arrow.style.arrow_end = Some(Arrowhead::Triangle);
    let path = vec![vec![[0.0, 0.0], [200.0, 120.0]]];
    let batched = append_batched_vector(Shape::new(), &arrow, &path, origin, zoom, &theme, 2, None);
    assert!(!batched.is_empty(), "an arrow draws its shaft and heads");
    assert!(!stroke_ops(&batched).is_empty(), "the shaft is stroked");
    assert!(
        batched
            .ops
            .iter()
            .any(|op| matches!(op, rune::shape::Op::FillArea { .. })),
        "an arrowhead is filled"
    );
    assert!(
        batched.ops.iter().all(|op| match op {
            rune::shape::Op::Stroke { color, .. }
            | rune::shape::Op::Fill { color, .. }
            | rune::shape::Op::FillArea { color, .. }
            | rune::shape::Op::Rect { color, .. } => color.a >= 0.999,
            _ => true,
        }),
        "a merged batch is opaque"
    );

    // A plain ellipse fills and outlines, in the same ops the element uses.
    let mut ellipse = Element::new("ellipse", 0.0, 0.0);
    ellipse.id = "batch-ellipse".into();
    let batched = append_batched_vector(Shape::new(), &ellipse, &[], origin, zoom, &theme, 2, None);
    assert!(!batched.is_empty());
    assert!(
        batched
            .ops
            .iter()
            .any(|op| matches!(op, rune::shape::Op::FillArea { .. })),
        "the fill is in the batch"
    );
    assert!(
        stroke_ops(&batched).iter().any(|points| points.len() > 2),
        "the outline is in the batch"
    );

    // Anything that cannot batch is left for its own node.
    let card = Element::new("ui_card", 0.0, 0.0);
    assert!(
        append_batched_vector(Shape::new(), &card, &[], origin, zoom, &theme, 2, None).is_empty(),
        "a card never joins a batch"
    );
}

#[test]
fn a_tile_element_is_positioned_relative_to_its_tile() {
    struct Tile {
        element: Element,
        strokes: Vec<Vec<Point>>,
        origin: Point,
        zoom: f32,
        theme: Theme,
    }
    fn tile_view(tile: &Tile, _cx: &mut Cx<Tile>) -> El {
        el().w_full().h_full().child(render_element_into_tile(
            &tile.element,
            &tile.strokes,
            tile.origin,
            tile.zoom,
            &tile.theme,
            None,
            2,
            None,
            None,
            None,
        ))
    }
    let mut element = Element::new("rect", 180.0, 150.0);
    element.id = "tile-box".into();
    (element.x, element.y) = (100.0, 100.0);
    element.w = 160.0;
    element.h = 100.0;
    element.style.opacity = 0.5;
    let tile = Tile {
        element,
        strokes: Vec::new(),
        origin: [50.0, 50.0],
        zoom: 2.0,
        theme: theme(None, false),
    };
    let env = Env {
        system_dark: false,
        scale: 1.0,
    };
    let mut rt = Runtime::new(tile, tile_view, (400.0, 300.0), env);
    rt.frame(0.0);
    rt.frame(0.016);
    let info = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("element-tile-box"))
        .expect("the tile element is built");
    // painted bounds [99, 99, 261, 201], grown by the 1-point fringe at zoom 2.
    assert!((info.rect[0] - 96.0).abs() < 0.01, "{:?}", info.rect);
    assert!((info.rect[1] - 96.0).abs() < 0.01, "{:?}", info.rect);
    assert!((info.rect[2] - 328.0).abs() < 0.01, "{:?}", info.rect);
    assert!((info.rect[3] - 208.0).abs() < 0.01, "{:?}", info.rect);
    assert!(
        (info.layer_opacity - 0.5).abs() < 0.01,
        "the element keeps its own fade"
    );
}

#[test]
fn expanded_charts_and_timelines_are_reused_until_their_source_changes() {
    let theme = theme(None, false);
    let local = Local {
        origin: [0.0, 0.0],
        zoom: 1.0,
        size: [100.0, 100.0],
        scroll: None,
        link_error: None,
        unit: false,
    };
    let builds = || super::EXPANDED_BUILDS.with(|built| built.get());

    let mut chart = Element::new("chart", 100.0, 100.0);
    chart.id = "memo-chart".into();
    let before = builds();
    let first = chart_parts(&local, &chart, &theme, 2, None);
    let second = chart_parts(&local, &chart, &theme, 2, None);
    assert_eq!(builds() - before, 1, "the second draw reuses the expansion");
    assert_eq!(first.len(), second.len());
    let mut changed = chart.clone();
    changed.chart.as_mut().unwrap().text.push('\n');
    chart_parts(&local, &changed, &theme, 2, None);
    assert_eq!(builds() - before, 2, "new source text re-expands");
    let mut revealed = changed.clone();
    revealed.chart.as_mut().unwrap().reveal = Some(0.5);
    chart_parts(&local, &revealed, &theme, 2, None);
    assert_eq!(builds() - before, 3, "a new reveal re-expands");
    let mut moved = revealed.clone();
    moved.x += 100.0;
    chart_parts(&local, &moved, &theme, 2, None);
    assert_eq!(builds() - before, 4, "a moved chart re-expands");

    let mut timeline = Element::new("timeline", 100.0, 100.0);
    timeline.id = "memo-timeline".into();
    let before = builds();
    let first = timeline_parts(&local, &timeline, &theme, 2, None);
    let second = timeline_parts(&local, &timeline, &theme, 2, None);
    assert_eq!(builds() - before, 1, "the second draw reuses the expansion");
    assert_eq!(first.len(), second.len());
    let mut earlier = timeline.clone();
    earlier.timeline.as_mut().unwrap().until = Some(1995.0);
    timeline_parts(&local, &earlier, &theme, 2, None);
    assert_eq!(builds() - before, 2, "an earlier cut re-expands");
    let mut later = earlier.clone();
    later.timeline.as_mut().unwrap().until = Some(2000.0);
    timeline_parts(&local, &later, &theme, 2, None);
    assert_eq!(builds() - before, 3, "a later cut re-expands");
}

#[test]
fn a_tile_fingerprint_changes_with_what_the_element_draws() {
    let light = theme(None, false);
    let dark = theme(None, true);
    let mut e = Element::new("rect", 180.0, 150.0);
    e.id = "fingerprint-tile".into();
    let strokes = Vec::new();
    let base = element_fingerprint(&e, &light, 1.0, None, &strokes, None, 2, None);
    assert_eq!(
        base,
        element_fingerprint(&e, &light, 1.0, None, &strokes, None, 2, None)
    );
    let mut moved = e.clone();
    moved.x += 40.0;
    assert_eq!(
        base,
        element_fingerprint(&moved, &light, 1.0, None, &strokes, None, 2, None),
        "moving only moves the wrapper"
    );
    let mut faded = e.clone();
    faded.style.opacity = 0.4;
    assert_eq!(
        base,
        element_fingerprint(&faded, &light, 1.0, None, &strokes, None, 2, None),
        "the fade is applied by the wrapper"
    );
    assert_ne!(
        base,
        element_fingerprint(&e, &dark, 1.0, None, &strokes, None, 2, None),
        "the theme is part of the drawing"
    );
    assert_ne!(
        base,
        element_fingerprint(&e, &light, 2.0, None, &strokes, None, 2, None),
        "the tile's zoom is part of the drawing"
    );
    assert_ne!(
        base,
        element_fingerprint(
            &e,
            &light,
            1.0,
            None,
            &strokes,
            Some(&Picture::Loading),
            2,
            None
        ),
        "an image's state is part of the drawing"
    );

    // A card's scroll changes its picture, and only a Markdown card has one.
    let mut card = long_card("fingerprint-card", 0.0, 0.0);
    let top = element_fingerprint(&card, &light, 1.0, Some(0.0), &strokes, None, 2, None);
    let down = element_fingerprint(&card, &light, 1.0, Some(40.0), &strokes, None, 2, None);
    assert_ne!(top, down);
    assert_ne!(
        top,
        element_fingerprint(&card, &light, 1.0, None, &strokes, None, 2, None),
        "a windowed card draws its scroll thumb, an exported one does not"
    );
    assert_eq!(
        element_fingerprint(&e, &light, 1.0, Some(40.0), &strokes, None, 2, None),
        base,
        "a non-card has no scroll"
    );
    card.kind = "text".into();
    assert_ne!(
        top,
        element_fingerprint(&card, &light, 1.0, Some(0.0), &strokes, None, 2, None)
    );

    // A connector's resolved points are part of its drawing.
    let mut arrow = Element::new("arrow", 0.0, 0.0);
    arrow.id = "fingerprint-arrow".into();
    let one = vec![vec![[0.0, 0.0], [100.0, 0.0]]];
    let two = vec![vec![[0.0, 0.0], [100.0, 50.0]]];
    assert_ne!(
        element_fingerprint(&arrow, &light, 1.0, None, &one, None, 2, None),
        element_fingerprint(&arrow, &light, 1.0, None, &two, None, 2, None)
    );

    // The taught hand is part of a `Mine` drawing.
    let mut mine = Element::new("freehand", 0.0, 0.0);
    mine.id = "fingerprint-mine".into();
    mine.hand = Some(Hand::Mine);
    mine.points = vec![[0.0, 0.0], [40.0, 40.0]];
    let taught = crate::ink::HandProfile {
        wobble: 4.0,
        ..crate::ink::profile(Hand::Loose)
    };
    assert_ne!(
        element_fingerprint(&mine, &light, 1.0, None, &strokes, None, 2, Some(&taught)),
        element_fingerprint(
            &mine,
            &light,
            1.0,
            None,
            &strokes,
            None,
            2,
            Some(&crate::ink::profile(Hand::Sketch))
        )
    );
}

#[test]
fn offscreen_freehand_is_culled_by_its_points_not_its_stale_box() {
    let mut d = Document::default();
    let mut near = Element::new("freehand", 100.0, 100.0);
    near.id = "near-ink".into();
    near.points = vec![[0.0, 0.0], [40.0, 10.0]];
    // A box far from its own points must not decide: the points are the drawing.
    let mut stale = Element::new("freehand", 0.0, 0.0);
    stale.id = "stale-ink".into();
    (stale.x, stale.y, stale.w, stale.h) = (-9_000.0, -9_000.0, 10.0, 10.0);
    stale.points = vec![[9_100.0, 9_100.0], [9_160.0, 9_120.0]];
    let mut far = Element::new("freehand", 5_000.0, 5_000.0);
    far.id = "far-ink".into();
    far.points = vec![[0.0, 0.0], [40.0, 10.0]];
    d.elements = vec![near, stale, far];
    let built = shown(&Canvas::new(d).runtime());
    assert!(built.contains(&"near-ink".to_string()), "{built:?}");
    assert!(
        built.contains(&"stale-ink".to_string()),
        "the points decide, not the box: {built:?}"
    );
    assert!(!built.contains(&"far-ink".to_string()), "{built:?}");
}

#[test]
fn a_zoom_change_rebuilds_no_freehand_drawing() {
    let mut d = Document::default();
    let mut stroke = Element::new("freehand", 100.0, 100.0);
    stroke.id = "ink".into();
    stroke.points = vec![[0.0, 0.0], [80.0, 30.0], [160.0, 10.0]];
    stroke.brush = Some(Brush::Ink);
    stroke.style.stroke = "#000000".into();
    stroke.style.stroke_width = 3.0;
    d.elements.push(stroke);
    let mut rect = Element::new("rect", 400.0, 100.0);
    rect.id = "box".into();
    d.elements.push(rect);
    let mut rt = Canvas::new(d).runtime();
    let before = super::DRAWN.get();
    rt.update(|s, _| s.viewport.zoom = 2.0);
    rt.frame(0.016);
    assert_eq!(
        super::DRAWN.get() - before,
        1,
        "only the rectangle is rebuilt"
    );
    assert_eq!(
        shown(&rt),
        ["ink", "box"],
        "the ink is still drawn at the new zoom"
    );
}
