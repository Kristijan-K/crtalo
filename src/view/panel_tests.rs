//! The style panel shows only the groups that apply to the selection or to the active tool.
use crate::app::tests::{rect_at, rt_for, state};
use crate::app::{AppState, Tool};
use crate::view;
use rune::{Env, Runtime};

fn has(rt: &Runtime<AppState>, key: &str) -> bool {
    rt.elements().iter().any(|e| e.key.as_deref() == Some(key))
}

fn rect_of(rt: &Runtime<AppState>, key: &str) -> [f32; 4] {
    rt.elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("{key} is not on screen"))
        .rect
}

fn click(rt: &mut Runtime<AppState>, key: &str) {
    let [x, y, w, h] = rect_of(rt, key);
    rt.pointer_down(x + w / 2.0, y + h / 2.0);
    rt.pointer_up(x + w / 2.0, y + h / 2.0);
    rt.frame(0.02);
}

fn tool_rt(tool: Tool) -> Runtime<AppState> {
    let mut s = state();
    s.tool = tool;
    rt_for(s)
}

#[test]
fn select_tool_with_nothing_selected_shows_no_style_panel() {
    let rt = tool_rt(Tool::Select);
    assert!(!has(&rt, "style-panel"));
}

#[test]
fn pen_tool_shows_brush_width_and_opacity_but_no_fill() {
    let rt = tool_rt(Tool::Pen);
    assert!(has(&rt, "style-section-BRUSH"));
    assert!(has(&rt, "style-section-WIDTH"));
    assert!(has(&rt, "style-section-OPACITY"));
    assert!(!has(&rt, "style-section-FILL"));
    assert!(!has(&rt, "style-section-HAND"));
}

#[test]
fn shape_tool_shows_fill_but_dash_waits_under_more() {
    let mut rt = tool_rt(Tool::Rect);
    assert!(has(&rt, "style-section-FILL"));
    assert!(has(&rt, "style-section-FILL STYLE"));
    assert!(!has(&rt, "style-section-BRUSH"));
    assert!(!has(&rt, "style-section-DASH"));
    click(&mut rt, "style-more");
    assert!(has(&rt, "style-section-DASH"));
    assert!(has(&rt, "style-section-CORNER RADIUS"));
}

#[test]
fn a_selected_rectangle_gets_label_colour_and_no_brush_or_route() {
    let mut s = state();
    s.store.document.elements.push(rect_at("a", 300.0, 300.0));
    s.selected = vec!["a".into()];
    let mut rt = rt_for(s);
    rt.frame(0.02);
    assert!(has(&rt, "style-section-FILL"));
    assert!(has(&rt, "style-section-LABEL COLOUR"));
    assert!(!has(&rt, "style-section-BRUSH"));
    click(&mut rt, "style-more");
    assert!(!has(&rt, "style-section-ROUTE"));
}

#[test]
fn the_panel_never_runs_past_the_bottom_of_a_short_window() {
    let mut s = state();
    s.tool = Tool::Rect;
    let mut rt = Runtime::new(
        s,
        view::view,
        (900.0, 600.0),
        Env {
            system_dark: false,
            scale: 1.0,
        },
    );
    rt.frame(0.0);
    let [_, y, _, h] = rect_of(&rt, "style-panel");
    assert!(
        y + h <= 600.0 - 60.0,
        "panel bottom {} overlaps the controls",
        y + h
    );
}

#[test]
fn the_hex_field_shows_the_current_stroke() {
    let rt = tool_rt(Tool::Pen);
    assert_eq!(
        rt.state.stroke_hex.borrow().text,
        rt.state.defaults.stroke.trim_start_matches('#')
    );
    assert!(has(&rt, "stroke-hex-input"));
}

fn rt_sized(s: AppState, w: f32, h: f32) -> Runtime<AppState> {
    let mut rt = Runtime::new(
        s,
        view::view,
        (w, h),
        Env {
            system_dark: false,
            scale: 1.0,
        },
    );
    rt.frame(0.0);
    rt
}

fn overlaps(a: [f32; 4], b: [f32; 4]) -> bool {
    a[0] < b[0] + b[2] && b[0] < a[0] + a[2] && a[1] < b[1] + b[3] && b[1] < a[1] + a[3]
}

#[test]
fn the_toolbar_never_overlaps_the_title_or_the_ai_box() {
    for (w, h) in [
        (900.0, 600.0),
        (1000.0, 700.0),
        (1280.0, 800.0),
        (1440.0, 900.0),
        (1600.0, 1000.0),
    ] {
        let rt = rt_sized(state(), w, h);
        let toolbar = rect_of(&rt, "chrome-toolbar");
        for other in ["chrome-brand", "chrome-settings"] {
            assert!(
                !overlaps(toolbar, rect_of(&rt, other)),
                "{w}x{h}: toolbar {toolbar:?} overlaps {other}"
            );
        }
    }
}

#[test]
fn a_narrow_toolbar_keeps_the_rare_tools_in_a_more_flyout() {
    let mut rt = rt_sized(state(), 900.0, 600.0);
    assert!(!has(&rt, "tool-image"));
    click(&mut rt, "tool-more");
    assert!(has(&rt, "more-tool-image"));
    click(&mut rt, "more-tool-image");
    assert_eq!(rt.state.tool, Tool::Image);
    assert!(!has(&rt, "more-tools"), "choosing a tool closes the flyout");
}

#[test]
fn insert_diagram_menu_creates_editable_shapes() {
    let mut rt = rt_sized(state(), 900.0, 600.0);
    click(&mut rt, "diagram-menu-trigger");
    assert!(has(&rt, "insert-horizontal-lanes"));
    click(&mut rt, "insert-horizontal-lanes");
    assert_eq!(
        rt.state
            .store
            .document
            .elements
            .iter()
            .filter(|e| e.kind == "lane")
            .count(),
        3
    );
    click(&mut rt, "diagram-menu-trigger");
    click(&mut rt, "insert-database");
    assert!(
        rt.state
            .store
            .document
            .elements
            .iter()
            .any(|e| e.kind == "database")
    );
    click(&mut rt, "diagram-menu-trigger");
    click(&mut rt, "insert-erd");
    assert!(
        rt.state
            .store
            .document
            .elements
            .iter()
            .any(|e| e.table.as_ref().is_some_and(|t| !t.row_ids.is_empty()))
    );
    click(&mut rt, "diagram-menu-trigger");
    click(&mut rt, "insert-timeline");
    assert!(
        rt.state
            .store
            .document
            .elements
            .iter()
            .any(|e| e.kind == "timeline")
    );
    assert!(rt.state.modal == crate::app::Modal::Text);
}

#[test]
fn arrow_end_controls_apply_all_cardinalities_and_real_none() {
    use crate::scene::{Arrowhead, Element};
    let mut s = state();
    let mut arrow = Element::new("arrow", 400.0, 350.0);
    arrow.id = "relation".into();
    arrow.points = vec![[0.0, 0.0], [200.0, 0.0]];
    s.store.document.elements.push(arrow);
    s.selected = vec!["relation".into()];
    s.style_more = true;
    let mut rt = rt_sized(s, 1440.0, 1800.0);
    for (name, value) in [
        ("0..1", Arrowhead::ZeroOrOne),
        ("1", Arrowhead::ExactlyOne),
        ("0..*", Arrowhead::ZeroOrMany),
        ("1..*", Arrowhead::OneOrMany),
    ] {
        click(&mut rt, &format!("arrow-start-cardinality-{name}"));
        assert_eq!(
            rt.state.store.document.elements[0].style.arrow_start,
            Some(value)
        );
        click(&mut rt, &format!("arrow-end-cardinality-{name}"));
        assert_eq!(
            rt.state.store.document.elements[0].style.arrow_end,
            Some(value)
        );
    }
    click(&mut rt, "arrow-end-choice-None");
    assert_eq!(
        rt.state.store.document.elements[0].style.arrow_end,
        Some(Arrowhead::None)
    );
}

#[test]
fn a_wide_toolbar_shows_every_tool() {
    let rt = rt_sized(state(), 1440.0, 900.0);
    assert!(has(&rt, "tool-image"));
    assert!(!has(&rt, "tool-more"));
}

#[test]
fn clicking_the_zoom_level_resets_it_to_one_hundred_percent() {
    let mut s = state();
    let mut doc = crate::scene::Document::default();
    doc.viewport.zoom = 2.5;
    s.store = crate::scene::Store::new(doc).unwrap();
    let mut rt = rt_sized(s, 1200.0, 800.0);
    assert!(has(&rt, "zoom-level"));
    click(&mut rt, "zoom-level");
    assert!((rt.state.store.document.viewport.zoom - 1.0).abs() < 1e-4);
}

#[test]
fn the_bottom_left_bar_stays_clear_of_the_style_panel() {
    let mut s = state();
    s.tool = Tool::Rect;
    let mut rt = rt_sized(s, 900.0, 600.0);
    rt.frame(0.02);
    let style = rect_of(&rt, "style-panel");
    let bar = rect_of(&rt, "chrome-navigation");
    assert!(
        !overlaps(style, bar),
        "style panel {style:?} covers the zoom bar {bar:?}"
    );
    assert!(rect_of(&rt, "zoom-level")[1] > 0.0);
}

#[test]
fn clicking_a_layer_row_selects_that_element_and_its_toggles_work() {
    let mut s = state();
    s.store.document.elements.push(rect_at("a", 300.0, 300.0));
    s.store.document.elements.push(rect_at("b", 500.0, 300.0));
    s.layers_panel = true;
    let mut rt = rt_sized(s, 1200.0, 800.0);
    assert!(has(&rt, "layer-row-a") && has(&rt, "layer-row-b"));
    // The name, not the row's centre: the centre of a row is its "bring forward" arrow.
    click(&mut rt, "layer-name-a");
    assert_eq!(rt.state.selected, vec!["a".to_string()]);
    click(&mut rt, "layer-lock-b");
    let locked = |id: &str| {
        rt.state
            .store
            .document
            .elements
            .iter()
            .find(|e| e.id == id)
            .unwrap()
            .locked
    };
    assert!(
        locked("b") && !locked("a"),
        "the lock toggle locks its own row"
    );
    click(&mut rt, "layer-hide-b");
    let hidden = rt
        .state
        .store
        .document
        .elements
        .iter()
        .find(|e| e.id == "b")
        .unwrap()
        .hidden;
    assert!(hidden, "the hide toggle hides its own row");
}
