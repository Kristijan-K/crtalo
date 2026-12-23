//! The style panel shows only the groups that apply to the selection or to the active tool.
use crate::app::tests::{rect_at, rt_for, state};
use crate::app::{AppState, Modal, Tool};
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

#[test]
fn a_selected_timeline_opens_the_structured_editor_and_adds_a_lane() {
    let mut s = state();
    let mut timeline = crate::scene::Element::new("timeline", 100.0, 100.0);
    timeline.id = "tl".into();
    timeline.timeline = Some(crate::scene::TimelineData {
        text: "timeline\nlane home Home\ntrack ana #e03131 Ana\n1990 start ana home Born\n".into(),
        until: None,
    });
    s.store.document.elements.push(timeline);
    s.selected = vec!["tl".into()];
    let mut rt = rt_sized(s, 1400.0, 1600.0);
    assert!(has(&rt, "timeline-bar"));
    click(&mut rt, "timeline-edit");
    assert!(has(&rt, "timeline-editor"));
    assert!(has(&rt, "timeline-lane-id"));
    assert!(has(&rt, "timeline-track-id"));
    assert!(has(&rt, "timeline-event-statement"));

    rt.state.timeline_edit.lane_id = rune::TextEdit::new("club");
    rt.state.timeline_edit.lane_label = rune::TextEdit::new("Club");
    click(&mut rt, "timeline-lane-save");
    let source = rt
        .state
        .store
        .document
        .elements
        .iter()
        .find(|e| e.id == "tl")
        .and_then(|e| e.timeline.as_ref())
        .unwrap()
        .text
        .clone();
    assert!(source.contains("lane club Club"), "{source}");
    click(&mut rt, "timeline-close");
    assert_eq!(rt.state.modal, crate::app::Modal::None);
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
fn the_timeline_editor_fits_a_short_window() {
    let mut s = state();
    let mut timeline = crate::scene::Element::new("timeline", 100.0, 100.0);
    timeline.id = "tl".into();
    timeline.timeline = Some(crate::scene::TimelineData {
        text: "timeline\nlane home Home\ntrack ana Ana\n1990 start ana home Born\n".into(),
        until: None,
    });
    s.store.document.elements.push(timeline);
    s.selected = vec!["tl".into()];
    s.open_timeline_edit();
    let rt = rt_sized(s, 500.0, 350.0);
    let [x, y, w, h] = rect_of(&rt, "timeline-editor");
    assert!(
        x >= 0.0 && y >= 0.0 && x + w <= 500.0 && y + h <= 350.0,
        "{x} {y} {w} {h}"
    );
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
    rt.on_key = Some(crate::app::on_key);
    rt.frame(0.0);
    rt
}

fn overlaps(a: [f32; 4], b: [f32; 4]) -> bool {
    a[0] < b[0] + b[2] && b[0] < a[0] + a[2] && a[1] < b[1] + b[3] && b[1] < a[1] + a[3]
}

#[test]
fn the_image_drawer_reserves_canvas_space_and_keeps_its_controls_clear() {
    for (w, h) in [(420., 350.), (900., 600.), (1200., 800.), (1600., 1000.)] {
        let mut s = state();
        s.images_open = false;
        let mut rt = rt_sized(s, w, h);
        let brand = rect_of(&rt, "chrome-brand");
        for key in [
            "images-toggle",
            "file-menu-trigger",
            "image-pill-1",
            "image-open",
        ] {
            assert!(
                inside(rect_of(&rt, key), brand),
                "{w}: {key} outside {brand:?}"
            );
        }
        click(&mut rt, "images-toggle");
        let drawer = rect_of(&rt, "images-panel");
        assert!(!overlaps(
            rect_of(&rt, "image-close-1"),
            rect_of(&rt, "image-open-footer")
        ));
        if w == 420. {
            rt.update(|s, _| s.minimap_visible = Some(true));
            rt.frame(0.01);
            assert!(!rt.state.minimap_is_shown(h));
        }
        assert!(inside(drawer, [0., 0., w, h]));
        for key in ["chrome-brand", "chrome-toolbar", "chrome-navigation"] {
            assert!(
                !overlaps(drawer, rect_of(&rt, key)),
                "{w}: drawer overlaps {key}"
            );
        }
        for key in ["image-row-1", "image-close-1", "image-open-footer"] {
            assert!(
                inside(rect_of(&rt, key), drawer),
                "{w}: {key} outside {drawer:?}"
            );
        }
        let [l, t, r, b] = rt.state.unobstructed_canvas_rect();
        assert!(!overlaps(drawer, [l, t, r - l, b - t]));
        let zoom = rt.state.store.document.viewport.zoom;
        rt.wheel(drawer[0] + 30., drawer[1] + 24., 120.);
        rt.frame(0.05);
        assert_eq!(rt.state.store.document.viewport.zoom, zoom);
        click(&mut rt, "images-collapse");
        assert!(!has(&rt, "images-panel"));
    }
}

#[test]
fn the_style_panel_moves_beside_open_images() {
    let mut s = state();
    s.images_open = true;
    s.tool = Tool::Pen;
    let rt = rt_sized(s, 1200., 800.);
    assert!(!overlaps(
        rect_of(&rt, "images-panel"),
        rect_of(&rt, "style-panel")
    ));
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
fn ai_help_and_settings_share_one_top_right_pill() {
    for (w, h) in [
        (900.0, 600.0),
        (1200.0, 800.0),
        (1280.0, 800.0),
        (1600.0, 1000.0),
    ] {
        let mut s = state();
        // Verify a long document title truncates inside chrome-brand and never overlaps the toolbar.
        s.store.document.meta.title = "Digger Doodles — App Design Tour".into();
        let rt = rt_sized(s, w, h);
        let brand = rect_of(&rt, "chrome-brand");
        let toolbar = rect_of(&rt, "chrome-toolbar");
        let settings = rect_of(&rt, "chrome-settings");
        for key in ["open-ai", "help", "settings"] {
            assert!(
                inside(rect_of(&rt, key), settings),
                "{w}x{h}: {key} is not in the top-right pill {settings:?}"
            );
        }
        assert_eq!(
            has(&rt, "open-automation"),
            crate::app::automation::SHOW_AUTOMATION_UI,
            "{w}x{h}: the Scripts pill entry must match SHOW_AUTOMATION_UI"
        );
        assert!(
            !has(&rt, "chrome-assist"),
            "{w}x{h}: old bottom-right chrome-assist cluster should be merged into chrome-settings"
        );
        assert!(
            inside(settings, [0.0, 0.0, w, h]) && settings[1] < h / 2.0 && settings[0] > w / 2.0,
            "{w}x{h}: top-right pill {settings:?} is not in the top-right corner"
        );
        assert!(
            !overlaps(brand, toolbar),
            "{w}x{h}: brand {brand:?} overlaps toolbar {toolbar:?}"
        );
        assert!(
            !overlaps(toolbar, settings),
            "{w}x{h}: toolbar {toolbar:?} overlaps top-right pill {settings:?}"
        );
        if w >= 1200.0 {
            assert!(
                has(&rt, "tool-stamps"),
                "{w}x{h}: toolbar should stay in Wide mode so tool-stamps sits on the bar"
            );
        }
        // Empty document hides the minimap, so status tucks into the bottom-right corner.
        let status = rect_of(&rt, "status");
        assert!(
            inside(status, [0.0, 0.0, w, h]) && status[1] > h / 2.0,
            "{w}x{h}: status pill {status:?} is not at bottom-right"
        );
        assert!(
            (w - (status[0] + status[2]) - 20.0).abs() < 2.0,
            "{w}x{h}: status pill right edge should be 20 pt from window edge when minimap is hidden: {status:?}"
        );
    }
}

#[test]
fn a_narrow_toolbar_keeps_the_rare_tools_in_a_more_flyout() {
    let mut rt = rt_sized(state(), 900.0, 600.0);
    assert!(!has(&rt, "tool-laser"));
    click(&mut rt, "tool-more");
    assert!(has(&rt, "more-tool-laser"));
    click(&mut rt, "more-tool-laser");
    assert!(
        !has(&rt, "more-tools"),
        "choosing the tool closes the flyout"
    );
    assert_eq!(rt.state.tool, Tool::Laser);
}

#[test]
fn the_more_flyout_lists_tools_only_and_leaves_insert_actions_to_insert() {
    let mut rt = rt_sized(state(), 900.0, 600.0);
    click(&mut rt, "tool-more");
    for key in ["more-tool-image", "more-tool-code", "more-tool-ui"] {
        assert!(!has(&rt, key), "{key} is duplicated from the Insert menu");
    }
    for key in [
        "more-tool-stamps",
        "more-tool-laser",
        "more-tool-eyedropper",
        "more-tool-region",
        "more-tool-scene",
    ] {
        assert!(has(&rt, key), "{key} is still a tool");
    }
}

#[test]
fn the_insert_menu_imports_an_image() {
    let dir = std::env::temp_dir().join(format!(
        "crtalo-insert-image-{}",
        uuid::Uuid::new_v4().simple()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let picture = dir.join("picture.png");
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(8, 8)
        .write_to(&mut bytes, image::ImageFormat::Png)
        .unwrap();
    std::fs::write(&picture, bytes.into_inner()).unwrap();

    let mut rt = rt_sized(state(), 900.0, 600.0);
    click(&mut rt, "diagram-menu-trigger");
    click(&mut rt, "insert-image");
    assert!(
        !has(&rt, "diagram-menu"),
        "choosing the item closes the Insert menu"
    );
    let (kind, options) = rt.file_dialog().expect("Image asks for a file");
    assert_eq!(kind, rune::FileDialogKind::Open);
    assert_eq!(options.filters[0].0, "Images");
    rt.resolve_file_dialog(Some(picture)).unwrap();
    rt.frame(0.02);
    assert_eq!(rt.state.tool, Tool::Select);
    assert!(
        rt.state
            .store
            .document
            .elements
            .iter()
            .any(|e| e.kind == "image"),
        "the chosen picture is placed"
    );
    drop(rt);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_narrow_flyout_selects_laser_and_eyedropper_as_its_shortcuts_say() {
    let mut rt = rt_sized(state(), 900.0, 600.0);
    click(&mut rt, "tool-more");
    click(&mut rt, "more-tool-laser");
    assert_eq!(rt.state.tool, Tool::Laser);
    click(&mut rt, "tool-more");
    click(&mut rt, "more-tool-eyedropper");
    assert_eq!(rt.state.tool, Tool::Eyedropper);
}

#[test]
fn toolbar_shape_buttons_select_their_tool_without_inserting() {
    let mut rt = rt_sized(state(), 1440.0, 900.0);
    for (key, tool) in [
        ("tool-rect", Tool::Rect),
        ("tool-ellipse", Tool::Ellipse),
        ("tool-diamond", Tool::Diamond),
        ("tool-triangle", Tool::Triangle),
        ("tool-line", Tool::Line),
        ("tool-sticky", Tool::Sticky),
        ("tool-frame", Tool::Frame),
    ] {
        click(&mut rt, key);
        assert_eq!(rt.state.tool, tool, "{key} selects its tool");
        assert!(
            rt.state.store.document.elements.is_empty(),
            "{key} only selects the tool; it inserts nothing"
        );
    }
}

#[test]
fn a_click_with_the_rectangle_tool_places_a_rect_centred_on_the_point() {
    let mut rt = rt_sized(state(), 1440.0, 900.0);
    click(&mut rt, "tool-rect");
    assert_eq!(rt.state.tool, Tool::Rect);
    rt.pointer_down(500.0, 400.0);
    rt.pointer_up(500.0, 400.0);
    rt.frame(0.02);
    let e = rt
        .state
        .store
        .document
        .elements
        .last()
        .expect("the click places a rectangle");
    assert_eq!(e.kind, "rect");
    assert!(
        (e.x + e.w / 2.0 - 500.0).abs() < 0.01,
        "{:?}",
        e.x + e.w / 2.0
    );
    assert!(
        (e.y + e.h / 2.0 - 400.0).abs() < 0.01,
        "{:?}",
        e.y + e.h / 2.0
    );
    assert_eq!(rt.state.tool, Tool::Select);
}

#[test]
fn a_drag_with_the_rectangle_tool_places_a_rect_of_that_size() {
    let mut rt = rt_sized(state(), 1440.0, 900.0);
    click(&mut rt, "tool-rect");
    drag(&mut rt, [400.0, 300.0], [560.0, 410.0]);
    let e = rt
        .state
        .store
        .document
        .elements
        .last()
        .expect("the drag places a rectangle");
    assert_eq!(e.kind, "rect");
    assert!((e.x - 400.0).abs() < 0.01, "{:?}", e.x);
    assert!((e.y - 300.0).abs() < 0.01, "{:?}", e.y);
    assert!((e.w - 160.0).abs() < 0.01, "{:?}", e.w);
    assert!((e.h - 110.0).abs() < 0.01, "{:?}", e.h);
}

#[test]
fn insert_menu_labels_are_consistent_and_have_no_trailing_ellipsis() {
    let mut rt = rt_sized(state(), 1440.0, 900.0);
    click(&mut rt, "diagram-menu-trigger");
    let menu = rect_of(&rt, "diagram-menu");
    for (key, label) in [
        ("insert-horizontal-lanes", "Horizontal swimlanes"),
        ("insert-vertical-lanes", "Vertical swimlanes"),
        ("insert-database", "Database cylinder"),
        ("insert-erd", "ERD table"),
        ("insert-table", "Table"),
        ("insert-timeline", "Timeline"),
        ("insert-chart", "Chart"),
        ("insert-markdown", "Markdown note"),
        ("insert-code", "Code card"),
        ("insert-image", "Image"),
        ("insert-components", "My components"),
    ] {
        let item = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("{key} is not in the Insert menu"));
        assert_eq!(item.label.as_deref(), Some(label), "{key} accessible label");
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.text.as_deref() == Some(label)),
            "{key} shows {label:?}"
        );
    }
    for e in rt.elements() {
        if !inside(e.rect, menu) || e.key.as_deref() == Some("insert-shapes") {
            continue;
        }
        for text in [e.label.as_deref(), e.text.as_deref()]
            .into_iter()
            .flatten()
        {
            if text == "Browse Elements & Shapes…" {
                continue;
            }
            assert!(!text.contains('…'), "Insert menu still shows {text:?}");
        }
    }
}

#[test]
fn the_insert_menu_shows_the_hotkey_of_every_action_that_has_one() {
    let mut rt = rt_sized(state(), 1440.0, 900.0);
    click(&mut rt, "diagram-menu-trigger");
    for (key, shortcut) in [
        ("insert-horizontal-lanes", "Alt+H"),
        ("insert-vertical-lanes", "Alt+V"),
        ("insert-database", "Shift+D"),
        ("insert-erd", "Shift+E"),
        ("insert-table", "Shift+T"),
        ("insert-timeline", "Alt+T"),
        ("insert-chart", "Alt+C"),
        ("insert-markdown", "Shift+M"),
        ("insert-code", "Backtick"),
        ("insert-image", "I"),
    ] {
        let item = rect_of(&rt, key);
        let expected = crate::shortcut_text::shortcut_label(shortcut);
        let hint = rt
            .elements()
            .into_iter()
            .find(|e| e.text.as_deref() == Some(expected.as_ref()) && inside(e.rect, item))
            .unwrap_or_else(|| panic!("{key} shows its hotkey {expected:?}"));
        let gap = item[0] + item[2] - (hint.rect[0] + hint.rect[2]);
        assert!(
            (10.0..=20.0).contains(&gap),
            "{key} hotkey sits at the right edge, {gap} px from it: {:?} in {item:?}",
            hint.rect
        );
    }
}

#[test]
fn insert_diagram_menu_creates_editable_shapes() {
    let mut rt = rt_sized(state(), 900.0, 600.0);
    click(&mut rt, "diagram-menu-trigger");
    assert!(has(&rt, "insert-horizontal-lanes"));
    click(&mut rt, "insert-horizontal-lanes");
    assert_eq!(rt.state.insert_options.as_ref().unwrap().primary.text, "3");
    click(&mut rt, "insert-options-confirm");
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
    click(&mut rt, "insert-options-confirm");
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
    click(&mut rt, "insert-options-confirm");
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
fn structured_insert_counts_are_editable_and_the_result_is_one_undo_step() {
    use crate::app::InsertKind;
    use crate::scene::LaneOrientation;
    let mut s = state();
    s.cursor = Some([500.0, 350.0]);
    s.configure_insert(InsertKind::Lanes(LaneOrientation::Horizontal));
    let mut rt = rt_sized(s, 900.0, 600.0);
    click(&mut rt, "insert-count-primary-more");
    click(&mut rt, "insert-count-primary-more");
    click(&mut rt, "insert-options-confirm");
    let lanes = &rt.state.store.document.elements;
    assert_eq!(lanes.len(), 5);
    assert_eq!(rt.state.selected.len(), 5);
    assert_eq!(lanes[0].label.as_deref(), Some("Lane 1"));
    assert_eq!(lanes[4].label.as_deref(), Some("Lane 5"));
    assert!(((lanes[0].y + lanes[4].y + lanes[4].h) / 2.0 - 350.0).abs() < 0.01);
    assert!(rt.state.store.undo());
    assert!(rt.state.store.document.elements.is_empty());

    rt.state
        .configure_insert(InsertKind::Lanes(LaneOrientation::Vertical));
    rt.state.insert_options.as_mut().unwrap().primary = rune::TextEdit::new("2");
    rt.state.confirm_insert_options();
    let lanes = &rt.state.store.document.elements;
    assert_eq!(lanes.len(), 2);
    assert!(((lanes[0].x + lanes[1].x + lanes[1].w) / 2.0 - 500.0).abs() < 0.01);
    assert_eq!(lanes[1].x - lanes[0].x, 200.0);
}

#[test]
fn invalid_insert_counts_and_cancel_never_change_the_document() {
    use crate::app::InsertKind;
    use crate::scene::LaneOrientation;
    let mut s = state();
    s.configure_insert(InsertKind::Lanes(LaneOrientation::Horizontal));
    let mut rt = rt_sized(s, 900.0, 600.0);
    for invalid in ["0", "51", "-1", "abc", ""] {
        rt.state.insert_options.as_mut().unwrap().primary = rune::TextEdit::new(invalid);
        click(&mut rt, "insert-options-confirm");
        assert_eq!(rt.state.modal, Modal::InsertOptions);
        assert!(rt.state.insert_options.as_ref().unwrap().error.is_some());
        assert!(rt.state.store.document.elements.is_empty());
    }
    click(&mut rt, "insert-options-cancel");
    assert_eq!(rt.state.modal, Modal::None);
    assert!(rt.state.insert_options.is_none());
    assert!(rt.state.store.document.elements.is_empty());
}

#[test]
fn a_count_can_be_typed_and_submitted_with_enter() {
    use crate::app::InsertKind;
    use crate::scene::LaneOrientation;
    let mut s = state();
    s.configure_insert(InsertKind::Lanes(LaneOrientation::Horizontal));
    let mut rt = rt_sized(s, 900.0, 600.0);
    click(&mut rt, "insert-count-primary");
    rt.key(rune::KeyEvent {
        key: rune::Key::Command('a'),
        mods: rune::Mods {
            cmd: true,
            ..Default::default()
        },
    });
    rt.key(key(rune::Key::Text("7".into())));
    rt.frame(0.02);
    assert_eq!(rt.state.insert_options.as_ref().unwrap().primary.text, "7");
    rt.key(key(rune::Key::Enter));
    rt.frame(0.02);
    assert_eq!(rt.state.store.document.elements.len(), 7);
    assert_eq!(rt.state.modal, Modal::None);
}

#[test]
fn small_window_menus_scroll_to_every_item() {
    let mut rt = rt_sized(state(), 420.0, 350.0);
    click(&mut rt, "diagram-menu-trigger");
    let [x, y, w, h] = rect_of(&rt, "diagram-menu-scroll");
    rt.wheel(x + w / 2.0, y + h / 2.0, -1000.0);
    rt.frame(0.1);
    rt.frame(0.1);
    assert!(inside(
        rect_of(&rt, "insert-components"),
        rect_of(&rt, "diagram-menu")
    ));
    click(&mut rt, "insert-components");
    assert_eq!(rt.state.popover, Some(crate::app::Popover::Components));
    click(&mut rt, "components-close");

    click(&mut rt, "tool-more");
    let [x, y, w, h] = rect_of(&rt, "more-tools-scroll");
    rt.wheel(x + w / 2.0, y + h / 2.0, -1500.0);
    rt.frame(0.1);
    rt.frame(0.1);
    assert!(inside(
        rect_of(&rt, "more-tool-scene"),
        rect_of(&rt, "more-tools")
    ));
    click(&mut rt, "more-tool-scene");
    assert_eq!(rt.state.tool, Tool::Scene);
}

#[test]
fn navigating_insert_preserves_the_last_canvas_pointer_position() {
    let mut rt = rt_sized(state(), 900.0, 600.0);
    rt.pointer_move(500.0, 400.0);
    rt.frame(0.02);
    assert_eq!(rt.state.cursor, Some([500.0, 400.0]), "canvas move");
    click(&mut rt, "diagram-menu-trigger");
    assert_eq!(rt.state.cursor, Some([500.0, 400.0]), "opening menu");
    let [x, y, w, h] = rect_of(&rt, "insert-horizontal-lanes");
    rt.pointer_move(x + w / 2.0, y + h / 2.0);
    assert_eq!(rt.state.cursor, Some([500.0, 400.0]), "moving over menu");
    click(&mut rt, "insert-horizontal-lanes");
    assert_eq!(rt.state.cursor, Some([500.0, 400.0]), "choosing menu item");
    click(&mut rt, "insert-options-confirm");
    let lanes = &rt.state.store.document.elements;
    assert_eq!(lanes.len(), 3);
    assert!((lanes[1].x + lanes[1].w / 2.0 - 500.0).abs() < 0.01);
    assert!((lanes[1].y + lanes[1].h / 2.0 - 400.0).abs() < 0.01);
}

#[test]
fn tables_erd_and_timeline_use_the_requested_starting_counts() {
    use crate::app::InsertKind;
    let mut s = state();
    s.configure_insert(InsertKind::Table);
    s.insert_options.as_mut().unwrap().primary = rune::TextEdit::new("6");
    s.insert_options.as_mut().unwrap().secondary = rune::TextEdit::new("5");
    s.confirm_insert_options();
    let table = s
        .store
        .document
        .elements
        .last()
        .unwrap()
        .table
        .as_ref()
        .unwrap();
    assert_eq!(table.rows.len(), 6);
    assert!(table.rows.iter().all(|row| row.len() == 5));
    assert_eq!(table.rows[0][0], "Column 1");
    assert!(table.row_ids.is_empty());
    assert!(s.store.undo());

    s.configure_insert(InsertKind::Erd);
    s.insert_options.as_mut().unwrap().primary = rune::TextEdit::new("5");
    s.confirm_insert_options();
    let table = s
        .store
        .document
        .elements
        .last()
        .unwrap()
        .table
        .as_ref()
        .unwrap();
    assert_eq!(table.rows.len(), 6); // title plus five fields
    assert_eq!(table.row_ids.len(), 6);
    assert_eq!(table.rows[5][0], "field_5");
    assert!(s.store.undo());

    s.configure_insert(InsertKind::Timeline);
    s.insert_options.as_mut().unwrap().primary = rune::TextEdit::new("4");
    s.insert_options.as_mut().unwrap().secondary = rune::TextEdit::new("3");
    s.confirm_insert_options();
    assert_eq!(s.modal, Modal::Text);
    let timeline = crate::timeline::parse(&s.edit.text).unwrap();
    assert_eq!((timeline.lanes.len(), timeline.tracks.len()), (4, 3));
}

#[test]
fn insert_and_component_picker_fit_and_remain_separate_from_file() {
    for (w, h) in [
        (420.0, 350.0),
        (700.0, 500.0),
        (900.0, 600.0),
        (1440.0, 900.0),
    ] {
        let mut rt = rt_sized(state(), w, h);
        let toolbar = rect_of(&rt, "chrome-toolbar");
        let insert = rect_of(&rt, "diagram-menu-trigger");
        assert!(
            inside(insert, toolbar),
            "Insert {insert:?} not in {toolbar:?}"
        );
        assert!(inside(toolbar, [0.0, 0.0, w, h]), "toolbar {toolbar:?}");
        for other in ["chrome-brand", "chrome-settings"] {
            assert!(
                !overlaps(toolbar, rect_of(&rt, other)),
                "{w}x{h}: {toolbar:?} overlaps {other}"
            );
        }
        click(&mut rt, "diagram-menu-trigger");
        let menu = rect_of(&rt, "diagram-menu");
        assert!(inside(menu, [0.0, 0.0, w, h]), "menu {menu:?}");
        assert!(!has(&rt, "file-menu"));
        if h >= 600.0 {
            click(&mut rt, "insert-shapes");
            assert_eq!(rt.state.popover, Some(crate::app::Popover::Shapes));
            click(&mut rt, "shapes-close");
        }
        let mut s = state();
        s.modal = Modal::Picker;
        rt = rt_sized(s, w, h);
        let picker = rect_of(&rt, "ui-picker");
        assert!(inside(picker, [0.0, 0.0, w, h]), "picker {picker:?}");
        assert!(inside(rect_of(&rt, "ui-picker-cancel"), picker));
        assert!(!overlaps(
            rect_of(&rt, "ui-button"),
            rect_of(&rt, "ui-input")
        ));
        click(&mut rt, "ui-modal");
        assert_eq!(rt.state.modal, Modal::None);
        assert!(
            rt.state
                .store
                .document
                .elements
                .iter()
                .any(|e| e.kind == "ui_modal")
        );
    }
}

fn markdown_state(text: &str) -> (AppState, String) {
    let mut s = state();
    let mut card = crate::scene::Element::new("markdown", 400.0, 300.0);
    card.markdown.as_mut().unwrap().text = text.into();
    let id = card.id.clone();
    s.store.document.elements.push(card);
    s.selected = vec![id.clone()];
    (s, id)
}

#[test]
fn a_selected_markdown_card_has_a_visible_edit_button_that_opens_its_source() {
    let (s, id) = markdown_state("# Old");
    let mut rt = rt_for(s);
    assert!(has(&rt, "style-edit-source"), "the Edit button is visible");
    click(&mut rt, "style-edit-source");
    assert!(matches!(rt.state.modal, Modal::Text));
    assert_eq!(rt.state.edit_id.as_deref(), Some(id.as_str()));
    assert_eq!(rt.state.edit.text, "# Old");
}

#[test]
fn a_selected_erd_table_has_a_visible_edit_button_that_opens_its_fields() {
    let mut s = state();
    s.insert_erd();
    let id = s.selected[0].clone();
    let source = crate::architecture::editor_text(&s.store.document.elements[0]).unwrap();
    let mut rt = rt_for(s);
    assert!(has(&rt, "style-edit-source"));
    click(&mut rt, "style-edit-source");
    assert!(matches!(rt.state.modal, Modal::Text));
    assert_eq!(rt.state.edit_id.as_deref(), Some(id.as_str()));
    assert_eq!(rt.state.edit.text, source);
}

#[test]
fn a_selected_timeline_has_a_visible_edit_button_that_opens_its_source() {
    let mut s = state();
    s.insert_timeline();
    let id = s.selected[0].clone();
    s.finish_text(true);
    let mut rt = rt_for(s);
    assert!(has(&rt, "style-edit-source"));
    click(&mut rt, "style-edit-source");
    assert!(matches!(rt.state.modal, Modal::Text));
    assert_eq!(rt.state.edit_id.as_deref(), Some(id.as_str()));
    assert_eq!(rt.state.edit.text, crate::timeline::EXAMPLE);
}

#[test]
fn a_plain_rectangle_has_no_source_edit_affordance() {
    let mut s = state();
    s.store.document.elements.push(rect_at("box", 300.0, 300.0));
    s.selected = vec!["box".into()];
    let rt = rt_for(s);
    assert!(!has(&rt, "style-edit-source"));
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
fn a_wide_toolbar_shows_the_rare_tools_inline() {
    let rt = rt_sized(state(), 1440.0, 900.0);
    for key in [
        "tool-stamps",
        "tool-laser",
        "tool-eyedropper",
        "tool-region",
        "tool-scene",
    ] {
        assert!(has(&rt, key), "{key} is on the wide toolbar");
    }
    assert!(!has(&rt, "tool-more"));
    assert!(
        !has(&rt, "tool-image"),
        "Image lives in the Insert menu only"
    );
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

fn small_box(id: &str, x: f32, y: f32) -> crate::scene::Element {
    let mut e = rect_at(id, x, y);
    e.w = 96.0;
    e.h = 48.0;
    e
}

fn drag(rt: &mut Runtime<AppState>, from: [f32; 2], to: [f32; 2]) {
    rt.pointer_down(from[0], from[1]);
    rt.pointer_move((from[0] + to[0]) / 2.0, (from[1] + to[1]) / 2.0);
    rt.pointer_move(to[0], to[1]);
    rt.pointer_up(to[0], to[1]);
    rt.frame(0.02);
}

/// Two untidy boxes on the left, two in a clean row far to the right.
fn two_clusters() -> AppState {
    let mut s = state();
    s.store.document.elements.push(small_box("a", 213.0, 301.0));
    s.store.document.elements.push(small_box("b", 389.0, 313.0));
    s.store.document.elements.push(small_box("c", 800.0, 300.0));
    s.store.document.elements.push(small_box("d", 960.0, 300.0));
    s
}

#[test]
fn the_region_tool_is_on_the_toolbar_and_marks_a_region_that_tidy_alone_changes() {
    let mut rt = rt_sized(two_clusters(), 1440.0, 900.0);
    assert!(
        has(&rt, "tool-region"),
        "the Region tool has a toolbar button"
    );
    assert!(!has(&rt, "region-bar"), "nothing is marked yet");
    click(&mut rt, "tool-region");
    assert_eq!(rt.state.tool, Tool::Region);

    // Drag a rectangle around the two untidy boxes only.
    drag(&mut rt, [180.0, 270.0], [520.0, 400.0]);
    assert_eq!(rt.state.tool, Tool::Select, "the tool returns to Select");
    assert!(rt.state.region.is_some());
    let mut inside = rt.state.region_ids();
    inside.sort();
    assert_eq!(inside, ["a", "b"]);
    assert_eq!(
        rt.state.selected,
        ["a", "b"],
        "the region selects what it holds"
    );
    assert!(has(&rt, "region-overlay"));
    assert!(has(&rt, "region-bar"));
    assert!(has(&rt, "region-ai") && has(&rt, "region-tidy") && has(&rt, "region-clear"));

    let before = rt.state.store.document.clone();
    click(&mut rt, "region-tidy");
    let after = &rt.state.store.document;
    let find = |d: &crate::scene::Document, id: &str| {
        d.elements.iter().find(|e| e.id == id).unwrap().clone()
    };
    for id in ["c", "d"] {
        assert_eq!(
            find(after, id),
            find(&before, id),
            "{id} is outside the region"
        );
    }
    let (a, b) = (find(after, "a"), find(after, "b"));
    assert_eq!(
        a.y + a.h / 2.0,
        b.y + b.h / 2.0,
        "the two inside are now level"
    );
    assert_ne!(find(&before, "a").y, find(&before, "b").y);
    assert!(rt.state.status.starts_with("Tidied"), "{}", rt.state.status);

    // One undo puts everything back.
    assert!(rt.state.store.can_undo());
    rt.state.undo(false);
    assert_eq!(rt.state.store.document, before, "tidy is one undo step");
}

#[test]
fn a_click_escape_or_the_cross_clears_the_region() {
    let mut rt = rt_sized(two_clusters(), 1440.0, 900.0);
    for how in 0..3 {
        click(&mut rt, "tool-region");
        drag(&mut rt, [180.0, 270.0], [520.0, 400.0]);
        assert!(rt.state.region.is_some(), "way {how}: marked");
        match how {
            0 => click(&mut rt, "region-clear"),
            1 => {
                rt.key(rune::KeyEvent {
                    key: rune::Key::Escape,
                    mods: rune::Mods::default(),
                });
                rt.frame(0.02);
            }
            _ => {
                click(&mut rt, "tool-region");
                rt.pointer_down(700.0, 600.0);
                rt.pointer_up(700.0, 600.0);
                rt.frame(0.02);
            }
        }
        assert!(rt.state.region.is_none(), "way {how}: cleared");
        assert!(!has(&rt, "region-bar") && !has(&rt, "region-overlay"));
    }
}

#[test]
fn z_selects_the_region_tool_and_ask_ai_opens_the_panel_scoped_to_it() {
    let mut rt = rt_sized(two_clusters(), 1440.0, 900.0);
    rt.key(rune::KeyEvent {
        key: rune::Key::Text("z".into()),
        mods: rune::Mods::default(),
    });
    rt.frame(0.02);
    assert_eq!(rt.state.tool, Tool::Region);
    drag(&mut rt, [180.0, 270.0], [520.0, 400.0]);
    click(&mut rt, "region-ai");
    assert!(rt.state.ai_panel.open);
    assert_eq!(rt.state.scope_name().as_deref(), Some("Region · 2 objects"));
    // The request carries the region and only its elements.
    let request = rt
        .state
        .request_for_test(crate::ai::Mode::Tidy, "tidy".into());
    assert_eq!(request.selection.len(), 2);
    let region = request.region.expect("a region");
    assert!(region[0] <= 213.0 && region[2] >= 485.0, "{region:?}");
    assert!(region[2] < 800.0, "stops before the other cluster");
}

#[test]
fn a_narrow_toolbar_offers_region_in_the_more_flyout() {
    let mut rt = rt_sized(state(), 900.0, 600.0);
    click(&mut rt, "tool-more");
    click(&mut rt, "more-tool-region");
    assert_eq!(rt.state.tool, Tool::Region);
}

#[test]
fn the_replay_bar_opens_the_export_dialog_without_claiming_screen_recording() {
    let mut rt = rt_sized(two_clusters(), 1440.0, 900.0);
    rt.state.open_replay();
    rt.frame(0.02);
    assert!(has(&rt, "replay-bar"));
    assert!(has(&rt, "replay-export"));
    assert!(has(&rt, "replay-pencil"));
    assert!(!has(&rt, "replay-ui"), "there is no UI-recording toggle");
    // The bar's controls stay inside the window.
    let [x, _, w, _] = rect_of(&rt, "replay-bar");
    assert!(x >= 0.0 && x + w <= 1440.0);
    let [bx, _, bw, _] = rect_of(&rt, "replay-close");
    assert!(bx + bw <= x + w, "Close stays inside the bar");
    click(&mut rt, "replay-export");
    assert_eq!(rt.state.modal, crate::app::Modal::Export);
    assert!(rt.state.export.from_replay);
    assert_eq!(rt.state.export.format, crate::app::ExportFormat::Mp4);
    assert!(has(&rt, "export-dialog"));
    assert!(has(&rt, "export-format-gif"));
    assert!(has(&rt, "export-pace-speed"));
    assert!(has(&rt, "export-speed"));
    assert!(
        !has(&rt, "export-seconds"),
        "the replay opens in speed mode"
    );
}

#[test]
fn replay_pencil_toggle_is_independent_and_survives_style_and_export() {
    let mut rt = rt_sized(long_label_deck(), 1440.0, 900.0);
    rt.state.open_replay();
    rt.frame(0.02);
    click(&mut rt, "replay-pencil");
    assert!(!rt.state.replay_bar.as_ref().unwrap().show_tip);
    assert_eq!(
        rt.state.replay_bar.as_ref().unwrap().style,
        crate::scene_plan::Style::Draw
    );
    click(&mut rt, "replay-style-slides");
    assert!(!rt.state.replay_bar.as_ref().unwrap().show_tip);
    click(&mut rt, "replay-style-draw");
    assert!(!rt.state.replay_bar.as_ref().unwrap().show_tip);
    click(&mut rt, "replay-export");
    assert!(
        !rt.state.export.show_tip,
        "bar-initiated exports inherit the pencil choice"
    );
}

#[test]
fn the_export_dialog_offers_every_supported_format_and_size_choice() {
    let mut s = state();
    s.tool = Tool::Pen;
    let mut rt = rt_sized(s, 1440.0, 900.0);
    rt.state.open_export(crate::app::ExportFormat::Png);
    rt.frame(0.02);
    for key in [
        "export-format-png",
        "export-format-svg",
        "export-format-pdf",
        "export-format-mp4",
        "export-format-gif",
        "export-scope-everything",
        "export-scope-scenes",
        "export-scope-outside",
        "export-crop-drawing",
        "export-crop-page",
        "export-crop-selection",
        "export-theme-light",
        "export-theme-dark",
        "export-size-auto",
        "export-size-landscape",
        "export-size-portrait",
        "export-chrome",
        "export-start",
    ] {
        assert!(has(&rt, key), "{key} is not on screen");
    }
    click(&mut rt, "export-format-gif");
    assert_eq!(rt.state.export.format, crate::app::ExportFormat::Gif);
    rt.frame(0.02);
    assert!(has(&rt, "export-seconds") && has(&rt, "export-pen"));
    click(&mut rt, "export-size-portrait");
    assert_eq!(rt.state.export.width.text, "800");
    assert_eq!(rt.state.export.height.text, "1280");
    click(&mut rt, "export-chrome");
    assert!(rt.state.export.chrome);
    rt.frame(0.02);
    assert!(
        !has(&rt, "export-crop-drawing"),
        "crop does not apply to the window"
    );
    assert!(
        !has(&rt, "export-size-portrait"),
        "size does not apply to the window"
    );
    click(&mut rt, "export-cancel");
    assert_eq!(rt.state.modal, crate::app::Modal::None);
}

#[test]
fn the_export_dialog_offers_a_content_scope_and_each_numbered_scene() {
    let mut s = two_clusters();
    for (i, (x, y)) in [(150.0, 250.0), (750.0, 250.0)].iter().enumerate() {
        let mut scene = crate::scene::Element::new("scene", *x, *y);
        scene.id = format!("s{i}");
        scene.w = 300.0;
        scene.h = 150.0;
        scene.label = Some(format!("Part {}", i + 1));
        scene.scene = Some(crate::scene::SceneSettings {
            order: i as u32 + 1,
            ..Default::default()
        });
        s.store.document.elements.push(scene);
    }
    let mut rt = rt_sized(s, 1440.0, 900.0);
    rt.state.open_export(crate::app::ExportFormat::Png);
    rt.frame(0.02);
    click(&mut rt, "export-scope-scenes");
    assert_eq!(
        rt.state.export.scope,
        crate::export::spec::ExportScope::Scenes
    );
    assert!(has(&rt, "export-scope-all-scenes"));
    assert!(has(&rt, "export-scope-scene-0") && has(&rt, "export-scope-scene-1"));
    click(&mut rt, "export-scope-scene-1");
    assert_eq!(
        rt.state.export.scope,
        crate::export::spec::ExportScope::Scene("s1".into())
    );
    click(&mut rt, "export-scope-everything");
    assert_eq!(
        rt.state.export.scope,
        crate::export::spec::ExportScope::Everything
    );
}

#[test]
fn the_region_bar_never_covers_the_style_panel() {
    let mut s = state();
    s.store.document.elements.push(small_box("a", 30.0, 300.0));
    s.store.document.elements.push(small_box("b", 200.0, 330.0));
    let mut rt = rt_sized(s, 1280.0, 800.0);
    click(&mut rt, "tool-region");
    // A region that starts at the left edge of the canvas, right under the style panel.
    drag(&mut rt, [10.0, 280.0], [400.0, 420.0]);
    assert!(has(&rt, "region-bar") && has(&rt, "style-panel"));
    assert!(
        !overlaps(rect_of(&rt, "region-bar"), rect_of(&rt, "style-panel")),
        "bar {:?} covers panel {:?}",
        rect_of(&rt, "region-bar"),
        rect_of(&rt, "style-panel")
    );
}

#[test]
fn the_timeline_editor_intro_wraps_and_its_body_fits_the_scroll_area() {
    let mut s = state();
    let mut timeline = crate::scene::Element::new("timeline", 100.0, 100.0);
    timeline.id = "tl".into();
    timeline.timeline = Some(crate::scene::TimelineData {
        text: "timeline\nlane home Home\ntrack ana Ana\n1990 start ana home Born\n".into(),
        until: None,
    });
    s.store.document.elements.push(timeline);
    s.selected = vec!["tl".into()];
    s.open_timeline_edit();
    let rt = rt_sized(s, 1440.0, 900.0);
    let [_, _, panel_w, _] = rect_of(&rt, "timeline-editor");
    let [_, _, intro_w, intro_h] = rect_of(&rt, "timeline-editor-intro");
    // The panel pads 18 on each side; the intro must wrap inside what is left.
    assert!(
        intro_w <= panel_w - 36.0 + 0.5,
        "intro is {intro_w} wide in a {panel_w} panel"
    );
    assert!(intro_h > 20.0, "intro wraps onto a second line: {intro_h}");
    // Nothing at the bottom (the Statement hint) is cut off when the panel is at rest.
    let [_, _, _, scroll_h] = rect_of(&rt, "timeline-editor-scroll");
    let [_, _, _, body_h] = rect_of(&rt, "timeline-editor-body");
    assert!(
        body_h <= scroll_h + 0.5,
        "editor body {body_h} is taller than its scroll area {scroll_h}"
    );
}

#[test]
fn escape_cancels_a_layer_rename_and_keeps_the_name() {
    let mut s = state();
    s.store.document.elements.push(labelled("a", "Old"));
    s.layers_panel = true;
    s.renaming = Some(("a".into(), rune::TextEdit::new("Old")));
    let mut rt = rt_sized(s, 1200.0, 800.0);
    click(&mut rt, "layer-rename-a");
    rt.key(key(rune::Key::Text("x".into())));
    rt.frame(0.02);
    assert_eq!(rt.state.renaming.as_ref().unwrap().1.text, "Oldx");
    rt.key(key(rune::Key::Escape));
    rt.frame(0.02);
    assert!(rt.state.renaming.is_none(), "Escape closes the rename");
    assert_eq!(
        rt.state.store.document.elements[0].label.as_deref(),
        Some("Old")
    );
}

#[test]
fn enter_saves_a_layer_rename() {
    let mut s = state();
    s.store.document.elements.push(labelled("a", "Old"));
    s.layers_panel = true;
    s.renaming = Some(("a".into(), rune::TextEdit::new("Old")));
    let mut rt = rt_sized(s, 1200.0, 800.0);
    click(&mut rt, "layer-rename-a");
    rt.key(key(rune::Key::Text("x".into())));
    rt.frame(0.02);
    rt.key(key(rune::Key::Enter));
    rt.frame(0.02);
    assert!(rt.state.renaming.is_none(), "Enter closes the rename");
    assert_eq!(
        rt.state.store.document.elements[0].label.as_deref(),
        Some("Oldx")
    );
}

fn labelled(id: &str, label: &str) -> crate::scene::Element {
    let mut e = rect_at(id, 300.0, 300.0);
    e.label = Some(label.into());
    e
}

fn key(k: rune::Key) -> rune::KeyEvent {
    rune::KeyEvent {
        key: k,
        mods: rune::Mods::default(),
    }
}

#[test]
fn a_long_layer_name_is_cut_before_the_row_buttons() {
    let mut s = state();
    let mut long = rect_at("a", 300.0, 300.0);
    long.label = Some("Third-party provider with a name far too long for the panel".into());
    s.store.document.elements.push(long);
    s.layers_panel = true;
    let rt = rt_sized(s, 1440.0, 900.0);
    let [nx, _, nw, _] = rect_of(&rt, "layer-label-a");
    let [ux, _, _, _] = rect_of(&rt, "layer-up-a");
    assert!(
        nx + nw <= ux,
        "name ends at {} and runs into the bring-forward button at {ux}",
        nx + nw
    );
}

/// A drawing of `n` labelled boxes, the last one on top of the list.
fn long_list(n: usize) -> AppState {
    let mut s = state();
    for i in 0..n {
        s.store
            .document
            .elements
            .push(labelled(&format!("e{i}"), &format!("Row {i}")));
    }
    s.layers_panel = true;
    s
}

fn mounted_rows(rt: &Runtime<AppState>) -> usize {
    rt.elements()
        .iter()
        .filter(|e| {
            e.key
                .as_deref()
                .is_some_and(|k| k.starts_with("layer-row-"))
        })
        .count()
}

fn element_flags(rt: &Runtime<AppState>, id: &str) -> (bool, bool) {
    let e = rt
        .state
        .store
        .document
        .elements
        .iter()
        .find(|e| e.id == id)
        .unwrap();
    (e.locked, e.hidden)
}

#[test]
fn a_long_layer_list_mounts_only_the_rows_on_screen() {
    let rt = rt_sized(long_list(300), 1200.0, 800.0);
    let mounted = mounted_rows(&rt);
    assert!(
        mounted > 0 && mounted < 100,
        "{mounted} of 300 rows are mounted"
    );
    assert!(has(&rt, "layer-row-e299"), "the top row is on screen");
    assert!(
        !has(&rt, "layer-row-e0"),
        "a row at the bottom is offscreen"
    );
}

#[test]
fn selecting_locking_and_hiding_work_on_a_long_list() {
    let mut rt = rt_sized(long_list(300), 1200.0, 800.0);
    click(&mut rt, "layer-name-e299");
    assert_eq!(rt.state.selected, ["e299"]);
    click(&mut rt, "layer-lock-e298");
    click(&mut rt, "layer-hide-e297");
    assert_eq!(
        element_flags(&rt, "e298"),
        (true, false),
        "the lock toggle locks its row"
    );
    assert_eq!(
        element_flags(&rt, "e297"),
        (false, true),
        "the hide toggle hides its row"
    );
    assert_eq!(element_flags(&rt, "e299"), (false, false));
}

#[test]
fn renaming_a_row_of_a_long_list_saves_on_enter() {
    let mut s = long_list(300);
    s.renaming = Some(("e299".into(), rune::TextEdit::new("Old".to_string())));
    let mut rt = rt_sized(s, 1200.0, 800.0);
    click(&mut rt, "layer-rename-e299");
    rt.key(key(rune::Key::Text("x".into())));
    rt.frame(0.02);
    rt.key(key(rune::Key::Enter));
    rt.frame(0.02);
    assert!(rt.state.renaming.is_none(), "Enter closes the rename");
    assert_eq!(
        rt.state
            .store
            .document
            .elements
            .last()
            .unwrap()
            .label
            .as_deref(),
        Some("Oldx")
    );
}

#[test]
fn a_row_still_acts_on_its_own_element_after_rows_are_added_above_it() {
    let mut rt = rt_sized(long_list(300), 1200.0, 800.0);
    // A click rebuilds the list; the new element then becomes the top row, above e298.
    click(&mut rt, "layer-name-e299");
    rt.state
        .store
        .document
        .elements
        .push(labelled("new", "New"));
    click(&mut rt, "layer-name-e299");
    click(&mut rt, "layer-lock-e298");
    assert!(element_flags(&rt, "e298").0, "the row for e298 locks e298");
    assert!(
        !element_flags(&rt, "new").0,
        "the element added above is untouched"
    );
}

fn inside(inner: [f32; 4], outer: [f32; 4]) -> bool {
    inner[0] >= outer[0]
        && inner[1] >= outer[1]
        && inner[0] + inner[2] <= outer[0] + outer[2]
        && inner[1] + inner[3] <= outer[1] + outer[3]
}

#[test]
fn the_shortcuts_card_keeps_every_row_and_its_close_button_inside() {
    for (w, h) in [(1440.0, 900.0), (1000.0, 640.0)] {
        let mut s = state();
        s.modal = Modal::Help;
        let rt = rt_sized(s, w, h);
        let card = rect_of(&rt, "help-dialog");
        let close = rect_of(&rt, "help-close");
        let rows = rect_of(&rt, "help-scroll");
        assert!(inside(card, [0.0, 0.0, w, h]), "card {card:?} in {w}x{h}");
        assert!(
            inside(close, card),
            "Close {close:?} outside card {card:?} at {w}x{h}"
        );
        assert!(
            inside(rows, card),
            "rows {rows:?} outside card {card:?} at {w}x{h}"
        );
        assert!(
            rows[1] + rows[3] <= close[1],
            "rows overlap Close at {w}x{h}"
        );
    }
}

fn element_by_key(rt: &Runtime<AppState>, key: &str) -> rune::ElementInfo {
    rt.elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("{key} is not on screen"))
}

#[test]
fn help_buttons_look_clickable_and_have_clean_labels() {
    let mut s = state();
    s.modal = Modal::Help;
    let mut rt = rt_sized(s, 1440.0, 900.0);
    for key in ["help-tutorials", "help-tour", "help-setup", "help-close"] {
        let e = element_by_key(&rt, key);
        assert_eq!(e.role, "button");
        assert!(e.border_color.is_some(), "{key} has no visible edge");
        let label = e.label.clone().unwrap_or_default();
        assert!(
            !label.ends_with('…') && !label.ends_with("..."),
            "{key} keeps a trailing ellipsis: {label}"
        );
    }
    // Hovering lights the surface and shows the hand, so the footer reads as clickable.
    let [x, y, w, h] = rect_of(&rt, "help-tutorials");
    rt.pointer_move(x + w / 2.0, y + h / 2.0);
    rt.frame(0.02);
    assert_eq!(rt.cursor(), rune::Cursor::Pointer);
    assert!(
        element_by_key(&rt, "help-tutorials").hover > 0.0,
        "the pointer did not reach the button's surface"
    );
}

#[test]
fn action_buttons_have_no_trailing_ellipsis() {
    let mut rt = rt_sized(state(), 1440.0, 900.0);
    rt.state.open_export(crate::app::ExportFormat::Png);
    rt.frame(0.02);
    let texts: Vec<String> = rt.elements().into_iter().filter_map(|e| e.text).collect();
    assert!(
        texts.iter().any(|t| t == "Export"),
        "the export action is labelled Export"
    );
    for e in rt.elements() {
        if e.role == "button"
            && let Some(label) = e.label
        {
            assert!(
                !label.ends_with('…') && !label.ends_with("..."),
                "a button keeps a trailing ellipsis: {label}"
            );
        }
    }
}

#[test]
fn the_export_card_ends_just_below_its_buttons() {
    for (w, h) in [(1440.0, 900.0), (1000.0, 640.0)] {
        let mut rt = rt_sized(state(), w, h);
        rt.state.open_export(crate::app::ExportFormat::Png);
        rt.frame(0.02);
        let card = rect_of(&rt, "export-dialog");
        let start = rect_of(&rt, "export-start");
        let cancel = rect_of(&rt, "export-cancel");
        assert!(inside(card, [0.0, 0.0, w, h]), "card {card:?} in {w}x{h}");
        assert!(inside(start, card) && inside(cancel, card));
        let gap = card[1] + card[3] - (start[1] + start[3]);
        assert!(
            gap <= 24.0,
            "{gap} px of empty space under the buttons at {w}x{h}"
        );
    }
}

#[test]
fn a_selected_chart_shows_its_bar_and_its_grid_edits_a_value() {
    let mut s = state();
    let mut chart = crate::scene::Element::new("chart", 100.0, 100.0);
    chart.id = "ch".into();
    chart.chart = Some(crate::scene::ChartData {
        text: crate::chart::EXAMPLE.into(),
        reveal: None,
    });
    s.store.document.elements.push(chart);
    s.selected = vec!["ch".into()];
    let mut rt = rt_sized(s, 1400.0, 1600.0);
    assert!(has(&rt, "chart-bar"));
    click(&mut rt, "chart-data");
    assert!(has(&rt, "chart-editor"));
    click(&mut rt, "chart-cell-1-2");
    assert!(has(&rt, "chart-cell-input"));
    rt.state.chart_edit.cell_text = rune::TextEdit::new("175");
    click(&mut rt, "chart-cell-save");
    let text = rt.state.store.document.elements[0]
        .chart
        .as_ref()
        .unwrap()
        .text
        .clone();
    assert!(text.contains("Q1,120,175"), "{text}");
    click(&mut rt, "chart-close");
    assert_eq!(rt.state.modal, Modal::None);
}

#[test]
fn the_chart_bar_switches_the_type_in_one_step() {
    let mut s = state();
    let mut chart = crate::scene::Element::new("chart", 100.0, 100.0);
    chart.id = "ch".into();
    chart.chart = Some(crate::scene::ChartData {
        text: crate::chart::EXAMPLE.into(),
        reveal: None,
    });
    s.store.document.elements.push(chart);
    s.selected = vec!["ch".into()];
    let mut rt = rt_sized(s, 1400.0, 1600.0);
    let revision = rt.state.store.revision;
    click(&mut rt, "chart-type-line");
    let text = rt.state.store.document.elements[0]
        .chart
        .as_ref()
        .unwrap()
        .text
        .clone();
    assert!(text.starts_with("chart line"), "{text}");
    assert_eq!(rt.state.store.revision, revision + 1);
}

#[test]
fn a_scene_replay_numbers_each_scene_on_the_scrubber_and_offers_follow_after_a_pan() {
    let mut s = state();
    let mut doc = crate::scene::Document::default();
    for (n, x) in [0.0f32, 400.0, 800.0].into_iter().enumerate() {
        let mut frame = crate::scene::Element::new("frame", x, 0.0);
        frame.id = format!("f{n}");
        frame.x = x;
        frame.y = 0.0;
        frame.w = 300.0;
        frame.h = 200.0;
        doc.elements.push(frame);
    }
    s.store = crate::scene::Store::new(doc).unwrap();
    s.canvas_size = [1400.0, 900.0];
    s.open_replay();
    let mut rt = rt_sized(s, 1400.0, 900.0);
    assert!(has(&rt, "replay-scene-tick-1"));
    assert!(has(&rt, "replay-scene-tick-3"));
    assert!(!has(&rt, "replay-scene-tick-4"));
    assert!(!has(&rt, "replay-follow"), "the camera is following");

    // Taking the camera off the scenes shows Follow; clicking it resumes the camera.
    rt.state.replay_bar.as_mut().expect("a replay").following = false;
    rt.frame(0.02);
    assert!(has(&rt, "replay-follow"));
    click(&mut rt, "replay-follow");
    assert!(rt.state.replay_bar.as_ref().expect("a replay").following);
    assert!(!has(&rt, "replay-follow"));
}

// Scenes in the editor: the Scenes layer, the Scene tool, the Scenes panel and Suggest. See
// scene_edit.rs for the rules these tests check.

fn scene_at(id: &str, order: u32, x: f32, y: f32, w: f32, h: f32) -> crate::scene::Element {
    let mut e = crate::scene::Element::new("scene", x, y);
    e.id = id.into();
    e.x = x;
    e.y = y;
    e.w = w;
    e.h = h;
    e.label = Some(format!("Scene {order}"));
    e.scene = Some(crate::scene::SceneSettings {
        order,
        hold: None,
        speed: None,
        transition: crate::scene::Transition::Glide,
        show_for: None,
        notes: None,
        narration: None,
    });
    e
}

fn scene_ids_of(rt: &Runtime<AppState>) -> Vec<String> {
    rt.state.scene_ids()
}

fn scene_element<'a>(rt: &'a Runtime<AppState>, id: &str) -> &'a crate::scene::Element {
    rt.state
        .store
        .document
        .elements
        .iter()
        .find(|e| e.id == id)
        .unwrap()
}

fn history_len(rt: &Runtime<AppState>) -> usize {
    rt.state.store.history().count()
}

fn escape(rt: &mut Runtime<AppState>) {
    rt.key(rune::KeyEvent {
        key: rune::Key::Escape,
        mods: rune::Mods::default(),
    });
    rt.frame(0.02);
}

#[test]
fn the_scene_tool_sits_by_region_and_choosing_it_shows_the_layer() {
    let mut rt = rt_sized(state(), 1440.0, 900.0);
    assert!(!rt.state.scenes_layer, "the layer starts hidden");
    assert!(
        has(&rt, "tool-scene"),
        "the Scene tool has a toolbar button"
    );
    click(&mut rt, "tool-scene");
    assert_eq!(rt.state.tool, Tool::Scene);
    assert!(rt.state.scenes_layer);
}

#[test]
fn a_drag_with_the_scene_tool_makes_a_sixteen_by_ten_scene_that_one_undo_removes() {
    let mut rt = rt_sized(state(), 1440.0, 900.0);
    click(&mut rt, "tool-scene");
    let before = rt.state.store.document.clone();
    drag(&mut rt, [300.0, 200.0], [620.0, 300.0]);
    let ids = scene_ids_of(&rt);
    assert_eq!(ids.len(), 1, "one scene was made");
    let e = scene_element(&rt, &ids[0]);
    assert!((e.w / e.h - 1.6).abs() < 0.001, "16:10 by default: {e:?}");
    assert_eq!(e.scene.as_ref().unwrap().order, 1);
    assert_eq!(e.label.as_deref(), Some("Scene 1"));
    assert_eq!(rt.state.selected, ids, "the new scene is selected");
    assert_eq!(rt.state.tool, Tool::Select, "the tool returns to Select");
    rt.state.undo(false);
    assert_eq!(rt.state.store.document, before, "one undo removes it");
}

#[test]
fn holding_shift_while_dragging_with_the_scene_tool_keeps_a_free_rectangle() {
    let mut rt = rt_sized(state(), 1440.0, 900.0);
    click(&mut rt, "tool-scene");
    rt.physical_input(rune::PhysicalInput::Modifiers(rune::Mods {
        shift: true,
        ..rune::Mods::default()
    }));
    drag(&mut rt, [300.0, 200.0], [620.0, 300.0]);
    rt.physical_input(rune::PhysicalInput::Modifiers(rune::Mods::default()));
    let id = scene_ids_of(&rt).remove(0);
    let e = scene_element(&rt, &id);
    assert_eq!((e.w, e.h), (320.0, 100.0), "the drag's own size");
}

#[test]
fn with_the_layer_hidden_a_click_on_a_scene_picks_the_shape_under_it() {
    let mut s = state();
    s.store.document.elements.push(rect_at("box", 300.0, 200.0));
    s.store
        .document
        .elements
        .push(scene_at("s", 1, 300.0, 200.0, 160.0, 100.0));
    s.store
        .document
        .elements
        .push(scene_at("empty", 2, 700.0, 200.0, 160.0, 100.0));
    let mut rt = rt_sized(s, 1440.0, 900.0);
    let at = |rt: &Runtime<AppState>, x: f32, y: f32| rt.state.world_to_screen(x, y);

    let [x, y] = at(&rt, 380.0, 250.0);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.02);
    assert_eq!(
        rt.state.selected,
        ["box"],
        "the scene is not there to click"
    );

    let [x, y] = at(&rt, 780.0, 250.0);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.02);
    assert!(rt.state.selected.is_empty(), "a scene alone is not picked");

    rt.state.select_all();
    assert_eq!(rt.state.selected, ["box"], "select-all leaves scenes out");
}

#[test]
fn with_the_layer_shown_a_click_selects_a_scene_and_a_drag_moves_it() {
    let mut s = state();
    s.layers_panel = true;
    s.store
        .document
        .elements
        .push(scene_at("s", 1, 300.0, 200.0, 160.0, 100.0));
    let mut rt = rt_sized(s, 1440.0, 900.0);
    click(&mut rt, "scenes-layer-toggle");
    assert!(rt.state.scenes_layer);
    let [x, y] = rt.state.world_to_screen(380.0, 250.0);
    drag(&mut rt, [x, y], [x + 50.0, y + 20.0]);
    assert_eq!(rt.state.selected, ["s"]);
    let e = scene_element(&rt, "s");
    assert_eq!((e.x, e.y), (350.0, 220.0), "the scene moved with the drag");
}

#[test]
fn the_file_menu_shows_and_hides_the_scenes() {
    let mut rt = rt_sized(state(), 1440.0, 900.0);
    click(&mut rt, "file-menu-trigger");
    click(&mut rt, "menu-show-scenes");
    assert!(rt.state.scenes_layer);
    click(&mut rt, "file-menu-trigger");
    click(&mut rt, "menu-show-scenes");
    assert!(!rt.state.scenes_layer);
}

#[test]
fn the_file_menu_and_save_as_have_no_single_file_setting() {
    let mut rt = rt_sized(state(), 1440.0, 900.0);
    let texts = |rt: &Runtime<AppState>| -> Vec<String> {
        rt.elements().into_iter().filter_map(|e| e.text).collect()
    };
    click(&mut rt, "file-menu-trigger");
    assert!(has(&rt, "menu-save-as"), "the File menu keeps Save as");
    assert!(
        !has(&rt, "menu-embed-images"),
        "the File menu has no Single file item"
    );
    let shown = texts(&rt);
    assert!(
        !shown.iter().any(|t| t.contains("Single file")),
        "the File menu still shows Single file: {shown:?}"
    );

    // Save As has no Single file box, but keeps its size estimate for the one file it writes.
    rt.update(|s, tx| s.save_as(tx));
    rt.frame(0.016);
    assert!(!has(&rt, "files-embed"), "Save as has no Single file box");
    let shown = texts(&rt);
    assert!(
        !shown.iter().any(|t| t.contains("Single file")),
        "Save as still shows Single file: {shown:?}"
    );
    assert!(
        shown.iter().any(|t| t.starts_with("About ")),
        "Save as keeps the size estimate: {shown:?}"
    );
}

#[test]
fn presentation_settings_cycle_the_saved_presenter_bar() {
    use crate::scene::PresentControls;
    let mut rt = rt_sized(state(), 1440.0, 900.0);
    let shows = |rt: &Runtime<AppState>, text: &str| {
        rt.elements()
            .iter()
            .any(|e| e.text.as_deref() == Some(text))
    };
    click(&mut rt, "file-menu-trigger");
    assert!(
        has(&rt, "menu-presentation-settings"),
        "File keeps one entry to presentation settings"
    );
    assert!(
        !has(&rt, "menu-present-controls"),
        "slide controls left the File menu"
    );
    assert!(
        !has(&rt, "menu-slide-intro"),
        "intro controls left the File menu"
    );
    click(&mut rt, "menu-presentation-settings");
    assert!(has(&rt, "presentation-settings-dialog"));
    assert!(shows(&rt, "Presenter bar: Full"));
    click(&mut rt, "presentation-controls-pages");
    assert_eq!(
        rt.state
            .store
            .document
            .meta
            .slides
            .as_ref()
            .unwrap()
            .controls,
        PresentControls::Pages
    );
    assert!(shows(&rt, "Presenter bar: Pages"));
    click(&mut rt, "presentation-controls-none");
    assert_eq!(
        rt.state
            .store
            .document
            .meta
            .slides
            .as_ref()
            .unwrap()
            .controls,
        PresentControls::None
    );
    click(&mut rt, "presentation-controls-full");
    assert_eq!(
        rt.state
            .store
            .document
            .meta
            .slides
            .as_ref()
            .unwrap()
            .controls,
        PresentControls::Full
    );
}

#[test]
fn presentation_settings_expose_and_save_intro_toggle_duration_speed_and_pencil() {
    let mut rt = rt_sized(state(), 1440.0, 900.0);
    let shows = |rt: &Runtime<AppState>, text: &str| {
        rt.elements()
            .iter()
            .any(|e| e.text.as_deref() == Some(text))
    };
    rt.state.open_presentation_settings();
    rt.frame(0.02);
    assert!(shows(&rt, "Intro length: 3.0s"));
    assert!(shows(&rt, "Intro speed: 1.0×"));
    click(&mut rt, "presentation-intro");
    assert!(rt.state.store.document.meta.slides.as_ref().unwrap().intro);
    click(&mut rt, "presentation-intro-duration");
    click(&mut rt, "presentation-intro-speed");
    click(&mut rt, "presentation-intro-pencil");
    let settings = rt.state.store.document.meta.slides.as_ref().unwrap();
    assert_eq!(settings.intro_duration, 6.0);
    assert_eq!(settings.intro_speed, 2.0);
    assert!(!settings.intro_pencil);
}

#[test]
fn presentation_settings_show_a_scene_notes_field_and_save_it() {
    let mut s = state();
    s.layers_panel = true;
    s.scenes_layer = true;
    let mut e = scene_at("s", 1, 0.0, 0.0, 300.0, 200.0);
    e.scene.as_mut().unwrap().notes = Some("Opening".into());
    s.store.document.elements.push(e);
    let mut rt = rt_sized(s, 1440.0, 1600.0);
    click(&mut rt, "scene-notes-1");
    assert!(has(&rt, "presentation-settings-dialog"));
    assert!(has(&rt, "presentation-notes-input"));
    assert!(has(&rt, "presentation-live-preview"));
    assert!(has(&rt, "scene-thumb-s") || has(&rt, "presentation-slide-1"));
    rt.state.scene_notes_edit.as_mut().unwrap().1 = rune::TextEdit::new("New point");
    click(&mut rt, "presentation-notes-save");
    assert_eq!(rt.state.scene_notes("s").as_deref(), Some("New point"));
    click(&mut rt, "presentation-notes-clear");
    assert_eq!(rt.state.scene_notes("s"), None);
}

#[test]
fn presentation_settings_edit_scene_narration_and_drawing_voice_and_rate() {
    let mut s = state();
    s.layers_panel = true;
    s.scenes_layer = true;
    let mut e = scene_at("s", 1, 0.0, 0.0, 300.0, 200.0);
    e.scene.as_mut().unwrap().notes = Some("Opening notes".into());
    s.store.document.elements.push(e);
    let mut rt = rt_sized(s, 1440.0, 1600.0);
    click(&mut rt, "scene-notes-1");
    for key in [
        "presentation-narration-input",
        "presentation-narration-save",
        "presentation-narration-from-notes",
        "presentation-narration-voice",
        "presentation-narration-voice-save",
        "presentation-narration-rate-0.9",
        "presentation-narration-rate-1.0",
        "presentation-narration-rate-1.15",
        "presentation-narration-preview",
    ] {
        assert!(has(&rt, key), "missing {key}");
    }
    assert!(
        rt.elements()
            .iter()
            .any(|e| e.text.as_deref() == Some("Spoken in narrated videos \u{b7} exported")),
        "the narration status line is shown"
    );
    // Notes are not spoken implicitly.
    assert_eq!(rt.state.scene_narration("s"), None);
    rt.state.narration_edits.scene.as_mut().unwrap().1 =
        rune::TextEdit::new("Hello from narration");
    click(&mut rt, "presentation-narration-save");
    assert_eq!(
        rt.state.scene_narration("s").as_deref(),
        Some("Hello from narration")
    );
    click(&mut rt, "presentation-narration-from-notes");
    assert_eq!(
        rt.state.scene_narration("s").as_deref(),
        Some("Opening notes")
    );
    assert_eq!(
        rt.state.narration_edits.scene.as_ref().unwrap().1.text,
        "Opening notes"
    );
    rt.state.narration_edits.voice = rune::TextEdit::new("af_heart");
    click(&mut rt, "presentation-narration-voice-save");
    assert_eq!(
        rt.state.narration_settings().voice.as_deref(),
        Some("af_heart")
    );
    click(&mut rt, "presentation-narration-rate-1.15");
    assert!((rt.state.narration_settings().rate - 1.15).abs() < 1e-4);
    click(&mut rt, "presentation-narration-clear");
    assert_eq!(rt.state.scene_narration("s"), None);
}

#[test]
fn presentation_settings_voice_picker_lists_voices_and_selects_one() {
    let mut s = state();
    s.layers_panel = true;
    s.scenes_layer = true;
    let mut e = scene_at("s", 1, 0.0, 0.0, 300.0, 200.0);
    e.scene.as_mut().unwrap().narration = Some("Hello".into());
    s.store.document.elements.push(e);
    let mut rt = rt_sized(s, 1440.0, 1600.0);
    rt.state.open_presentation_settings();
    rt.state.voice_ui.presentation_voices = vec!["af_heart".into(), "af_bella".into()];
    rt.state.voice_ui.presentation_voices_message = None;
    rt.state.voice_ui.preview_status =
        Some("Voice preview ready (0.4 s): /tmp/voice-cache/clip.wav".into());
    rt.frame(0.02);
    assert!(has(&rt, "presentation-narration-voice-list"));
    assert!(has(&rt, "presentation-narration-voice-option-0"));
    assert!(has(&rt, "presentation-narration-voice-option-1"));
    assert!(has(&rt, "presentation-narration-preview-status"));
    click(&mut rt, "presentation-narration-voice-option-1");
    assert_eq!(
        rt.state.narration_settings().voice.as_deref(),
        Some("af_bella")
    );
    assert_eq!(rt.state.narration_edits.voice.text, "af_bella");
}

#[test]
fn the_scenes_panel_lists_scenes_and_moves_them_in_one_step_each() {
    let mut s = state();
    s.layers_panel = true;
    s.scenes_layer = true;
    for (id, order, x) in [("a", 1, 0.0), ("b", 2, 400.0), ("c", 3, 800.0)] {
        s.store
            .document
            .elements
            .push(scene_at(id, order, x, 0.0, 300.0, 188.0));
    }
    let mut rt = rt_sized(s, 1440.0, 900.0);
    for n in 1..=3 {
        assert!(has(&rt, &format!("scene-row-{n}")), "row {n} is listed");
    }
    let steps = history_len(&rt);
    click(&mut rt, "scene-up-2");
    assert_eq!(scene_ids_of(&rt), ["b", "a", "c"]);
    assert_eq!(history_len(&rt), steps + 1, "one undo step");
    assert_eq!(scene_element(&rt, "b").scene.as_ref().unwrap().order, 1);
}

#[test]
fn the_scenes_panel_changes_transition_and_hold_and_delete_renumbers() {
    let mut s = state();
    s.layers_panel = true;
    s.scenes_layer = true;
    for (id, order, x) in [("a", 1, 0.0), ("b", 2, 400.0), ("c", 3, 800.0)] {
        s.store
            .document
            .elements
            .push(scene_at(id, order, x, 0.0, 300.0, 188.0));
    }
    let mut rt = rt_sized(s, 1440.0, 900.0);

    let steps = history_len(&rt);
    click(&mut rt, "scene-transition-1");
    assert_eq!(
        scene_element(&rt, "a").scene.as_ref().unwrap().transition,
        crate::scene::Transition::Slide
    );
    assert_eq!(history_len(&rt), steps + 1);

    click(&mut rt, "scene-hold-more-1");
    let hold = scene_element(&rt, "a").scene.as_ref().unwrap().hold;
    assert!(hold.is_some_and(|h| (h - 0.8).abs() < 1e-6), "{hold:?}");
    assert!(has(&rt, "scene-hold-1"));

    click(&mut rt, "scene-speed-more-1");
    let speed = scene_element(&rt, "a").scene.as_ref().unwrap().speed;
    assert_eq!(speed, Some(1.5));
    assert!(has(&rt, "scene-speed-1"));

    let panel = rect_of(&rt, "layers-panel");
    for key in [
        "scenes-present",
        "scenes-suggest",
        "scene-hold-more-1",
        "scene-speed-more-1",
    ] {
        let r = rect_of(&rt, key);
        assert!(
            r[0] >= panel[0] && r[0] + r[2] <= panel[0] + panel[2] + 0.5,
            "{key} overflows layers-panel: {r:?} vs {panel:?}"
        );
    }

    click(&mut rt, "scene-delete-2");
    assert_eq!(scene_ids_of(&rt), ["a", "c"]);
    let orders: Vec<u32> = ["a", "c"]
        .iter()
        .map(|id| scene_element(&rt, id).scene.as_ref().unwrap().order)
        .collect();
    assert_eq!(orders, [1, 2], "the scene after the deleted one moves up");
    assert!(!has(&rt, "scene-row-3"));
}

#[test]
fn scene_flows_dialog_lists_flowing_connectors_and_toggles_scene_membership() {
    use crate::scene::{Flow, FlowLook};
    let mut s = state();
    s.layers_panel = true;
    s.scenes_layer = true;
    for (id, order, x) in [("s1", 1, 0.0), ("s2", 2, 500.0)] {
        s.store
            .document
            .elements
            .push(scene_at(id, order, x, 0.0, 300.0, 188.0));
    }
    let mut all = crate::scene::Element::new("arrow", 80.0, 100.0);
    all.id = "all".into();
    all.label = Some("Web to API".into());
    (all.w, all.h) = (120.0, 0.0);
    all.points = vec![[0.0, 0.0], [120.0, 0.0]];
    all.style.flow = Some(Flow {
        look: FlowLook::Comet,
        ..Default::default()
    });
    let mut scoped = crate::scene::Element::new("arrow", 220.0, 100.0);
    scoped.id = "scoped".into();
    scoped.label = Some("API to DB".into());
    (scoped.w, scoped.h) = (120.0, 0.0);
    scoped.points = vec![[0.0, 0.0], [120.0, 0.0]];
    scoped.style.flow = Some(Flow {
        look: FlowLook::Dots,
        scenes: vec!["s2".into()],
        delay: 0.5,
        ..Default::default()
    });
    let mut still = crate::scene::Element::new("arrow", 360.0, 100.0);
    still.id = "still".into();
    (still.w, still.h) = (120.0, 0.0);
    still.points = vec![[0.0, 0.0], [120.0, 0.0]];
    s.store.document.elements.extend([all, scoped, still]);
    s.selected = vec!["s1".into()];
    let mut rt = rt_sized(s, 1440.0, 1000.0);

    assert!(
        has(&rt, "scene-flows-1"),
        "the selected scene offers its flows"
    );
    assert!(
        !has(&rt, "scene-flows-2"),
        "an unselected scene row keeps the button tucked away"
    );
    click(&mut rt, "scene-flows-1");
    assert_eq!(rt.state.modal, Modal::SceneFlows);
    assert!(has(&rt, "scene-flows-dialog") || has(&rt, "scene-flows-close"));
    for key in [
        "scene-flow-row-0",
        "scene-flow-row-1",
        "scene-flow-toggle-all",
        "scene-flow-toggle-scoped",
    ] {
        assert!(has(&rt, key), "{key} is missing from the dialog");
    }
    assert!(
        !has(&rt, "scene-flow-toggle-still"),
        "a connector without flow is not listed"
    );
    let flow_of = |rt: &Runtime<AppState>, id: &str| {
        rt.state
            .store
            .document
            .elements
            .iter()
            .find(|e| e.id == id)
            .and_then(|e| e.style.flow.clone())
            .unwrap()
    };
    // "all" runs everywhere (empty scenes); unticking s1 turns that into the explicit rest.
    let steps = history_len(&rt);
    click(&mut rt, "scene-flow-toggle-all");
    assert_eq!(flow_of(&rt, "all").scenes, ["s2"]);
    assert_eq!(history_len(&rt), steps + 1, "one undo step");
    // "scoped" names s2 only; ticking it here adds s1.
    click(&mut rt, "scene-flow-toggle-scoped");
    assert_eq!(flow_of(&rt, "scoped").scenes, ["s2", "s1"]);
    // Unticking it again leaves s2, its only other scene.
    click(&mut rt, "scene-flow-toggle-scoped");
    assert_eq!(flow_of(&rt, "scoped").scenes, ["s2"]);

    // From s2, "scoped"'s only remaining scene cannot be removed: empty means every scene.
    click(&mut rt, "scene-flows-close");
    assert_eq!(rt.state.modal, Modal::None);
    rt.state.select_scene("s2");
    rt.invalidate();
    rt.frame(0.02);
    assert_eq!(rt.state.selected, ["s2"]);
    assert_eq!(rt.state.modal, Modal::None);
    assert!(has(&rt, "scene-flows-2"), "s2 row offers its flows");
    assert!(!has(&rt, "scene-flows-1"), "s1 is no longer selected");
    click(&mut rt, "scene-flows-2");
    let steps = history_len(&rt);
    click(&mut rt, "scene-flow-toggle-scoped");
    assert_eq!(flow_of(&rt, "scoped").scenes, ["s2"]);
    assert_eq!(
        history_len(&rt),
        steps,
        "the refused toggle changes nothing"
    );
    assert!(
        rt.state.status.contains("turn its flow off"),
        "{}",
        rt.state.status
    );
    escape(&mut rt);
    assert_eq!(rt.state.modal, Modal::None);
}

#[test]
fn suggest_scenes_shows_ghosts_that_change_nothing_until_applied_or_discarded() {
    let mut s = two_clusters();
    s.layers_panel = true;
    s.scenes_layer = true;
    let before = s.store.document.clone();
    let mut rt = rt_sized(s, 1440.0, 900.0);

    click(&mut rt, "scenes-suggest");
    assert!(has(&rt, "scene-ghost-1") && has(&rt, "scene-ghost-2"));
    assert_eq!(
        rt.state.store.document, before,
        "suggesting changes nothing"
    );

    click(&mut rt, "scenes-suggest-discard");
    assert!(!has(&rt, "scene-ghost-1"));
    assert_eq!(
        rt.state.store.document, before,
        "discard leaves the drawing"
    );

    click(&mut rt, "scenes-suggest");
    let steps = history_len(&rt);
    click(&mut rt, "scenes-suggest-apply");
    assert_eq!(scene_ids_of(&rt).len(), 2, "apply adds one scene per ghost");
    assert_eq!(history_len(&rt), steps + 1, "apply is one undo step");
    assert!(!has(&rt, "scene-ghost-1"), "the ghosts go once applied");
    rt.state.undo(false);
    assert_eq!(rt.state.store.document, before);
}

#[test]
fn escape_discards_suggested_scenes_and_leaves_the_drawing() {
    let mut s = two_clusters();
    s.layers_panel = true;
    s.scenes_layer = true;
    let before = s.store.document.clone();
    let mut rt = rt_sized(s, 1440.0, 900.0);
    click(&mut rt, "scenes-suggest");
    assert!(has(&rt, "scene-ghost-1"));
    escape(&mut rt);
    assert!(!has(&rt, "scene-ghost-1"), "Escape removes the ghosts");
    assert_eq!(rt.state.store.document, before);
}

#[test]
fn make_scene_turns_the_marked_region_into_the_next_scene() {
    let mut rt = rt_sized(two_clusters(), 1440.0, 900.0);
    click(&mut rt, "tool-region");
    drag(&mut rt, [180.0, 270.0], [520.0, 400.0]);
    let [l, t, r, b] = rt.state.region.expect("a region is marked");
    click(&mut rt, "region-make-scene");
    assert!(rt.state.scenes_layer, "making a scene shows the layer");
    let ids = scene_ids_of(&rt);
    assert_eq!(ids.len(), 1);
    let e = scene_element(&rt, &ids[0]);
    let close = |a: f32, b: f32| (a - b).abs() < 0.001;
    assert!(close(e.x, l) && close(e.y, t), "{e:?}");
    assert!(close(e.x + e.w, r) && close(e.y + e.h, b), "{e:?}");
}

#[test]
fn the_picture_of_a_drawing_never_shows_the_scenes_or_their_badges() {
    let with_layer = || {
        let mut s = state();
        s.store
            .document
            .elements
            .push(scene_at("s", 1, 100.0, 100.0, 300.0, 188.0));
        s.scenes_layer = true;
        s
    };
    let shown = rt_sized(with_layer(), 1440.0, 900.0);
    assert!(has(&shown, "scene-overlay") && has(&shown, "scene-badge-1"));

    let mut s = with_layer();
    s.canvas_only = true;
    let picture = rt_sized(s, 1440.0, 900.0);
    assert!(!has(&picture, "scene-overlay"), "no outline in a picture");
    assert!(!has(&picture, "scene-badge-1"), "no badge in a picture");
}

#[test]
fn a_presentation_never_shows_the_scenes_layer_even_when_it_is_on() {
    let mut s = state();
    s.store
        .document
        .elements
        .push(scene_at("s", 1, 100.0, 100.0, 300.0, 188.0));
    s.scenes_layer = true;
    s.start_presenting(&mut rune::Tx::default());
    let rt = rt_sized(s, 1440.0, 900.0);
    assert!(!has(&rt, "scene-overlay"));
    assert!(!has(&rt, "scene-badge-1"));
}

#[test]
fn the_presenter_hud_navigates_without_double_advancing() {
    let mut s = state();
    for (id, x) in [("a", 0.0f32), ("b", 400.0), ("c", 800.0)] {
        let mut e = crate::scene::Element::new("frame", x, 0.0);
        e.id = id.into();
        e.x = x;
        e.y = 0.0;
        e.w = 300.0;
        e.h = 200.0;
        s.store.document.elements.push(e);
    }
    let mut rt = rt_sized(s, 1200.0, 800.0);
    rt.key(key(rune::Key::Function(5)));
    rt.frame(0.016);
    assert!(rt.state.presenting());
    assert!(has(&rt, "present-hud"));
    assert!(has(&rt, "present-matte"), "the scene is focused");

    click(&mut rt, "present-next");
    assert_eq!(
        rt.state.slideshow.as_ref().expect("presenting").slide,
        1,
        "one click moves one slide, not two"
    );
    click(&mut rt, "present-next");
    assert_eq!(rt.state.slideshow.as_ref().expect("presenting").slide, 2);
    click(&mut rt, "present-prev");
    assert_eq!(rt.state.slideshow.as_ref().expect("presenting").slide, 1);

    click(&mut rt, "present-replay");
    assert!(matches!(rt.state.modal, Modal::Replay));
    assert!(rt.state.presenting(), "replaying stays in the presentation");
    rt.state.close_replay();
    rt.frame(0.016);

    click(&mut rt, "present-exit");
    assert!(!rt.state.presenting());
}

#[test]
fn a_whole_drawing_presentation_has_no_matte() {
    let mut s = state();
    s.store.document.elements.push(rect_at("box", 100.0, 100.0));
    let mut rt = rt_sized(s, 1200.0, 800.0);
    rt.key(key(rune::Key::Function(5)));
    rt.frame(0.016);
    assert!(rt.state.presenting());
    assert!(!has(&rt, "present-matte"));
}

fn model(id: &str, name: &str) -> crate::ai::Model {
    crate::ai::Model {
        id: id.to_owned(),
        name: name.to_owned(),
        tools: true,
        vision: false,
        variants: Vec::new(),
    }
}

#[test]
fn the_setup_guide_model_picker_lists_filters_and_selects_a_model() {
    let mut s = state();
    s.models = vec![
        crate::ai::Model {
            vision: true,
            variants: vec!["max".into(), "min".into()],
            ..model("openai/gpt-6-luna", "GPT-6 Luna")
        },
        model("anthropic/claude-9", "Claude 9"),
    ];
    s.open_setup_guide();
    let mut rt = rt_sized(s, 1200.0, 1600.0);
    assert_eq!(rt.state.modal, Modal::Setup);
    assert!(has(&rt, "setup-model-picker"));
    assert!(!has(&rt, "setup-model-dropdown"));

    click(&mut rt, "setup-model-picker");
    assert!(has(&rt, "setup-model-dropdown"));
    assert!(has(&rt, "setup-model-search"));
    assert!(has(&rt, "setup-model-option-default"));
    assert!(has(&rt, "setup-model-openai/gpt-6-luna"));
    assert!(has(&rt, "setup-model-anthropic/claude-9"));

    rt.update(|s, _| s.model_search = rune::TextEdit::new("claude"));
    rt.frame(0.016);
    assert!(has(&rt, "setup-model-anthropic/claude-9"));
    assert!(!has(&rt, "setup-model-openai/gpt-6-luna"));

    click(&mut rt, "setup-model-anthropic/claude-9");
    assert_eq!(rt.state.settings_model.text, "anthropic/claude-9");
    assert!(!rt.state.model_picker_open);
    assert!(!has(&rt, "setup-model-dropdown"));
}

#[test]
fn the_setup_guide_model_picker_accepts_a_custom_model_name() {
    let mut s = state();
    s.open_setup_guide();
    s.settings_agent = crate::agents::Agent::Codex;
    let mut rt = rt_sized(s, 1200.0, 1600.0);

    click(&mut rt, "setup-model-picker");
    assert!(has(&rt, "setup-model-dropdown"));
    rt.update(|s, _| s.model_search = rune::TextEdit::new("gpt-5"));
    rt.frame(0.016);
    assert!(has(&rt, "setup-model-option-custom"));

    click(&mut rt, "setup-model-option-custom");
    assert_eq!(rt.state.settings_model.text, "gpt-5");
    assert!(!rt.state.model_picker_open);
}

#[test]
fn the_setup_guide_default_returns_to_the_server_default_model() {
    let mut s = state();
    s.models = vec![model("openai/gpt-6-luna", "GPT-6 Luna")];
    s.open_setup_guide();
    s.settings_model = rune::TextEdit::new("openai/gpt-6-luna");
    let mut rt = rt_sized(s, 1200.0, 1600.0);

    click(&mut rt, "setup-model-picker");
    click(&mut rt, "setup-model-option-default");
    assert!(rt.state.settings_model.text.is_empty());
    assert!(!rt.state.model_picker_open);

    rt.update(|s, _| s.settings_model = rune::TextEdit::new("openai/gpt-6-luna"));
    rt.frame(0.016);
    click(&mut rt, "setup-default");
    assert!(rt.state.settings_model.text.is_empty());
}

#[test]
fn the_setup_guide_variant_chips_switch_the_selected_model_variant() {
    let mut s = state();
    s.models = vec![crate::ai::Model {
        variants: vec!["max".into(), "min".into()],
        ..model("openai/gpt-6-luna", "GPT-6 Luna")
    }];
    s.open_setup_guide();
    s.settings_model = rune::TextEdit::new("openai/gpt-6-luna");
    let mut rt = rt_sized(s, 1200.0, 1600.0);
    assert!(has(&rt, "setup-variant-picker"));
    assert!(has(&rt, "setup-variant-default"));
    assert!(has(&rt, "setup-variant-max"));
    assert!(has(&rt, "setup-variant-min"));

    click(&mut rt, "setup-variant-max");
    assert_eq!(rt.state.settings_model.text, "openai/gpt-6-luna#max");

    click(&mut rt, "setup-variant-default");
    assert_eq!(rt.state.settings_model.text, "openai/gpt-6-luna");
}

#[test]
fn picking_a_model_keeps_a_variant_only_when_the_new_model_offers_it() {
    let mut s = state();
    s.models = vec![
        crate::ai::Model {
            variants: vec!["max".into(), "min".into()],
            ..model("openai/gpt-6-luna", "GPT-6 Luna")
        },
        crate::ai::Model {
            variants: vec!["min".into()],
            ..model("anthropic/claude-9", "Claude 9")
        },
    ];
    s.settings_model = rune::TextEdit::new("openai/gpt-6-luna#max");
    s.pick_model("anthropic/claude-9");
    assert_eq!(s.settings_model.text, "anthropic/claude-9");

    s.settings_model = rune::TextEdit::new("openai/gpt-6-luna#min");
    s.pick_model("anthropic/claude-9");
    assert_eq!(s.settings_model.text, "anthropic/claude-9#min");
}

#[test]
fn the_settings_modal_points_to_the_setup_guide_instead_of_editing_the_model() {
    let mut s = state();
    s.modal = Modal::Settings;
    s.settings_section = 2; // AI & models
    s.models = vec![model("openai/gpt-6-luna", "GPT-6 Luna")];
    s.settings_model = rune::TextEdit::new("openai/gpt-6-luna");
    let mut rt = rt_sized(s, 1200.0, 1600.0);
    assert!(has(&rt, "settings-setup"));
    assert!(!has(&rt, "settings-model-picker"));
    assert!(!has(&rt, "settings-server"));
    assert!(!has(&rt, "settings-models-refresh"));

    click(&mut rt, "settings-setup");
    assert_eq!(rt.state.modal, Modal::Setup);
}

#[test]
fn the_ai_panel_model_chip_opens_a_per_ask_picker() {
    let mut s = state();
    s.ai_panel.open = true;
    s.settings.model = "openai/gpt-6-luna".into();
    s.ai_panel.ask_model = "openai/gpt-6-luna".into();
    let mut rt = rt_sized(s, 1200.0, 1000.0);
    assert!(has(&rt, "ai-panel-model"));
    click(&mut rt, "ai-panel-model");
    assert!(rt.state.ai_panel.ask_picker_open);
    assert!(has(&rt, "ai-panel-model-dropdown"));
    assert_eq!(rt.state.modal, Modal::None);
    // The saved default is untouched by opening the picker.
    assert_eq!(rt.state.settings.model, "openai/gpt-6-luna");
}

#[test]
fn the_ai_panel_model_picker_changes_only_this_ask() {
    let mut s = state();
    s.ai_panel.open = true;
    s.settings.model = "openai/gpt-6-luna".into();
    s.ai_panel.ask_model = "openai/gpt-6-luna".into();
    s.models = vec![
        model("openai/gpt-6-luna", "GPT-6 Luna"),
        model("anthropic/claude-9", "Claude 9"),
    ];
    let mut rt = rt_sized(s, 1200.0, 1000.0);
    click(&mut rt, "ai-panel-model");
    assert!(has(&rt, "ai-panel-model-anthropic/claude-9"));
    click(&mut rt, "ai-panel-model-anthropic/claude-9");
    assert_eq!(rt.state.ai_panel.ask_model, "anthropic/claude-9");
    assert!(!rt.state.ai_panel.ask_picker_open);
    // Saved settings keep the old default.
    assert_eq!(rt.state.settings.model, "openai/gpt-6-luna");
    assert_eq!(rt.state.settings_model.text, "");
}

#[test]
fn opening_the_ai_panel_resets_the_ask_model_to_the_saved_default() {
    let mut s = state();
    s.settings.model = "openai/gpt-6-luna".into();
    s.ai_panel.ask_model = "anthropic/claude-9".into();
    s.show_prompt();
    assert!(s.ai_panel.open);
    assert_eq!(s.ai_panel.ask_model, "openai/gpt-6-luna");
    assert!(!s.ai_panel.ask_picker_open);
}

// --- AI panel: layout, mode switching and the local Tidy. See ai_panel.rs. ---

fn ai_rt(s: AppState) -> Runtime<AppState> {
    rt_sized(s, 1200.0, 900.0)
}

#[test]
fn the_prompt_scrolls_above_the_buttons_and_its_close_sits_on_the_right() {
    let mut s = state();
    s.show_prompt();
    let rt = ai_rt(s);
    assert!(has(&rt, "prompt-scroll") && has(&rt, "prompt-input"));
    let scroll = rect_of(&rt, "prompt-scroll");
    let run = rect_of(&rt, "prompt-run");
    assert!(
        !overlaps(scroll, run),
        "prompt box {scroll:?} covers Run {run:?}"
    );
    assert!(
        scroll[1] + scroll[3] <= run[1],
        "prompt box ends at {} but Run starts at {}",
        scroll[1] + scroll[3],
        run[1]
    );

    let panel = rect_of(&rt, "ai-panel");
    let close = rect_of(&rt, "ai-close");
    assert!(inside(close, panel), "Close {close:?} outside {panel:?}");
    assert!(
        close[0] > panel[0] + panel[2] / 2.0,
        "Close {close:?} is not on the right half of {panel:?}"
    );
    assert!(
        close[1] < scroll[1],
        "Close aligns with the title, above the prompt"
    );
}

#[test]
fn a_fifteen_line_prompt_is_capped_by_its_scroll_box_and_never_covers_run() {
    let mut s = state();
    s.show_prompt();
    s.prompt = rune::TextEdit::new(
        (1..=15)
            .map(|n| format!("line {n} of a very long prompt"))
            .collect::<Vec<_>>()
            .join("\n"),
    );
    let rt = ai_rt(s);
    let scroll = rect_of(&rt, "prompt-scroll");
    assert!(
        scroll[3] <= 160.0 + 0.5,
        "the prompt box grew to {} instead of staying at 160",
        scroll[3]
    );
    let run = rect_of(&rt, "prompt-run");
    assert!(
        !overlaps(scroll, run),
        "long prompt {scroll:?} covers Run {run:?}"
    );
}

#[test]
fn the_panel_has_one_ask_ai_title_and_one_run_button_and_no_mode_tabs_or_beautify() {
    let mut s = state();
    s.show_prompt();
    let rt = ai_rt(s);
    for gone in [
        "ai-modes",
        "ai-mode-draw",
        "ai-mode-annotate",
        "ai-mode-diagram",
        "ai-mode-tidy",
        "beautify",
        "prompt-tidy-local",
    ] {
        assert!(!has(&rt, gone), "{gone} is still in the panel");
    }
    assert!(has(&rt, "prompt-run"));
    let texts: Vec<String> = rt
        .elements()
        .iter()
        .filter_map(|e| e.text.clone())
        .collect();
    assert!(texts.iter().any(|t| t == "Ask AI"), "{texts:?}");
    assert!(
        !texts
            .iter()
            .any(|t| t.contains("Tidy (no AI)") || t.starts_with("Beautify")),
        "{texts:?}"
    );
}

#[test]
fn the_scope_line_names_the_region_the_selection_or_the_whole_canvas() {
    let texts_of = |rt: &Runtime<AppState>| -> Vec<String> {
        rt.elements()
            .iter()
            .filter_map(|e| e.text.clone())
            .collect()
    };

    let mut s = state();
    s.show_prompt();
    let rt = ai_rt(s);
    assert!(texts_of(&rt).iter().any(|t| t == "Whole canvas"));

    let mut s = state();
    s.show_prompt();
    s.selected = vec!["a".into()];
    let rt = ai_rt(s);
    assert!(
        texts_of(&rt)
            .iter()
            .any(|t| t == "Selection · 1 object · plus room around it"),
        "{:?}",
        texts_of(&rt)
    );

    let mut s = state();
    s.show_prompt();
    s.set_region([0.0, 0.0, 300.0, 200.0]);
    let rt = ai_rt(s);
    assert!(
        texts_of(&rt)
            .iter()
            .any(|t| t.starts_with("Region · ") && t.ends_with("· AI stays inside it")),
        "{:?}",
        texts_of(&rt)
    );
}

#[test]
fn an_empty_prompt_is_refused_and_never_tidies_the_canvas() {
    let mut s = two_clusters();
    s.client = Some(crate::ai::Client::dummy_for_test());
    s.show_prompt();
    s.prompt = rune::TextEdit::new("");
    let before = s.store.document.clone();
    let mut rt = ai_rt(s);
    click(&mut rt, "prompt-run");
    assert_eq!(rt.state.error.as_deref(), Some("Enter a prompt first"));
    assert!(rt.state.working_jobs() == 0, "no AI session was started");
    assert_eq!(
        rt.state.store.document, before,
        "an empty prompt changes nothing"
    );
    assert!(
        !rt.state.status.starts_with("Tidied"),
        "{}",
        rt.state.status
    );
}

#[test]
fn the_panel_counts_the_ai_jobs_working_and_a_job_can_be_stopped_from_its_row() {
    use crate::app::tests::start_job_in;
    use crate::claims::Area;
    let mut s = state();
    let mut doc = crate::scene::Document::default();
    doc.elements.push(rect_at("a", 0.0, 0.0));
    doc.elements.push(rect_at("b", 500.0, 0.0));
    s.store = crate::scene::Store::new(doc).unwrap();
    let first = start_job_in(
        &mut s,
        "ses_one",
        Area::Region([-10.0, -10.0, 150.0, 150.0]),
    );
    let second = start_job_in(
        &mut s,
        "ses_two",
        Area::Region([490.0, -10.0, 650.0, 150.0]),
    );
    s.show_prompt();
    let mut rt = rt_sized(s, 1200.0, 900.0);
    let texts: Vec<String> = rt
        .elements()
        .iter()
        .filter_map(|e| e.text.clone())
        .collect();
    assert!(
        texts.iter().any(|t| t == "2 AI jobs working"),
        "the panel counts its jobs: {texts:?}"
    );
    assert!(has(&rt, &format!("job-{first}-stop")));
    assert!(has(&rt, &format!("job-{second}-stop")));
    // The prompt stays open while jobs work: a new request is never refused for that.
    assert!(rt.state.ai_panel.open);

    click(&mut rt, &format!("job-{first}-stop"));
    assert_eq!(rt.state.working_jobs(), 1, "the stopped job is gone");
    assert!(!has(&rt, &format!("job-{first}-stop")));
    assert!(has(&rt, &format!("job-{second}-stop")));

    // The status bar Cancel button also cancels remaining working jobs when the panel is closed.
    rt.state.close_ai_panel();
    rt.frame(0.016);
    assert!(has(&rt, "cancel-ai"));
    click(&mut rt, "cancel-ai");
    assert_eq!(rt.state.working_jobs(), 0, "Cancel stops the working job");
}

#[test]
fn the_fonts_share_one_row_and_pressing_one_sets_the_selected_text() {
    let mut s = state();
    let mut note = crate::scene::Element::new("text", 300.0, 300.0);
    note.id = "note".into();
    (note.w, note.h) = (200.0, 40.0);
    note.label = Some("Hello".into());
    s.store.document.elements.push(note);
    s.selected = vec!["note".into()];
    let mut rt = rt_for(s);
    let tops: Vec<f32> = ["sans", "hand", "mono", "serif"]
        .iter()
        .map(|font| rect_of(&rt, &format!("font-choice-{font}"))[1])
        .collect();
    assert!(tops.iter().all(|&top| top == tops[0]), "{tops:?}");
    for (key, font) in [
        ("font-choice-hand", crate::scene::Font::Hand),
        ("font-choice-serif", crate::scene::Font::Serif),
    ] {
        click(&mut rt, key);
        let note = rt
            .state
            .store
            .document
            .elements
            .iter()
            .find(|e| e.id == "note");
        assert_eq!(note.and_then(|e| e.style.font), Some(font), "{key}");
    }
}

#[test]
fn minimap_auto_shows_for_large_or_offscreen_boards_and_shifts_status_cleanly() {
    #[inline(never)]
    fn assert_minimap(s: AppState, expected: bool, check_status_left: bool) {
        let rt = rt_sized(s, 1280.0, 800.0);
        assert_eq!(has(&rt, "minimap"), expected);
        if check_status_left {
            let minimap = rect_of(&rt, "minimap");
            let status = rect_of(&rt, "status");
            assert!(
                !overlaps(minimap, status),
                "status {status:?} overlaps minimap {minimap:?}"
            );
            assert!(
                status[0] + status[2] <= minimap[0],
                "status {status:?} should sit to the left of minimap {minimap:?}"
            );
        }
    }

    // Empty document: hidden.
    assert_minimap(state(), false, false);

    // Small document fully inside viewport: auto-hidden.
    let mut s_small = state();
    s_small
        .store
        .document
        .elements
        .push(rect_at("a", 300.0, 300.0));
    assert_minimap(s_small, false, false);

    // Small document extending past the viewport: auto-shown.
    let mut s_off = state();
    s_off
        .store
        .document
        .elements
        .push(rect_at("a", 300.0, 300.0));
    s_off
        .store
        .document
        .elements
        .push(rect_at("far", 2400.0, 1400.0));
    assert_minimap(s_off, true, true);

    // >= 20 elements fully inside viewport: auto-shown.
    let mut s_many = state();
    for i in 0..20 {
        s_many.store.document.elements.push(rect_at(
            &format!("e{i}"),
            200.0 + (i % 5) as f32 * 40.0,
            200.0 + (i / 5) as f32 * 40.0,
        ));
    }
    assert_minimap(s_many, true, false);
}

#[test]
fn minimap_toggles_via_button_shortcut_and_close_button() {
    let mut s = state();
    s.store.document.elements.push(rect_at("a", 300.0, 300.0));
    let mut rt = rt_sized(s, 1280.0, 800.0);
    assert!(!has(&rt, "minimap"));

    // Toggle on via bottom-left Map button.
    click(&mut rt, "minimap-toggle");
    assert!(has(&rt, "minimap"));

    // Dismiss via the minimap's own × button.
    click(&mut rt, "minimap-close");
    assert!(!has(&rt, "minimap"));

    // Toggle on and off via Alt+M shortcut.
    let alt_m = rune::KeyEvent {
        key: rune::Key::Text("m".into()),
        mods: rune::Mods {
            alt: true,
            ..Default::default()
        },
    };
    rt.key(alt_m.clone());
    rt.frame(0.02);
    assert!(has(&rt, "minimap"));
    rt.key(alt_m);
    rt.frame(0.02);
    assert!(!has(&rt, "minimap"));
}

#[test]
fn minimap_toggles_and_shows_empty_state_when_nothing_is_drawn() {
    let mut rt = rt_sized(state(), 1280.0, 800.0);
    assert!(!has(&rt, "minimap"));

    // Clicking Map on an empty canvas opens the minimap with its empty hint and viewport box.
    click(&mut rt, "minimap-toggle");
    assert!(has(&rt, "minimap"));
    assert!(has(&rt, "minimap-empty"));
    assert!(rt.state.camera.minimap_transform().is_some());

    // Clicking inside the empty minimap navigates without errors.
    let map = rect_of(&rt, "minimap-canvas");
    rt.pointer_down(map[0] + map[2] * 0.75, map[1] + map[3] * 0.75);
    rt.pointer_up(map[0] + map[2] * 0.75, map[1] + map[3] * 0.75);
    rt.frame(0.02);
    assert!(has(&rt, "minimap"));

    // Drawing an element transitions the open minimap out of its empty state.
    click(&mut rt, "tool-rect");
    drag(&mut rt, [400.0, 300.0], [560.0, 410.0]);
    assert!(has(&rt, "minimap"));
    assert!(!has(&rt, "minimap-empty"));

    // Clicking Map again closes the minimap.
    click(&mut rt, "minimap-toggle");
    assert!(!has(&rt, "minimap"));
}

#[test]
fn minimap_click_drag_double_click_and_wheel_navigate_without_leaking_to_canvas() {
    let mut s = state();
    s.store.document.elements.push(rect_at("origin", 0.0, 0.0));
    s.store
        .document
        .elements
        .push(rect_at("far", 3000.0, 2000.0));
    s.minimap_visible = Some(true);
    let mut rt = rt_sized(s, 1280.0, 800.0);
    assert!(has(&rt, "minimap-canvas"));
    let map = rect_of(&rt, "minimap-canvas");
    let tf = rt.state.camera.minimap_transform().expect("transform set");
    // Navigation centres in the unobstructed rect (clear of the open panels), not the
    // whole-window centre, so the clicked point lands there even with panels open.
    // The rect is read after each move's frame, once the panels are measured.

    // 1. Click near bottom-right of minimap (near "far") -> centres camera there & doesn't select.
    let target_local = [map[2] * 0.8, map[3] * 0.8];
    let want_world = tf.map_to_world(target_local);
    let click_x = map[0] + target_local[0];
    let click_y = map[1] + target_local[1];
    rt.pointer_down(click_x, click_y);
    rt.pointer_up(click_x, click_y);
    rt.frame(0.02);
    let rect = rt.state.unobstructed_canvas_rect();
    let centre = [(rect[0] + rect[2]) / 2.0, (rect[1] + rect[3]) / 2.0];
    let center_after_click = rt.state.screen_to_world(centre[0], centre[1]);
    assert!(
        (center_after_click[0] - want_world[0]).abs() < 5.0
            && (center_after_click[1] - want_world[1]).abs() < 5.0,
        "click jump missed: got {center_after_click:?}, want {want_world:?}"
    );
    assert!(
        rt.state.selected.is_empty(),
        "minimap click must not hit canvas"
    );

    // 2. Drag across minimap -> pans camera smoothly to the dragged world point.
    let drag_end_local = [map[2] * 0.25, map[3] * 0.25];
    let want_drag_world = tf.map_to_world(drag_end_local);
    drag(
        &mut rt,
        [map[0] + map[2] * 0.7, map[1] + map[3] * 0.7],
        [map[0] + drag_end_local[0], map[1] + drag_end_local[1]],
    );
    let rect = rt.state.unobstructed_canvas_rect();
    let centre = [(rect[0] + rect[2]) / 2.0, (rect[1] + rect[3]) / 2.0];
    let center_after_drag = rt.state.screen_to_world(centre[0], centre[1]);
    assert!(
        (center_after_drag[0] - want_drag_world[0]).abs() < 5.0
            && (center_after_drag[1] - want_drag_world[1]).abs() < 5.0,
        "drag pan missed: got {center_after_drag:?}, want {want_drag_world:?}"
    );
    assert!(!rt.state.minimap_dragging);

    // 3. Wheel over minimap -> zooms in around the mapped world point without panning away.
    let zoom_before = rt.state.store.document.viewport.zoom;
    let wheel_x = map[0] + map[2] * 0.5;
    let wheel_y = map[1] + map[3] * 0.5;
    let mapped_world = tf.map_to_world([map[2] * 0.5, map[3] * 0.5]);
    let screen_before = rt.state.world_to_screen(mapped_world[0], mapped_world[1]);
    rt.wheel_event(rune::WheelEvent::new(0.0, 120.0).at(wheel_x, wheel_y));
    rt.frame(0.02);
    assert!(
        rt.state.store.document.viewport.zoom > zoom_before,
        "wheel over minimap should zoom in"
    );
    let screen_after = rt.state.world_to_screen(mapped_world[0], mapped_world[1]);
    assert!(
        (screen_after[0] - screen_before[0]).abs() < 1.0
            && (screen_after[1] - screen_before[1]).abs() < 1.0,
        "wheel over minimap should keep the mapped world point fixed: {screen_before:?} -> {screen_after:?}"
    );

    // 4. Double-click on minimap -> Fit all content.
    rt.pointer_down(wheel_x, wheel_y);
    rt.pointer_up(wheel_x, wheel_y);
    rt.frame(0.05);
    rt.pointer_down(wheel_x, wheel_y);
    rt.pointer_up(wheel_x, wheel_y);
    rt.frame(0.05);
    // After Fit, both origin (0,0) and far (3000,2000) lie inside the 1280x800 window.
    let p0 = rt.state.world_to_screen(0.0, 0.0);
    let p1 = rt.state.world_to_screen(3000.0, 2000.0);
    assert!(
        p0[0] >= 0.0 && p0[1] >= 0.0 && p1[0] <= 1280.0 && p1[1] <= 800.0,
        "double-click should Fit all content: p0={p0:?}, p1={p1:?}"
    );
}

#[test]
fn right_side_panels_stay_clear_of_minimap_and_short_windows_hide_minimap() {
    let mut s = state();
    for i in 0..30 {
        s.store
            .document
            .elements
            .push(rect_at(&format!("r{i}"), i as f32 * 80.0, i as f32 * 40.0));
    }
    s.layers_panel = true;
    let rt = rt_sized(s, 1280.0, 800.0);
    let layers = rect_of(&rt, "layers-panel");
    let minimap = rect_of(&rt, "minimap");
    assert!(
        !overlaps(layers, minimap) && layers[1] + layers[3] <= minimap[1],
        "layers-panel {layers:?} overlaps minimap {minimap:?}"
    );

    // On short windows (< 520 pt) with a right-side panel open, minimap hides automatically.
    let mut s_short = state();
    for i in 0..25 {
        s_short
            .store
            .document
            .elements
            .push(rect_at(&format!("r{i}"), i as f32 * 80.0, 0.0));
    }
    s_short.layers_panel = true;
    let rt_short = rt_sized(s_short, 1000.0, 500.0);
    assert!(!has(&rt_short, "minimap"));

    // Same for ai-panel on normal and short windows.
    let mut s_ai = state();
    for i in 0..25 {
        s_ai.store
            .document
            .elements
            .push(rect_at(&format!("r{i}"), i as f32 * 80.0, 0.0));
    }
    s_ai.show_prompt();
    let rt_ai = rt_sized(s_ai, 1280.0, 800.0);
    let ai = rect_of(&rt_ai, "ai-panel");
    let minimap = rect_of(&rt_ai, "minimap");
    assert!(
        !overlaps(ai, minimap) && ai[1] + ai[3] <= minimap[1],
        "ai-panel {ai:?} overlaps minimap {minimap:?}"
    );
}

// ---- Slides: the replay bar chip, the export style and the Scenes panel fields ----

#[test]
fn the_replay_bar_offers_draw_or_slides_and_slides_hides_the_speed_presets() {
    let mut s = state();
    s.store = crate::scene::Store::new(crate::app::tests::slide_deck()).unwrap();
    s.canvas_size = [640.0, 400.0];
    let mut rt = rt_sized(s, 1440.0, 900.0);
    rt.state.open_replay();
    rt.frame(0.02);
    assert!(has(&rt, "replay-style-draw") && has(&rt, "replay-style-slides"));
    assert!(has(&rt, "replay-speed-1x"), "Draw has the speed presets");

    click(&mut rt, "replay-style-slides");
    rt.frame(0.02);
    assert_eq!(
        rt.state.replay_bar.as_ref().unwrap().style,
        crate::scene_plan::Style::Slides
    );
    assert!(
        !has(&rt, "replay-speed-1x"),
        "Slides draws nothing, so no speed"
    );
    assert!(
        has(&rt, "replay-hold-reset"),
        "the slide time stepper stays"
    );
    // The bar stays inside the window with the chip and the slide time on it.
    let [x, _, w, _] = rect_of(&rt, "replay-bar");
    assert!(
        x >= 0.0 && x + w <= 1440.0,
        "the bar fits the window: {x} {w}"
    );
    let [bx, _, bw, _] = rect_of(&rt, "replay-close");
    assert!(bx + bw <= x + w, "Close stays inside the bar");

    click(&mut rt, "replay-style-draw");
    rt.frame(0.02);
    assert!(has(&rt, "replay-speed-1x"), "Draw brings the speeds back");
}

#[test]
fn the_export_dialog_offers_draw_or_slides_for_a_video_that_follows_scenes() {
    let mut s = state();
    s.store = crate::scene::Store::new(crate::app::tests::slide_deck()).unwrap();
    s.open_export(crate::app::ExportFormat::Mp4);
    let mut rt = rt_sized(s, 1440.0, 900.0);
    rt.frame(0.02);
    assert!(has(&rt, "export-style-draw") && has(&rt, "export-style-slides"));
    assert!(
        has(&rt, "export-scene-hold"),
        "Draw keeps the hold under the camera"
    );

    click(&mut rt, "export-style-slides");
    rt.frame(0.02);
    assert_eq!(rt.state.export.style, crate::scene_plan::Style::Slides);
    assert!(has(&rt, "export-pace-natural") && has(&rt, "export-slide-time"));
    assert!(!has(&rt, "export-speed"), "Slides offers no speed");
    assert!(!has(&rt, "export-pen"), "nothing is drawn, so no pen");
    assert!(
        !has(&rt, "export-scene-hold"),
        "the slide time is in the REPLAY section"
    );

    // A length still works, and the field is seconds.
    click(&mut rt, "export-pace-length");
    rt.frame(0.02);
    assert!(has(&rt, "export-seconds"));

    // A PNG has no camera, so no style.
    click(&mut rt, "export-cancel");
    let mut s = state();
    s.store = crate::scene::Store::new(crate::app::tests::slide_deck()).unwrap();
    s.open_export(crate::app::ExportFormat::Png);
    let mut rt = rt_sized(s, 1440.0, 900.0);
    rt.frame(0.02);
    assert!(!has(&rt, "export-style-slides"));
}

#[test]
fn the_scenes_panel_sets_each_scenes_show_for_and_the_drawing_slide_time() {
    let mut s = state();
    s.layers_panel = true;
    s.scenes_layer = true;
    for (id, order, x) in [("a", 1, 0.0), ("b", 2, 400.0), ("c", 3, 800.0)] {
        s.store
            .document
            .elements
            .push(scene_at(id, order, x, 0.0, 300.0, 188.0));
    }
    let mut rt = rt_sized(s, 1440.0, 900.0);
    assert!(
        has(&rt, "scene-show-for-1"),
        "each row shows its time on screen"
    );
    assert!(
        has(&rt, "slides-show-for"),
        "the drawing's slide time is listed"
    );

    let steps = history_len(&rt);
    click(&mut rt, "scene-show-for-more-1");
    assert_eq!(
        scene_element(&rt, "a").scene.as_ref().unwrap().show_for,
        Some(5.5)
    );
    assert_eq!(history_len(&rt), steps + 1, "one undo step");

    click(&mut rt, "scene-show-for-reset-1");
    assert_eq!(
        scene_element(&rt, "a").scene.as_ref().unwrap().show_for,
        None
    );

    click(&mut rt, "slides-show-for-more");
    assert_eq!(
        rt.state
            .store
            .document
            .meta
            .slides
            .as_ref()
            .and_then(|slides| slides.show_for),
        Some(5.5),
        "the drawing default is written to meta.slides"
    );
    click(&mut rt, "slides-show-for-reset");
    assert_eq!(crate::scenes::slide_default(&rt.state.store.document), None);

    let panel = rect_of(&rt, "layers-panel");
    for key in [
        "scene-show-for-more-1",
        "scene-show-for-reset-1",
        "slides-show-for-more",
        "slides-show-for-reset",
    ] {
        let r = rect_of(&rt, key);
        assert!(
            r[0] >= panel[0] && r[0] + r[2] <= panel[0] + panel[2] + 0.5,
            "{key} overflows layers-panel: {r:?} vs {panel:?}"
        );
    }
}

// ---- Narrow windows: the replay bar, the Scenes steppers and the presenter HUD ----

/// The slide deck, with its first scene given a long label, for the narrow-window checks.
fn long_label_deck() -> AppState {
    let mut s = state();
    let mut doc = crate::app::tests::slide_deck();
    if let Some(scene) = doc.elements.iter_mut().find(|e| e.id == "s1") {
        scene.label =
            Some("A very long scene label that keeps going well past any sensible width".into());
    }
    s.store = crate::scene::Store::new(doc).unwrap();
    s.canvas_size = [640.0, 400.0];
    s
}

/// Whether the rectangle inner lies inside outer, to within half a pixel.
fn contained(inner: [f32; 4], outer: [f32; 4]) -> bool {
    inner[0] >= outer[0] - 0.5
        && inner[1] >= outer[1] - 0.5
        && inner[0] + inner[2] <= outer[0] + outer[2] + 0.5
        && inner[1] + inner[3] <= outer[1] + outer[3] + 0.5
}

#[test]
fn the_replay_bar_fits_narrow_windows_in_both_styles_and_clears_the_view_controls() {
    for (w, h) in [
        (600.0, 600.0),
        (800.0, 600.0),
        (1000.0, 700.0),
        (1400.0, 900.0),
    ] {
        for slides in [false, true] {
            let mut rt = rt_sized(long_label_deck(), w, h);
            rt.state.open_replay();
            rt.frame(0.02);
            if slides {
                click(&mut rt, "replay-style-slides");
                rt.frame(0.02);
            }
            let bar = rect_of(&rt, "replay-bar");
            let label = format!("{w}x{h} slides={slides}");
            assert!(
                contained(bar, [0.0, 0.0, w, h]),
                "{label}: the bar {bar:?} runs past the window"
            );
            for key in [
                "replay-play",
                "replay-clock",
                "replay-pencil",
                "replay-style-draw",
                "replay-style-slides",
                "replay-hold-more",
                "replay-export",
                "replay-close",
                "replay-track",
            ] {
                let r = rect_of(&rt, key);
                assert!(
                    contained(r, bar),
                    "{label}: {key} {r:?} leaves the bar {bar:?}"
                );
            }
            if !slides {
                assert!(
                    contained(rect_of(&rt, "replay-speed-4x"), bar),
                    "{label}: the 4× preset fits"
                );
                assert!(
                    contained(rect_of(&rt, "replay-speed-10x"), bar),
                    "{label}: the 10× preset fits"
                );
                if w <= 600.0 {
                    let speed = rect_of(&rt, "replay-speed-10x");
                    let hold = rect_of(&rt, "replay-hold-more");
                    let pencil = rect_of(&rt, "replay-pencil");
                    assert!(
                        speed[1] + speed[3] < hold[1],
                        "{label}: pace and holds use separate rows"
                    );
                    assert!(
                        (hold[1] - pencil[1]).abs() < 1.0,
                        "{label}: pencil shares the holds row"
                    );
                }
            }
            // The bar keeps clear of the bottom-left view controls. Below the one-row width it also
            // clears the bottom-right status, whose box spans most of the bottom edge.
            let zoom = rect_of(&rt, "zoom-out");
            let minimap = rect_of(&rt, "minimap-toggle");
            let view = [zoom[0], zoom[1], minimap[0] + minimap[2] - zoom[0], zoom[3]];
            assert!(
                !overlaps(bar, view),
                "{label}: the bar {bar:?} covers the view controls {view:?}"
            );
            if w < 1240.0 {
                let status = rect_of(&rt, "status");
                assert!(
                    !overlaps(bar, status),
                    "{label}: the bar {bar:?} covers the status {status:?}"
                );
            }
        }
    }
}

#[test]
fn the_replay_bar_keeps_its_one_row_layout_on_a_wide_window() {
    // Wide enough for the scenes bar (980) beside the bottom-left controls, projects button
    // included (they end at 454); narrower windows take the stacked form instead.
    let mut rt = rt_sized(long_label_deck(), 1560.0, 900.0);
    rt.state.open_replay();
    rt.frame(0.02);
    let [x, y, _, _] = rect_of(&rt, "replay-bar");
    assert!(x >= 454.0, "the bar starts beside the view controls: {x}");
    assert!(
        (y - 804.0).abs() < 0.5,
        "the bar sits on its usual line: {y}"
    );
    let [_, play_y, _, _] = rect_of(&rt, "replay-play");
    let [_, close_y, _, _] = rect_of(&rt, "replay-close");
    assert!((play_y - close_y).abs() < 0.5, "wide: one row of controls");
}

#[test]
fn the_scene_steppers_share_their_columns_on_every_row() {
    let mut s = long_label_deck();
    s.layers_panel = true;
    s.scenes_layer = true;
    let mut rt = rt_sized(s, 1440.0, 900.0);
    rt.frame(0.02);
    let x = |rt: &Runtime<AppState>, key: &str| rect_of(rt, key)[0];
    let right = |rt: &Runtime<AppState>, key: &str| {
        let [rx, _, rw, _] = rect_of(rt, key);
        rx + rw
    };
    let first = (
        x(&rt, "scene-speed-less-1"),
        x(&rt, "scene-speed-more-1"),
        x(&rt, "scene-hold-less-1"),
        x(&rt, "scene-show-for-less-1"),
        x(&rt, "scene-show-for-more-1"),
        right(&rt, "scene-show-for-reset-1"),
    );
    for n in 2..=3 {
        let row = (
            x(&rt, &format!("scene-speed-less-{n}")),
            x(&rt, &format!("scene-speed-more-{n}")),
            x(&rt, &format!("scene-hold-less-{n}")),
            x(&rt, &format!("scene-show-for-less-{n}")),
            x(&rt, &format!("scene-show-for-more-{n}")),
            right(&rt, &format!("scene-show-for-reset-{n}")),
        );
        assert_eq!(
            row, first,
            "scene {n}'s steppers sit in the same columns as scene 1's"
        );
    }
    // The Auto button sits inside its row, and the value columns are identical too.
    let row = rect_of(&rt, "scene-row-1");
    assert!(
        right(&rt, "scene-show-for-reset-1") <= row[0] + row[2] + 0.5,
        "Auto stays inside the scene row"
    );
    assert!(
        (x(&rt, "scene-speed-less-1") - x(&rt, "scene-show-for-less-1")).abs() < 0.5,
        "Speed and Show for share the − column"
    );
}

#[test]
fn the_presenter_hud_keeps_every_control_inside_its_panel_at_narrow_widths() {
    for (w, h) in [(800.0, 600.0), (900.0, 700.0), (1400.0, 900.0)] {
        let mut s = long_label_deck();
        s.start_presenting(&mut rune::Tx::default());
        let mut rt = rt_sized(s, w, h);
        rt.frame(0.02);
        let hud = rect_of(&rt, "present-hud");
        assert!(
            contained(hud, [0.0, 0.0, w, h]),
            "{w}: the HUD {hud:?} runs past the window"
        );
        for key in [
            "present-prev",
            "present-next",
            "present-play",
            "present-time-less",
            "present-time-more",
            "present-notes-toggle",
            "present-loop",
            "present-replay",
            "present-controls",
            "present-exit",
        ] {
            let r = rect_of(&rt, key);
            assert!(contained(r, hud), "{w}: {key} {r:?} leaves the HUD {hud:?}");
        }
    }
}

#[test]
fn the_pages_presenter_bar_shows_only_slide_navigation_and_the_cycle_button() {
    for (w, h) in [(800.0, 600.0), (900.0, 700.0), (1400.0, 900.0)] {
        let mut s = long_label_deck();
        s.start_presenting(&mut rune::Tx::default());
        let mut rt = rt_sized(s, w, h);
        rt.key(key(rune::Key::Text("h".into())));
        rt.frame(0.02);
        assert!(
            rt.state.presenting(),
            "H is a presenter key, not an exit or an edit"
        );

        let hud = rect_of(&rt, "present-hud");
        assert!(
            contained(hud, [0.0, 0.0, w, h]),
            "{w}: the HUD {hud:?} runs past the window"
        );
        // rect_of gives [x, y, width, height].
        assert!(
            (hud[2] - 340.0).abs() < 0.5,
            "{w}: the Pages bar is 340 wide, got {hud:?}"
        );
        for key in ["present-prev", "present-next", "present-controls"] {
            let r = rect_of(&rt, key);
            assert!(contained(r, hud), "{w}: {key} {r:?} leaves the HUD {hud:?}");
        }
        for key in [
            "present-play",
            "present-time-less",
            "present-time-more",
            "present-notes-toggle",
            "present-loop",
            "present-replay",
            "present-exit",
        ] {
            assert!(!has(&rt, key), "{w}: {key} is not in the Pages bar");
        }
    }
}

#[test]
fn replay_motion_starts_the_inline_preview_of_the_previewed_slide() {
    let mut s = long_label_deck();
    s.open_presentation_settings();
    // Tall enough for the slides list to sit inside the panel's scroll fold below narration.
    let mut rt = rt_sized(s, 1400.0, 1550.0);
    rt.frame(0.02);
    assert!(
        has(&rt, "scene-thumb-s1"),
        "the live preview is a real miniature"
    );
    assert!(
        !has(&rt, "presentation-motion-status"),
        "no motion preview before Replay motion"
    );
    click(&mut rt, "presentation-motion-play");
    assert!(
        rt.state.presentation_motion().is_some(),
        "Replay motion starts the inline preview"
    );
    rt.frame(0.02);
    assert!(
        has(&rt, "presentation-motion-status"),
        "the running preview says so in the panel"
    );
    // Choosing another slide stops it: the finished miniature takes the box back.
    click(&mut rt, "presentation-slide-preview-2");
    assert!(
        rt.state.presentation_motion().is_none(),
        "switching slides cancels the motion preview"
    );
    assert!(
        !has(&rt, "presentation-motion-status"),
        "and its status line goes with it"
    );
}

#[test]
fn the_hidden_presenter_bar_draws_no_hud_and_its_hint_comes_and_goes_with_h() {
    let (w, h) = (1200.0, 800.0);
    let mut s = long_label_deck();
    s.start_presenting(&mut rune::Tx::default());
    let mut rt = rt_sized(s, w, h);
    rt.key(key(rune::Key::Text("h".into())));
    rt.key(key(rune::Key::Text("h".into())));
    rt.frame(0.02);
    assert!(!has(&rt, "present-hud"), "a hidden bar draws no HUD");
    assert!(
        has(&rt, "present-hidden-hint"),
        "the hint says how to show it"
    );
    let hint = rect_of(&rt, "present-hidden-hint");
    assert!(
        contained(hint, [0.0, 0.0, w, h]),
        "the hint {hint:?} runs past the window"
    );

    rt.key(key(rune::Key::Text("h".into())));
    rt.frame(0.02);
    assert!(has(&rt, "present-hud"), "H shows the full bar again");
    assert!(!has(&rt, "present-hidden-hint"), "and the hint goes");
}

#[test]
fn a_replay_hides_the_hidden_bar_hint_so_the_two_hints_never_overlap() {
    let (w, h) = (1200.0, 800.0);
    let mut s = long_label_deck();
    s.start_presenting(&mut rune::Tx::default());
    let mut rt = rt_sized(s, w, h);
    rt.key(key(rune::Key::Text("h".into())));
    rt.key(key(rune::Key::Text("h".into())));
    rt.frame(0.02);
    assert!(has(&rt, "present-hidden-hint"));
    rt.key(key(rune::Key::Text("r".into())));
    rt.frame(0.02);
    assert!(has(&rt, "present-hint"), "the replay shows its own hint");
    assert!(
        !has(&rt, "present-hidden-hint"),
        "and the hidden bar's hint gives way to it"
    );
}

#[test]
fn ai_panel_scrolls_and_never_overlaps_minimap_with_multiple_jobs_on_small_screen() {
    use crate::app::tests::start_job_in;
    use crate::claims::Area;
    for (w, h) in [(800.0, 540.0), (900.0, 600.0)] {
        let mut s = state();
        for i in 0..25 {
            s.store
                .document
                .elements
                .push(rect_at(&format!("r{i}"), i as f32 * 80.0, 0.0));
        }
        start_job_in(&mut s, "ses_1", Area::Region([-10.0, -10.0, 150.0, 150.0]));
        start_job_in(&mut s, "ses_2", Area::Region([490.0, -10.0, 650.0, 150.0]));
        s.show_prompt();
        let rt = rt_sized(s, w, h);
        assert!(has(&rt, "ai-panel-scroll"), "{w}x{h}: missing scroll box");
        assert!(has(&rt, "minimap"), "{w}x{h}: minimap should be shown");
        let ai = rect_of(&rt, "ai-panel");
        let minimap = rect_of(&rt, "minimap");
        assert!(
            contained(ai, [0.0, 0.0, w, h]),
            "{w}x{h}: ai-panel {ai:?} outside window"
        );
        assert!(
            !overlaps(ai, minimap) && ai[1] + ai[3] <= minimap[1],
            "{w}x{h}: ai-panel {ai:?} overlaps minimap {minimap:?}"
        );
    }
}

#[test]
fn region_bar_never_overlaps_ai_panel_on_small_screen() {
    for (w, h) in [(800.0, 540.0), (900.0, 600.0)] {
        let mut s = state();
        s.store.document.elements.push(rect_at("a", 500.0, 180.0));
        s.set_region([460.0, 160.0, 820.0, 340.0]);
        s.show_prompt();
        let rt = rt_sized(s, w, h);
        assert!(has(&rt, "region-bar") && has(&rt, "ai-panel"));
        let bar = rect_of(&rt, "region-bar");
        let ai = rect_of(&rt, "ai-panel");
        assert!(
            contained(bar, [0.0, 0.0, w, h]),
            "{w}x{h}: region-bar {bar:?} outside window"
        );
        assert!(
            !overlaps(bar, ai),
            "{w}x{h}: region-bar {bar:?} overlaps ai-panel {ai:?}"
        );
    }
}

#[test]
fn small_screen_scales_ui_down_while_desktop_stays_unscaled() {
    assert_eq!(view::ui_scale(1440.0, 900.0), 1.0);
    assert!(view::ui_scale(900.0, 600.0) < 1.0);

    let mut s_desktop = state();
    s_desktop.show_prompt();
    let rt_desktop = rt_sized(s_desktop, 1440.0, 900.0);

    let mut s_small = state();
    s_small.show_prompt();
    let rt_small = rt_sized(s_small, 800.0, 540.0);

    let desktop_w = rect_of(&rt_desktop, "ai-panel")[2];
    let small_w = rect_of(&rt_small, "ai-panel")[2];
    assert!(
        small_w < desktop_w,
        "small-screen ai-panel {small_w} should be narrower than desktop {desktop_w}"
    );
}

#[test]
fn file_menu_fits_window_scales_down_and_scrolls_to_export() {
    use crate::app::Popover;
    use crate::app::files::{Preview, THUMB_NONE};
    use std::sync::{Arc, OnceLock, atomic::AtomicU8};

    let make_previews = || {
        (0..5)
            .map(|i| Preview {
                path: format!("/tmp/drawing-{i}.json").into(),
                label: format!("Drawing {i} — App Design"),
                at: 1000,
                missing: false,
                thumb: Arc::new(OnceLock::new()),
                state: Arc::new(AtomicU8::new(THUMB_NONE)),
            })
            .collect::<Vec<_>>()
    };

    let mut s_desktop = state();
    s_desktop.menu_previews = make_previews();
    s_desktop.popover = Some(Popover::FileMenu);
    let rt_desktop = rt_sized(s_desktop, 1440.0, 900.0);
    let desktop_menu = rect_of(&rt_desktop, "file-menu");

    for (w, h) in [(1200.0, 700.0), (800.0, 540.0), (420.0, 350.0)] {
        let mut s = state();
        s.menu_previews = make_previews();
        s.popover = Some(Popover::FileMenu);
        let mut rt = rt_sized(s, w, h);
        assert!(has(&rt, "file-menu-scroll"), "{w}x{h}: missing scroll box");
        let menu = rect_of(&rt, "file-menu");
        assert!(
            contained(menu, [0.0, 0.0, w, h]),
            "{w}x{h}: file-menu {menu:?} overflows window"
        );
        if w < 1200.0 {
            assert!(
                menu[2] < desktop_menu[2],
                "{w}x{h}: file-menu width {} should scale down from desktop {}",
                menu[2],
                desktop_menu[2]
            );
        }
        let [sx, sy, sw, sh] = rect_of(&rt, "file-menu-scroll");
        rt.wheel(sx + sw / 2.0, sy + sh / 2.0, -2500.0);
        rt.frame(0.1);
        rt.frame(0.1);
        let export_item = rect_of(&rt, "menu-export");
        assert!(
            inside(export_item, menu),
            "{w}x{h}: menu-export {export_item:?} should scroll into file-menu {menu:?}"
        );
        click(&mut rt, "menu-export");
        assert_eq!(rt.state.modal, Modal::Export);
    }
}

#[test]
fn context_menu_scrolls_inside_short_window() {
    let mut s = state();
    s.store.document.elements.push(rect_at("a", 100.0, 100.0));
    s.store.document.elements.push(rect_at("b", 260.0, 100.0));
    s.selected = vec!["a".into(), "b".into()];
    s.context_menu = Some([80.0, 60.0]);
    let mut rt = rt_sized(s, 420.0, 350.0);
    let menu = rect_of(&rt, "context-menu");
    assert!(
        contained(menu, [0.0, 0.0, 420.0, 350.0]),
        "context-menu {menu:?} overflows short window"
    );
    let [sx, sy, sw, sh] = rect_of(&rt, "context-menu-scroll");
    rt.wheel(sx + sw / 2.0, sy + sh / 2.0, -2500.0);
    rt.frame(0.1);
    rt.frame(0.1);
    assert!(inside(rect_of(&rt, "context-Save as stamp"), menu));
}

/// Every row of a popover menu and every keycap inside it lies within the menu's width, so no
/// shortcut is pushed past the card's edge when the interface size or window changes.
#[test]
fn insert_and_more_tools_menus_keep_every_keycap_inside_the_card() {
    use crate::app::Popover;
    for (w, h) in [(1920.0, 1080.0), (1280.0, 800.0)] {
        for scale in [1.0_f32, 1.5, 2.0] {
            for (popover, menu_key) in [
                (Popover::DiagramMenu, "diagram-menu"),
                (Popover::MoreTools, "more-tools"),
            ] {
                let mut s = state();
                s.settings.interface_scale = scale;
                s.popover = Some(popover);
                let rt = rt_sized(s, w, h);
                let menu = rect_of(&rt, menu_key);
                let label = format!("{menu_key} at {w}x{h} scale {scale}");
                assert!(contained(menu, [0.0, 0.0, w, h]), "{label}: menu {menu:?}");
                let root = element_by_key(&rt, menu_key);
                let inside_menu_x =
                    |r: [f32; 4]| r[0] >= menu[0] - 0.5 && r[0] + r[2] <= menu[0] + menu[2] + 0.5;
                let mut keycaps = 0;
                for e in rt.elements() {
                    if !e.path.starts_with(&format!("{}/", root.path)) {
                        continue;
                    }
                    assert!(
                        inside_menu_x(e.rect),
                        "{label}: {:?} {:?} runs past the card {menu:?}",
                        e.key,
                        e.rect
                    );
                    if let Some(row_key) = e.key.as_deref().and_then(|k| k.strip_suffix("-keys")) {
                        keycaps += 1;
                        let row = element_by_key(&rt, row_key);
                        assert!(
                            contained(e.rect, row.rect),
                            "{label}: keycap {:?} leaves its row {:?}",
                            e.rect,
                            row.rect
                        );
                    }
                }
                assert!(keycaps >= 4, "{label}: only {keycaps} keycaps found");
            }
        }
    }
}

/// A selected copy of a stamp, recoloured green, with the stamp's palette tags.
fn stamp_copy_state(stamp_dir: &std::path::Path) -> AppState {
    let mut s = state();
    s.stamp_dir = Some(stamp_dir.to_path_buf());
    s.refresh_stamps();
    let mut copy = crate::scene::Element::new("rect", 100.0, 100.0);
    copy.id = "copy".into();
    (copy.w, copy.h) = (60.0, 40.0);
    copy.style.fill = "#00ff00".into();
    copy.style.stroke = "transparent".into();
    copy.palette = Some(crate::scene::PaletteTags {
        stamp: Some("Brand".into()),
        fill: Some("Colour 1".into()),
        stroke: None,
        text: None,
    });
    let mut document = s.store.document.clone();
    document.elements = vec![copy];
    s.commit(document);
    s.selected = vec!["copy".into()];
    s
}

#[test]
fn a_selected_stamp_copy_shows_its_stamp_colours_and_reset_and_the_library_has_edit() {
    let dir = std::env::temp_dir().join(format!(
        "crtalo-panel-stamps-{}",
        uuid::Uuid::new_v4().simple()
    ));
    let source = crate::assets::Assets::at(dir.join("source"));
    let mut stamp = crate::scene::Element::new("rect", 0.0, 0.0);
    (stamp.w, stamp.h) = (60.0, 40.0);
    stamp.style.fill = "#ff0000".into();
    stamp.style.stroke = "transparent".into();
    let library = dir.join("library");
    crate::stamps::save(&library, "Brand", vec![stamp], &source.folders(), None).expect("saves");

    let s = stamp_copy_state(&library);
    let rt = rt_sized(s, 1400.0, 1600.0);
    assert!(
        has(&rt, "stamp-colours"),
        "the Stamp colours section is shown"
    );
    assert!(has(&rt, "stamp-colour-colour-1"), "one swatch per entry");
    assert!(
        has(&rt, "stamp-colours-reset"),
        "the stamp is there, so it can reset"
    );
    assert!(!has(&rt, "stamp-colours-gone"));

    // The library's popover offers Edit beside Rename and Delete.
    let mut library_open = stamp_copy_state(&library);
    library_open.selected.clear();
    library_open.refresh_stamps();
    library_open.popover = Some(crate::app::Popover::Stamps);
    let slug = library_open.stamps[0].slug.clone();
    let rt = rt_sized(library_open, 1400.0, 1600.0);
    assert!(has(&rt, &format!("stamp-edit-{slug}")), "Edit is listed");
    assert!(has(&rt, &format!("stamp-rename-{slug}")));
    // The stamp is deleted: the section stays, with a note in place of the reset action.
    crate::stamps::delete(&library, &crate::stamps::slug_of("Brand")).expect("deletes");
    let gone = stamp_copy_state(&library);
    let rt = rt_sized(gone, 1400.0, 1600.0);
    assert!(has(&rt, "stamp-colours"));
    assert!(
        has(&rt, "stamp-colours-gone"),
        "the note says the stamp is gone"
    );
    assert!(!has(&rt, "stamp-colours-reset"));

    let _ = std::fs::remove_dir_all(&dir);
}

/// A picture at the window's left edge, selected: its bar must not cover the style panel beside it.
#[test]
fn the_picture_bar_stays_clear_of_the_style_panel_at_the_left_edge() {
    let mut s = state();
    let mut picture = crate::scene::Element::new("image", 0.0, 200.0);
    picture.id = "pic".into();
    (picture.w, picture.h) = (240.0, 160.0);
    picture.image = Some(crate::scene::ImageData {
        asset: "sha256-0000000000000000000000000000000000000000000000000000000000000000.png".into(),
        natural: [240.0, 160.0],
        ..Default::default()
    });
    s.store.document.elements.push(picture);
    s.selected = vec!["pic".into()];
    let rt = rt_sized(s, 1000.0, 700.0);
    let style = rect_of(&rt, "style-panel");
    let bar = rect_of(&rt, "image-tools");
    assert!(
        !overlaps(style, bar),
        "the picture bar {bar:?} covers the style panel {style:?}"
    );
    assert!(
        bar[0] >= 0.0 && bar[0] + bar[2] <= 1000.0,
        "the picture bar {bar:?} runs off the window"
    );
}

/// Two palette-named colours of a selection: each name sits under its swatch in a cell of fixed
/// width, cut short when long, so the names wrap to new lines instead of running into the panel's
/// edge or each other.
#[test]
fn stamp_colour_names_are_cut_to_their_cells_and_wrap_inside_the_style_panel() {
    use crate::scene::PaletteTags;
    let mut s = state();
    for (id, fill, colour, stroke) in [
        (
            "a",
            "Primary brand blue for buttons",
            "#1d4ed8",
            Some("Ink"),
        ),
        ("b", "Accent", "#f59e0b", None),
    ] {
        let mut e = crate::scene::Element::new("rect", 100.0, 100.0);
        e.id = id.into();
        (e.w, e.h) = (60.0, 40.0);
        e.style.fill = colour.into();
        e.style.stroke = "#111827".into();
        e.palette = Some(PaletteTags {
            stamp: Some("Brand".into()),
            fill: Some(fill.into()),
            stroke: stroke.map(Into::into),
            text: None,
        });
        s.store.document.elements.push(e);
    }
    s.selected = vec!["a".into(), "b".into()];
    let rt = rt_sized(s, 1400.0, 900.0);
    let panel = rect_of(&rt, "style-panel");
    let cell = |name: &str| {
        rect_of(
            &rt,
            &format!("stamp-colour-name-{}", crate::stamps::slug_of(name)),
        )
    };
    let long = cell("Primary brand blue for buttons");
    let ink = cell("Ink");
    let accent = cell("Accent");
    for (name, r) in [("long", long), ("Ink", ink), ("Accent", accent)] {
        assert!(r[2] <= 64.5, "{name} cell {r:?} is wider than its cell");
        assert!(
            r[0] >= panel[0] && r[0] + r[2] <= panel[0] + panel[2],
            "{name} cell {r:?} runs past the style panel {panel:?}"
        );
    }
    assert!(
        !overlaps(long, ink) && !overlaps(ink, accent) && !overlaps(long, accent),
        "names run into each other: {long:?} {ink:?} {accent:?}"
    );
    assert!(
        (long[1] - ink[1]).abs() < 0.5,
        "two swatches share a line when the panel has room: {long:?} {ink:?}"
    );
}

#[test]
fn a_workspace_lease_is_framed_on_the_canvas_and_its_row_offers_release() {
    use crate::app::tests::{LEASED_WORKSPACE, lease_record, lease_test_root, window_with_lease};
    let root = lease_test_root("panel");
    let (mut s, document) = window_with_lease(&root, [-10.0, -10.0, 300.0, 300.0]);
    s.ai_panel.open = true;
    let mut rt = rt_sized(s, 1200.0, 1000.0);
    let frame = format!("lease-frame-{LEASED_WORKSPACE}");
    let row = format!("lease-{LEASED_WORKSPACE}");
    assert!(has(&rt, &frame), "the leased area is framed on the canvas");
    assert!(has(&rt, &format!("lease-label-{LEASED_WORKSPACE}")));
    assert!(has(&rt, &row), "the AI panel lists the lease");
    click(&mut rt, &format!("{row}-release"));
    assert!(rt.state.workspace_leases.shown.is_empty());
    assert_eq!(lease_record(&document)["released"], true);
    rt.frame(0.02);
    assert!(!has(&rt, &row), "the row goes with the lease");
    assert!(!has(&rt, &frame), "and so does its frame");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn share_button_starts_live_session_copies_link_and_opens_popover() {
    let clipboard = rune::clipboard::memory();
    let mut rt = rt_sized(state(), 1280.0, 800.0);
    rt.poll = Some(crate::app::poll);
    rt.use_clipboard(&clipboard);
    assert!(has(&rt, "share-toggle"));
    click(&mut rt, "share-toggle");
    assert_eq!(
        rt.state.modal,
        Modal::ShareChoice,
        "Share offers the chooser first"
    );
    click(&mut rt, "share-choice-quick");
    assert!(
        rt.state.is_collab_host(),
        "A quick link starts a HostSession"
    );
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while std::time::Instant::now() < deadline && rt.state.collab.share_link().is_none() {
        rt.frame(0.02);
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let copied = clipboard.text().expect("Share copied the join link");
    assert!(
        crate::collab::looks_like_share_link(&copied),
        "copied link should be a crtalo://join/ ticket: {}",
        copied.as_str()
    );
    assert!(has(&rt, "share-popover"), "Share popover opens");
    assert!(has(&rt, "share-access-rw"));
    assert!(has(&rt, "share-access-ro"));
    click(&mut rt, "share-stop");
    assert!(!rt.state.is_collab_host(), "Stop sharing ends the session");
    assert!(!has(&rt, "share-popover"));
}

#[test]
fn a_live_guest_copy_shows_the_open_or_stay_choice() {
    let mut rt = rt_sized(state(), 1280.0, 800.0);
    rt.update(|s, _| s.modal = Modal::CopyChoice);
    rt.frame(0.02);
    assert!(
        has(&rt, "copy-choice-open"),
        "the choice offers opening the copy"
    );
    assert!(
        has(&rt, "copy-choice-stay"),
        "the choice offers staying live"
    );
}

#[test]
fn an_ended_session_offers_a_local_copy_but_no_disconnect() {
    let mut rt = rt_sized(state(), 1280.0, 800.0);
    rt.update(|s, _| {
        s.collab.ended = Some("Host stopped sharing".into());
        s.collab.disconnected_reason = Some("Host stopped sharing".into());
        s.popover = Some(crate::app::Popover::Share);
    });
    rt.frame(0.02);
    assert!(has(&rt, "share-popover"));
    assert!(
        has(&rt, "share-save-copy"),
        "an ended window can save a copy"
    );
    assert!(
        !has(&rt, "share-disconnect"),
        "there is no session to disconnect from"
    );
}

#[test]
fn open_dialog_external_section_pastes_link_and_shows_connect() {
    let mut rt = rt_sized(state(), 1280.0, 800.0);
    click(&mut rt, "file-menu-trigger");
    click(&mut rt, "menu-open");
    assert!(has(&rt, "files-external"), "External sits in Open sidebar");
    click(&mut rt, "files-external");
    assert!(has(&rt, "files-external-pane"));
    assert!(has(&rt, "files-external-link"));
    assert!(has(&rt, "files-external-name"));
    rt.paste_content(rune::ClipboardContent::new("crtalo://join/abc123"));
    rt.frame(0.02);
    let link_text = rt
        .state
        .files
        .as_ref()
        .map(|d| d.external_link.text.clone())
        .unwrap_or_default();
    assert_eq!(link_text, "crtalo://join/abc123");
    let texts: Vec<String> = rt
        .elements()
        .iter()
        .filter_map(|e| e.text.clone())
        .collect();
    assert!(texts.iter().any(|t| t == "Connect"), "{texts:?}");
}

#[test]
fn remote_ai_claim_frame_and_calm_human_presence_render_on_canvas_and_ai_panel() {
    let mut s = state();
    s.store
        .document
        .elements
        .push(rect_at("box1", 120.0, 120.0));
    s.collab.my_peer_id = "host".into();
    s.collab.peers.push(crate::collab::PeerInfo {
        id: "peer_alex".into(),
        name: "Alex".into(),
        color_index: 1,
        is_host: false,
        transport: crate::collab::LinkTransport::DirectP2p,
        cursor: Some([220.0, 240.0]),
        selected: vec!["box1".into()],
        editing_text: true,
        online: true,
    });
    s.collab.room_jobs.push(crate::collab::RoomAiJob {
        job_id: "ai_alex_1".into(),
        peer_id: "peer_alex".into(),
        peer_name: "Alex".into(),
        color_index: 1,
        mode: crate::ai::Mode::Draw,
        label: "Draw service box".into(),
        area: crate::claims::Area::Region([80.0, 80.0, 340.0, 300.0]),
        status: crate::collab::RemoteJobStatus::Running,
        started_unix_ms: crate::collab::unix_now_ms(),
        preview_elements: Vec::new(),
        preview_removed: Vec::new(),
        merge: false,
    });
    s.ai_panel.open = true;
    let rt = rt_sized(s, 1280.0, 800.0);
    assert!(has(&rt, "remote-claim-ai_alex_1-frame"));
    assert!(has(&rt, "remote-claim-ai_alex_1-label"));
    assert!(has(&rt, "peer-sel-peer_alex-box1"));
    assert!(has(&rt, "peer-typing-peer_alex"));
    assert!(has(&rt, "peer-cursor-arrow-peer_alex"));
    assert!(has(&rt, "peer-cursor-name-peer_alex"));
    assert!(has(&rt, "remote-job-ai_alex_1"));
}

// ---- Merge review (app/merge.rs, view/merge.rs) ----

#[test]
fn a_conflict_shows_its_box_choice_bar_and_panel_row_and_apply_is_clickable() {
    let (_, ours, theirs) = crate::app::merge_tests::conflicting_pair();
    let mut s = state();
    s.store.document = ours;
    s.begin_merge(theirs, None, false, crate::app::merge::Stage::Choosing);
    let mut rt = rt_sized(s, 1400.0, 900.0);
    // The non-blocking Choosing panel comes first, with Manual merge and Place side-by-side.
    assert!(has(&rt, "merge-choose-manual"));
    assert!(has(&rt, "merge-separate"));
    assert!(!has(&rt, "merge-1-ours"), "action bars wait for Reviewing");
    click(&mut rt, "merge-choose-manual");
    assert!(has(&rt, "merge-box-1"), "one conflict box");
    assert!(has(&rt, "merge-1-ours"));
    assert!(has(&rt, "merge-1-theirs"));
    assert!(has(&rt, "merge-1-both"));
    assert!(has(&rt, "merge-1-ai"));
    assert!(has(&rt, "merge-1-edit"));
    assert!(has(&rt, "merge-row-1"), "the panel lists the hunk");
    assert!(has(&rt, "merge-panel"));
    // Choosing theirs, then Apply merge, applies the merge as one undo step.
    click(&mut rt, "merge-1-theirs");
    click(&mut rt, "merge-apply");
    assert!(rt.state.merge.is_none(), "applied");
    assert!(rt.state.store.can_undo());
    let r1 = rt
        .state
        .store
        .document
        .elements
        .iter()
        .find(|e| e.id == "r1")
        .unwrap();
    assert_eq!(r1.y, 300.0, "theirs is in the drawing");
}

#[test]
fn cancel_in_the_review_keeps_the_drawing() {
    let (_, ours, theirs) = crate::app::merge_tests::conflicting_pair();
    let mut s = state();
    s.store.document = ours.clone();
    s.begin_merge(theirs, None, false, crate::app::merge::Stage::Reviewing);
    let mut rt = rt_sized(s, 1400.0, 900.0);
    click(&mut rt, "merge-1-theirs");
    click(&mut rt, "merge-bottom-cancel");
    assert!(rt.state.merge.is_none());
    assert_eq!(
        rt.state.store.document, ours,
        "cancel leaves the drawing as it was, view included"
    );
}

#[test]
fn merge_panel_shows_empty_states_on_demand_compare_and_post_merge_notice() {
    let (_, ours, theirs) = crate::app::merge_tests::conflicting_pair();
    let mut s = state();
    s.store.document = ours;
    s.begin_merge(theirs, None, false, crate::app::merge::Stage::Choosing);
    let mut rt = rt_sized(s, 1400.0, 900.0);
    click(&mut rt, "merge-choose-manual");
    let panel_rect = rect_of(&rt, "merge-panel");
    for key in [
        "merge-filter-all",
        "merge-filter-conflicts",
        "merge-filter-theirs",
        "merge-filter-ours",
    ] {
        let r = rect_of(&rt, key);
        assert!(
            r[0] >= panel_rect[0] && r[0] + r[2] <= panel_rect[0] + panel_rect[2] + 0.5,
            "filter button {key} ({r:?}) overflows merge-panel ({panel_rect:?})"
        );
    }
    // Compare does not auto-open on entry; clicking Compare opens it with a close button.
    assert!(
        !has(&rt, "merge-compare-1"),
        "compare stays closed until toggled"
    );
    assert!(
        !has(&rt, "merge-all-theirs"),
        "bulk take-all hidden for a single conflict"
    );
    click(&mut rt, "merge-1-compare");
    assert!(has(&rt, "merge-compare-1"));
    assert!(has(&rt, "merge-compare-close"));
    click(&mut rt, "merge-compare-close");
    assert!(!has(&rt, "merge-compare-1"));
    // Filtering to Clean (0 clean changes) shows an explicit empty state instead of a blank void.
    click(&mut rt, "merge-filter-theirs");
    assert!(has(&rt, "merge-empty-state"));
    // Applying shows the dismissible post-merge notice banner with Undo.
    click(&mut rt, "merge-1-theirs");
    click(&mut rt, "merge-apply");
    assert!(has(&rt, "merge-notice"));
    assert!(has(&rt, "merge-notice-undo"));
    click(&mut rt, "merge-notice-close");
    assert!(!has(&rt, "merge-notice"));
}

// ---- Persistent links: the Share chooser, the link form and Live connections (share_links.rs). ----

fn links_rt(
    fake: &std::sync::Arc<crate::app::share_links::fake::Fake>,
    file: Option<std::path::PathBuf>,
) -> Runtime<AppState> {
    let mut s = state();
    s.share_links = crate::app::share_links::fake::state(fake);
    s.file = file;
    let mut rt = rt_sized(s, 1280.0, 900.0);
    rt.poll = Some(crate::app::poll);
    rt
}

fn saved_drawing(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "crtalo-panel-links-{}",
        uuid::Uuid::new_v4().simple()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("{name}.rune-canvas.json"));
    std::fs::write(&path, b"{}").unwrap();
    std::fs::canonicalize(&path).unwrap()
}

const DAY_MS_TEST: u64 = 24 * 60 * 60 * 1000;

#[test]
fn the_share_chooser_offers_a_quick_or_a_persistent_link() {
    let fake = crate::app::share_links::fake::Fake::new(true, Vec::new());
    let mut rt = links_rt(&fake, None);
    click(&mut rt, "share-toggle");
    assert_eq!(rt.state.modal, Modal::ShareChoice);
    assert!(has(&rt, "share-choice-quick"));
    assert!(has(&rt, "share-choice-persistent"));
    assert!(has(&rt, "share-choice-web"));
    click(&mut rt, "share-choice-persistent");
    assert_eq!(rt.state.modal, Modal::PersistentLink);
    assert!(has(&rt, "share-link-create"));
    click(&mut rt, "share-link-cancel");
    assert_eq!(rt.state.modal, Modal::None);
    assert!(!rt.state.is_collab_host(), "cancelling starts nothing");
}

#[test]
fn the_share_chooser_opens_the_form_for_a_web_browser_link() {
    let fake = crate::app::share_links::fake::Fake::new(true, Vec::new());
    let mut rt = links_rt(&fake, None);
    click(&mut rt, "share-toggle");
    assert_eq!(rt.state.modal, Modal::ShareChoice);
    click(&mut rt, "share-choice-web");
    assert_eq!(rt.state.modal, Modal::PersistentLink);
    assert!(rt.state.share_links.enable_web);
    assert!(rt.state.share_links.view_only);
    assert!(has(&rt, "share-link-web-on"));
    assert!(has(&rt, "share-link-web-off"));
    click(&mut rt, "share-link-web-off");
    assert!(!rt.state.share_links.enable_web);
    click(&mut rt, "share-link-web-on");
    assert!(rt.state.share_links.enable_web);
}

#[test]
fn the_persistent_form_defaults_to_can_edit_thirty_days_and_eight_guests() {
    let fake = crate::app::share_links::fake::Fake::new(true, Vec::new());
    let mut rt = links_rt(&fake, None);
    rt.update(|s, _| s.open_persistent_form());
    rt.frame(0.02);
    assert!(has(&rt, "share-link-rw") && has(&rt, "share-life-30") && has(&rt, "share-guests-8"));
    assert!(!rt.state.share_links.view_only);
    assert_eq!(rt.state.share_links.lifetime.days(), 30);
    assert_eq!(rt.state.share_links.max_guests, 8);
}

#[test]
fn without_the_service_the_form_offers_to_install_it_and_creates_nothing() {
    let fake = crate::app::share_links::fake::Fake::new(false, Vec::new());
    let file = saved_drawing("offline");
    let mut rt = links_rt(&fake, Some(file));
    rt.update(|s, _| s.open_persistent_form());
    rt.frame(0.02);
    click(&mut rt, "share-link-create");
    assert!(
        has(&rt, "share-service-install"),
        "the form offers to install and start the service"
    );
    assert!(
        fake.ops().is_empty(),
        "no link is created without the service"
    );
}

#[test]
fn compare_shows_the_review_without_an_apply_path() {
    let (_, ours, theirs) = crate::app::merge_tests::conflicting_pair();
    let mut s = state();
    s.store.document = ours;
    s.begin_merge(theirs, None, true, crate::app::merge::Stage::Reviewing);
    let rt = rt_sized(s, 1400.0, 900.0);
    assert!(has(&rt, "merge-panel"));
    assert!(!has(&rt, "merge-apply"), "compare mode hides Apply");
    assert!(
        !has(&rt, "merge-1-ours"),
        "compare mode hides mutating choices"
    );
    assert!(
        has(&rt, "merge-bottom-cancel"),
        "compare mode keeps Close compare"
    );
    assert!(rt.state.merge.as_ref().unwrap().compare);
}

#[test]
fn live_connections_lists_each_persistent_link_with_its_state() {
    let file = saved_drawing("list");
    let far = u64::MAX / 2;
    let past = 1_000;
    let rows = vec![
        crate::app::share_links::fake::link(
            "lnk_active0001",
            &file.to_string_lossy(),
            "active",
            "active",
            far,
        ),
        crate::app::share_links::fake::link(
            "lnk_paused0002",
            "/gone/paused.json",
            "paused",
            "paused",
            far,
        ),
        crate::app::share_links::fake::link(
            "lnk_expired003",
            "/gone/expired.json",
            "active",
            "expired",
            past,
        ),
        crate::app::share_links::fake::link(
            "lnk_missing004",
            "/gone/missing.json",
            "active",
            "drawing missing",
            far,
        ),
    ];
    let fake = crate::app::share_links::fake::Fake::new(true, rows);
    let mut rt = links_rt(&fake, None);
    click(&mut rt, "share-toggle");
    rt.update(|s, _| s.open_live_connections());
    rt.frame(0.02);
    for id in [
        "lnk_active0001",
        "lnk_paused0002",
        "lnk_expired003",
        "lnk_missing004",
    ] {
        assert!(has(&rt, &format!("live-row-{id}")), "{id} is listed");
    }
    let states: Vec<&str> = rt
        .state
        .share_links
        .rows
        .iter()
        .map(|r| r.state_text(true))
        .collect();
    assert_eq!(states, ["Active", "Paused", "Expired", "Drawing missing"]);
    assert!(has(&rt, "live-allow") && has(&rt, "live-stop-all"));
}

#[test]
fn live_connections_shows_this_windows_quick_session_above_the_links() {
    let fake = crate::app::share_links::fake::Fake::new(true, Vec::new());
    let mut rt = links_rt(&fake, None);
    rt.use_clipboard(&rune::clipboard::memory());
    rt.update(|s, tx| s.start_quick_share(tx));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while std::time::Instant::now() < deadline && rt.state.collab.share_link().is_none() {
        rt.frame(0.02);
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    rt.update(|s, _| s.open_live_connections());
    rt.frame(0.02);
    assert!(has(&rt, "live-quick-stop"), "the quick session is listed");
    rt.update(|s, _| s.stop_collab());
}

#[test]
fn revoke_asks_for_a_second_press_before_it_revokes() {
    let file = saved_drawing("revoke");
    let rows = vec![crate::app::share_links::fake::link(
        "lnk_revoke0001",
        &file.to_string_lossy(),
        "active",
        "active",
        u64::MAX / 2,
    )];
    let fake = crate::app::share_links::fake::Fake::new(true, rows);
    let mut rt = links_rt(&fake, None);
    rt.update(|s, _| s.open_live_connections());
    rt.frame(0.02);
    click(&mut rt, "live-revoke-lnk_revoke0001");
    assert_eq!(
        rt.state.share_links.confirm_revoke.as_deref(),
        Some("lnk_revoke0001")
    );
    assert!(fake.ops().is_empty(), "nothing is revoked yet");
    click(&mut rt, "live-revoke-confirm-lnk_revoke0001");
    rt.frame(0.02);
    assert_eq!(
        fake.ops(),
        vec![crate::app::share_links::LinkOp::Revoke(
            "lnk_revoke0001".into()
        )]
    );
    assert!(
        !has(&rt, "live-row-lnk_revoke0001"),
        "the revoked link is gone"
    );
}

#[test]
fn renew_is_offered_within_three_days_of_the_end_and_the_share_popover_says_so() {
    let file = saved_drawing("renew");
    let soon = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
        + 2 * DAY_MS_TEST;
    let rows = vec![crate::app::share_links::fake::link(
        "lnk_renew00001",
        &file.to_string_lossy(),
        "active",
        "active",
        soon,
    )];
    let fake = crate::app::share_links::fake::Fake::new(true, rows);
    let mut rt = links_rt(&fake, Some(file));
    rt.frame(0.02);
    rt.update(|s, _| s.popover = Some(crate::app::Popover::Share));
    rt.frame(0.02);
    assert!(has(&rt, "share-renew"), "the popover offers Renew");
    assert!(has(&rt, "share-manage"));
    click(&mut rt, "share-renew");
    rt.frame(0.02);
    assert_eq!(
        fake.ops(),
        vec![crate::app::share_links::LinkOp::Renew(
            "lnk_renew00001".into()
        )]
    );
}

#[test]
fn the_share_popover_offers_publish_even_before_any_provider_is_configured() {
    // Fresh-install shape: the window knows nothing about tunnel providers or
    // env setup. With browser access on, Publish is there and clickable, and the
    // click is the explicit opt-in the service acts on.
    let file = saved_drawing("publish");
    let mut row = crate::app::share_links::fake::link(
        "lnk_publish001",
        &file.to_string_lossy(),
        "active",
        "active",
        u64::MAX / 2,
    );
    row["web_enabled"] = serde_json::json!(true);
    row["web_tunnel"] = serde_json::json!(false);
    row["web_status"] = serde_json::json!("loopback");
    let fake = crate::app::share_links::fake::Fake::new(true, vec![row]);
    let mut rt = links_rt(&fake, Some(file));
    rt.frame(0.02);
    rt.update(|s, _| {
        s.collab.role = Some(crate::app::collab::CollabRole::Guest(
            crate::collab::client::GuestSession::detached(),
        ));
        s.collab.owner = true;
        s.popover = Some(crate::app::Popover::Share);
    });
    rt.frame(0.02);
    assert!(has(&rt, "share-web-tunnel"), "Publish is offered");
    let texts = texts_of(&rt);
    assert!(texts.iter().any(|t| t == "Publish via tunnel"), "{texts:?}");
    click(&mut rt, "share-web-tunnel");
    rt.frame(0.02);
    assert_eq!(
        fake.ops(),
        vec![crate::app::share_links::LinkOp::SetWebTunnel {
            id: "lnk_publish001".into(),
            on: true,
        }],
        "clicking Publish is the explicit opt-in"
    );
    // A failure coming back (say, no browser build on the service) is shown in the
    // popover itself, not hidden behind the dialog.
    rt.update(|s, _| {
        s.share_links.error = Some("browser tunnel unavailable: no browser build found".into());
    });
    rt.frame(0.02);
    let texts = texts_of(&rt);
    assert!(
        texts.iter().any(|t| t.contains("no browser build found")),
        "{texts:?}"
    );
}

#[test]
fn stop_all_pauses_every_link_from_the_dialog() {
    let file = saved_drawing("stopall");
    let rows = vec![crate::app::share_links::fake::link(
        "lnk_stopall001",
        &file.to_string_lossy(),
        "active",
        "active",
        u64::MAX / 2,
    )];
    let fake = crate::app::share_links::fake::Fake::new(true, rows);
    let mut rt = links_rt(&fake, None);
    rt.update(|s, _| s.open_live_connections());
    rt.frame(0.02);
    click(&mut rt, "live-stop-all");
    rt.frame(0.02);
    assert!(
        fake.ops()
            .contains(&crate::app::share_links::LinkOp::StopAll)
    );
    assert_eq!(rt.state.share_links.rows[0].state_text(true), "Paused");
}

/// A room member as the service or a guest sees it.
fn member(id: &str, name: &str, is_host: bool) -> crate::collab::PeerInfo {
    crate::collab::PeerInfo {
        id: id.into(),
        name: name.into(),
        color_index: 0,
        is_host,
        transport: crate::collab::LinkTransport::DirectP2p,
        cursor: None,
        selected: Vec::new(),
        editing_text: false,
        online: true,
    }
}

/// A window in a room with the Share popover open. `owner` makes it the owner of a persistent link.
fn room_window(owner: bool, me: &str, peers: Vec<crate::collab::PeerInfo>) -> Runtime<AppState> {
    let mut rt = rt_sized(state(), 1280.0, 800.0);
    rt.update(move |s, _| {
        s.collab.role = Some(crate::app::collab::CollabRole::Guest(
            crate::collab::client::GuestSession::detached(),
        ));
        s.collab.owner = owner;
        s.collab.my_peer_id = me.into();
        s.collab.peers = peers;
        s.popover = Some(crate::app::Popover::Share);
    });
    rt.frame(0.02);
    rt
}

fn texts_of(rt: &Runtime<AppState>) -> Vec<String> {
    rt.elements()
        .iter()
        .filter_map(|e| e.text.clone())
        .collect()
}

#[test]
fn a_persistent_room_lists_people_only_and_counts_them() {
    // The service's room peer is host but no person: it is not listed, not counted, not kicked.
    let rt = room_window(
        true,
        "me",
        vec![
            member(crate::collab::HOST_PEER_ID, "Host", true),
            member("me", "kkosu", false),
            member("ana", "Ana", false),
        ],
    );
    assert!(has(&rt, "share-popover"));
    assert!(
        !has(&rt, &format!("share-peer-{}", crate::collab::HOST_PEER_ID)),
        "no service row"
    );
    let texts = texts_of(&rt);
    assert!(texts.iter().any(|t| t == "PARTICIPANTS (2)"), "{texts:?}");
    assert!(texts.iter().any(|t| t == "Live · 2"), "{texts:?}");
    assert!(
        texts.iter().any(|t| t == "kkosu — Owner · You"),
        "{texts:?}"
    );
    assert!(has(&rt, "share-peer-ana"));
    assert!(has(&rt, "share-kick-ana"), "the owner can kick a guest");
    assert!(
        !has(&rt, "share-kick-me"),
        "the owner never offers Kick on its own row"
    );
}

#[test]
fn a_quick_room_still_lists_its_host_and_counts_it() {
    let rt = room_window(
        false,
        "me",
        vec![
            member(crate::collab::HOST_PEER_ID, "Kristijan", true),
            member("me", "Ana", false),
        ],
    );
    assert!(
        has(&rt, &format!("share-peer-{}", crate::collab::HOST_PEER_ID)),
        "the quick host is a person"
    );
    let texts = texts_of(&rt);
    assert!(texts.iter().any(|t| t == "PARTICIPANTS (2)"), "{texts:?}");
    assert!(texts.iter().any(|t| t == "Live · 2"), "{texts:?}");
    assert!(!texts.iter().any(|t| t.contains("Owner")), "{texts:?}");
}

#[test]
fn shortcuts_dialog_includes_palette_shortcuts_and_keeps_entries_inside_columns() {
    for (w, h) in [(1440.0, 900.0), (1000.0, 640.0)] {
        let mut s = state();
        s.modal = Modal::Help;
        let rt = rt_sized(s, w, h);
        let card = rect_of(&rt, "help-dialog");
        let scroll = rect_of(&rt, "help-scroll");
        let texts = texts_of(&rt);
        assert!(texts.iter().any(|t| t == "Command palette"));
        assert!(texts.iter().any(|t| t == "Find & replace"));
        for el in rt.elements() {
            if el.text.is_some()
                && el.rect[0] >= scroll[0] - 0.5
                && el.rect[0] < scroll[0] + scroll[2]
                && el.rect[1] >= scroll[1]
                && el.rect[1] < scroll[1] + scroll[3]
            {
                assert!(
                    el.rect[0] >= card[0] && el.rect[0] + el.rect[2] <= card[0] + card[2] + 0.5,
                    "help text {:?} overflows dialog {:?} at {w}x{h}: {:?}",
                    el.text,
                    card,
                    el.rect
                );
            }
        }
    }
}

#[test]
fn file_menu_exposes_templates_styles_and_command_palette() {
    let mut s = state();
    s.open_file_menu();
    let mut rt = rt_sized(s, 1440.0, 900.0);
    for key in ["menu-templates", "menu-styles", "menu-commands"] {
        assert!(has(&rt, key), "{key} is in the File menu");
    }
    click(&mut rt, "menu-templates");
    assert!(rt.state.palette_open());
    assert_eq!(
        rt.state.command_palette.mode,
        crate::app::command_palette::PaletteMode::Templates
    );
}

#[test]
fn template_board_bar_renders_save_template_without_compile() {
    let dir = std::env::temp_dir().join(format!(
        "crtalo-panel-template-bar-{}",
        uuid::Uuid::new_v4().simple()
    ));
    let mut s = state();
    s.template_dir = Some(dir.clone());
    s.open_new_template_mode();
    s.command_palette.template_name = rune::TextEdit::new("Board One");
    s.confirm_new_template_board();
    s.poll_template_board();

    let rt = rt_sized(s, 1440.0, 900.0);
    assert!(has(&rt, "template-board-bar"));
    assert!(has(&rt, "template-board-save"));
    assert!(!has(&rt, "style-board-compile"));
    let texts = texts_of(&rt);
    assert!(texts.iter().any(|t| t == "Template board · Board One"));
    assert!(texts.iter().any(|t| t == "Save template"));
    let _ = std::fs::remove_dir_all(&dir);
}

fn assert_descendants_within_x(rt: &Runtime<AppState>, root_key: &str, label: &str) {
    let root = element_by_key(rt, root_key);
    let box_r = root.rect;
    let prefix = format!("{}/", root.path);
    let mut checked = 0usize;
    for e in rt.elements() {
        if !e.path.starts_with(&prefix) || e.rect[2] <= 0.0 || e.rect[3] <= 0.0 {
            continue;
        }
        checked += 1;
        assert!(
            e.rect[0] >= box_r[0] - 0.5 && e.rect[0] + e.rect[2] <= box_r[0] + box_r[2] + 0.5,
            "{label}: descendant {:?} ({:?}) {:?} overflows {root_key} {box_r:?}",
            e.key,
            e.text,
            e.rect
        );
    }
    assert!(checked > 0, "{label}: {root_key} had no descendants");
}

#[test]
fn command_palette_all_tabs_stay_inside_card_without_text_overflow() {
    use crate::app::command_palette::PaletteMode;
    for (w, h) in [(920.0, 640.0), (1280.0, 800.0)] {
        for scale in [1.0_f32, 1.5] {
            for mode in [
                PaletteMode::Commands,
                PaletteMode::Find,
                PaletteMode::Templates,
                PaletteMode::Styles,
            ] {
                let mut s = state();
                s.settings.interface_scale = scale;
                s.open_command_palette();
                s.switch_palette_mode(mode);
                s.command_palette.template_naming = mode == PaletteMode::Templates;
                s.command_palette.style_naming = mode == PaletteMode::Styles;
                let rt = rt_sized(s, w, h);
                let dialog = rect_of(&rt, "palette-dialog");
                let label = format!("palette {mode:?} at {w}x{h} scale {scale}");
                assert!(contained(dialog, [0.0, 0.0, w, h]), "{label}: {dialog:?}");
                assert_descendants_within_x(&rt, "palette-dialog", &label);
            }
        }
    }
}

#[test]
fn files_external_join_link_paste_stays_inside_dialog_and_keeps_paste_button() {
    let long_link = format!("crtalo://join/{}", "a1b2c3d4e5f6".repeat(25));
    for (w, h) in [(920.0, 640.0), (1280.0, 800.0)] {
        for scale in [1.0_f32, 1.5] {
            let mut s = state();
            s.settings.interface_scale = scale;
            let mut rt = rt_sized(s, w, h);
            let link = long_link.clone();
            rt.update(move |s, tx| {
                s.open_external_dialog(tx);
                if let Some(d) = &mut s.files {
                    d.external_link = rune::TextEdit::new(link);
                }
            });
            rt.frame(0.02);
            let label = format!("files external join at {w}x{h} scale {scale}");
            let dialog = rect_of(&rt, "files-dialog");
            assert!(contained(dialog, [0.0, 0.0, w, h]), "{label}: {dialog:?}");
            assert!(
                has(&rt, "files-external-paste"),
                "{label}: Paste button missing"
            );
            assert_descendants_within_x(&rt, "files-dialog", &label);
            assert_descendants_within_x(&rt, "files-external-pane", &label);
        }
    }
}

#[test]
fn modals_banners_and_popovers_keep_text_inside_cards() {
    // This matrix builds several complete editor runtimes in one debug stack frame.
    std::thread::Builder::new()
        .stack_size(8 * 1024 * 1024)
        .spawn(check_modal_layouts)
        .unwrap()
        .join()
        .unwrap();
}

fn check_modal_layouts() {
    use crate::app::{Modal, Popover};
    use crate::file_lease::{Held, Holder};

    for (w, h) in [(920.0, 640.0), (1280.0, 800.0)] {
        // Confirmation / stamp modals
        for (name, setup) in [
            (
                "DiscardEdits",
                Box::new(|s: &mut AppState| {
                    s.modal = Modal::DiscardEdits;
                }) as Box<dyn Fn(&mut AppState)>,
            ),
            (
                "CopyChoice",
                Box::new(|s: &mut AppState| {
                    s.modal = Modal::CopyChoice;
                }),
            ),
            (
                "ConfirmDiscard",
                Box::new(|s: &mut AppState| {
                    s.modal = Modal::ConfirmDiscard;
                }),
            ),
            (
                "StampName",
                Box::new(|s: &mut AppState| {
                    s.modal = Modal::StampName;
                }),
            ),
            (
                "StampPalette",
                Box::new(|s: &mut AppState| {
                    s.modal = Modal::StampPalette;
                    s.stamp_palette_edit = vec![(
                        rune::TextEdit::new(
                            "Very long stamp colour label that must scroll instead of pushing the swatch",
                        ),
                        rune::TextEdit::new("#5541bf"),
                    )];
                }),
            ),
        ] {
            let mut s = state();
            setup(&mut s);
            let rt = rt_sized(s, w, h);
            assert_descendants_within_x(&rt, "modal-shade", &format!("{name} at {w}x{h}"));
        }

        // Lease banner
        let mut s = state();
        s.file = Some(std::path::PathBuf::from(
            "/tmp/example-drawing.rune-canvas.json",
        ));
        s.lease_notice = Some(Held {
            holder: Holder::Headless,
            label: "AI chat".into(),
        });
        let rt = rt_sized(s, w, h);
        assert_descendants_within_x(&rt, "lease-banner", &format!("lease-banner at {w}x{h}"));

        // Popovers: Stamps, Components, PresentationSettings
        for (popover, key) in [
            (Popover::Stamps, "stamps"),
            (Popover::Components, "components-panel"),
            (Popover::PresentationSettings, "presentation-settings"),
        ] {
            let mut s = state();
            s.popover = Some(popover);
            let rt = rt_sized(s, w, h);
            assert_descendants_within_x(&rt, key, &format!("{key} at {w}x{h}"));
        }

        // Inspect & Automation side panels
        let mut s = state();
        s.inspect.open = true;
        let rt = rt_sized(s, w, h);
        assert_descendants_within_x(&rt, "inspect-panel", &format!("inspect-panel at {w}x{h}"));

        let mut s = state();
        s.automation.open = true;
        let rt = rt_sized(s, w, h);
        assert_descendants_within_x(
            &rt,
            "automation-panel",
            &format!("automation-panel at {w}x{h}"),
        );
    }
}

#[test]
fn the_error_banner_has_a_close_button_that_dismisses_it() {
    let long = "Cannot discover OpenCode models: Cannot run opencode: No such file or directory (os error 2)";
    for (w, h) in [(420.0, 350.0), (1200.0, 800.0)] {
        let mut s = state();
        s.error = Some(long.into());
        let mut rt = rt_sized(s, w, h);
        let banner = rect_of(&rt, "error-banner");
        let close = rect_of(&rt, "error-close");
        assert!(
            inside(close, banner),
            "{w}x{h}: close {close:?} outside banner {banner:?}"
        );
        assert!(
            inside(banner, [0.0, 0.0, w, h]),
            "{w}x{h}: banner {banner:?} outside window"
        );
        click(&mut rt, "error-close");
        assert!(rt.state.error.is_none(), "{w}x{h}: the error is dismissed");
        assert!(!has(&rt, "error-banner"), "{w}x{h}: the banner is gone");
    }
}

#[test]
fn the_export_dialog_offers_narration_and_subtitle_toggles_for_narrated_videos() {
    let mut s = state();
    for i in 0..2 {
        let mut scene = crate::scene::Element::new("scene", i as f32 * 500.0, 0.0);
        scene.id = format!("s{i}");
        (scene.w, scene.h) = (400.0, 300.0);
        scene.label = Some(format!("Part {}", i + 1));
        scene.scene = Some(crate::scene::SceneSettings {
            order: i as u32 + 1,
            narration: Some("a".repeat(30)),
            ..Default::default()
        });
        s.store.document.elements.push(scene);
    }
    s.settings.voice.engine = crate::ai::VoiceEngine::Command;
    s.open_export(crate::app::ExportFormat::Mp4);
    let mut rt = rt_sized(s, 1440.0, 900.0);
    rt.frame(0.02);
    for key in [
        "export-narration",
        "export-narration-summary",
        "export-subtitles-burned",
        "export-subtitles-track",
        "export-subtitles-files",
    ] {
        assert!(has(&rt, key), "{key} is missing from the export dialog");
    }
    assert!(rt.state.export.narration);
    assert!(texts_of(&rt).iter().any(|text| text == "On"));
    assert!(
        texts_of(&rt)
            .iter()
            .any(|text| text.starts_with("Narration: 2 scenes · about ")),
        "{:?}",
        texts_of(&rt)
    );
    click(&mut rt, "export-subtitles-burned");
    click(&mut rt, "export-subtitles-track");
    click(&mut rt, "export-subtitles-files");
    assert!(!rt.state.export.narration_burned);
    assert!(rt.state.export.narration_track && rt.state.export.narration_files);
    click(&mut rt, "export-narration");
    assert!(!rt.state.export.narration);
    assert!(texts_of(&rt).iter().any(|text| text == "Off"));

    // A still, or a drawing without narration, does not offer the row.
    rt.update(|s, _| s.set_export_format(crate::app::ExportFormat::Png));
    rt.frame(0.02);
    assert!(!has(&rt, "export-narration"));
    rt.update(|s, _| {
        s.close_export();
        s.store.document.elements.clear();
        s.open_export(crate::app::ExportFormat::Mp4);
    });
    rt.frame(0.02);
    assert!(!has(&rt, "export-narration"));
}

#[test]
fn the_export_dialog_warns_about_a_remote_speech_host_and_shows_the_estimate() {
    let mut s = state();
    for i in 0..5 {
        let mut scene = crate::scene::Element::new("scene", i as f32 * 500.0, 0.0);
        scene.id = format!("s{i}");
        (scene.w, scene.h) = (400.0, 300.0);
        scene.scene = Some(crate::scene::SceneSettings {
            order: i as u32 + 1,
            narration: Some("a".repeat(216)),
            ..Default::default()
        });
        s.store.document.elements.push(scene);
    }
    s.settings.voice.engine = crate::ai::VoiceEngine::Http;
    s.settings.voice.http = crate::ai::HttpVoice {
        base_url: "https://api.openai.com/v1".into(),
        model: "gpt-4o-mini-tts".into(),
        ..Default::default()
    };
    s.open_export(crate::app::ExportFormat::Mp4);
    let mut rt = rt_sized(s, 1440.0, 900.0);
    rt.frame(0.02);
    assert!(has(&rt, "export-narration-warning"));
    let texts = texts_of(&rt);
    assert!(
        texts
            .iter()
            .any(|text| text == "Narration: 5 scenes · about 1:12"),
        "{texts:?}"
    );
    assert!(
        texts
            .iter()
            .any(|text| text == "Narration text is sent to api.openai.com"),
        "{texts:?}"
    );
}

#[test]
fn the_projects_explorer_lists_projects_favorites_grids_and_removes_without_deleting() {
    use std::path::PathBuf;
    let base = std::env::temp_dir().join(format!(
        "crtalo-panel-projects-{}",
        uuid::Uuid::new_v4().simple()
    ));
    let make = |name: &str, drawings: &[(&str, &str)]| {
        let root = base.join(name);
        let dir = root.join(".crtalo/drawings");
        std::fs::create_dir_all(&dir).unwrap();
        for (file, title) in drawings {
            std::fs::write(
                dir.join(format!("{file}.rune-canvas.json")),
                format!(r#"{{"meta":{{"title":"{title}"}},"elements":[]}}"#),
            )
            .unwrap();
        }
        root
    };
    let alpha = make("alpha", &[("plan", "Harbour plan"), ("tour", "Tour")]);
    let beta = make("beta", &[("sketch", "Sketch")]);

    let mut s = state();
    s.projects.register(&alpha, 10);
    s.projects.register(&beta, 20);
    let mut rt = rt_sized(s, 1400.0, 900.0);
    assert!(
        !has(&rt, "projects-toggle"),
        "the bottom-left Projects button is removed"
    );
    assert!(
        !has(&rt, "projects-panel"),
        "the floating Projects drawer is removed"
    );

    // Trigger Ctrl+O on an untitled drawing with indexed projects: opens straight to Projects.
    rt.key(key(rune::Key::Command('o')));
    rt.frame(0.02);
    assert!(has(&rt, "files-dialog"), "the Open dialog shows");
    assert!(has(&rt, "files-projects-pane"), "lands on Projects view");
    assert!(has(&rt, "files-nav-projects"), "sidebar has single Projects entry");
    assert_eq!(rt.state.files.as_ref().unwrap().project_rows.len(), 2);

    // Favorite the first row: it stays listed and is marked.
    let first_root = rt.state.files.as_ref().unwrap().project_rows[0].root.clone();
    click(&mut rt, "projects-fav-0");
    assert!(
        rt.state
            .projects
            .projects
            .iter()
            .find(|p| p.root == first_root)
            .is_some_and(|p| p.favorite),
        "the star toggles the favorite"
    );

    // Click the project row: the drawings grid appears with Reveal and Browse folder.
    click(&mut rt, "projects-row-0");
    assert!(has(&rt, "projects-grid"), "the thumbnail grid shows");
    assert!(has(&rt, "projects-drawing-0"));
    assert!(has(&rt, "projects-back"));
    assert!(has(&rt, "project-reveal"));
    assert!(has(&rt, "project-browse-folder"));
    click(&mut rt, "projects-back");
    assert!(has(&rt, "projects-list"), "back to the project list");

    // Remove drops the row but never the files.
    let before_files: Vec<PathBuf> = [alpha.clone(), beta.clone()]
        .iter()
        .map(|r| r.join(".crtalo/drawings/plan.rune-canvas.json"))
        .chain([beta.join(".crtalo/drawings/sketch.rune-canvas.json")])
        .collect();
    click(&mut rt, "projects-remove-0");
    assert_eq!(
        rt.state.files.as_ref().unwrap().project_rows.len(),
        1,
        "one project remains listed"
    );
    for file in &before_files {
        if file.exists() {
            assert!(file.is_file(), "{} stays on disk", file.display());
        }
    }
    assert!(
        alpha
            .join(".crtalo/drawings/tour.rune-canvas.json")
            .is_file()
            && beta
                .join(".crtalo/drawings/sketch.rune-canvas.json")
                .is_file(),
        "removing from the index deletes nothing"
    );
    std::fs::remove_dir_all(base).unwrap();
}

#[test]
fn settings_files_section_controls_the_project_scan() {
    let mut s = state();
    s.modal = Modal::Settings;
    s.settings_section = 4; // Files & recovery
    let mut rt = rt_sized(s, 1000.0, 800.0);
    assert!(has(&rt, "settings-project-scan"));
    assert!(has(&rt, "settings-project-roots"));
    assert!(has(&rt, "settings-project-scan-now"));
    assert!(rt.state.settings.project_scan_enabled);
    click(&mut rt, "settings-project-scan");
    assert!(
        !rt.state.settings.project_scan_enabled,
        "the switch toggles"
    );
    click(&mut rt, "settings-project-root-dev");
    assert!(
        !rt.state
            .settings
            .project_scan_roots
            .iter()
            .any(|r| r == "~/dev")
            || !crate::app::projects::effective_scan_roots(&rt.state.settings.project_scan_roots)
                .iter()
                .any(|r| r == "~/dev"),
        "dropping ~/dev takes it out of the effective roots"
    );
}
