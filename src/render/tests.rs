use super::tiles::{
    DotGrid, TileSource, active_dependents_layer, active_layer, active_rigid_layer, grid_offset,
    tile_points,
};
use super::*;
use crate::scene::{Arrowhead, Bindings, Brush, Dash, FillStyle, Hand, Route};
use rune::render::{KIND_LAYER, KIND_LAYER_END};
use rune::{Cx, Env, Live, Runtime, TextEdit};
use std::cell::Cell;
use std::rc::Rc;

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
    // A marker is opaque and drawn in order with the ink, so only the highlighter is a wash.
    assert_eq!(
        ids,
        [
            "hatch",
            "highlight",
            "fill",
            "frame",
            "ink-1",
            "marker-1",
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
    // Ink and marker stay on their own node: the batch paints different pixels (see the measurement
    // at the end of this file).
    for brush in [Brush::Ink, Brush::Marker] {
        let mut stroke = Element::new("freehand", 0.0, 0.0);
        stroke.points = vec![[0.0, 0.0], [40.0, 40.0]];
        stroke.brush = Some(brush);
        assert!(!can_batch_vector(&stroke), "{brush:?} keeps its own node");
    }
    // Pencil is see-through, so it keeps its own layer.
    let mut pencil = Element::new("freehand", 0.0, 0.0);
    pencil.points = vec![[0.0, 0.0], [40.0, 40.0]];
    pencil.brush = Some(Brush::Pencil);
    assert!(
        !can_batch_vector(&pencil),
        "pencil is translucent and grained"
    );
    let mut hand = Element::new("ellipse", 0.0, 0.0);
    hand.hand = Some(Hand::Sketch);
    assert!(!can_batch_vector(&hand), "a hand-drawn outline");
    // A wash paints under the ink, before the batch.
    let mut wash = Element::new("freehand", 0.0, 0.0);
    wash.points = vec![[0.0, 0.0], [40.0, 40.0]];
    wash.stage = Some(crate::scene::Stage::Colour);
    assert!(!can_batch_vector(&wash));
    let mut highlighter = Element::new("freehand", 0.0, 0.0);
    highlighter.points = vec![[0.0, 0.0], [40.0, 40.0]];
    highlighter.brush = Some(Brush::Highlighter);
    assert!(!can_batch_vector(&highlighter), "a highlighter is a wash");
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
    let batched = append_batched_vector(Shape::new(), &freehand, &strokes, origin, zoom, &theme, 2);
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
    let batched = append_batched_vector(Shape::new(), &arrow, &path, origin, zoom, &theme, 2);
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
    let batched = append_batched_vector(Shape::new(), &ellipse, &[], origin, zoom, &theme, 2);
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
        append_batched_vector(Shape::new(), &card, &[], origin, zoom, &theme, 2).is_empty(),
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
        let fingerprint = element_fingerprint(
            &tile.element,
            &tile.theme,
            tile.zoom,
            None,
            &tile.strokes,
            None,
            2,
            None,
        );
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
            fingerprint,
            "test",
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

/// A camera over a `TileSource`, with the handles a test drives it by.
struct Tiled {
    source: Rc<TileSource>,
    size: [f32; 2],
    pan: Live<[f32; 2]>,
    scale: Live<f32>,
    views: Rc<Cell<usize>>,
}

impl Tiled {
    fn new(source: Rc<TileSource>, size: [f32; 2]) -> Self {
        Self {
            source,
            size,
            pan: Live::new([0.0, 0.0]),
            scale: Live::new(1.0),
            views: Rc::new(Cell::new(0)),
        }
    }
}

fn tiled_view(s: &Tiled, _cx: &mut Cx<Tiled>) -> El {
    s.views.set(s.views.get() + 1);
    let [w, h] = s.size;
    el().key("root").w_full().h_full().child(
        el().key("tile-window")
            .absolute(0.0, 0.0)
            .size(w, h)
            .clip_soft(0.0)
            .child(
                el().key("tile-camera")
                    .absolute(0.0, 0.0)
                    .size(w, h)
                    .origin(0.0, 0.0)
                    .live_offset(&s.pan)
                    .live_scale(&s.scale)
                    .virtual_items(s.source.clone()),
            ),
    )
}

fn tiled_runtime(state: Tiled) -> Runtime<Tiled> {
    let size = state.size;
    let env = Env {
        system_dark: false,
        scale: 1.0,
    };
    let mut rt = Runtime::new(state, tiled_view, (size[0], size[1]), env);
    rt.frame(0.0);
    rt.frame(0.016);
    rt
}

fn mounted_tiles(rt: &Runtime<Tiled>) -> Vec<String> {
    rt.elements()
        .into_iter()
        .filter_map(|e| e.key)
        .filter(|key| key.starts_with("tile:") || key.starts_with("img:"))
        .collect()
}

/// The number of cached subtrees that elided to a layer pair this frame.
fn layer_pairs(rt: &Runtime<Tiled>) -> (usize, usize) {
    let mut starts = 0;
    let mut ends = 0;
    for instance in &rt.instances {
        if instance.params[1] == KIND_LAYER {
            starts += 1;
        } else if instance.params[1] == KIND_LAYER_END {
            ends += 1;
        }
    }
    (starts, ends)
}

fn tile_node(kind: &str, x: f32, y: f32, w: f32, h: f32) -> Element {
    let mut e = Element::new(kind, 0.0, 0.0);
    (e.x, e.y, e.w, e.h) = (x, y, w, h);
    e
}

#[test]
fn a_thousand_elements_draw_in_sparse_batched_tiles_far_below_the_full_tree() {
    let mut doc = Document::default();
    let (cols, rows) = (40usize, 25usize);
    for n in 0..1_000usize {
        let col = n % cols;
        let row = (n / cols) % rows;
        let (x, y) = (10.0 + col as f32 * 29.0, 10.0 + row as f32 * 31.0);
        let e = match n {
            0..=649 => {
                let mut e = tile_node("ellipse", x, y, 20.0, 18.0);
                e.style.fill = "#4c6ef5".into();
                e.style.stroke = "#1c3faa".into();
                e.style.stroke_width = 1.5;
                e
            }
            650..=749 => {
                let mut e = tile_node("arrow", x, y, 20.0, 18.0);
                e.points = vec![[0.0, 0.0], [16.0, 10.0]];
                e.style.stroke = "#1c3faa".into();
                e
            }
            750..=799 => {
                let mut e = tile_node("freehand", x, y, 20.0, 18.0);
                e.points = vec![[0.0, 0.0], [6.0, 4.0], [14.0, 9.0]];
                e.brush = Some(Brush::Ink);
                e.style.stroke = "#3a241a".into();
                e.style.stroke_width = 2.0;
                e
            }
            800..=899 => {
                let mut e = tile_node("text", x, y, 20.0, 18.0);
                e.label = Some(format!("Node {n}"));
                e
            }
            _ => tile_node("ui_card", x, y, 20.0, 18.0),
        };
        doc.elements.push(e);
    }
    assert_eq!(doc.elements.len(), 1_000);

    let viewport = Viewport::default();
    let size = [1200.0, 800.0];
    let assets = Assets::at("/nonexistent/opendraw.assets".into()).blocking();
    let source = TileSource::new();
    {
        let context = RenderContext::new(&viewport, size, false, &assets);
        source.sync_content(&doc, &context, 1.0, 1.0, &HashSet::new(), &viewport, size);
    }

    assert_eq!(source.tile_px(), 380.0);
    assert_eq!(source.tile_zoom(), 1.0);
    assert_eq!(source.world_tile(), 380.0);
    assert_eq!(source.content_gen(), 1);

    // The viewport spans many tiles, but only those holding elements emit a key.
    let tiles = source.tile_slices();
    assert!(
        (8..16).contains(&tiles.len()),
        "{} sparse tiles: {tiles:?}",
        tiles.len()
    );
    let mut total = 0;
    let mut widest = 0;
    for (tx, ty, slices) in &tiles {
        assert_eq!(slices.len(), 1, "no images: one cached slice at {tx},{ty}");
        assert!(slices[0].cached);
        assert!(slices[0].key.starts_with("tile:"), "{}", slices[0].key);
        widest = widest.max(slices[0].elements);
        total += slices[0].elements;
    }
    assert!(
        widest > 100,
        "the busiest tile batches {widest} vectors into one canvas"
    );
    assert!(
        (1_000..=1_200).contains(&total),
        "every visible element is drawn once, seams excepted: {total}"
    );

    struct Full {
        document: Document,
        viewport: Viewport,
        assets: Assets,
    }
    fn full_view(s: &Full, cx: &mut Cx<Full>) -> El {
        let context = RenderContext::new(
            &s.viewport,
            [1200.0, 800.0],
            cx.env().system_dark,
            &s.assets,
        );
        super::document(el().key("root").w_full().h_full(), &s.document, &context)
    }

    let tiled = tiled_runtime(Tiled::new(source, size));
    let env = Env {
        system_dark: false,
        scale: 1.0,
    };
    let mut full = Runtime::new(
        Full {
            document: doc,
            viewport,
            assets: Assets::at("/nonexistent/opendraw.assets".into()).blocking(),
        },
        full_view,
        (size[0], size[1]),
        env,
    );
    full.frame(0.0);
    full.frame(0.016);
    let (tiled_count, full_count) = (tiled.elements().len(), full.elements().len());
    assert!(
        tiled_count * 2 < full_count,
        "tiles keep {tiled_count} nodes, the full tree {full_count}"
    );
    assert_eq!(tile_points(1.0), 380.0);
    assert_eq!(tile_points(2.0), 190.0);
    assert_eq!(
        tile_points(0.5),
        380.0,
        "a scale below 1x does not grow tiles"
    );
    assert_eq!(
        tile_points(f32::INFINITY),
        380.0,
        "a non-finite scale falls back to 1x instead of shrinking tiles"
    );
}

#[test]
fn an_image_splits_a_tile_into_three_slices_and_only_the_vectors_are_cached() {
    let mut doc = Document::default();
    let mut below = tile_node("ellipse", 40.0, 40.0, 80.0, 60.0);
    below.id = "below".into();
    below.style.fill = "#4c6ef5".into();
    below.style.stroke = "#1c3faa".into();
    let mut picture = tile_node("image", 150.0, 40.0, 80.0, 60.0);
    picture.id = "img".into();
    picture.image = Some(crate::scene::ImageData {
        asset: format!("sha256-{}.png", "0".repeat(64)),
        natural: [10.0, 10.0],
        ..Default::default()
    });
    let mut above = tile_node("ellipse", 260.0, 40.0, 80.0, 60.0);
    above.id = "above".into();
    above.style.fill = "#e8590c".into();
    above.style.stroke = "#a63a06".into();
    doc.elements = vec![below, picture, above];

    let viewport = Viewport::default();
    let size = [300.0, 300.0];
    let assets = Assets::at("/nonexistent/opendraw.assets".into()).blocking();
    let source = TileSource::new();
    {
        let context = RenderContext::new(&viewport, size, false, &assets);
        source.sync_content(&doc, &context, 1.0, 1.0, &HashSet::new(), &viewport, size);
    }
    let tiles = source.tile_slices();
    assert_eq!(tiles.len(), 1, "{tiles:?}");
    let slices = &tiles[0].2;
    assert_eq!(slices.len(), 3, "vector, image, vector: {slices:?}");
    assert_eq!(
        slices.iter().map(|s| s.cached).collect::<Vec<_>>(),
        [true, false, true]
    );
    assert!(slices[0].key.starts_with("tile:"));
    assert!(slices[1].key.starts_with("img:"), "{}", slices[1].key);
    assert!(slices[2].key.starts_with("tile:"));
    assert_ne!(slices[0].key, slices[2].key, "each run has its own key");

    let state = Tiled::new(source, size);
    let pan = state.pan.clone();
    let mut rt = tiled_runtime(state);
    pan.set([3.0, 0.0]);
    rt.frame(0.016);
    rt.frame(0.016);
    assert_eq!(
        layer_pairs(&rt),
        (2, 2),
        "the two vector slices elide; the image slice keeps drawing live"
    );
    let images = rt
        .elements()
        .into_iter()
        .filter(|e| e.key.as_deref() == Some("element-img"))
        .count();
    assert_eq!(images, 1, "the image is drawn once, by its own slice");
}

#[test]
fn a_pan_inside_a_tile_mounts_nothing_and_crossing_a_boundary_mounts_only_entering_tiles() {
    let mut doc = Document::default();
    let mut near = tile_node("ellipse", 40.0, 40.0, 80.0, 60.0);
    near.id = "near".into();
    near.style.fill = "#4c6ef5".into();
    near.style.stroke = "#1c3faa".into();
    let mut card = Element::new("ui_card", 0.0, 0.0);
    card.id = "card".into();
    (card.x, card.y, card.w, card.h) = (120.0, 120.0, 200.0, 140.0);
    let mut far = tile_node("ellipse", 5000.0, 40.0, 80.0, 60.0);
    far.id = "far".into();
    far.style.fill = "#4c6ef5".into();
    far.style.stroke = "#1c3faa".into();
    doc.elements = vec![near, card, far];

    let mut viewport = Viewport::default();
    let size = [512.0, 512.0];
    let assets = Assets::at("/nonexistent/opendraw.assets".into()).blocking();
    let source = TileSource::new();
    {
        let context = RenderContext::new(&viewport, size, false, &assets);
        source.sync_content(&doc, &context, 1.0, 1.0, &HashSet::new(), &viewport, size);
    }
    let first = source.slice_keys();
    assert_eq!(first.len(), 1, "{first:?}");
    assert!(first[0].starts_with("tile:0:0:"), "{}", first[0]);
    let version = source.version();
    assert_eq!(source.visible_range(), Some([-1, -1, 2, 2]));

    let state = Tiled::new(source.clone(), size);
    let pan = state.pan.clone();
    let views = state.views.clone();
    let mut rt = tiled_runtime(state);
    let settled = views.get();
    assert_eq!(mounted_tiles(&rt), first);
    assert_eq!(layer_pairs(&rt), (1, 1), "the one cached tile has settled");

    // A pan that stays inside the tile changes no key and no version.
    viewport.pan_x = -4.0;
    assert!(!source.sync_viewport_only(&viewport, size));
    assert_eq!(source.version(), version);
    pan.set([-4.0, 0.0]);
    rt.frame(0.016);
    assert_eq!(views.get(), settled, "an inside-tile pan never reruns view");
    assert_eq!(mounted_tiles(&rt), first);
    assert_eq!(layer_pairs(&rt), (1, 1));

    // Crossing to the far cluster unmounts the old tile and mounts the new one, still without
    // running view: Rune's virtual remount path does the work.
    viewport.pan_x = -4960.0;
    assert!(source.sync_viewport_only(&viewport, size));
    assert_ne!(source.version(), version);
    let far_keys = source.slice_keys();
    assert_eq!(far_keys.len(), 1, "{far_keys:?}");
    assert!(far_keys[0].starts_with("tile:13:0:"), "{}", far_keys[0]);
    pan.set([-4960.0, 0.0]);
    rt.frame(0.016);
    rt.frame(0.016);
    assert_eq!(
        views.get(),
        settled,
        "the remount fast path never reruns view"
    );
    assert_eq!(mounted_tiles(&rt), far_keys);
    assert!(!mounted_tiles(&rt).contains(&first[0]));
    assert_eq!(layer_pairs(&rt), (1, 1));
    assert!(
        !source.sync_viewport_only(&viewport, size),
        "same range now"
    );

    // Editing the far element changes only its tile's key.
    doc.elements[2].style.fill = "#e8590c".into();
    doc.version += 1;
    let version = source.version();
    let generation = source.content_gen();
    {
        let context = RenderContext::new(&viewport, size, false, &assets);
        source.sync_content(&doc, &context, 1.0, 1.0, &HashSet::new(), &viewport, size);
    }
    assert_ne!(source.version(), version);
    assert_eq!(source.content_gen(), generation + 1);
    let edited = source.slice_keys();
    assert_eq!(edited.len(), 1);
    assert_ne!(edited[0], far_keys[0], "the changed fill changes the key");
    rt.frame(0.016);
    rt.frame(0.016);
    assert_eq!(
        views.get(),
        settled,
        "a content edit does not rerun view either"
    );
    assert_eq!(mounted_tiles(&rt), edited);
    assert_eq!(layer_pairs(&rt), (1, 1));
    assert!(!source.sync_viewport_only(&viewport, size));
}

#[test]
fn excluding_one_element_changes_only_the_tiles_that_contain_it() {
    let mut doc = Document::default();
    for (tile, (x, y)) in [
        (0, (40.0_f32, 40.0_f32)),
        (1, (600.0, 40.0)),
        (2, (40.0, 600.0)),
        (3, (600.0, 600.0)),
    ] {
        for n in 0..2 {
            let mut e = tile_node("ellipse", x + n as f32 * 60.0, y, 40.0, 40.0);
            e.id = format!("e{tile}-{n}");
            e.style.fill = "#4c6ef5".into();
            e.style.stroke = "#1c3faa".into();
            doc.elements.push(e);
        }
    }

    let viewport = Viewport::default();
    let size = [1200.0, 800.0];
    let assets = Assets::at("/nonexistent/opendraw.assets".into()).blocking();
    let source = TileSource::new();
    let none = HashSet::new();
    {
        let context = RenderContext::new(&viewport, size, false, &assets);
        source.sync_content(&doc, &context, 1.0, 1.0, &none, &viewport, size);
    }
    let before = source.tile_slices();
    assert_eq!(before.len(), 4, "{before:?}");
    let version = source.version();

    let exclude: HashSet<String> = ["e0-0".to_owned()].into();
    {
        let context = RenderContext::new(&viewport, size, false, &assets);
        source.sync_content(&doc, &context, 1.0, 1.0, &exclude, &viewport, size);
    }
    assert_ne!(source.version(), version);
    let after = source.tile_slices();
    assert_eq!(after.len(), 4);
    let mut changed = Vec::new();
    for ((tx, ty, before), (_, _, after)) in before.iter().zip(&after) {
        if before != after {
            changed.push((*tx, *ty));
        }
    }
    assert_eq!(
        changed,
        [(0, 0)],
        "only the tile holding the element changes"
    );
    let drawn: usize = after
        .iter()
        .flat_map(|(_, _, slices)| slices)
        .map(|s| s.elements)
        .sum();
    assert_eq!(
        drawn, 7,
        "the excluded element is gone, every other one stays"
    );
}

#[test]
fn the_dot_grid_is_one_cached_pixel_cell_and_moves_by_its_offset() {
    let color = rune::color::hex("#8e9bb3").unwrap();
    let grid = DotGrid::new();
    let first = grid.pixels(24, color);
    let again = grid.pixels(24, color);
    assert_eq!(
        format!("{first:?}"),
        format!("{again:?}"),
        "the same cell is reused, not rebuilt"
    );
    assert_eq!(first.size(), (24, 24), "a one-cell tile");
    first
        .with_rgba(|w, h, data| {
            assert_eq!(data.len(), (w * h * 4) as usize);
            assert!(data[3] > 0, "the dot starts in the cell's top-left pixel");
            let far = ((12 * w + 12) * 4 + 3) as usize;
            assert_eq!(data[far], 0, "the rest of the cell is transparent");
            let lit = (0..(w * h) as usize)
                .filter(|i| data[i * 4 + 3] > 0)
                .count();
            assert!((1..=4).contains(&lit), "{lit} lit pixels for a 1.35px dot");
        })
        .expect("a set cell reads back");
    assert_eq!(grid.cached(), 1);
    assert_ne!(
        format!("{first:?}"),
        format!("{:?}", grid.pixels(24, Color::WHITE))
    );
    assert_eq!(grid.cached(), 2, "a new colour is a new cell");

    for (pan, zoom) in [
        (0.0_f32, 1.0_f32),
        (1.0, 1.0),
        (23.9, 1.0),
        (24.0, 1.0),
        (-24.0, 1.0),
        (24.0 * 7.0 + 5.0, 1.0),
        (-1000.5, 1.0),
        (0.0, 2.0),
        (3.0, 0.4),
    ] {
        let spacing = (24.0 * zoom).max(10.0).round();
        let offset = grid_offset(pan, 0.0, zoom);
        assert!(
            offset[0] >= -spacing && offset[0] < 0.0,
            "{offset:?} at pan {pan}, zoom {zoom}"
        );
        let cells = (pan - offset[0]) / spacing;
        assert!(
            (cells - cells.round()).abs() < 0.001,
            "a dot lands on every grid line: {offset:?} at {pan}"
        );
    }
    assert_eq!(grid_offset(10.0, 10.0, 0.2), [0.0, 0.0]);
    assert_eq!(grid_offset(f32::INFINITY, 0.0, 1.0), [0.0, 0.0]);

    struct Grid {
        grid: DotGrid,
        viewport: Viewport,
        size: [f32; 2],
        color: Color,
    }
    fn grid_view(s: &Grid, _cx: &mut Cx<Grid>) -> El {
        el().key("root")
            .w_full()
            .h_full()
            .child(s.grid.el(&s.viewport, s.size, s.color))
    }
    let state = Grid {
        grid: DotGrid::new(),
        viewport: Viewport {
            pan_x: 5.0,
            pan_y: 7.0,
            zoom: 1.0,
        },
        size: [300.0, 200.0],
        color,
    };
    let env = Env {
        system_dark: false,
        scale: 1.0,
    };
    let mut rt = Runtime::new(state, grid_view, (300.0, 200.0), env);
    rt.frame(0.0);
    rt.frame(0.016);
    let pattern = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("canvas-grid-pattern"))
        .expect("the tiled quad is drawn");
    assert!(
        (pattern.rect[2] - 348.0).abs() < 0.1,
        "the quad is the window plus a cell on each side: {pattern:?}"
    );
    assert!((pattern.rect[3] - 248.0).abs() < 0.1, "{pattern:?}");

    rt.update(|s, _| s.viewport.zoom = 0.2);
    rt.frame(0.016);
    rt.frame(0.016);
    let left = rt.elements();
    assert!(
        left.iter()
            .all(|e| e.key.as_deref() != Some("canvas-grid-pattern") || e.exiting),
        "zoom below 0.35 builds no new grid: {left:?}"
    );
}

#[test]
fn the_active_layer_draws_only_the_dragged_elements_and_moves_by_its_live_offset() {
    let mut doc = Document::default();
    let mut active = tile_node("ellipse", 100.0, 100.0, 80.0, 60.0);
    active.id = "active".into();
    active.style.fill = "#4c6ef5".into();
    active.style.stroke = "#1c3faa".into();
    let mut other = tile_node("ellipse", 400.0, 100.0, 80.0, 60.0);
    other.id = "other".into();
    other.style.fill = "#4c6ef5".into();
    other.style.stroke = "#1c3faa".into();
    let mut bound = Element::new("arrow", 0.0, 0.0);
    bound.id = "bound".into();
    bound.bindings = Some(Bindings {
        start_id: Some("active".into()),
        end_id: Some("other".into()),
        ..Default::default()
    });
    bound.style.stroke = "#000000".into();
    let mut unbound = Element::new("arrow", 0.0, 0.0);
    unbound.id = "unbound".into();
    unbound.bindings = Some(Bindings {
        start_id: Some("other".into()),
        ..Default::default()
    });
    unbound.style.stroke = "#000000".into();
    doc.elements = vec![active, other, bound, unbound];

    struct Active {
        document: Document,
        viewport: Viewport,
        assets: Assets,
        ids: HashSet<String>,
        drag: Live<[f32; 2]>,
        views: Rc<Cell<usize>>,
    }
    fn active_view(s: &Active, cx: &mut Cx<Active>) -> El {
        s.views.set(s.views.get() + 1);
        let context =
            RenderContext::new(&s.viewport, [800.0, 600.0], cx.env().system_dark, &s.assets);
        let layer = active_layer(&s.document, &context, 1.0, &s.ids, &s.drag);
        el().key("root").w_full().h_full().child(layer)
    }
    fn rect(rt: &Runtime<Active>, key: &str) -> [f32; 4] {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("{key} is not drawn"))
            .rect
    }

    let state = Active {
        document: doc,
        viewport: Viewport::default(),
        assets: Assets::at("/nonexistent/opendraw.assets".into()).blocking(),
        ids: ["active".to_owned()].into(),
        drag: Live::new([0.0, 0.0]),
        views: Rc::new(Cell::new(0)),
    };
    let drag = state.drag.clone();
    let views = state.views.clone();
    let env = Env {
        system_dark: false,
        scale: 1.0,
    };
    let mut rt = Runtime::new(state, active_view, (800.0, 600.0), env);
    rt.frame(0.0);
    rt.frame(0.016);
    let settled = views.get();
    let keys: Vec<String> = rt.elements().into_iter().filter_map(|e| e.key).collect();
    assert!(keys.iter().any(|k| k == "element-active"), "{keys:?}");
    assert!(
        keys.iter().any(|k| k == "element-bound"),
        "a connector bound to the active element comes with it: {keys:?}"
    );
    assert!(!keys.iter().any(|k| k == "element-other"), "{keys:?}");
    assert!(!keys.iter().any(|k| k == "element-unbound"), "{keys:?}");

    let before = rect(&rt, "element-active");
    drag.set([30.0, 12.0]);
    rt.frame(0.016);
    assert_eq!(
        views.get(),
        settled,
        "moving an active layer reruns no view"
    );
    let after = rect(&rt, "element-active");
    assert!(
        (after[0] - before[0] - 30.0).abs() < 0.01,
        "{before:?} -> {after:?}"
    );
    assert!(
        (after[1] - before[1] - 12.0).abs() < 0.01,
        "{before:?} -> {after:?}"
    );
}

#[test]
fn an_unchanged_commit_returns_before_rebuilding_any_tile() {
    let mut doc = Document::default();
    for (i, (x, y)) in [(40.0, 40.0), (600.0, 60.0), (60.0, 600.0)]
        .into_iter()
        .enumerate()
    {
        let mut e = tile_node("ellipse", x, y, 60.0, 40.0);
        e.id = format!("e{i}");
        e.style.fill = "#4c6ef5".into();
        e.style.stroke = "#1c3faa".into();
        doc.elements.push(e);
    }
    let viewport = Viewport::default();
    let size = [1200.0, 800.0];
    let assets = Assets::at("/nonexistent/opendraw.assets".into()).blocking();
    let source = TileSource::new();
    let none = HashSet::new();
    {
        let context = RenderContext::new(&viewport, size, false, &assets);
        source.sync_content(&doc, &context, 1.0, 1.0, &none, &viewport, size);
    }
    let version = source.version();
    let generation = source.content_gen();
    let keys = source.slice_keys();
    let tiles = source.tile_slices();
    assert!(tiles.len() >= 3, "{tiles:?}");

    // Repeat commits that hand the tiles exactly what they already hold: no snapshot, no key
    // change, no rebuild. Before the input gate every one of these cloned the document and
    // re-prepared every visible element.
    for _ in 0..5 {
        let context = RenderContext::new(&viewport, size, false, &assets);
        source.sync_content(&doc, &context, 1.0, 1.0, &none, &viewport, size);
    }
    assert_eq!(source.content_gen(), generation, "no snapshot is taken");
    assert_eq!(source.version(), version, "nothing remounts");
    assert_eq!(source.slice_keys(), keys, "the keys are untouched");
    assert_eq!(source.tile_slices(), tiles, "every tile is untouched");

    // A viewport shift inside the same tile range is the same content too.
    let nudged = Viewport {
        pan_x: -3.0,
        pan_y: -2.0,
        zoom: 1.0,
    };
    {
        let context = RenderContext::new(&nudged, size, false, &assets);
        source.sync_content(&doc, &context, 1.0, 1.0, &none, &nudged, size);
    }
    assert_eq!(source.content_gen(), generation, "a pan rebuilds no tile");

    // One edit takes one snapshot, and only the tiles it touches change.
    doc.elements[1].style.fill = "#e8590c".into();
    doc.version += 1;
    {
        let context = RenderContext::new(&nudged, size, false, &assets);
        source.sync_content(&doc, &context, 1.0, 1.0, &none, &nudged, size);
    }
    assert_eq!(source.content_gen(), generation + 1);
    assert_ne!(source.version(), version);
    let after = source.tile_slices();
    let changed = after
        .iter()
        .zip(&tiles)
        .filter(|(before, after)| before != after)
        .count();
    assert_eq!(changed, 1, "only the edited element's tile changes");

    // The next identical commit is free again.
    let version = source.version();
    let generation = source.content_gen();
    {
        let context = RenderContext::new(&nudged, size, false, &assets);
        source.sync_content(&doc, &context, 1.0, 1.0, &none, &nudged, size);
    }
    assert_eq!(source.content_gen(), generation);
    assert_eq!(source.version(), version);
}

/// One element drawn into a tile, for tests that compare what two tiles mount.
struct OneTileElement {
    element: Element,
    strokes: Vec<Vec<Point>>,
    origin: Point,
    zoom: f32,
    theme: Theme,
    fingerprint: u64,
}

fn one_tile_element_view(s: &OneTileElement, _cx: &mut Cx<OneTileElement>) -> El {
    el().w_full().h_full().child(render_element_into_tile(
        &s.element,
        &s.strokes,
        s.origin,
        s.zoom,
        &s.theme,
        None,
        2,
        None,
        None,
        None,
        s.fingerprint,
        "test",
    ))
}

/// Draw one element into a tile at `origin` and `zoom`, and return the number of nodes it builds
/// and every node's rect relative to the element's wrapper, normalized by its size.
fn drawn_in_tile(
    element: &Element,
    origin: Point,
    zoom: f32,
    theme: &Theme,
) -> (usize, Vec<[f32; 4]>) {
    let strokes: Vec<Vec<Point>> = Vec::new();
    let fingerprint = element_fingerprint(element, theme, zoom, None, &strokes, None, 2, None);
    let state = OneTileElement {
        element: element.clone(),
        strokes,
        origin,
        zoom,
        theme: *theme,
        fingerprint,
    };
    let env = Env {
        system_dark: false,
        scale: 1.0,
    };
    // Wide enough that no tile origin puts the element outside the window, where clipping
    // would change its layout.
    let mut rt = Runtime::new(state, one_tile_element_view, (3000.0, 1200.0), env);
    rt.frame(0.0);
    rt.frame(0.016);
    let nodes = rt.elements();
    let wrapper = format!("element-{}", element.id);
    let base = nodes
        .iter()
        .find(|node| node.key.as_deref() == Some(wrapper.as_str()))
        .unwrap_or_else(|| panic!("{wrapper} is drawn"))
        .rect;
    let (w, h) = (base[2].max(1.0), base[3].max(1.0));
    // The root container above the element moves with the tile, so compare only the element and
    // what it draws.
    let drawn: Vec<_> = nodes
        .iter()
        .filter(|node| !node.exiting && node.parent.is_some())
        .collect();
    let relative = drawn
        .iter()
        .map(|node| {
            [
                (node.rect[0] - base[0]) / w,
                (node.rect[1] - base[1]) / h,
                node.rect[2] / w,
                node.rect[3] / h,
            ]
        })
        .collect();
    (drawn.len(), relative)
}

fn same_rects(a: &[[f32; 4]], b: &[[f32; 4]], tolerance: f32) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(a, b)| {
            a.iter()
                .zip(b)
                .all(|(a, b)| (a - b).abs() <= tolerance * b.abs().max(1.0))
        })
}

#[test]
fn a_freehand_stroke_is_inked_once_for_every_tile_and_zoom() {
    let theme = theme(None, false);
    let mut stroke = Element::new("freehand", 120.0, 80.0);
    stroke.id = "ink-stroke".into();
    (stroke.w, stroke.h) = (220.0, 140.0);
    stroke.points = (0..24)
        .map(|i| [i as f32 * 9.0, 70.0 + (i as f32 * 0.6).sin() * 30.0])
        .collect();
    stroke.brush = Some(Brush::Ink);
    stroke.hand = Some(Hand::Sketch);
    stroke.style.stroke = "#3a241a".into();
    stroke.style.stroke_width = 3.0;

    let before = super::ink::ink_builds();
    let first = drawn_in_tile(&stroke, [0.0, 0.0], 1.0, &theme);
    assert_eq!(
        super::ink::ink_builds() - before,
        1,
        "the stroke is inked once"
    );
    assert!(first.1.len() > 2, "the ink draws its layers: {:?}", first.1);

    // The next tile over draws the same stroke from the cache, at the same wrapper geometry.
    let shifted = drawn_in_tile(&stroke, [512.0, 0.0], 1.0, &theme);
    assert_eq!(
        super::ink::ink_builds() - before,
        1,
        "the second tile reuses the ink"
    );
    assert_eq!(shifted.0, first.0);
    assert!(
        same_rects(&first.1, &shifted.1, 1e-4),
        "the same stroke draws the same way in every tile: {:?} vs {:?}",
        first.1,
        shifted.1
    );

    // Zooming rebuilds no ink: the drawing is in world units under a view box.
    let zoomed = drawn_in_tile(&stroke, [0.0, 0.0], 2.0, &theme);
    assert_eq!(
        super::ink::ink_builds() - before,
        1,
        "a zoom reuses the ink"
    );
    assert_eq!(
        zoomed.0, first.0,
        "the zoomed stroke keeps its layers and nodes"
    );

    // Recolouring it is a different drawing, and only then does the ink engine run again.
    let mut recoloured = stroke.clone();
    recoloured.style.stroke = "#1c3faa".into();
    drawn_in_tile(&recoloured, [0.0, 0.0], 1.0, &theme);
    assert_eq!(
        super::ink::ink_builds() - before,
        2,
        "a new colour inks again"
    );
}

#[test]
fn a_hand_drawn_shape_is_inked_once_for_every_tile_at_one_zoom() {
    let theme = theme(None, false);
    let mut shape = Element::new("rect", 200.0, 120.0);
    shape.id = "hand-rect".into();
    (shape.w, shape.h) = (240.0, 150.0);
    shape.hand = Some(Hand::Sketch);
    shape.style.fill = "#f2e8d5".into();
    shape.style.stroke = "#3a241a".into();
    shape.style.stroke_width = 2.0;

    let before = super::ink::ink_builds();
    let first = drawn_in_tile(&shape, [0.0, 0.0], 1.0, &theme);
    assert_eq!(super::ink::ink_builds() - before, 1);
    let shifted = drawn_in_tile(&shape, [512.0, 256.0], 1.0, &theme);
    assert_eq!(
        super::ink::ink_builds() - before,
        1,
        "another tile at the same zoom reuses the sides"
    );
    assert_eq!(shifted.0, first.0);
    assert!(same_rects(&first.1, &shifted.1, 1e-4));

    // The sides are inked in wrapper points, so a zoom is a new drawing.
    drawn_in_tile(&shape, [0.0, 0.0], 2.0, &theme);
    assert_eq!(
        super::ink::ink_builds() - before,
        2,
        "a zoom inks the sides at its own size"
    );
}

thread_local! {
    /// The tree the next pixel test paints. The runtime's view takes it once, on its first frame.
    static PIXEL_TREE: std::cell::RefCell<Option<rune::El>> = const { std::cell::RefCell::new(None) };
}

fn pixel_view(_: &(), _: &mut Cx<()>) -> rune::El {
    PIXEL_TREE
        .with(|tree| tree.borrow_mut().take())
        .unwrap_or_else(rune::el)
}

/// The RGBA pixels one tree paints in a window of `size`, read back from Rune's offscreen GPU
/// renderer. Two trees that paint the same pixels read back the same bytes.
fn paint_pixels(gpu: &rune::render::Gpu, tree: rune::El, size: (u32, u32)) -> Vec<u8> {
    use rune::render::{OFFSCREEN_FORMAT, Offscreen, Renderer};
    PIXEL_TREE.with(|slot| *slot.borrow_mut() = Some(tree));
    let mut rt = Runtime::new(
        (),
        pixel_view,
        (size.0 as f32, size.1 as f32),
        Env::new(false, 1.0),
    );
    rt.frame(0.0);
    let mut renderer = Renderer::new(&gpu.device, OFFSCREEN_FORMAT);
    let target = Offscreen::new(&gpu.device, size.0, size.1);
    renderer.render_runtime_to_offscreen(&gpu.device, &gpu.queue, &target, &mut rt);
    target.read(&gpu.device)
}

/// Measures the batched ink against its node, pixel by pixel, on the GPU. Batching ink is refused
/// because the two differ at anti-aliased edges; this keeps the numbers to hand. Run it with
/// `cargo test --locked --bin opendraw -- --ignored an_ink_stroke_batched`. If the difference is
/// ever zero, ink may join the batch again.
#[test]
#[ignore = "measures the batched ink against its node on the GPU"]
fn an_ink_stroke_batched_into_a_tile_paints_the_same_pixels_as_its_own_node() {
    use rune::render::Gpu;
    let Some(gpu) = Gpu::test_headless() else {
        return;
    };
    let size = (360u32, 240u32);
    let wave = [
        [0.0, 0.0],
        [60.0, 40.0],
        [120.0, 0.0],
        [180.0, 46.0],
        [240.0, 8.0],
    ];
    let ring = [
        [0.0, 0.0],
        [200.0, 0.0],
        [200.0, 120.0],
        [0.0, 120.0],
        [0.0, 0.0],
    ];
    let mut cases = Vec::new();
    for hand in [Hand::Clean, Hand::Sketch, Hand::Loose] {
        for (closed, points) in [(false, &wave[..]), (true, &ring[..])] {
            for dark in [false, true] {
                cases.push((hand, closed, points.to_vec(), dark, Brush::Ink));
            }
        }
    }
    cases.push((Hand::Sketch, false, wave.to_vec(), false, Brush::Marker));
    let blank = paint_pixels(&gpu, el().size(size.0 as f32, size.1 as f32), size);
    for (index, (hand, closed, points, dark, brush)) in cases.into_iter().enumerate() {
        let name = format!("{brush:?}-{hand:?}-closed-{closed}-dark-{dark}");
        let mut doc = Document::default();
        let mut e = Element::new("freehand", 40.0, 40.0);
        e.id = format!("pixel-{index}");
        e.points = points;
        e.closed = closed;
        e.hand = Some(hand);
        e.brush = Some(brush);
        e.style.stroke = "#202020".into();
        e.style.stroke_width = 6.0;
        if closed {
            e.style.fill = "#ffd43b".into();
            e.style.fill_style = FillStyle::Solid;
        }
        doc.elements.push(e.clone());
        let theme = theme(None, dark);
        let strokes = geometry::paths(&Index::new(&doc), &e);
        // The batched drawing: the ink's own polygons in the tile's coordinates, as a batch would paint them.
        let batched =
            ink::append_freehand(Shape::new(), &test_local([0.0, 0.0], 1.0), &e, &theme, None);
        let batched = el().size(size.0 as f32, size.1 as f32).child(
            rune::canvas(batched)
                .absolute(0.0, 0.0)
                .size(size.0 as f32, size.1 as f32),
        );
        // The node path, as a tile without a batch mounts it.
        let node = render_element_into_tile(
            &e,
            &strokes,
            [0.0, 0.0],
            1.0,
            &theme,
            None,
            1,
            None,
            None,
            None,
            index as u64 + 1,
            &format!("pixel-node-{index}"),
        );
        let node = el().size(size.0 as f32, size.1 as f32).child(node);
        let batched = paint_pixels(&gpu, batched, size);
        let node = paint_pixels(&gpu, node, size);
        assert!(
            batched.iter().zip(&blank).any(|(a, b)| a != b),
            "{name}: the batch paints something"
        );
        let differing = batched.iter().zip(&node).filter(|(a, b)| a != b).count();
        let worst = batched
            .iter()
            .zip(&node)
            .map(|(a, b)| a.abs_diff(*b))
            .max()
            .unwrap_or(0);
        eprintln!("{name}: {differing} channels differ, worst by {worst}");
    }
}

#[test]
fn only_the_highlighter_is_a_wash_among_the_brushes() {
    use crate::scene::Stage;
    let stroke = |brush: Option<Brush>, fill: FillStyle, stage: Option<Stage>| {
        let mut e = Element::new("freehand", 0.0, 0.0);
        e.points = vec![[0.0, 0.0], [40.0, 40.0]];
        e.brush = brush;
        e.style.fill_style = fill;
        e.stage = stage;
        e
    };
    // The pen's brushes are drawn in order, so the marker and the ink sit on top of what is under them.
    for brush in [Brush::Ink, Brush::Pencil, Brush::Marker, Brush::Brush] {
        assert!(
            !is_wash(&stroke(Some(brush), FillStyle::Solid, None)),
            "{brush:?}"
        );
    }
    assert!(is_wash(&stroke(
        Some(Brush::Highlighter),
        FillStyle::Solid,
        None
    )));
    // Marker fills and the colour and shade stages are still washes: they are colour, not ink.
    assert!(is_wash(&stroke(None, FillStyle::Marker, None)));
    assert!(is_wash(&stroke(Some(Brush::Ink), FillStyle::Marker, None)));
    assert!(is_wash(&stroke(
        Some(Brush::Ink),
        FillStyle::Solid,
        Some(Stage::Colour)
    )));
    assert!(is_wash(&stroke(
        Some(Brush::Ink),
        FillStyle::Solid,
        Some(Stage::Shade)
    )));
}

#[test]
fn tile_points_stays_within_the_384px_bucket_across_display_scales() {
    for scale in [1.0_f32, 1.5, 2.0, 3.0] {
        let pts = tile_points(scale);
        let dev_px = (pts * scale).ceil() as u32;
        // Even with +1px floor/ceil expansion on a fractional pan offset, the tile stays inside
        // Rune's 384px texture bucket (`width.div_ceil(64) * 64`).
        let worst_px = dev_px + 1;
        let bucket = worst_px.div_ceil(64) * 64;
        assert_eq!(
            bucket, 384,
            "scale {scale}: {pts}pt -> {dev_px}px (+1 = {worst_px}px) spilled to {bucket}px bucket"
        );
    }
}

#[test]
fn sync_viewport_only_updates_last_sync_key_so_unchanged_sync_content_early_outs() {
    use rune::VirtualItems;

    let mut doc = Document::default();
    for (i, x) in [40.0_f32, 1200.0].into_iter().enumerate() {
        let mut e = tile_node("ellipse", x, 40.0, 60.0, 40.0);
        e.id = format!("e{i}");
        e.style.fill = "#4c6ef5".into();
        e.style.stroke = "#1c3faa".into();
        doc.elements.push(e);
    }
    let mut viewport = Viewport::default();
    let size = [600.0, 400.0];
    let assets = Assets::at("/nonexistent/opendraw.assets".into()).blocking();
    let source = TileSource::new();
    let none = HashSet::new();

    assert_eq!(source.element_count(), 0);
    assert!(!source.would_cross_range(&viewport, size));
    {
        let context = RenderContext::new(&viewport, size, false, &assets);
        source.sync_content_with_key(&doc, &context, 1.0, 1.0, &none, &viewport, size, Some(1));
    }
    assert_eq!(source.element_count(), 2);
    assert_eq!(source.content_gen(), 1);

    // A small pan stays inside the tile range.
    viewport.pan_x = -5.0;
    assert!(!source.would_cross_range(&viewport, size));
    assert!(!source.sync_viewport_only(&viewport, size));

    // Crossing a tile boundary updates the mounted range AND refreshes `last_sync_key`.
    viewport.pan_x = -1100.0;
    assert!(source.would_cross_range(&viewport, size));
    assert!(source.sync_viewport_only(&viewport, size));
    assert!(!source.would_cross_range(&viewport, size));

    let gen_after_pan = source.content_gen();
    let ver_after_pan = source.version();
    let keys_after_pan = source.slice_keys();

    // A subsequent `sync_content` / `sync_content_with_key` with unchanged content and the same
    // panned viewport must early-out without cloning, rebuilding, or bumping `content_gen`.
    {
        let context = RenderContext::new(&viewport, size, false, &assets);
        source.sync_content(&doc, &context, 1.0, 1.0, &none, &viewport, size);
        source.sync_content_with_key(&doc, &context, 1.0, 1.0, &none, &viewport, size, Some(1));
    }
    assert_eq!(source.content_gen(), gen_after_pan);
    assert_eq!(source.version(), ver_after_pan);
    assert_eq!(source.slice_keys(), keys_after_pan);

    // Verify `set_panning` tightens `mount_budget` when > 12 tiles are mounted.
    let mut dense = Document::default();
    for ty in 0..4 {
        for tx in 0..4 {
            let mut e = tile_node(
                "ellipse",
                tx as f32 * 380.0 + 20.0,
                ty as f32 * 380.0 + 20.0,
                40.0,
                40.0,
            );
            e.id = format!("d-{tx}-{ty}");
            dense.elements.push(e);
        }
    }
    let big_size = [1600.0, 1600.0];
    let big_vp = Viewport::default();
    let pan_source = TileSource::new();
    {
        let context = RenderContext::new(&big_vp, big_size, false, &assets);
        pan_source.sync_content(&dense, &context, 1.0, 1.0, &none, &big_vp, big_size);
    }
    assert_eq!(pan_source.slice_keys().len(), 16);
    assert_eq!(pan_source.mount_budget(), None);
    pan_source.set_panning(true);
    assert_eq!(pan_source.mount_budget(), Some(4));
    pan_source.set_panning(false);
    assert_eq!(pan_source.mount_budget(), None);
}

#[test]
fn sync_overview_from_shares_snapshot_at_overview_zoom_and_clear_empties_it() {
    let mut doc = Document::default();
    for (i, (x, y)) in [(40.0, 40.0), (500.0, 40.0), (40.0, 500.0), (500.0, 500.0)]
        .into_iter()
        .enumerate()
    {
        let mut e = tile_node("ellipse", x, y, 60.0, 40.0);
        e.id = format!("ov-{i}");
        e.style.fill = "#4c6ef5".into();
        e.style.stroke = "#1c3faa".into();
        doc.elements.push(e);
    }
    let viewport = Viewport::default();
    let size = [800.0, 800.0];
    let assets = Assets::at("/nonexistent/opendraw.assets".into()).blocking();
    let crisp = TileSource::new();
    let overview = TileSource::new();
    let none = HashSet::new();
    {
        let context = RenderContext::new(&viewport, size, false, &assets);
        crisp.sync_content(&doc, &context, 1.0, 1.0, &none, &viewport, size);
    }
    assert_eq!(crisp.tile_slices().len(), 4);

    let before_ver = overview.version();
    overview.sync_overview_from(&crisp, 0.25, &viewport, size);
    assert_ne!(overview.version(), before_ver);
    assert_eq!(overview.tile_zoom(), 0.25);
    assert_eq!(overview.world_tile(), 380.0 / 0.25);
    assert_eq!(overview.element_count(), 4);
    // At 0.25x overview zoom, one tile covers 1520x1520 world units, collapsing all 4 elements into
    // a single coarse tile.
    let ov_tiles = overview.tile_slices();
    assert_eq!(ov_tiles.len(), 1, "{ov_tiles:?}");
    assert_eq!(ov_tiles[0].2[0].elements, 4);

    // Repeating with the same inputs hits the sync gate with zero rebuild.
    let gen_before = overview.content_gen();
    let ver_before = overview.version();
    overview.sync_overview_from(&crisp, 0.25, &viewport, size);
    assert_eq!(overview.content_gen(), gen_before);
    assert_eq!(overview.version(), ver_before);

    // `clear()` drops all tiles and bumps version once; a second clear is a no-op.
    overview.clear();
    assert_ne!(overview.version(), ver_before);
    assert!(overview.slice_keys().is_empty());
    assert!(overview.visible_range().is_none());
    assert_eq!(overview.element_count(), 0);
    let ver_cleared = overview.version();
    overview.clear();
    assert_eq!(overview.version(), ver_cleared);
}

#[test]
fn active_rigid_layer_positions_elements_identically_to_active_layer_and_caches_non_image_groups() {
    let mut doc = Document::default();
    let mut a = tile_node("ellipse", 100.0, 120.0, 80.0, 60.0);
    a.id = "a".into();
    a.style.fill = "#4c6ef5".into();
    a.style.stroke = "#1c3faa".into();
    let mut b = tile_node("rect", 240.0, 180.0, 100.0, 70.0);
    b.id = "b".into();
    b.style.fill = "#e8590c".into();
    b.style.stroke = "#a63a06".into();
    let mut img = tile_node("image", 380.0, 140.0, 80.0, 60.0);
    img.id = "img".into();
    img.image = Some(crate::scene::ImageData {
        asset: format!("sha256-{}.png", "0".repeat(64)),
        natural: [10.0, 10.0],
        ..Default::default()
    });
    let mut dep = Element::new("arrow", 0.0, 0.0);
    dep.id = "dep".into();
    dep.bindings = Some(Bindings {
        start_id: Some("a".into()),
        end_id: Some("b".into()),
        ..Default::default()
    });
    dep.style.stroke = "#000000".into();
    doc.elements = vec![a, b, img, dep];

    enum Mode {
        Legacy(HashSet<String>),
        Rigid(Vec<usize>),
        Dependents(Vec<usize>),
    }
    struct Harness {
        document: Document,
        viewport: Viewport,
        assets: Assets,
        zoom: f32,
        mode: Mode,
        drag: Live<[f32; 2]>,
    }
    fn harness_view(s: &Harness, cx: &mut Cx<Harness>) -> El {
        let context = RenderContext::new(
            &s.viewport,
            [1200.0, 800.0],
            cx.env().system_dark,
            &s.assets,
        );
        let layer = match &s.mode {
            Mode::Legacy(ids) => active_layer(&s.document, &context, s.zoom, ids, &s.drag),
            Mode::Rigid(indices) => active_rigid_layer(
                &s.document,
                &context,
                s.zoom,
                cx.env().scale,
                indices,
                &s.drag,
            ),
            Mode::Dependents(indices) => {
                active_dependents_layer(&s.document, &context, s.zoom, indices)
            }
        };
        el().key("root").w_full().h_full().child(layer)
    }
    fn run(doc: &Document, zoom: f32, mode: Mode, offset: [f32; 2]) -> Runtime<Harness> {
        let drag = Live::new(offset);
        let state = Harness {
            document: doc.clone(),
            viewport: Viewport::default(),
            assets: Assets::at("/nonexistent/opendraw.assets".into()).blocking(),
            zoom,
            mode,
            drag,
        };
        let env = Env {
            system_dark: false,
            scale: 1.0,
        };
        let mut rt = Runtime::new(state, harness_view, (1200.0, 800.0), env);
        rt.frame(0.0);
        rt.frame(0.016);
        rt.frame(0.016);
        rt
    }
    fn rect_of(rt: &Runtime<Harness>, key: &str) -> [f32; 4] {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("{key} is not drawn"))
            .rect
    }
    fn count_layers(rt: &Runtime<Harness>) -> (usize, usize) {
        let mut starts = 0;
        let mut ends = 0;
        for instance in &rt.instances {
            if instance.params[1] == KIND_LAYER {
                starts += 1;
            } else if instance.params[1] == KIND_LAYER_END {
                ends += 1;
            }
        }
        (starts, ends)
    }

    // 1. Non-image rigid group: identical element positions to `active_layer` at 1x and 2x,
    //    both before and after `drag_offset`, and wrapped in a cached container.
    for zoom in [1.0_f32, 2.0] {
        for offset in [[0.0, 0.0], [37.5, -19.25]] {
            let legacy = run(
                &doc,
                zoom,
                Mode::Legacy(["a".into(), "b".into()].into()),
                offset,
            );
            let rigid = run(&doc, zoom, Mode::Rigid(vec![0, 1]), offset);
            for key in ["element-a", "element-b"] {
                let expected = rect_of(&legacy, key);
                let actual = rect_of(&rigid, key);
                for axis in 0..4 {
                    assert!(
                        (actual[axis] - expected[axis]).abs() < 0.02,
                        "zoom {zoom}, offset {offset:?}, {key}[{axis}]: {actual:?} vs {expected:?}"
                    );
                }
            }
            assert!(
                rigid
                    .elements()
                    .iter()
                    .any(|e| e.key.as_deref() == Some("active-rigid-cache")),
                "non-image rigid group is wrapped in a cached container"
            );
            assert_eq!(
                count_layers(&rigid),
                (1, 1),
                "non-image rigid group elides to one cached layer"
            );
        }
    }

    // 2. Group containing an image: skips caching yet lands at the exact same coordinates.
    let legacy_img = run(
        &doc,
        1.0,
        Mode::Legacy(["a".into(), "img".into()].into()),
        [15.0, 25.0],
    );
    let rigid_img = run(&doc, 1.0, Mode::Rigid(vec![0, 2]), [15.0, 25.0]);
    assert!(
        rigid_img
            .elements()
            .iter()
            .all(|e| e.key.as_deref() != Some("active-rigid-cache")),
        "image group is not cached"
    );
    assert_eq!(count_layers(&rigid_img), (0, 0));
    for key in ["element-a", "element-img"] {
        let expected = rect_of(&legacy_img, key);
        let actual = rect_of(&rigid_img, key);
        for axis in 0..4 {
            assert!(
                (actual[axis] - expected[axis]).abs() < 0.02,
                "{key}[{axis}]: {actual:?} vs {expected:?}"
            );
        }
    }

    // 3. Dependents layer draws only the dependent indices with no drag offset.
    let deps = run(&doc, 1.0, Mode::Dependents(vec![3]), [100.0, 100.0]);
    let dep_keys: Vec<String> = deps.elements().into_iter().filter_map(|e| e.key).collect();
    assert!(dep_keys.iter().any(|k| k == "element-dep"), "{dep_keys:?}");
    assert!(!dep_keys.iter().any(|k| k == "element-a"), "{dep_keys:?}");
    assert!(!dep_keys.iter().any(|k| k == "element-b"), "{dep_keys:?}");
}
