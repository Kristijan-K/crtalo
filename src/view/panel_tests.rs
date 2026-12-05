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
    let dir = std::env::temp_dir().join(format!(
        "opendraw-toolbar-image-{}",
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
    assert!(!has(&rt, "tool-image"));
    click(&mut rt, "tool-more");
    assert!(has(&rt, "more-tool-image"));
    click(&mut rt, "more-tool-image");
    assert!(
        !has(&rt, "more-tools"),
        "choosing the tool closes the flyout"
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
    assert!(has(&rt, "export-seconds"));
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
