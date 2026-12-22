//! Looping demo drawings for the tutorial library.
//!
//! Every tutorial's detail page shows a small, animated Crtalo drawing that demonstrates the
//! feature: it is played back with the same replay engine as the real canvas. The demos are
//! authored here, with the app, so what a tutorial claims to show is what its preview shows;
//! there is no way for a reader to replace a demo with their own drawing.
//!
//! The built-in demonstrations are ordinary documents, so they animate exactly like real work:
//! labels are written, shapes are outlined, highlighter bands sweep across text, and timelines and
//! charts reveal over their own clock.

use crate::architecture::{self, Field};
use crate::scene::{
    Arrowhead, Brush, CodeData, Document, Element, Hand, LaneOrientation, MarkdownData, Style,
    TableData,
};

/// The demo for a tutorial: the built-in demonstration authored for it.
pub fn demo_document(tutorial_id: &str) -> Document {
    built_in(tutorial_id)
}

// ---------------------------------------------------------------------------------------------
// Element helpers. A demo lives in a 640 x 400 world, so previews fit it the same way everywhere.

fn base(title: &str) -> Document {
    let mut document = Document::default();
    document.meta.title = title.to_owned();
    text(&mut document, "title", 40.0, 18.0, 560.0, title, 24.0);
    document
}

fn id_of(tutorial_id: &str, suffix: &str) -> String {
    format!("{tutorial_id}-{suffix}")
}

fn text(d: &mut Document, id: &str, x: f32, y: f32, w: f32, label: &str, size: f32) -> Element {
    let mut e = Element::new("text", 0.0, 0.0);
    e.id = id.to_owned();
    e.x = x;
    e.y = y;
    e.w = w;
    e.h = size * 1.5;
    e.label = Some(label.to_owned());
    e.style = Style {
        stroke: "auto".into(),
        fill: "transparent".into(),
        font_size: Some(size),
        ..Style::default()
    };
    d.elements.push(e.clone());
    e
}

// Builders take one element's fields flat, so each call site reads as its element's geometry.
#[allow(clippy::too_many_arguments)]
fn boxed(
    d: &mut Document,
    id: &str,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    fill: &str,
    stroke: &str,
    label: &str,
) -> Element {
    let mut e = Element::new("rect", 0.0, 0.0);
    e.id = id.to_owned();
    (e.x, e.y, e.w, e.h) = (x, y, w, h);
    e.label = (!label.is_empty()).then(|| label.to_owned());
    e.style.fill = fill.to_owned();
    e.style.stroke = stroke.to_owned();
    e.style.stroke_width = 2.0;
    d.elements.push(e.clone());
    e
}

#[allow(clippy::too_many_arguments)] // Same builder shape as `boxed`.
fn ellipse(
    d: &mut Document,
    id: &str,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    fill: &str,
    stroke: &str,
) -> Element {
    let mut e = Element::new("ellipse", 0.0, 0.0);
    e.id = id.to_owned();
    (e.x, e.y, e.w, e.h) = (x, y, w, h);
    e.style.fill = fill.to_owned();
    e.style.stroke = stroke.to_owned();
    d.elements.push(e.clone());
    e
}

fn diamond(d: &mut Document, id: &str, x: f32, y: f32, w: f32, h: f32, label: &str) -> Element {
    let mut e = Element::new("diamond", 0.0, 0.0);
    e.id = id.to_owned();
    (e.x, e.y, e.w, e.h) = (x, y, w, h);
    e.label = Some(label.to_owned());
    e.style.fill = "#e7f5ff".into();
    e.style.stroke = "#1971c2".into();
    d.elements.push(e.clone());
    e
}

/// A hand-drawn stroke through absolute points; the element's origin stays at the world origin so
/// the points need no conversion.
fn stroke(
    d: &mut Document,
    id: &str,
    points: &[[f32; 2]],
    brush: Brush,
    color: &str,
    width: f32,
) -> Element {
    let mut e = Element::new("freehand", 0.0, 0.0);
    e.id = id.to_owned();
    e.x = 0.0;
    e.y = 0.0;
    e.points = points.to_vec();
    e.w = points.iter().map(|p| p[0]).fold(0.0, f32::max);
    e.h = points.iter().map(|p| p[1]).fold(0.0, f32::max);
    e.brush = Some(brush);
    e.hand = Some(Hand::Clean);
    e.style.stroke = color.to_owned();
    e.style.fill = "transparent".into();
    e.style.stroke_width = width;
    e.style.opacity = 1.0;
    d.elements.push(e.clone());
    e
}

/// A translucent highlighter sweep across a horizontal run.
fn highlight(d: &mut Document, id: &str, x0: f32, x1: f32, y: f32) {
    let mut points = Vec::new();
    let steps = 16;
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        points.push([x0 + (x1 - x0) * t, y + (t * 9.0).sin() * 1.2]);
    }
    stroke(d, id, &points, Brush::Highlighter, "#ffd43b", 26.0);
}

fn arrow(d: &mut Document, id: &str, from: [f32; 2], to: [f32; 2], head: Arrowhead) -> Element {
    let mut e = Element::new("arrow", 0.0, 0.0);
    e.id = id.to_owned();
    e.x = 0.0;
    e.y = 0.0;
    e.points = vec![from, to];
    e.w = from[0].max(to[0]);
    e.h = from[1].max(to[1]);
    e.style.stroke = "#495057".into();
    e.style.fill = "transparent".into();
    e.style.stroke_width = 2.4;
    e.style.arrow_end = Some(head);
    d.elements.push(e.clone());
    e
}

fn pin(d: &mut Document, id: &str, x: f32, y: f32, number: &str) {
    let mut e = ellipse(d, id, x, y, 28.0, 28.0, "#e03131", "#ffffff");
    e.pin = true;
    e.label = Some(number.to_owned());
    e.style.stroke_width = 2.0;
    if let Some(last) = d.elements.last_mut() {
        *last = e;
    }
}

fn sticky(d: &mut Document, id: &str, x: f32, y: f32, w: f32, h: f32, label: &str) -> Element {
    let mut e = Element::new("sticky", 0.0, 0.0);
    e.id = id.to_owned();
    (e.x, e.y, e.w, e.h) = (x, y, w, h);
    e.label = Some(label.to_owned());
    e.style.fill = "#ffe99a".into();
    e.style.stroke = "#e8b91c".into();
    d.elements.push(e.clone());
    e
}

#[allow(clippy::too_many_arguments)] // Same builder shape as `boxed`.
fn code_card(
    d: &mut Document,
    id: &str,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    title: &str,
    text: &str,
    lang: &str,
) -> Element {
    let mut e = Element::new("code", 0.0, 0.0);
    e.id = id.to_owned();
    (e.x, e.y, e.w, e.h) = (x, y, w, h);
    e.code = Some(CodeData {
        text: text.to_owned(),
        lang: Some(lang.to_owned()),
        title: Some(title.to_owned()),
        line_numbers: true,
        start_line: 1,
        highlight: vec![2],
        link: None,
        theme: None,
    });
    d.elements.push(e.clone());
    e
}

fn markdown_card(
    d: &mut Document,
    id: &str,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    text: &str,
) -> Element {
    let mut e = Element::new("markdown", 0.0, 0.0);
    e.id = id.to_owned();
    (e.x, e.y, e.w, e.h) = (x, y, w, h);
    e.markdown = Some(MarkdownData {
        text: text.to_owned(),
        plain: false,
    });
    d.elements.push(e.clone());
    e
}

fn table_card(d: &mut Document, id: &str, x: f32, y: f32, rows: Vec<Vec<&str>>) -> Element {
    let mut e = Element::new("table", 0.0, 0.0);
    e.id = id.to_owned();
    (e.x, e.y) = (x, y);
    e.w = 300.0;
    e.h = 34.0 * rows.len() as f32 + 12.0;
    e.table = Some(TableData {
        rows: rows
            .into_iter()
            .map(|row| row.into_iter().map(str::to_owned).collect())
            .collect(),
        header: true,
        row_ids: Vec::new(),
    });
    d.elements.push(e.clone());
    e
}

fn lane(d: &mut Document, id: &str, x: f32, y: f32, w: f32, h: f32, name: &str) -> Element {
    let mut e = architecture::lane(x + w / 2.0, y + h / 2.0, LaneOrientation::Horizontal, name);
    e.id = id.to_owned();
    (e.x, e.y, e.w, e.h) = (x, y, w, h);
    d.elements.push(e.clone());
    e
}

fn erd(
    d: &mut Document,
    id: &str,
    title: &str,
    fields: &[(&str, &str, &str)],
    x: f32,
    y: f32,
) -> Element {
    let fields: Vec<Field> = fields
        .iter()
        .map(|(name, kind, key)| Field {
            id: format!("{id}-{name}"),
            name: (*name).to_owned(),
            field_type: (*kind).to_owned(),
            key: (*key).to_owned(),
        })
        .collect();
    let mut e = architecture::erd(title, &fields, x, y).expect("a demo ERD is valid");
    e.id = id.to_owned();
    d.elements.push(e.clone());
    e
}

fn timeline_card(d: &mut Document, id: &str, x: f32, y: f32, w: f32, h: f32) {
    let mut e = Element::new("timeline", 0.0, 0.0);
    e.id = id.to_owned();
    (e.x, e.y, e.w, e.h) = (x, y, w, h);
    e.timeline = Some(crate::scene::TimelineData {
        text: crate::timeline::EXAMPLE.into(),
        until: None,
    });
    d.elements.push(e);
}

fn chart_card(d: &mut Document, id: &str, x: f32, y: f32, w: f32, h: f32) {
    let mut e = Element::new("chart", 0.0, 0.0);
    e.id = id.to_owned();
    (e.x, e.y, e.w, e.h) = (x, y, w, h);
    e.chart = Some(crate::scene::ChartData {
        text: crate::chart::EXAMPLE.into(),
        reveal: None,
    });
    d.elements.push(e);
}

fn frame(d: &mut Document, id: &str, x: f32, y: f32, w: f32, h: f32, label: &str) -> Element {
    let mut e = Element::new("frame", 0.0, 0.0);
    e.id = id.to_owned();
    (e.x, e.y, e.w, e.h) = (x, y, w, h);
    e.label = Some(label.to_owned());
    e.style.stroke = "#adb5bd".into();
    e.style.stroke_width = 1.5;
    e.style.fill = "transparent".into();
    e.style.dash = crate::scene::Dash::Dashed;
    d.elements.push(e.clone());
    e
}

fn ui_button(d: &mut Document, id: &str, x: f32, y: f32, w: f32, h: f32, label: &str) -> Element {
    let mut e = Element::new("ui_button", 0.0, 0.0);
    e.id = id.to_owned();
    (e.x, e.y, e.w, e.h) = (x, y, w, h);
    e.label = Some(label.to_owned());
    d.elements.push(e.clone());
    e
}

fn ui_input(d: &mut Document, id: &str, x: f32, y: f32, w: f32, h: f32, label: &str) -> Element {
    let mut e = Element::new("ui_input", 0.0, 0.0);
    e.id = id.to_owned();
    (e.x, e.y, e.w, e.h) = (x, y, w, h);
    e.label = Some(label.to_owned());
    d.elements.push(e.clone());
    e
}

fn ui_card(d: &mut Document, id: &str, x: f32, y: f32, w: f32, h: f32, label: &str) -> Element {
    let mut e = Element::new("ui_card", 0.0, 0.0);
    e.id = id.to_owned();
    (e.x, e.y, e.w, e.h) = (x, y, w, h);
    e.label = Some(label.to_owned());
    d.elements.push(e.clone());
    e
}

fn ui_modal(d: &mut Document, id: &str, x: f32, y: f32, w: f32, h: f32, label: &str) -> Element {
    let mut e = Element::new("ui_modal", 0.0, 0.0);
    e.id = id.to_owned();
    (e.x, e.y, e.w, e.h) = (x, y, w, h);
    e.label = Some(label.to_owned());
    d.elements.push(e.clone());
    e
}

fn database(d: &mut Document, id: &str, x: f32, y: f32, w: f32, h: f32, label: &str) -> Element {
    let mut e = Element::new("database", 0.0, 0.0);
    e.id = id.to_owned();
    (e.x, e.y, e.w, e.h) = (x, y, w, h);
    e.label = Some(label.to_owned());
    d.elements.push(e.clone());
    e
}

/// A curved pen flourish for demos that just need ink.
fn flourish(d: &mut Document, id: &str, x: f32, y: f32, w: f32) {
    let mut points = Vec::new();
    for i in 0..=28 {
        let t = i as f32 / 28.0;
        points.push([
            x + w * t,
            y + (t * std::f32::consts::TAU * 1.5).sin() * 26.0,
        ]);
    }
    stroke(d, id, &points, Brush::Ink, "#495057", 3.0);
}

/// Sparkles around a feature, drawn as four-point stars.
fn sparkle(d: &mut Document, id: &str, x: f32, y: f32, size: f32) {
    let points = vec![
        [x, y - size],
        [x + size * 0.24, y - size * 0.24],
        [x + size, y],
        [x + size * 0.24, y + size * 0.24],
        [x, y + size],
        [x - size * 0.24, y + size * 0.24],
        [x - size, y],
        [x - size * 0.24, y - size * 0.24],
        [x, y - size],
    ];
    stroke(d, id, &points, Brush::Ink, "#f08c00", 2.5);
}

/// A little picture stand-in: a frame with a mountain and sun, for image tutorials.
fn picture(d: &mut Document, id: &str, x: f32, y: f32, w: f32, h: f32) {
    frame(d, id, x, y, w, h, "Picture");
    stroke(
        d,
        &format!("{id}-mountain"),
        &[
            [x + 12.0, y + h - 14.0],
            [x + w * 0.34, y + h * 0.42],
            [x + w * 0.55, y + h - 14.0],
            [x + w * 0.72, y + h * 0.58],
            [x + w - 12.0, y + h - 14.0],
        ],
        Brush::Pencil,
        "#495057",
        2.0,
    );
    ellipse(
        d,
        &format!("{id}-sun"),
        x + w - 52.0,
        y + 14.0,
        24.0,
        24.0,
        "#ffd43b",
        "#f08c00",
    );
}

/// The tutorial's built-in demonstration.
fn built_in(tutorial_id: &str) -> Document {
    match tutorial_id {
        "first-five-minutes" => first_five_minutes(tutorial_id),
        "open-save-start" => open_save_start(tutorial_id),
        "themes" => themes(tutorial_id),
        "templates" => templates(tutorial_id),
        "merge" => merge(tutorial_id),
        "conflict-compare" => conflict_compare(tutorial_id),
        "paste-as" => paste_as(tutorial_id),
        "palette" => palette(tutorial_id),
        "find-replace" => find_replace(tutorial_id),
        "quality-inspector" => quality_inspector(tutorial_id),
        "auto-layout" => auto_layout(tutorial_id),
        "boolean" => boolean(tutorial_id),
        "pen-brushes-hands" => pen_brushes(tutorial_id),
        "highlighter" => highlighter(tutorial_id),
        "eraser-eyedropper" => eraser(tutorial_id),
        "style-panel" => style_panel(tutorial_id),
        "hand-calibration" => hand_calibration(tutorial_id),
        "stylus-pressure" => stylus_pressure(tutorial_id),
        "insert-shapes" => insert_shapes(tutorial_id),
        "connectors-bind" => connectors(tutorial_id),
        "connector-ends" => connector_ends(tutorial_id),
        "shape-packs" => shape_packs(tutorial_id),
        "smart-grid-flow" => smart_grid_flow(tutorial_id),
        "ui-components" => ui_components(tutorial_id),
        "align-distribute" => align_distribute(tutorial_id),
        "select-nudge" => select_nudge(tutorial_id),
        "groups-layers" => groups_layers(tutorial_id),
        "copy-paste-style" => copy_paste_style(tutorial_id),
        "view-pan-zoom" => view_pan_zoom(tutorial_id),
        "swimlanes" => swimlanes(tutorial_id),
        "erd-tables" => erd_tables(tutorial_id),
        "tables" => tables(tutorial_id),
        "timeline" => timeline(tutorial_id),
        "charts" => charts(tutorial_id),
        "code-cards" => code_cards(tutorial_id),
        "markdown-notes" => markdown_notes(tutorial_id),
        "uml-diagrams" => uml_diagrams(tutorial_id),
        "paste-anything" => paste_anything(tutorial_id),
        "smart-import" => smart_import(tutorial_id),
        "import-ai-redraw" => import_ai_redraw(tutorial_id),
        "paste-diagrams" => paste_diagrams(tutorial_id),
        "file-content" => file_content(tutorial_id),
        "import-images" => import_images(tutorial_id),
        "image-crop-spotlight" => image_crop(tutorial_id),
        "image-redact" => image_redact(tutorial_id),
        "image-blur-pixelate" => image_blur_pixelate(tutorial_id),
        "image-trace" => image_trace(tutorial_id),
        "svg-colours" => svg_colours(tutorial_id),
        "pins" => pins(tutorial_id),
        "callouts" => callouts(tutorial_id),
        "annotate-cli" => annotate_cli(tutorial_id),
        "copy-png" => copy_png(tutorial_id),
        "ai-panel" => ai_panel(tutorial_id),
        "ai-setup" => ai_setup(tutorial_id),
        "ai-privacy" => ai_privacy(tutorial_id),
        "region-tidy" => region_tidy(tutorial_id),
        "region-ai" => region_ai(tutorial_id),
        "ai-tidy" => ai_tidy(tutorial_id),
        "make-a-style" => make_a_style(tutorial_id),
        "default-style" => default_style(tutorial_id),
        "replay-drawing" => replay_drawing(tutorial_id),
        "present" => present(tutorial_id),
        "frames-scenes" => frames_scenes(tutorial_id),
        "narrated-video" => narrated_video(tutorial_id),
        "export-drawing" => export_drawing(tutorial_id),
        "export-replay" => export_replay(tutorial_id),
        "headless-export" => headless_export(tutorial_id),
        "file-dialog" => file_dialog(tutorial_id),
        "history-versions" => history_versions(tutorial_id),
        "autosave-recovery" => autosave_recovery(tutorial_id),
        "live-share" => live_share(tutorial_id),
        "persistent-share" => persistent_share(tutorial_id),
        "web-sharing" => web_sharing(tutorial_id),
        "live-connections" => live_connections(tutorial_id),
        "chat-mcp" => chat_mcp(tutorial_id),
        "live-window" => live_window(tutorial_id),
        "workspace-leases" => workspace_leases(tutorial_id),
        "http-jobs" => http_jobs(tutorial_id),
        "mcp-tools" => mcp_tools(tutorial_id),
        "headless-conflict" => headless_conflict(tutorial_id),
        "import-copy" => import_copy(tutorial_id),
        "stamps" => stamps(tutorial_id),
        "components-reusable" => components_reusable(tutorial_id),
        // A catalogued tutorial that predates its own builder still gets a real demonstration.
        other => fallback(other),
    }
}

// ---------------------------------------------------------------------------------------------
// One builder per group of features.

fn first_five_minutes(id: &str) -> Document {
    // The very first card is deliberately text-only: it teaches the keyboard before any tool,
    // so its demo is a short typed cheat sheet rather than a drawing.
    let mut d = base("First five minutes");
    for (key, y, label, size) in [
        ("draw", 92.0, "P  ·  draw a mark", 18.0),
        ("pan", 136.0, "Space + drag  ·  pan", 18.0),
        ("zoom", 180.0, "Ctrl + scroll  ·  zoom", 18.0),
        ("undo", 224.0, "Ctrl + Z  ·  undo any edit", 18.0),
        ("shortcuts", 268.0, "?  ·  every shortcut", 18.0),
        ("present", 312.0, "F5  ·  present the drawing", 18.0),
    ] {
        text(&mut d, &id_of(id, key), 80.0, y, 480.0, label, size);
    }
    d
}

fn open_save_start(id: &str) -> Document {
    let mut d = base("Open & save files");
    for (key, x, width, label) in [
        ("file", 40.0, 96.0, "File"),
        ("first", 146.0, 48.0, "1"),
        ("second", 204.0, 48.0, "2"),
        ("open", 262.0, 48.0, "+"),
    ] {
        let fill = if key == "second" {
            "#d0bfff"
        } else {
            "#f8f9fa"
        };
        boxed(
            &mut d,
            &id_of(id, key),
            x,
            72.0,
            width,
            44.0,
            fill,
            "#adb5bd",
            label,
        );
    }
    text(
        &mut d,
        &id_of(id, "active"),
        42.0,
        126.0,
        260.0,
        "Portrait studies",
        18.0,
    );
    boxed(
        &mut d,
        &id_of(id, "row1"),
        40.0,
        174.0,
        270.0,
        62.0,
        "#f8f9fa",
        "#adb5bd",
        "1    Balloon    ·    Unsaved    ×",
    );
    ellipse(
        &mut d,
        &id_of(id, "dot"),
        181.0,
        68.0,
        14.0,
        14.0,
        "#ffb020",
        "#f59f00",
    );
    boxed(
        &mut d,
        &id_of(id, "row2"),
        40.0,
        246.0,
        270.0,
        62.0,
        "#e5dbff",
        "#9775fa",
        "2    Portrait studies    ×",
    );
    for (key, y, label) in [
        ("add", 84.0, "Ctrl+O   Open another"),
        ("switch", 140.0, "Ctrl+Tab   Switch drawings"),
        ("unsaved", 196.0, "Orange dot: unsaved edits"),
        ("save", 252.0, "Ctrl+S   Save Portrait studies"),
        ("close", 308.0, "Ctrl+W   Close active drawing"),
    ] {
        text(&mut d, &id_of(id, key), 338.0, y, 280.0, label, 17.0);
    }
    d
}

fn themes(id: &str) -> Document {
    let mut d = base("Window themes");
    boxed(
        &mut d,
        &id_of(id, "light"),
        70.0,
        110.0,
        220.0,
        170.0,
        "#ffffff",
        "#ced4da",
        "Light",
    );
    boxed(
        &mut d,
        &id_of(id, "dark"),
        330.0,
        110.0,
        220.0,
        170.0,
        "#212529",
        "#495057",
        "Dark",
    );
    arrow(
        &mut d,
        &id_of(id, "switch"),
        [290.0, 195.0],
        [330.0, 195.0],
        Arrowhead::Arrow,
    );
    text(
        &mut d,
        &id_of(id, "hint"),
        70.0,
        306.0,
        500.0,
        "Auto follows Omarchy; drawings keep their own paper.",
        13.0,
    );
    d
}

fn pen_brushes(id: &str) -> Document {
    let mut d = base("Pen, brushes & hands");
    let brushes = [
        ("Pencil", Brush::Pencil, "#868e96", 2.0),
        ("Ink", Brush::Ink, "#212529", 3.2),
        ("Marker", Brush::Marker, "#e03131", 10.0),
    ];
    for (i, (name, brush, color, width)) in brushes.iter().enumerate() {
        let y = 120.0 + i as f32 * 58.0;
        let mut points = Vec::new();
        for k in 0..=26 {
            let t = k as f32 / 26.0;
            points.push([
                90.0 + 380.0 * t,
                y + (t * std::f32::consts::TAU).sin() * 14.0,
            ]);
        }
        stroke(
            &mut d,
            &id_of(id, &format!("stroke-{i}")),
            &points,
            *brush,
            color,
            *width,
        );
        text(
            &mut d,
            &id_of(id, &format!("label-{i}")),
            492.0,
            y - 10.0,
            110.0,
            name,
            14.0,
        );
    }
    d
}

fn highlighter(id: &str) -> Document {
    let mut d = base("Highlighter");
    text(
        &mut d,
        &id_of(id, "line1"),
        60.0,
        104.0,
        540.0,
        "Read the brief, then sketch the idea.",
        21.0,
    );
    text(
        &mut d,
        &id_of(id, "line2"),
        60.0,
        152.0,
        540.0,
        "Highlight what matters before you start.",
        21.0,
    );
    text(
        &mut d,
        &id_of(id, "line3"),
        60.0,
        200.0,
        540.0,
        "The band sits under the ink, never over it.",
        21.0,
    );
    highlight(&mut d, &id_of(id, "band1"), 54.0, 432.0, 118.0);
    highlight(&mut d, &id_of(id, "band2"), 54.0, 458.0, 166.0);
    stroke(
        &mut d,
        &id_of(id, "band3"),
        &(0..=16)
            .map(|i| [54.0 + 400.0 * i as f32 / 16.0, 214.0])
            .collect::<Vec<_>>(),
        Brush::Highlighter,
        "#ff922b",
        24.0,
    );
    text(
        &mut d,
        &id_of(id, "hint"),
        60.0,
        278.0,
        520.0,
        "Pick Highlighter, then drag across the words.",
        14.0,
    );
    d
}

fn eraser(id: &str) -> Document {
    let mut d = base("Eraser & eyedropper");
    flourish(&mut d, &id_of(id, "ink"), 80.0, 160.0, 300.0);
    boxed(
        &mut d,
        &id_of(id, "erased"),
        190.0,
        130.0,
        120.0,
        64.0,
        "#ffffff",
        "#adb5bd",
        "",
    );
    text(
        &mut d,
        &id_of(id, "erased-label"),
        196.0,
        148.0,
        110.0,
        "erased",
        13.0,
    );
    boxed(
        &mut d,
        &id_of(id, "chip"),
        440.0,
        128.0,
        90.0,
        60.0,
        "#ff8787",
        "#e03131",
        "",
    );
    arrow(
        &mut d,
        &id_of(id, "pick"),
        [440.0, 190.0],
        [380.0, 250.0],
        Arrowhead::Dot,
    );
    text(
        &mut d,
        &id_of(id, "hint"),
        80.0,
        306.0,
        500.0,
        "The eyedropper copies a colour from anything you point at.",
        13.0,
    );
    d
}

fn style_panel(id: &str) -> Document {
    let mut d = base("Style panel");
    for (i, fill) in ["#ffd43b", "#74c0fc", "#8ce99a"].iter().enumerate() {
        boxed(
            &mut d,
            &id_of(id, &format!("swatch-{i}")),
            80.0 + i as f32 * 120.0,
            120.0,
            96.0,
            96.0,
            fill,
            "#495057",
            "",
        );
    }
    text(
        &mut d,
        &id_of(id, "hint"),
        80.0,
        240.0,
        500.0,
        "Stroke, fill, width and opacity — for new work or the selection.",
        14.0,
    );
    text(
        &mut d,
        &id_of(id, "hint2"),
        80.0,
        268.0,
        500.0,
        "WIDTH 6 · OPACITY 100%",
        13.0,
    );
    d
}

fn hand_calibration(id: &str) -> Document {
    let mut d = base("Calibrate your hand");
    for (i, name) in ["Clean", "Careful", "Sketch", "Loose"].iter().enumerate() {
        let y = 116.0 + i as f32 * 54.0;
        let mut points = Vec::new();
        for k in 0..=24 {
            let t = k as f32 / 24.0;
            let wobble = if i == 0 {
                0.0
            } else {
                (t * 21.0).sin() * (i as f32)
            };
            points.push([90.0 + 360.0 * t, y + wobble]);
        }
        stroke(
            &mut d,
            &id_of(id, &format!("hand-{i}")),
            &points,
            Brush::Ink,
            "#343a40",
            3.0 + i as f32 * 0.4,
        );
        text(
            &mut d,
            &id_of(id, &format!("name-{i}")),
            470.0,
            y - 10.0,
            100.0,
            name,
            14.0,
        );
    }
    d
}

fn stylus_pressure(id: &str) -> Document {
    let mut d = base("Stylus pressure");
    for i in 0..4 {
        let y = 124.0 + i as f32 * 56.0;
        // Each stroke is pressed firmer than the one above it. The press builds from light at the
        // start to its peak in the middle and eases off, so the width changes along the stroke.
        // The floor is light, so the swell is clearly visible; the peak rises from stroke to stroke.
        let peak = 0.6 + 0.13 * i as f32;
        let mut points = Vec::new();
        let mut pressure = Vec::new();
        let mut time_ms = Vec::new();
        for k in 0..=26 {
            let t = k as f32 / 26.0;
            points.push([
                90.0 + 360.0 * t,
                y + (t * std::f32::consts::TAU).sin() * 12.0,
            ]);
            pressure.push(0.08 + (peak - 0.08) * (t * std::f32::consts::PI).sin());
            time_ms.push(k * 30);
        }
        stroke(
            &mut d,
            &id_of(id, &format!("press-{i}")),
            &points,
            Brush::Ink,
            "#1971c2",
            4.0 + i as f32 * 2.0,
        );
        // Recorded pressure and timing are what a tablet stroke carries. The timing also marks the
        // stroke as recorded, so the renderer uses its pressure rather than a clean hand's width.
        if let Some(last) = d.elements.last_mut() {
            last.pressure = pressure;
            last.time_ms = time_ms;
        }
    }
    text(
        &mut d,
        &id_of(id, "hint"),
        80.0,
        348.0,
        480.0,
        "Press harder for a wider line; tilt with a tablet.",
        13.0,
    );
    d
}

fn insert_shapes(id: &str) -> Document {
    let mut d = base("Insert shapes");
    boxed(
        &mut d,
        &id_of(id, "rect"),
        70.0,
        122.0,
        140.0,
        96.0,
        "#e7f5ff",
        "#1971c2",
        "Rect",
    );
    ellipse(
        &mut d,
        &id_of(id, "circle"),
        250.0,
        122.0,
        130.0,
        96.0,
        "#fff3bf",
        "#f08c00",
    );
    diamond(
        &mut d,
        &id_of(id, "decision"),
        430.0,
        112.0,
        150.0,
        116.0,
        "Decision",
    );
    text(
        &mut d,
        &id_of(id, "hint"),
        70.0,
        276.0,
        520.0,
        "Pick a shape, then drag it out. Hold Shift to keep it square.",
        13.0,
    );
    d
}

fn connectors(id: &str) -> Document {
    let mut d = base("Bind connectors");
    boxed(
        &mut d,
        &id_of(id, "a"),
        62.0,
        124.0,
        160.0,
        92.0,
        "#e7f5ff",
        "#1971c2",
        "Start",
    );
    boxed(
        &mut d,
        &id_of(id, "b"),
        426.0,
        124.0,
        160.0,
        92.0,
        "#fff3bf",
        "#f08c00",
        "End",
    );
    arrow(
        &mut d,
        &id_of(id, "link"),
        [222.0, 170.0],
        [426.0, 170.0],
        Arrowhead::Arrow,
    );
    arrow(
        &mut d,
        &id_of(id, "back"),
        [426.0, 210.0],
        [222.0, 210.0],
        Arrowhead::Arrow,
    );
    text(
        &mut d,
        &id_of(id, "hint"),
        62.0,
        270.0,
        500.0,
        "A bound connector follows the shapes it joins.",
        13.0,
    );
    d
}

fn connector_ends(id: &str) -> Document {
    let mut d = base("Connector ends");
    let heads = [
        ("Arrow", Arrowhead::Arrow),
        ("Triangle", Arrowhead::Triangle),
        ("Diamond", Arrowhead::Diamond),
        ("Dot", Arrowhead::Dot),
    ];
    for (i, (name, head)) in heads.iter().enumerate() {
        let x = 70.0 + i as f32 * 148.0;
        arrow(
            &mut d,
            &id_of(id, &format!("a-{i}")),
            [x, 150.0],
            [x + 100.0, 150.0],
            *head,
        );
        text(
            &mut d,
            &id_of(id, &format!("t-{i}")),
            x,
            180.0,
            120.0,
            name,
            13.0,
        );
    }
    text(
        &mut d,
        &id_of(id, "hint"),
        70.0,
        250.0,
        520.0,
        "1 → many, or any of the ERD cardinalities.",
        13.0,
    );
    d
}

fn shape_packs(id: &str) -> Document {
    let mut d = base("Shape packs & stencils");
    ui_input(
        &mut d,
        &id_of(id, "search"),
        60.0,
        78.0,
        520.0,
        42.0,
        "Search 60 shapes · 4 packs",
    );
    for (i, name) in ["Tech & Cloud", "Process", "UML", "Flowchart"]
        .iter()
        .enumerate()
    {
        boxed(
            &mut d,
            &id_of(id, &format!("chip-{i}")),
            60.0 + i as f32 * 133.0,
            136.0,
            121.0,
            34.0,
            "#f1f3f5",
            "#adb5bd",
            name,
        );
    }
    diamond(
        &mut d,
        &id_of(id, "decision"),
        70.0,
        190.0,
        150.0,
        96.0,
        "Decision",
    );
    boxed(
        &mut d,
        &id_of(id, "gateway"),
        250.0,
        200.0,
        150.0,
        76.0,
        "#e7f5ff",
        "#1971c2",
        "Gateway",
    );
    boxed(
        &mut d,
        &id_of(id, "server"),
        430.0,
        200.0,
        150.0,
        76.0,
        "#e7f5ff",
        "#1971c2",
        "Server",
    );
    boxed(
        &mut d,
        &id_of(id, "change-shape"),
        60.0,
        300.0,
        320.0,
        44.0,
        "#e5dbff",
        "#9775fa",
        "Change shape… keeps bindings",
    );
    text(
        &mut d,
        &id_of(id, "hint"),
        60.0,
        356.0,
        520.0,
        "Click or drag to place · Picture / Ink for icons",
        13.0,
    );
    d
}

fn smart_grid_flow(id: &str) -> Document {
    let mut d = base("Smart grid & flow");
    boxed(
        &mut d,
        &id_of(id, "start"),
        60.0,
        120.0,
        130.0,
        80.0,
        "#e7f5ff",
        "#1971c2",
        "Start",
    );
    boxed(
        &mut d,
        &id_of(id, "obstacle"),
        270.0,
        110.0,
        140.0,
        100.0,
        "#fff3bf",
        "#f08c00",
        "Box",
    );
    boxed(
        &mut d,
        &id_of(id, "end"),
        490.0,
        120.0,
        110.0,
        80.0,
        "#d3f9d8",
        "#2f9e44",
        "End",
    );
    stroke(
        &mut d,
        &id_of(id, "route"),
        &[
            [190.0, 160.0],
            [230.0, 160.0],
            [230.0, 90.0],
            [450.0, 90.0],
            [450.0, 160.0],
            [490.0, 160.0],
        ],
        Brush::Ink,
        "#1971c2",
        3.0,
    );
    for i in 0..5 {
        ellipse(
            &mut d,
            &id_of(id, &format!("dot-{i}")),
            250.0 + i as f32 * 36.0,
            84.0,
            12.0,
            12.0,
            "#1971c2",
            "#1971c2",
        );
    }
    arrow(
        &mut d,
        &id_of(id, "into-end"),
        [450.0, 160.0],
        [490.0, 160.0],
        Arrowhead::Arrow,
    );
    text(
        &mut d,
        &id_of(id, "smart-label"),
        60.0,
        228.0,
        520.0,
        "Smart grid · elbow around the box",
        13.0,
    );
    boxed(
        &mut d,
        &id_of(id, "bridge"),
        60.0,
        262.0,
        250.0,
        40.0,
        "#f1f3f5",
        "#adb5bd",
        "Bridge / Gap at crossings",
    );
    boxed(
        &mut d,
        &id_of(id, "stills"),
        330.0,
        262.0,
        250.0,
        40.0,
        "#f1f3f5",
        "#adb5bd",
        "Stills: no particles",
    );
    text(
        &mut d,
        &id_of(id, "hint"),
        60.0,
        322.0,
        520.0,
        "Flow: dots · dashes · comet · pulse in motion only",
        13.0,
    );
    d
}

fn ui_components(id: &str) -> Document {
    let mut d = base("UI components");
    ui_card(
        &mut d,
        &id_of(id, "card"),
        60.0,
        104.0,
        240.0,
        170.0,
        "Checkout",
    );
    ui_button(
        &mut d,
        &id_of(id, "button"),
        320.0,
        126.0,
        150.0,
        40.0,
        "Buy now",
    );
    ui_input(
        &mut d,
        &id_of(id, "input"),
        320.0,
        186.0,
        230.0,
        44.0,
        "Email address",
    );
    text(
        &mut d,
        &id_of(id, "hint"),
        60.0,
        300.0,
        520.0,
        "Drag a card, button or input; edit its label in place.",
        13.0,
    );
    d
}

fn align_distribute(id: &str) -> Document {
    let mut d = base("Align & distribute");
    for i in 0..3 {
        boxed(
            &mut d,
            &id_of(id, &format!("box-{i}")),
            90.0 + i as f32 * 152.0,
            132.0 + (i as f32) * 10.0,
            120.0,
            76.0,
            "#f8f9fa",
            "#868e96",
            "",
        );
    }
    stroke(
        &mut d,
        &id_of(id, "guide"),
        &[[90.0, 170.0], [570.0, 170.0]],
        Brush::Ink,
        "#e03131",
        1.5,
    );
    text(
        &mut d,
        &id_of(id, "hint"),
        90.0,
        268.0,
        500.0,
        "Select several, then align edges or distribute evenly.",
        13.0,
    );
    d
}

fn select_nudge(id: &str) -> Document {
    let mut d = base("Select & nudge");
    boxed(
        &mut d,
        &id_of(id, "card"),
        96.0,
        126.0,
        200.0,
        120.0,
        "#e7f5ff",
        "#1971c2",
        "Selected",
    );
    boxed(
        &mut d,
        &id_of(id, "target"),
        356.0,
        126.0,
        200.0,
        120.0,
        "#f8f9fa",
        "#ced4da",
        "",
    );
    stroke(
        &mut d,
        &id_of(id, "marquee"),
        &[
            [72.0, 106.0],
            [320.0, 106.0],
            [320.0, 268.0],
            [72.0, 268.0],
            [72.0, 106.0],
        ],
        Brush::Pencil,
        "#1971c2",
        1.5,
    );
    arrow(
        &mut d,
        &id_of(id, "nudge"),
        [200.0, 190.0],
        [270.0, 190.0],
        Arrowhead::Arrow,
    );
    d
}

fn groups_layers(id: &str) -> Document {
    let mut d = base("Groups & layers");
    for (i, fill) in ["#ffd43b", "#74c0fc", "#8ce99a"].iter().enumerate() {
        let mut e = boxed(
            &mut d,
            &id_of(id, &format!("layer-{i}")),
            110.0 + i as f32 * 60.0,
            126.0 + i as f32 * 44.0,
            220.0,
            130.0,
            fill,
            "#495057",
            &format!("Layer {}", i + 1),
        );
        e.group = Some(id_of(id, "stack"));
        if let Some(last) = d.elements.last_mut() {
            *last = e;
        }
    }
    text(
        &mut d,
        &id_of(id, "hint"),
        110.0,
        330.0,
        500.0,
        "A group moves as one; the layer list reorders it.",
        13.0,
    );
    d
}

fn copy_paste_style(id: &str) -> Document {
    let mut d = base("Copy & paste style");
    boxed(
        &mut d,
        &id_of(id, "source"),
        70.0,
        128.0,
        160.0,
        110.0,
        "#fff3bf",
        "#f08c00",
        "Style",
    );
    boxed(
        &mut d,
        &id_of(id, "target"),
        410.0,
        128.0,
        160.0,
        110.0,
        "#ffffff",
        "#adb5bd",
        "Target",
    );
    arrow(
        &mut d,
        &id_of(id, "carry"),
        [230.0, 184.0],
        [410.0, 184.0],
        Arrowhead::Arrow,
    );
    text(
        &mut d,
        &id_of(id, "hint"),
        70.0,
        278.0,
        500.0,
        "Ctrl+Alt+C copies a style; Ctrl+Alt+V applies it.",
        13.0,
    );
    d
}

fn view_pan_zoom(id: &str) -> Document {
    let mut d = base("Pan & zoom");
    frame(
        &mut d,
        &id_of(id, "canvas"),
        70.0,
        106.0,
        480.0,
        210.0,
        "Drawing",
    );
    boxed(
        &mut d,
        &id_of(id, "zoom"),
        430.0,
        146.0,
        110.0,
        100.0,
        "transparent",
        "#e03131",
        "",
    );
    text(
        &mut d,
        &id_of(id, "hint"),
        70.0,
        336.0,
        500.0,
        "Space+drag pans · Ctrl+scroll zooms · F fits the page.",
        13.0,
    );
    d
}

fn uml_diagrams(id: &str) -> Document {
    let mut d = base("UML diagrams");
    boxed(
        &mut d,
        &id_of(id, "customer"),
        60.0,
        80.0,
        150.0,
        44.0,
        "#e7f5ff",
        "#1971c2",
        "Customer",
    );
    arrow(
        &mut d,
        &id_of(id, "generalization"),
        [135.0, 124.0],
        [135.0, 168.0],
        Arrowhead::TriangleOpen,
    );
    text(
        &mut d,
        &id_of(id, "gen-label"),
        220.0,
        118.0,
        300.0,
        "hollow triangle = generalization",
        13.0,
    );
    boxed(
        &mut d,
        &id_of(id, "order-head"),
        60.0,
        170.0,
        240.0,
        40.0,
        "#d0ebff",
        "#1971c2",
        "Order",
    );
    boxed(
        &mut d,
        &id_of(id, "order-attrs"),
        60.0,
        210.0,
        240.0,
        44.0,
        "#ffffff",
        "#adb5bd",
        "- total: Money",
    );
    boxed(
        &mut d,
        &id_of(id, "order-ops"),
        60.0,
        254.0,
        240.0,
        44.0,
        "#ffffff",
        "#adb5bd",
        "place(): Receipt",
    );
    boxed(
        &mut d,
        &id_of(id, "user"),
        360.0,
        80.0,
        110.0,
        36.0,
        "#e7f5ff",
        "#1971c2",
        "User",
    );
    boxed(
        &mut d,
        &id_of(id, "system"),
        500.0,
        80.0,
        110.0,
        36.0,
        "#fff3bf",
        "#f08c00",
        "System",
    );
    stroke(
        &mut d,
        &id_of(id, "lifeline-user"),
        &[[415.0, 116.0], [415.0, 285.0]],
        Brush::Pencil,
        "#868e96",
        2.0,
    );
    stroke(
        &mut d,
        &id_of(id, "lifeline-system"),
        &[[555.0, 116.0], [555.0, 285.0]],
        Brush::Pencil,
        "#868e96",
        2.0,
    );
    arrow(
        &mut d,
        &id_of(id, "message"),
        [415.0, 150.0],
        [555.0, 150.0],
        Arrowhead::Arrow,
    );
    text(
        &mut d,
        &id_of(id, "message-label"),
        415.0,
        162.0,
        200.0,
        "placeOrder()",
        13.0,
    );
    arrow(
        &mut d,
        &id_of(id, "reply"),
        [555.0, 200.0],
        [415.0, 200.0],
        Arrowhead::Arrow,
    );
    text(
        &mut d,
        &id_of(id, "pack-hint"),
        60.0,
        330.0,
        540.0,
        "UML pack · use case / state / activity shapes + lanes",
        13.0,
    );
    d
}

fn swimlanes(id: &str) -> Document {
    let mut d = base("Swimlanes");
    let lanes = [("Customer", 118.0), ("Sales", 202.0), ("Fulfilment", 286.0)];
    for (i, (name, y)) in lanes.iter().enumerate() {
        lane(
            &mut d,
            &id_of(id, &format!("lane-{i}")),
            50.0,
            *y,
            550.0,
            80.0,
            name,
        );
    }
    for (i, (label, y)) in [("Order", 150.0), ("Confirm", 234.0), ("Ship", 318.0)]
        .iter()
        .enumerate()
    {
        boxed(
            &mut d,
            &id_of(id, &format!("step-{i}")),
            240.0,
            *y,
            120.0,
            40.0,
            "#e7f5ff",
            "#1971c2",
            label,
        );
    }
    arrow(
        &mut d,
        &id_of(id, "flow"),
        [300.0, 170.0],
        [300.0, 234.0],
        Arrowhead::Arrow,
    );
    d
}

fn erd_tables(id: &str) -> Document {
    let mut d = base("ERD tables");
    erd(
        &mut d,
        &id_of(id, "customer"),
        "Customer",
        &[
            ("id", "uuid", "PK"),
            ("email", "text", ""),
            ("name", "text", ""),
        ],
        190.0,
        140.0,
    );
    erd(
        &mut d,
        &id_of(id, "order"),
        "Order",
        &[
            ("id", "uuid", "PK"),
            ("customer_id", "uuid", "FK"),
            ("total", "money", ""),
        ],
        500.0,
        140.0,
    );
    arrow(
        &mut d,
        &id_of(id, "rel"),
        [296.0, 166.0],
        [330.0, 166.0],
        Arrowhead::One,
    );
    text(
        &mut d,
        &id_of(id, "hint"),
        70.0,
        330.0,
        500.0,
        "One customer has many orders: a real relationship.",
        13.0,
    );
    d
}

fn tables(id: &str) -> Document {
    let mut d = base("Tables");
    table_card(
        &mut d,
        &id_of(id, "table"),
        90.0,
        116.0,
        vec![
            vec!["City", "Nights", "Rating"],
            vec!["Lisbon", "3", "4.8"],
            vec!["Porto", "2", "4.7"],
            vec!["Sintra", "1", "4.9"],
        ],
    );
    text(
        &mut d,
        &id_of(id, "hint"),
        90.0,
        306.0,
        500.0,
        "Paste a CSV or Markdown table; edit cells in place.",
        13.0,
    );
    d
}

fn timeline(id: &str) -> Document {
    let mut d = base("Timeline");
    timeline_card(&mut d, &id_of(id, "timeline"), 44.0, 76.0, 560.0, 300.0);
    d
}

fn charts(id: &str) -> Document {
    let mut d = base("Charts");
    chart_card(&mut d, &id_of(id, "chart"), 54.0, 70.0, 540.0, 320.0);
    d
}

fn code_cards(id: &str) -> Document {
    let mut d = base("Code cards");
    code_card(
        &mut d,
        &id_of(id, "code"),
        70.0,
        102.0,
        510.0,
        230.0,
        "src/tutorial_demo.rs",
        "pub fn demo() -> Document {\n    let mut doc = Document::default();\n    doc.meta.title = \"Demo\".into();\n    doc\n}\n",
        "rust",
    );
    text(
        &mut d,
        &id_of(id, "hint"),
        70.0,
        348.0,
        500.0,
        "Paste code, link a file, and highlight lines.",
        13.0,
    );
    d
}

fn markdown_notes(id: &str) -> Document {
    let mut d = base("Markdown notes");
    markdown_card(
        &mut d,
        &id_of(id, "note"),
        70.0,
        100.0,
        500.0,
        250.0,
        "# Plan\n\n- [x] Sketch the idea\n- [ ] Pick colours\n- [ ] Present on Friday\n\n**Bold** and `code` both render.\n",
    );
    d
}

fn paste_anything(id: &str) -> Document {
    let mut d = base("Paste anything");
    let mut clipboard = boxed(
        &mut d,
        &id_of(id, "clipboard"),
        70.0,
        120.0,
        170.0,
        170.0,
        "#f8f9fa",
        "#868e96",
        "Clipboard",
    );
    clipboard.style.dash = crate::scene::Dash::Dashed;
    boxed(
        &mut d,
        &id_of(id, "pasted"),
        330.0,
        120.0,
        220.0,
        170.0,
        "#e7f5ff",
        "#1971c2",
        "Pasted",
    );
    arrow(
        &mut d,
        &id_of(id, "paste"),
        [244.0, 205.0],
        [330.0, 205.0],
        Arrowhead::Arrow,
    );
    text(
        &mut d,
        &id_of(id, "hint"),
        70.0,
        318.0,
        520.0,
        "Text, images, SVG and diagrams all land as editable objects.",
        13.0,
    );
    d
}

fn smart_import(id: &str) -> Document {
    let mut d = base("Smart Import");
    // Presentation -> one explicit scene per selected slide.
    text(
        &mut d,
        &id_of(id, "deck-label"),
        44.0,
        58.0,
        540.0,
        "Presentation → scenes",
        14.0,
    );
    for (i, label) in ["Slide 1", "Slide 2", "Slide 3"].iter().enumerate() {
        let x = 44.0 + i as f32 * 188.0;
        boxed(
            &mut d,
            &id_of(id, &format!("slide-{i}")),
            x,
            84.0,
            156.0,
            96.0,
            "#e7f5ff",
            "#1971c2",
            label,
        );
        text(
            &mut d,
            &id_of(id, &format!("slide-body-{i}")),
            x + 14.0,
            132.0,
            128.0,
            "editable text + shape",
            10.0,
        );
    }
    // Workbook -> named sections with editable tables and charts.
    text(
        &mut d,
        &id_of(id, "sheet-label"),
        44.0,
        202.0,
        540.0,
        "Workbook → sections",
        14.0,
    );
    frame(
        &mut d,
        &id_of(id, "sheet"),
        44.0,
        228.0,
        548.0,
        148.0,
        "Summary sheet",
    );
    table_card(
        &mut d,
        &id_of(id, "table"),
        70.0,
        262.0,
        vec![
            vec!["Region", "Q4"],
            vec!["North", "1,200"],
            vec!["South", "900"],
        ],
    );
    boxed(
        &mut d,
        &id_of(id, "chart"),
        392.0,
        266.0,
        160.0,
        82.0,
        "#f8f9fa",
        "#495057",
        "Chart",
    );
    text(
        &mut d,
        &id_of(id, "hint"),
        44.0,
        384.0,
        548.0,
        "Review first; Import commits once and one Undo removes it all.",
        12.0,
    );
    d
}

fn paste_diagrams(id: &str) -> Document {
    let mut d = base("Paste diagrams");
    code_card(
        &mut d,
        &id_of(id, "mermaid"),
        60.0,
        90.0,
        240.0,
        120.0,
        "flowchart.mmd",
        "flowchart LR\n  A[Start] --> B[Done]\n",
        "mermaid",
    );
    arrow(
        &mut d,
        &id_of(id, "link"),
        [300.0, 150.0],
        [340.0, 150.0],
        Arrowhead::Arrow,
    );
    boxed(
        &mut d,
        &id_of(id, "block"),
        340.0,
        95.0,
        240.0,
        70.0,
        "#e5dbff",
        "#6741d9",
        "Diagram block · default",
    );
    boxed(
        &mut d,
        &id_of(id, "shapes"),
        340.0,
        185.0,
        240.0,
        60.0,
        "#e7f5ff",
        "#1971c2",
        "Shapes · explicit loose shapes",
    );
    text(
        &mut d,
        &id_of(id, "hint"),
        60.0,
        275.0,
        540.0,
        "Default: one editable block · Shapes only when chosen",
        13.0,
    );
    boxed(
        &mut d,
        &id_of(id, "uml"),
        60.0,
        320.0,
        540.0,
        40.0,
        "#fff3bf",
        "#f08c00",
        "Also offered: UML classes · UML sequence",
    );
    d
}

fn file_content(id: &str) -> Document {
    let mut d = base("File content");
    code_card(
        &mut d,
        &id_of(id, "file"),
        70.0,
        106.0,
        500.0,
        230.0,
        "notes.md",
        "# Trip notes\n\n- Ferry at 09:00\n- Museum at noon\n- Dinner by the river\n",
        "markdown",
    );
    text(
        &mut d,
        &id_of(id, "hint"),
        70.0,
        348.0,
        500.0,
        "Drop a text or code file and it becomes a card.",
        13.0,
    );
    d
}

fn import_images(id: &str) -> Document {
    let mut d = base("Import images");
    picture(&mut d, &id_of(id, "photo"), 90.0, 108.0, 300.0, 210.0);
    arrow(
        &mut d,
        &id_of(id, "drop"),
        [420.0, 150.0],
        [390.0, 190.0],
        Arrowhead::Arrow,
    );
    text(
        &mut d,
        &id_of(id, "hint"),
        90.0,
        336.0,
        500.0,
        "Drop a picture, or paste one; it stays in the drawing.",
        13.0,
    );
    d
}

fn image_crop(id: &str) -> Document {
    let mut d = base("Crop & spotlight");
    picture(&mut d, &id_of(id, "photo"), 70.0, 104.0, 320.0, 230.0);
    stroke(
        &mut d,
        &id_of(id, "crop"),
        &[
            [150.0, 140.0],
            [300.0, 140.0],
            [300.0, 280.0],
            [150.0, 280.0],
            [150.0, 140.0],
        ],
        Brush::Ink,
        "#e03131",
        2.0,
    );
    text(
        &mut d,
        &id_of(id, "hint"),
        70.0,
        350.0,
        520.0,
        "Crop keeps the area; spotlight dims everything else.",
        13.0,
    );
    d
}

fn image_redact(id: &str) -> Document {
    let mut d = base("Redact a picture");
    picture(&mut d, &id_of(id, "photo"), 90.0, 104.0, 320.0, 230.0);
    boxed(
        &mut d,
        &id_of(id, "bar1"),
        130.0,
        150.0,
        190.0,
        26.0,
        "#000000",
        "#000000",
        "",
    );
    boxed(
        &mut d,
        &id_of(id, "bar2"),
        130.0,
        206.0,
        150.0,
        26.0,
        "#000000",
        "#000000",
        "",
    );
    text(
        &mut d,
        &id_of(id, "hint"),
        90.0,
        348.0,
        500.0,
        "Redaction burns the pixels out of the exported file.",
        13.0,
    );
    d
}

fn image_blur_pixelate(id: &str) -> Document {
    let mut d = base("Blur or pixelate a picture");
    picture(&mut d, &id_of(id, "photo"), 90.0, 104.0, 320.0, 230.0);
    // A mosaic over the picture's right side, the way pixelate hides a face or an email.
    let shades = [
        "#748ffc", "#4c6ef5", "#91a7ff", "#5c7cfa", "#9775fa", "#845ef7", "#b197fc", "#7950f2",
    ];
    for row in 0..4 {
        for col in 0..4 {
            boxed(
                &mut d,
                &id_of(id, &format!("mosaic-{row}-{col}")),
                270.0 + col as f32 * 28.0,
                144.0 + row as f32 * 28.0,
                28.0,
                28.0,
                shades[(row * 4 + col) % shades.len()],
                shades[(row * 4 + col) % shades.len()],
                "",
            );
        }
    }
    text(
        &mut d,
        &id_of(id, "blur-hint"),
        90.0,
        344.0,
        240.0,
        "Blur softens detail",
        13.0,
    );
    text(
        &mut d,
        &id_of(id, "pixelate-hint"),
        270.0,
        344.0,
        260.0,
        "Pixelate turns it to blocks",
        13.0,
    );
    d
}

fn image_trace(id: &str) -> Document {
    let mut d = base("Trace a picture");
    picture(&mut d, &id_of(id, "photo"), 90.0, 104.0, 300.0, 220.0);
    flourish(&mut d, &id_of(id, "trace"), 120.0, 210.0, 240.0);
    text(
        &mut d,
        &id_of(id, "hint"),
        90.0,
        344.0,
        520.0,
        "Lower the picture's opacity, lock it, and draw over the top.",
        13.0,
    );
    d
}

fn svg_colours(id: &str) -> Document {
    let mut d = base("Recolour an SVG");
    // The same small picture twice: in the file's own colours, then with two swatches swapped.
    let pictures = [
        (
            "original", 50.0_f32, "Original", "#e7f5ff", "#1971c2", "#ffd43b", "#f08c00", "#495057",
        ),
        (
            "recoloured",
            350.0_f32,
            "Recoloured",
            "#fff0f6",
            "#c2255c",
            "#b197fc",
            "#7048e8",
            "#2b8a3e",
        ),
    ];
    for (key, x, label, body, body_line, sun, sun_line, hills) in pictures {
        frame(
            &mut d,
            &id_of(id, &format!("{key}-frame")),
            x,
            104.0,
            240.0,
            220.0,
            label,
        );
        boxed(
            &mut d,
            &id_of(id, &format!("{key}-body")),
            x + 30.0,
            150.0,
            180.0,
            120.0,
            body,
            body_line,
            "",
        );
        ellipse(
            &mut d,
            &id_of(id, &format!("{key}-sun")),
            x + 160.0,
            160.0,
            36.0,
            36.0,
            sun,
            sun_line,
        );
        stroke(
            &mut d,
            &id_of(id, &format!("{key}-hills")),
            &[
                [x + 48.0, 255.0],
                [x + 98.0, 205.0],
                [x + 136.0, 236.0],
                [x + 166.0, 214.0],
                [x + 192.0, 252.0],
            ],
            Brush::Ink,
            hills,
            3.0,
        );
    }
    arrow(
        &mut d,
        &id_of(id, "go"),
        [300.0, 214.0],
        [344.0, 214.0],
        Arrowhead::Arrow,
    );
    text(
        &mut d,
        &id_of(id, "hint"),
        80.0,
        348.0,
        480.0,
        "Pick a swatch, then a colour. Reset colours brings the file's own back.",
        13.0,
    );
    d
}

fn pins(id: &str) -> Document {
    let mut d = base("Pins");
    ui_card(
        &mut d,
        &id_of(id, "card"),
        120.0,
        104.0,
        300.0,
        210.0,
        "Checkout",
    );
    pin(&mut d, &id_of(id, "pin1"), 140.0, 118.0, "1");
    pin(&mut d, &id_of(id, "pin2"), 360.0, 246.0, "2");
    text(
        &mut d,
        &id_of(id, "hint"),
        120.0,
        330.0,
        480.0,
        "Pins count in order and follow what they sit on.",
        13.0,
    );
    d
}

fn callouts(id: &str) -> Document {
    let mut d = base("Callouts");
    boxed(
        &mut d,
        &id_of(id, "box"),
        80.0,
        150.0,
        170.0,
        110.0,
        "#e7f5ff",
        "#1971c2",
        "Header",
    );
    arrow(
        &mut d,
        &id_of(id, "arrow"),
        [250.0, 190.0],
        [350.0, 150.0],
        Arrowhead::Arrow,
    );
    sticky(
        &mut d,
        &id_of(id, "note"),
        350.0,
        110.0,
        200.0,
        100.0,
        "Move this above the fold",
    );
    text(
        &mut d,
        &id_of(id, "hint"),
        80.0,
        306.0,
        500.0,
        "The callout arrow and its note stay together.",
        13.0,
    );
    d
}

fn annotate_cli(id: &str) -> Document {
    let mut d = base("Annotate from the CLI");
    code_card(
        &mut d,
        &id_of(id, "cmd"),
        60.0,
        100.0,
        330.0,
        150.0,
        "shell",
        "crtalo annotate screenshot.png\n",
        "bash",
    );
    picture(&mut d, &id_of(id, "shot"), 420.0, 104.0, 170.0, 140.0);
    arrow(
        &mut d,
        &id_of(id, "to"),
        [390.0, 176.0],
        [420.0, 176.0],
        Arrowhead::Arrow,
    );
    text(
        &mut d,
        &id_of(id, "hint"),
        60.0,
        280.0,
        500.0,
        "One command opens the screenshot ready to mark up.",
        13.0,
    );
    d
}

fn copy_png(id: &str) -> Document {
    let mut d = base("Copy a PNG");
    boxed(
        &mut d,
        &id_of(id, "drawing"),
        70.0,
        120.0,
        230.0,
        160.0,
        "#f8f9fa",
        "#868e96",
        "Drawing",
    );
    boxed(
        &mut d,
        &id_of(id, "png"),
        400.0,
        120.0,
        160.0,
        160.0,
        "#e7f5ff",
        "#1971c2",
        "PNG",
    );
    arrow(
        &mut d,
        &id_of(id, "copy"),
        [304.0, 200.0],
        [400.0, 200.0],
        Arrowhead::Arrow,
    );
    text(
        &mut d,
        &id_of(id, "hint"),
        70.0,
        310.0,
        500.0,
        "Copy the drawing as an image for any chat.",
        13.0,
    );
    d
}

fn ai_panel(id: &str) -> Document {
    let mut d = base("AI panel");
    ui_input(
        &mut d,
        &id_of(id, "prompt"),
        70.0,
        116.0,
        360.0,
        44.0,
        "Draw a login flow",
    );
    ui_button(&mut d, &id_of(id, "send"), 446.0, 116.0, 96.0, 44.0, "Run");
    boxed(
        &mut d,
        &id_of(id, "a"),
        90.0,
        200.0,
        140.0,
        70.0,
        "#e7f5ff",
        "#1971c2",
        "Email",
    );
    boxed(
        &mut d,
        &id_of(id, "b"),
        360.0,
        200.0,
        140.0,
        70.0,
        "#fff3bf",
        "#f08c00",
        "Home",
    );
    arrow(
        &mut d,
        &id_of(id, "flow"),
        [230.0, 235.0],
        [360.0, 235.0],
        Arrowhead::Arrow,
    );
    sparkle(&mut d, &id_of(id, "spark"), 500.0, 70.0, 18.0);
    text(
        &mut d,
        &id_of(id, "generate-note"),
        70.0,
        300.0,
        500.0,
        "Ask AI only: generate a picture when asked",
        13.0,
    );
    d
}

fn ai_setup(id: &str) -> Document {
    let mut d = base("Connect OpenCode");
    ui_modal(
        &mut d,
        &id_of(id, "dialog"),
        150.0,
        100.0,
        340.0,
        220.0,
        "Settings · AI & models",
    );
    ui_input(
        &mut d,
        &id_of(id, "server"),
        180.0,
        168.0,
        280.0,
        42.0,
        "Server URL",
    );
    ui_input(
        &mut d,
        &id_of(id, "model"),
        180.0,
        222.0,
        280.0,
        42.0,
        "provider/model",
    );
    text(
        &mut d,
        &id_of(id, "hint"),
        184.0,
        278.0,
        280.0,
        "OpenCode signs in; Crtalo asks for no key.",
        13.0,
    );
    sparkle(&mut d, &id_of(id, "spark"), 508.0, 120.0, 16.0);
    d
}

fn ai_privacy(id: &str) -> Document {
    let mut d = base("AI privacy");
    diamond(
        &mut d,
        &id_of(id, "shield"),
        70.0,
        116.0,
        180.0,
        170.0,
        "Local",
    );
    text(
        &mut d,
        &id_of(id, "line1"),
        300.0,
        130.0,
        300.0,
        "An AI run sends your prompt and the frozen canvas.",
        14.0,
    );
    text(
        &mut d,
        &id_of(id, "line2"),
        300.0,
        162.0,
        300.0,
        "A vision model also receives a PNG of the canvas.",
        14.0,
    );
    boxed(
        &mut d,
        &id_of(id, "lock"),
        300.0,
        208.0,
        130.0,
        54.0,
        "#d3f9d8",
        "#2f9e44",
        "Private",
    );
    d
}

fn region_tidy(id: &str) -> Document {
    let mut d = base("Region & tidy");
    frame(
        &mut d,
        &id_of(id, "region"),
        80.0,
        112.0,
        480.0,
        200.0,
        "Region",
    );
    for i in 0..3 {
        boxed(
            &mut d,
            &id_of(id, &format!("b-{i}")),
            110.0 + i as f32 * 150.0,
            146.0 + (i as f32) * 16.0,
            110.0,
            70.0,
            "#e7f5ff",
            "#1971c2",
            "",
        );
    }
    text(
        &mut d,
        &id_of(id, "hint"),
        80.0,
        330.0,
        500.0,
        "Tidy only touches what is inside the frame.",
        13.0,
    );
    d
}

fn region_ai(id: &str) -> Document {
    let mut d = base("Ask AI in a region");
    frame(
        &mut d,
        &id_of(id, "region"),
        80.0,
        112.0,
        300.0,
        190.0,
        "Region",
    );
    boxed(
        &mut d,
        &id_of(id, "shape"),
        130.0,
        160.0,
        140.0,
        80.0,
        "#f8f9fa",
        "#868e96",
        "Sketch",
    );
    sparkle(&mut d, &id_of(id, "spark"), 300.0, 120.0, 16.0);
    text(
        &mut d,
        &id_of(id, "hint"),
        420.0,
        140.0,
        180.0,
        "Only the framed area changes.",
        13.0,
    );
    d
}

fn ai_tidy(id: &str) -> Document {
    let mut d = base("AI tidy");
    text(
        &mut d,
        &id_of(id, "before"),
        70.0,
        104.0,
        200.0,
        "Before",
        13.0,
    );
    text(
        &mut d,
        &id_of(id, "after"),
        380.0,
        104.0,
        200.0,
        "After",
        13.0,
    );
    boxed(
        &mut d,
        &id_of(id, "b1"),
        70.0,
        136.0,
        100.0,
        60.0,
        "#f8f9fa",
        "#adb5bd",
        "",
    );
    boxed(
        &mut d,
        &id_of(id, "b2"),
        196.0,
        190.0,
        100.0,
        60.0,
        "#f8f9fa",
        "#adb5bd",
        "",
    );
    boxed(
        &mut d,
        &id_of(id, "a1"),
        380.0,
        140.0,
        110.0,
        64.0,
        "#e7f5ff",
        "#1971c2",
        "",
    );
    boxed(
        &mut d,
        &id_of(id, "a2"),
        380.0,
        224.0,
        110.0,
        64.0,
        "#e7f5ff",
        "#1971c2",
        "",
    );
    arrow(
        &mut d,
        &id_of(id, "go"),
        [320.0, 200.0],
        [370.0, 200.0],
        Arrowhead::Arrow,
    );
    d
}

/// A gentle wave through `x0` to `x1` around `y`, for an example stroke.
fn wave(x0: f32, x1: f32, y: f32) -> Vec<[f32; 2]> {
    let steps = 16;
    (0..=steps)
        .map(|i| {
            let t = i as f32 / steps as f32;
            [x0 + (x1 - x0) * t, y + (t * 6.0).sin() * 10.0]
        })
        .collect()
}

fn make_a_style(id: &str) -> Document {
    let mut d = base("Make your own style");
    // Two sections, each a rectangle with its heading at the top and one example inside.
    boxed(
        &mut d,
        &id_of(id, "lines"),
        40.0,
        70.0,
        280.0,
        250.0,
        "transparent",
        "#adb5bd",
        "",
    );
    text(
        &mut d,
        &id_of(id, "lines-head"),
        56.0,
        84.0,
        240.0,
        "Lines",
        16.0,
    );
    stroke(
        &mut d,
        &id_of(id, "line"),
        &wave(72.0, 300.0, 170.0),
        Brush::Ink,
        "#1e1e1e",
        4.0,
    );
    pin(&mut d, &id_of(id, "pin-1"), 66.0, 222.0, "1");
    text(
        &mut d,
        &id_of(id, "note-1"),
        100.0,
        226.0,
        210.0,
        "Pin 1: one pull per stroke",
        13.0,
    );

    boxed(
        &mut d,
        &id_of(id, "colour"),
        340.0,
        70.0,
        260.0,
        250.0,
        "transparent",
        "#adb5bd",
        "",
    );
    text(
        &mut d,
        &id_of(id, "colour-head"),
        356.0,
        84.0,
        220.0,
        "Colour",
        16.0,
    );
    stroke(
        &mut d,
        &id_of(id, "band"),
        &wave(372.0, 560.0, 170.0),
        Brush::Marker,
        "#4dabf7",
        22.0,
    );
    pin(&mut d, &id_of(id, "pin-2"), 366.0, 222.0, "2");
    text(
        &mut d,
        &id_of(id, "note-2"),
        400.0,
        226.0,
        190.0,
        "Pin 2: marker under the ink",
        13.0,
    );

    // The note the AI reads for the whole style.
    sticky(
        &mut d,
        &id_of(id, "ai"),
        40.0,
        336.0,
        300.0,
        44.0,
        "Notes for AI: the request wins",
    );
    d
}

fn replay_drawing(id: &str) -> Document {
    let mut d = base("Replay the drawing");
    flourish(&mut d, &id_of(id, "ink"), 80.0, 190.0, 330.0);
    stroke(
        &mut d,
        &id_of(id, "play"),
        &[
            [452.0, 128.0],
            [452.0, 208.0],
            [520.0, 168.0],
            [452.0, 128.0],
        ],
        Brush::Ink,
        "#1971c2",
        3.0,
    );
    text(
        &mut d,
        &id_of(id, "hint"),
        80.0,
        300.0,
        500.0,
        "Ctrl+R plays every stroke back in order.",
        13.0,
    );
    d
}

fn present(id: &str) -> Document {
    let mut d = base("Present");
    frame(
        &mut d,
        &id_of(id, "slide"),
        70.0,
        100.0,
        400.0,
        240.0,
        "Slide 1",
    );
    boxed(
        &mut d,
        &id_of(id, "card"),
        110.0,
        150.0,
        220.0,
        100.0,
        "#e7f5ff",
        "#1971c2",
        "Full screen",
    );
    arrow(
        &mut d,
        &id_of(id, "next"),
        [470.0, 220.0],
        [548.0, 220.0],
        Arrowhead::Arrow,
    );
    text(
        &mut d,
        &id_of(id, "hint"),
        70.0,
        356.0,
        500.0,
        "F5 presents; arrows move between scenes.",
        13.0,
    );
    d
}

fn frames_scenes(id: &str) -> Document {
    let mut d = base("Frames & scenes");
    for i in 0..3 {
        frame(
            &mut d,
            &id_of(id, &format!("frame-{i}")),
            50.0 + i as f32 * 190.0,
            116.0,
            160.0,
            180.0,
            &format!("Scene {}", i + 1),
        );
        boxed(
            &mut d,
            &id_of(id, &format!("body-{i}")),
            70.0 + i as f32 * 190.0,
            156.0,
            120.0,
            100.0,
            "#f8f9fa",
            "#ced4da",
            "",
        );
    }
    text(
        &mut d,
        &id_of(id, "hint"),
        50.0,
        320.0,
        540.0,
        "Frames box a section; scenes are camera stops in a replay.",
        13.0,
    );
    d
}

fn narrated_video(id: &str) -> Document {
    let mut d = base("Narrate a video");
    for (i, label) in ["Scene 1", "Scene 2", "Scene 3"].iter().enumerate() {
        boxed(
            &mut d,
            &id_of(id, &format!("scene-{i}")),
            60.0 + i as f32 * 190.0,
            100.0,
            150.0,
            70.0,
            "#e7f5ff",
            "#1971c2",
            label,
        );
    }
    arrow(
        &mut d,
        &id_of(id, "to-scene-2"),
        [210.0, 135.0],
        [250.0, 135.0],
        Arrowhead::Arrow,
    );
    arrow(
        &mut d,
        &id_of(id, "to-scene-3"),
        [400.0, 135.0],
        [440.0, 135.0],
        Arrowhead::Arrow,
    );
    boxed(
        &mut d,
        &id_of(id, "caption-cue"),
        60.0,
        200.0,
        480.0,
        44.0,
        "#e7f5ff",
        "#1971c2",
        "Caption cue · spoken narration",
    );
    boxed(
        &mut d,
        &id_of(id, "mp4"),
        60.0,
        262.0,
        230.0,
        44.0,
        "#d3f9d8",
        "#2f9e44",
        "MP4 · audio + captions",
    );
    boxed(
        &mut d,
        &id_of(id, "files"),
        310.0,
        262.0,
        230.0,
        44.0,
        "#d3f9d8",
        "#2f9e44",
        ".srt / .vtt files",
    );
    text(
        &mut d,
        &id_of(id, "hint"),
        60.0,
        330.0,
        540.0,
        "GIF · burned captions only — notes never exported",
        13.0,
    );
    d
}

fn export_drawing(id: &str) -> Document {
    let mut d = base("Export a drawing");
    boxed(
        &mut d,
        &id_of(id, "drawing"),
        70.0,
        120.0,
        230.0,
        160.0,
        "#f8f9fa",
        "#868e96",
        "Drawing",
    );
    boxed(
        &mut d,
        &id_of(id, "file"),
        410.0,
        120.0,
        160.0,
        160.0,
        "#e7f5ff",
        "#1971c2",
        "SVG / PDF",
    );
    arrow(
        &mut d,
        &id_of(id, "export"),
        [304.0, 200.0],
        [410.0, 200.0],
        Arrowhead::Arrow,
    );
    text(
        &mut d,
        &id_of(id, "hint"),
        70.0,
        310.0,
        500.0,
        "Pick PNG, SVG or PDF, a crop, and a size.",
        13.0,
    );
    d
}

fn export_replay(id: &str) -> Document {
    let mut d = base("Export a replay");
    flourish(&mut d, &id_of(id, "ink"), 80.0, 170.0, 260.0);
    stroke(
        &mut d,
        &id_of(id, "play"),
        &[
            [380.0, 130.0],
            [380.0, 198.0],
            [438.0, 164.0],
            [380.0, 130.0],
        ],
        Brush::Ink,
        "#1971c2",
        3.0,
    );
    arrow(
        &mut d,
        &id_of(id, "to"),
        [450.0, 164.0],
        [510.0, 164.0],
        Arrowhead::Arrow,
    );
    text(&mut d, &id_of(id, "mp4"), 512.0, 146.0, 80.0, "MP4", 16.0);
    text(
        &mut d,
        &id_of(id, "hint"),
        80.0,
        280.0,
        500.0,
        "Export a video of the replay — flow, narration and captions where set.",
        13.0,
    );
    boxed(
        &mut d,
        &id_of(id, "narration-captions"),
        80.0,
        322.0,
        300.0,
        40.0,
        "#d3f9d8",
        "#2f9e44",
        "Narration · captions",
    );
    d
}

fn headless_export(id: &str) -> Document {
    let mut d = base("Headless export");
    code_card(
        &mut d,
        &id_of(id, "cmd"),
        70.0,
        100.0,
        500.0,
        190.0,
        "shell",
        "crtalo --headless-document drawing.rune-canvas.json \\\n  --export out.png\n",
        "bash",
    );
    text(
        &mut d,
        &id_of(id, "hint"),
        70.0,
        312.0,
        500.0,
        "No window, no model: just the file and the image.",
        13.0,
    );
    d
}

fn file_dialog(id: &str) -> Document {
    let mut d = base("The file dialog");
    ui_modal(
        &mut d,
        &id_of(id, "dialog"),
        70.0,
        96.0,
        500.0,
        250.0,
        "Open drawing",
    );
    boxed(
        &mut d,
        &id_of(id, "projects"),
        92.0,
        190.0,
        112.0,
        34.0,
        "#f1f3f5",
        "#adb5bd",
        "Projects",
    );
    ui_input(
        &mut d,
        &id_of(id, "path"),
        220.0,
        190.0,
        328.0,
        42.0,
        "~/Drawings",
    );
    boxed(
        &mut d,
        &id_of(id, "project-badge"),
        220.0,
        252.0,
        206.0,
        40.0,
        "#e5dbff",
        "#6741d9",
        "Crtalo project · 12 drawings",
    );
    ui_button(
        &mut d,
        &id_of(id, "open"),
        438.0,
        252.0,
        110.0,
        40.0,
        "Open",
    );
    boxed(
        &mut d,
        &id_of(id, "open-drawings"),
        220.0,
        302.0,
        180.0,
        36.0,
        "#ffffff",
        "#adb5bd",
        "Open drawings",
    );
    d
}

fn history_versions(id: &str) -> Document {
    let mut d = base("History & versions");
    for i in 0..3 {
        frame(
            &mut d,
            &id_of(id, &format!("version-{i}")),
            90.0 + i as f32 * 34.0,
            116.0 + i as f32 * 26.0,
            240.0,
            150.0,
            &format!("Version {}", i + 1),
        );
    }
    arrow(
        &mut d,
        &id_of(id, "undo"),
        [420.0, 190.0],
        [360.0, 190.0],
        Arrowhead::Arrow,
    );
    text(
        &mut d,
        &id_of(id, "hint"),
        90.0,
        330.0,
        520.0,
        "Ctrl+Alt+S saves a named version to restore later.",
        13.0,
    );
    d
}

fn autosave_recovery(id: &str) -> Document {
    let mut d = base("Autosave & recovery");
    boxed(
        &mut d,
        &id_of(id, "doc"),
        90.0,
        120.0,
        220.0,
        160.0,
        "#f8f9fa",
        "#868e96",
        "Drawing",
    );
    ellipse(
        &mut d,
        &id_of(id, "clock"),
        360.0,
        130.0,
        110.0,
        110.0,
        "#fff3bf",
        "#f08c00",
    );
    stroke(
        &mut d,
        &id_of(id, "hands"),
        &[[415.0, 185.0], [415.0, 155.0], [440.0, 185.0]],
        Brush::Ink,
        "#f08c00",
        2.0,
    );
    text(
        &mut d,
        &id_of(id, "hint"),
        90.0,
        314.0,
        520.0,
        "A crash reopens the last autosaved state.",
        13.0,
    );
    d
}

fn live_share(id: &str) -> Document {
    let mut d = base("Share a drawing live");
    frame(
        &mut d,
        &id_of(id, "host"),
        60.0,
        104.0,
        240.0,
        190.0,
        "Your window",
    );
    frame(
        &mut d,
        &id_of(id, "guest"),
        360.0,
        104.0,
        240.0,
        190.0,
        "Their window",
    );
    for (side, x) in [("host", 90.0), ("guest", 390.0)] {
        boxed(
            &mut d,
            &id_of(id, &format!("{side}-box")),
            x,
            150.0,
            110.0,
            70.0,
            "#e7f5ff",
            "#1971c2",
            "Shared",
        );
        stroke(
            &mut d,
            &id_of(id, &format!("{side}-stroke")),
            &[
                [x + 20.0, 250.0],
                [x + 70.0, 232.0],
                [x + 120.0, 262.0],
                [x + 170.0, 240.0],
            ],
            Brush::Ink,
            "#e8590c",
            3.0,
        );
    }
    arrow(
        &mut d,
        &id_of(id, "link"),
        [306.0, 200.0],
        [354.0, 200.0],
        Arrowhead::Arrow,
    );
    text(
        &mut d,
        &id_of(id, "hint"),
        60.0,
        320.0,
        540.0,
        "Share copies a link; edits from either window show in both.",
        13.0,
    );
    d
}

fn chat_mcp(id: &str) -> Document {
    let mut d = base("Chats & MCP");
    boxed(
        &mut d,
        &id_of(id, "you"),
        70.0,
        116.0,
        260.0,
        74.0,
        "#e7f5ff",
        "#1971c2",
        "Draw a login flow",
    );
    boxed(
        &mut d,
        &id_of(id, "agent"),
        300.0,
        208.0,
        280.0,
        90.0,
        "#fff3bf",
        "#f08c00",
        "Added three shapes",
    );
    text(
        &mut d,
        &id_of(id, "hint"),
        70.0,
        320.0,
        500.0,
        "The agent sees the drawing and edits it with you.",
        13.0,
    );
    d
}

fn live_window(id: &str) -> Document {
    let mut d = base("Live window");
    frame(
        &mut d,
        &id_of(id, "window"),
        90.0,
        104.0,
        400.0,
        230.0,
        "Crtalo",
    );
    ellipse(
        &mut d,
        &id_of(id, "dot"),
        110.0,
        126.0,
        18.0,
        18.0,
        "#40c057",
        "#2f9e44",
    );
    boxed(
        &mut d,
        &id_of(id, "canvas"),
        130.0,
        168.0,
        320.0,
        130.0,
        "#f8f9fa",
        "#ced4da",
        "",
    );
    text(
        &mut d,
        &id_of(id, "hint"),
        90.0,
        350.0,
        500.0,
        "Edits appear in the window as the agent draws.",
        13.0,
    );
    d
}

fn http_jobs(id: &str) -> Document {
    let mut d = base("HTTP jobs");
    boxed(
        &mut d,
        &id_of(id, "client"),
        70.0,
        130.0,
        150.0,
        90.0,
        "#e7f5ff",
        "#1971c2",
        "Client",
    );
    database(
        &mut d,
        &id_of(id, "server"),
        400.0,
        112.0,
        170.0,
        130.0,
        "Crtalo",
    );
    arrow(
        &mut d,
        &id_of(id, "request"),
        [220.0, 158.0],
        [400.0, 158.0],
        Arrowhead::Arrow,
    );
    arrow(
        &mut d,
        &id_of(id, "response"),
        [400.0, 210.0],
        [220.0, 210.0],
        Arrowhead::Arrow,
    );
    text(
        &mut d,
        &id_of(id, "hint"),
        70.0,
        300.0,
        500.0,
        "Long jobs return an id you can poll.",
        13.0,
    );
    d
}

fn mcp_tools(id: &str) -> Document {
    let mut d = base("MCP tools");
    boxed(
        &mut d,
        &id_of(id, "agent"),
        60.0,
        150.0,
        150.0,
        90.0,
        "#fff3bf",
        "#f08c00",
        "Agent",
    );
    for (i, name) in [
        "script",
        "packs · UML",
        "smart grid · flow",
        "look",
        "export",
    ]
    .iter()
    .enumerate()
    {
        boxed(
            &mut d,
            &id_of(id, &format!("tool-{i}")),
            330.0,
            90.0 + i as f32 * 54.0,
            200.0,
            42.0,
            "#e7f5ff",
            "#1971c2",
            name,
        );
    }
    arrow(
        &mut d,
        &id_of(id, "call"),
        [210.0, 195.0],
        [330.0, 120.0],
        Arrowhead::Arrow,
    );
    text(
        &mut d,
        &id_of(id, "hint"),
        60.0,
        340.0,
        540.0,
        "Headless: editable art + PNG preview · no generate_image · chat-made share links",
        12.0,
    );
    d
}

fn headless_conflict(id: &str) -> Document {
    let mut d = base("Headless conflicts");
    frame(
        &mut d,
        &id_of(id, "mine"),
        80.0,
        116.0,
        200.0,
        150.0,
        "On disk",
    );
    frame(
        &mut d,
        &id_of(id, "theirs"),
        380.0,
        116.0,
        200.0,
        150.0,
        "In memory",
    );
    diamond(&mut d, &id_of(id, "warn"), 286.0, 160.0, 90.0, 80.0, "!");
    text(
        &mut d,
        &id_of(id, "hint"),
        80.0,
        318.0,
        520.0,
        "Crtalo asks which version to keep; it never guesses.",
        13.0,
    );
    d
}

fn import_copy(id: &str) -> Document {
    let mut d = base("Import a copy");
    frame(
        &mut d,
        &id_of(id, "source"),
        80.0,
        116.0,
        220.0,
        160.0,
        "Their file",
    );
    boxed(
        &mut d,
        &id_of(id, "copy"),
        410.0,
        116.0,
        180.0,
        160.0,
        "#e7f5ff",
        "#1971c2",
        "Your copy",
    );
    arrow(
        &mut d,
        &id_of(id, "import"),
        [304.0, 196.0],
        [410.0, 196.0],
        Arrowhead::Arrow,
    );
    text(
        &mut d,
        &id_of(id, "hint"),
        80.0,
        314.0,
        520.0,
        "The original is only read, never changed.",
        13.0,
    );
    d
}

fn stamps(id: &str) -> Document {
    let mut d = base("Stamps");
    // One star saved as a stamp, placed three times. The middle and right copies were recoloured.
    let colours = ["#e8590c", "#7048e8", "#2f9e44"];
    for (i, (x, y)) in [(130.0, 140.0), (300.0, 170.0), (470.0, 140.0)]
        .iter()
        .enumerate()
    {
        let mut points = Vec::new();
        for k in 0..=10 {
            let angle = -std::f32::consts::FRAC_PI_2 + k as f32 * std::f32::consts::TAU / 10.0;
            let r = if k % 2 == 0 { 34.0 } else { 15.0 };
            points.push([x + r * angle.cos(), y + r * angle.sin()]);
        }
        stroke(
            &mut d,
            &id_of(id, &format!("star-{i}")),
            &points,
            Brush::Ink,
            colours[i],
            2.5,
        );
    }
    text(
        &mut d,
        &id_of(id, "hint"),
        80.0,
        286.0,
        480.0,
        "Save a selection as a stamp, place copies, and recolour each one.",
        13.0,
    );
    d
}

fn workspace_leases(id: &str) -> Document {
    let mut d = base("Workspace leases");
    // A chat's workspace holds the dashed area; the person's edit there is refused, and the AI panel
    // on the right offers Release.
    frame(
        &mut d,
        &id_of(id, "lease"),
        60.0,
        104.0,
        280.0,
        200.0,
        "Chat workspace · 24 min left",
    );
    for (i, label) in ["Collect", "Check", "Confirm"].iter().enumerate() {
        let x = 80.0 + i as f32 * 90.0;
        boxed(
            &mut d,
            &id_of(id, &format!("step-{i}")),
            x,
            160.0,
            70.0,
            56.0,
            "#fff4e6",
            "#f08c00",
            label,
        );
    }
    arrow(
        &mut d,
        &id_of(id, "go-0"),
        [150.0, 188.0],
        [170.0, 188.0],
        Arrowhead::Arrow,
    );
    arrow(
        &mut d,
        &id_of(id, "go-1"),
        [240.0, 188.0],
        [260.0, 188.0],
        Arrowhead::Arrow,
    );
    text(
        &mut d,
        &id_of(id, "refused"),
        60.0,
        318.0,
        300.0,
        "Your edit here is refused while it is leased.",
        13.0,
    );
    // The panel reads as a list: its heading at the top, one lease row, and the Release button
    // below the row, so no two labels share a place.
    ui_card(&mut d, &id_of(id, "panel"), 390.0, 104.0, 200.0, 200.0, "");
    text(
        &mut d,
        &id_of(id, "panel-title"),
        390.0,
        116.0,
        200.0,
        "AI panel",
        14.0,
    );
    text(
        &mut d,
        &id_of(id, "lease-row"),
        390.0,
        158.0,
        200.0,
        "Chat workspace · 24 min left",
        12.0,
    );
    ui_button(
        &mut d,
        &id_of(id, "release"),
        410.0,
        196.0,
        160.0,
        36.0,
        "Release",
    );
    text(
        &mut d,
        &id_of(id, "hint"),
        60.0,
        362.0,
        520.0,
        "Release frees the area; the workspace can still be discarded.",
        13.0,
    );
    d
}

fn components_reusable(id: &str) -> Document {
    let mut d = base("Reusable components");
    boxed(
        &mut d,
        &id_of(id, "master"),
        70.0,
        124.0,
        170.0,
        100.0,
        "#e7f5ff",
        "#1971c2",
        "Master",
    );
    boxed(
        &mut d,
        &id_of(id, "instance-1"),
        330.0,
        104.0,
        170.0,
        100.0,
        "#fff3bf",
        "#f08c00",
        "Instance",
    );
    boxed(
        &mut d,
        &id_of(id, "instance-2"),
        330.0,
        228.0,
        170.0,
        100.0,
        "#fff3bf",
        "#f08c00",
        "Instance",
    );
    arrow(
        &mut d,
        &id_of(id, "link-1"),
        [240.0, 150.0],
        [330.0, 150.0],
        Arrowhead::Arrow,
    );
    arrow(
        &mut d,
        &id_of(id, "link-2"),
        [240.0, 204.0],
        [330.0, 268.0],
        Arrowhead::Arrow,
    );
    text(
        &mut d,
        &id_of(id, "hint"),
        70.0,
        344.0,
        500.0,
        "Edit the master once; linked instances follow it.",
        13.0,
    );
    d
}

fn templates(id: &str) -> Document {
    let mut d = base("Templates & boards");
    frame(
        &mut d,
        &id_of(id, "board"),
        46.0,
        86.0,
        236.0,
        224.0,
        "Template board",
    );
    for (key, y, fill, stroke, label) in [
        ("header", 126.0, "#e7f5ff", "#1971c2", "Header"),
        ("steps", 180.0, "#fff3bf", "#f08c00", "Steps"),
        ("footer", 234.0, "#d3f9d8", "#2b8a3e", "Footer"),
    ] {
        boxed(
            &mut d,
            &id_of(id, &format!("part-{key}")),
            66.0,
            y,
            196.0,
            40.0,
            fill,
            stroke,
            label,
        );
    }
    text(
        &mut d,
        &id_of(id, "save"),
        62.0,
        280.0,
        210.0,
        "Save template · Ctrl+S",
        12.5,
    );
    arrow(
        &mut d,
        &id_of(id, "to-new"),
        [282.0, 168.0],
        [344.0, 134.0],
        Arrowhead::Arrow,
    );
    arrow(
        &mut d,
        &id_of(id, "to-paste"),
        [282.0, 214.0],
        [344.0, 238.0],
        Arrowhead::Arrow,
    );
    boxed(
        &mut d,
        &id_of(id, "new"),
        352.0,
        96.0,
        238.0,
        74.0,
        "#e7f5ff",
        "#1971c2",
        "Enter · New drawing",
    );
    boxed(
        &mut d,
        &id_of(id, "paste"),
        352.0,
        196.0,
        232.0,
        74.0,
        "#d3f9d8",
        "#2b8a3e",
        "Alt+I · Paste fresh copies",
    );
    text(
        &mut d,
        &id_of(id, "hint"),
        46.0,
        340.0,
        550.0,
        "Shift+Tab once Styles, twice Templates · no built-in templates",
        13.0,
    );
    d
}

fn merge(id: &str) -> Document {
    let mut d = base("Merge drawings");
    frame(&mut d, &id_of(id, "ours"), 42.0, 86.0, 214.0, 166.0, "Ours");
    for (key, y, label) in [("intro", 136.0, "Intro"), ("plan", 188.0, "Plan")] {
        boxed(
            &mut d,
            &id_of(id, &format!("ours-{key}")),
            62.0,
            y,
            174.0,
            38.0,
            "#e7f5ff",
            "#1971c2",
            label,
        );
    }
    frame(
        &mut d,
        &id_of(id, "theirs"),
        384.0,
        86.0,
        214.0,
        166.0,
        "Theirs",
    );
    for (key, y, label) in [("intro", 136.0, "Intro"), ("plan", 188.0, "Plan + chart")] {
        boxed(
            &mut d,
            &id_of(id, &format!("theirs-{key}")),
            404.0,
            y,
            174.0,
            38.0,
            "#fff3bf",
            "#f08c00",
            label,
        );
    }
    diamond(
        &mut d,
        &id_of(id, "merge"),
        284.0,
        134.0,
        72.0,
        58.0,
        "Merge",
    );
    arrow(
        &mut d,
        &id_of(id, "from-ours"),
        [256.0, 163.0],
        [284.0, 163.0],
        Arrowhead::Arrow,
    );
    arrow(
        &mut d,
        &id_of(id, "from-theirs"),
        [356.0, 163.0],
        [384.0, 163.0],
        Arrowhead::Arrow,
    );
    boxed(
        &mut d,
        &id_of(id, "result"),
        186.0,
        282.0,
        268.0,
        46.0,
        "#d3f9d8",
        "#2b8a3e",
        "Merged · Apply once",
    );
    arrow(
        &mut d,
        &id_of(id, "to-result"),
        [320.0, 194.0],
        [320.0, 282.0],
        Arrowhead::Arrow,
    );
    text(
        &mut d,
        &id_of(id, "hint"),
        60.0,
        348.0,
        520.0,
        "One review, one undo · copies merge back three-way",
        13.0,
    );
    d
}

fn conflict_compare(id: &str) -> Document {
    let mut d = base("Resolve conflicts & compare");
    frame(
        &mut d,
        &id_of(id, "box"),
        44.0,
        84.0,
        552.0,
        178.0,
        "Conflict · 1",
    );
    if let Some(box_el) = d.elements.last_mut() {
        box_el.style.stroke = "#e8590c".into();
        box_el.style.fill = "#fff4e6".into();
    }
    for (key, x, fill, stroke, label) in [
        ("base", 64.0, "#f8f9fa", "#adb5bd", "Base"),
        ("ours", 236.0, "#e7f5ff", "#1971c2", "Ours"),
        ("theirs", 408.0, "#fff3bf", "#f08c00", "Theirs"),
    ] {
        boxed(
            &mut d,
            &id_of(id, key),
            x,
            124.0,
            152.0,
            78.0,
            fill,
            stroke,
            label,
        );
    }
    for (key, x, w, fill, stroke, label) in [
        ("choose-ours", 64.0, 112.0, "#f8f9fa", "#adb5bd", "Ours"),
        (
            "choose-theirs",
            186.0,
            112.0,
            "#f8f9fa",
            "#adb5bd",
            "Theirs",
        ),
        ("choose-both", 308.0, 112.0, "#f8f9fa", "#adb5bd", "Both"),
        ("compare", 430.0, 140.0, "#ffd8a8", "#e8590c", "Compare"),
    ] {
        boxed(
            &mut d,
            &id_of(id, key),
            x,
            218.0,
            w,
            30.0,
            fill,
            stroke,
            label,
        );
    }
    for (key, y, label) in [
        (
            "hint-1",
            280.0,
            "Compare shows base, ours and theirs at one scale.",
        ),
        (
            "hint-2",
            308.0,
            "Apply merge is one undo; unresolved boxes keep yours.",
        ),
        (
            "hint-3",
            336.0,
            "File → Compare with… is the same review, read-only.",
        ),
    ] {
        text(&mut d, &id_of(id, key), 60.0, y, 540.0, label, 13.0);
    }
    d
}

fn paste_as(id: &str) -> Document {
    let mut d = base("Paste as…");
    frame(
        &mut d,
        &id_of(id, "clipboard"),
        44.0,
        86.0,
        210.0,
        214.0,
        "Clipboard",
    );
    for (key, y, fill, stroke, label) in [
        ("table", 126.0, "#d3f9d8", "#2b8a3e", "Table · available"),
        (
            "picture",
            174.0,
            "#d3f9d8",
            "#2b8a3e",
            "Picture · available",
        ),
        (
            "text",
            222.0,
            "#f1f3f5",
            "#adb5bd",
            "Text · not on clipboard",
        ),
        (
            "code",
            270.0,
            "#f1f3f5",
            "#adb5bd",
            "Code · not on clipboard",
        ),
    ] {
        boxed(
            &mut d,
            &id_of(id, &format!("row-{key}")),
            60.0,
            y,
            178.0,
            36.0,
            fill,
            stroke,
            label,
        );
    }
    arrow(
        &mut d,
        &id_of(id, "paste"),
        [256.0, 192.0],
        [334.0, 192.0],
        Arrowhead::Arrow,
    );
    frame(
        &mut d,
        &id_of(id, "drawing"),
        336.0,
        86.0,
        252.0,
        214.0,
        "Drawing",
    );
    for (key, x, y, label) in [
        ("a1", 364.0, 130.0, "A1"),
        ("b1", 460.0, 130.0, "B1"),
        ("a2", 364.0, 188.0, "A2"),
        ("b2", 460.0, 188.0, "B2"),
    ] {
        boxed(
            &mut d,
            &id_of(id, &format!("cell-{key}")),
            x,
            y,
            88.0,
            46.0,
            "#e7f5ff",
            "#1971c2",
            label,
        );
    }
    text(
        &mut d,
        &id_of(id, "hint-1"),
        56.0,
        322.0,
        540.0,
        "Only readings the clipboard really offers are enabled; disabled rows say why.",
        13.0,
    );
    text(
        &mut d,
        &id_of(id, "hint-2"),
        56.0,
        350.0,
        540.0,
        "A copied Office or web table uses its HTML; right-click or the palette opens it.",
        13.0,
    );
    d
}

fn palette(id: &str) -> Document {
    let mut d = base("Command palette");
    frame(
        &mut d,
        &id_of(id, "panel"),
        54.0,
        84.0,
        532.0,
        238.0,
        "Command palette",
    );
    ui_input(
        &mut d,
        &id_of(id, "search"),
        76.0,
        112.0,
        488.0,
        34.0,
        "Type a command…",
    );
    for (key, x, w, fill, stroke, label) in [
        ("commands", 76.0, 118.0, "#e7f5ff", "#1971c2", "Commands"),
        ("find", 202.0, 132.0, "#f8f9fa", "#adb5bd", "Find & replace"),
        ("templates", 342.0, 108.0, "#f8f9fa", "#adb5bd", "Templates"),
        ("styles", 458.0, 106.0, "#e5dbff", "#6741d9", "Styles"),
    ] {
        boxed(
            &mut d,
            &id_of(id, &format!("tab-{key}")),
            x,
            158.0,
            w,
            30.0,
            fill,
            stroke,
            label,
        );
    }
    for (key, y, fill, stroke, label) in [
        (
            "row-merge",
            198.0,
            "#e7f5ff",
            "#1971c2",
            "Merge drawing…   compose · combine · add drawing",
        ),
        (
            "row-export",
            230.0,
            "#f8f9fa",
            "#adb5bd",
            "Export…   Ctrl+Shift+E",
        ),
        (
            "row-disabled",
            262.0,
            "#f8f9fa",
            "#adb5bd",
            "Nothing to undo   greyed with its reason",
        ),
    ] {
        boxed(
            &mut d,
            &id_of(id, key),
            76.0,
            y,
            488.0,
            26.0,
            fill,
            stroke,
            label,
        );
    }
    text(
        &mut d,
        &id_of(id, "hint-1"),
        56.0,
        336.0,
        535.0,
        "Shift+Tab once Styles · twice Templates · Enter runs or explains why not",
        13.0,
    );
    text(
        &mut d,
        &id_of(id, "hint-2"),
        56.0,
        362.0,
        535.0,
        "Ctrl+F opens Find & replace · blank canvas offers quick starts",
        12.5,
    );
    d
}

fn find_replace(id: &str) -> Document {
    let mut d = base("Find & replace text");
    frame(
        &mut d,
        &id_of(id, "panel"),
        44.0,
        84.0,
        552.0,
        226.0,
        "Find & replace",
    );
    ui_input(
        &mut d,
        &id_of(id, "find"),
        64.0,
        112.0,
        250.0,
        36.0,
        "Find   Dashboard",
    );
    ui_input(
        &mut d,
        &id_of(id, "replace"),
        330.0,
        112.0,
        250.0,
        36.0,
        "Replace   Overview",
    );
    text(
        &mut d,
        &id_of(id, "counts"),
        64.0,
        160.0,
        510.0,
        "3 hits · Enter jumps · Shift+Enter previous",
        12.5,
    );
    for (key, y, fill, stroke, label) in [
        (
            "hit-1",
            188.0,
            "#e7f5ff",
            "#1971c2",
            "1   Title: Travel dashboard",
        ),
        (
            "hit-2",
            224.0,
            "#f8f9fa",
            "#adb5bd",
            "2   Notes: the dashboard is ready",
        ),
        (
            "hit-3",
            260.0,
            "#f8f9fa",
            "#adb5bd",
            "3   Sidebar: Dashboard",
        ),
    ] {
        boxed(
            &mut d,
            &id_of(id, key),
            64.0,
            y,
            510.0,
            30.0,
            fill,
            stroke,
            label,
        );
    }
    text(
        &mut d,
        &id_of(id, "hint-1"),
        56.0,
        326.0,
        540.0,
        "Replace all is one undo; locked and AI-claimed hits are listed but skipped.",
        13.0,
    );
    text(
        &mut d,
        &id_of(id, "hint-2"),
        56.0,
        352.0,
        540.0,
        "Case and whole-word narrow matches; scopes: All, Selection, Visible, Region.",
        12.5,
    );
    d
}

fn quality_inspector(id: &str) -> Document {
    let mut d = base("Check drawing quality");
    frame(
        &mut d,
        &id_of(id, "canvas"),
        44.0,
        84.0,
        322.0,
        236.0,
        "Canvas",
    );
    boxed(
        &mut d,
        &id_of(id, "clipped"),
        66.0,
        124.0,
        152.0,
        44.0,
        "#fff3bf",
        "#f08c00",
        "Title that clips",
    );
    diamond(&mut d, &id_of(id, "warn"), 266.0, 124.0, 72.0, 54.0, "!");
    boxed(
        &mut d,
        &id_of(id, "a"),
        78.0,
        186.0,
        140.0,
        64.0,
        "#e7f5ff",
        "#1971c2",
        "Box A",
    );
    boxed(
        &mut d,
        &id_of(id, "b"),
        196.0,
        226.0,
        138.0,
        66.0,
        "#ffe3e3",
        "#e03131",
        "Box B",
    );
    frame(
        &mut d,
        &id_of(id, "panel"),
        384.0,
        84.0,
        212.0,
        236.0,
        "Inspect · 2",
    );
    for (key, y, label) in [
        ("f1", 126.0, "Blocking · Text clipped"),
        ("f2", 158.0, "Warning · Overlap"),
        ("f3", 190.0, "Warning · Low contrast"),
        ("f4", 222.0, "Note · Spacing tight"),
    ] {
        text(&mut d, &id_of(id, key), 402.0, y, 178.0, label, 12.5);
    }
    boxed(
        &mut d,
        &id_of(id, "apply"),
        402.0,
        258.0,
        176.0,
        32.0,
        "#e7f5ff",
        "#1971c2",
        "Apply fix…",
    );
    text(
        &mut d,
        &id_of(id, "hint-1"),
        56.0,
        332.0,
        540.0,
        "Alt+I opens · Alt+J/K walk findings · nothing changes until Confirm apply.",
        13.0,
    );
    text(
        &mut d,
        &id_of(id, "hint-2"),
        56.0,
        358.0,
        540.0,
        "Deterministic checks; Apply fix previews first, Ask AI to fix stays scoped.",
        12.5,
    );
    d
}

fn auto_layout(id: &str) -> Document {
    let mut d = base("Auto-layout diagrams");
    frame(
        &mut d,
        &id_of(id, "before"),
        38.0,
        84.0,
        214.0,
        224.0,
        "Before",
    );
    for (key, x, y, label) in [
        ("b-plan", 54.0, 124.0, "Plan"),
        ("b-design", 140.0, 158.0, "Design"),
        ("b-build", 68.0, 216.0, "Build"),
        ("b-ship", 146.0, 252.0, "Ship"),
    ] {
        boxed(
            &mut d,
            &id_of(id, key),
            x,
            y,
            80.0,
            34.0,
            "#f1f3f5",
            "#adb5bd",
            label,
        );
    }
    arrow(
        &mut d,
        &id_of(id, "go"),
        [258.0, 196.0],
        [338.0, 196.0],
        Arrowhead::Arrow,
    );
    text(
        &mut d,
        &id_of(id, "preview"),
        258.0,
        152.0,
        84.0,
        "Preview",
        12.5,
    );
    text(
        &mut d,
        &id_of(id, "apply"),
        264.0,
        206.0,
        70.0,
        "Apply",
        12.5,
    );
    frame(
        &mut d,
        &id_of(id, "after"),
        342.0,
        84.0,
        254.0,
        224.0,
        "After · flow",
    );
    for (key, x, y, fill, stroke, label) in [
        ("a-plan", 362.0, 124.0, "#e7f5ff", "#1971c2", "Plan"),
        ("a-design", 486.0, 124.0, "#e7f5ff", "#1971c2", "Design"),
        ("a-build", 362.0, 214.0, "#d3f9d8", "#2b8a3e", "Build"),
        ("a-ship", 486.0, 214.0, "#d3f9d8", "#2b8a3e", "Ship"),
    ] {
        boxed(
            &mut d,
            &id_of(id, key),
            x,
            y,
            84.0,
            34.0,
            fill,
            stroke,
            label,
        );
    }
    for (key, from, to) in [
        ("e1", [446.0, 141.0], [486.0, 141.0]),
        ("e2", [404.0, 158.0], [404.0, 214.0]),
        ("e3", [528.0, 158.0], [528.0, 214.0]),
        ("e4", [446.0, 231.0], [486.0, 231.0]),
    ] {
        arrow(&mut d, &id_of(id, key), from, to, Arrowhead::Arrow);
    }
    text(
        &mut d,
        &id_of(id, "hint-1"),
        44.0,
        324.0,
        552.0,
        "Alt+Shift+L · flow, graph, tree, mindmap, radial, swimlane, erd, sequence, grid, masonry",
        12.0,
    );
    text(
        &mut d,
        &id_of(id, "hint-2"),
        44.0,
        350.0,
        552.0,
        "Deterministic, keeps bindings; Apply is one undo; Alt+Shift+R reroutes only.",
        12.5,
    );
    d
}

fn boolean(id: &str) -> Document {
    let mut d = base("Boolean shapes");
    ellipse(
        &mut d,
        &id_of(id, "circle"),
        62.0,
        126.0,
        144.0,
        112.0,
        "#e7f5ff",
        "#1971c2",
    );
    boxed(
        &mut d,
        &id_of(id, "rect"),
        136.0,
        156.0,
        126.0,
        96.0,
        "#fff3bf",
        "#f08c00",
        "",
    );
    text(
        &mut d,
        &id_of(id, "subject"),
        62.0,
        250.0,
        200.0,
        "A + B · first selected is subject",
        12.5,
    );
    arrow(
        &mut d,
        &id_of(id, "combine"),
        [282.0, 190.0],
        [350.0, 190.0],
        Arrowhead::Arrow,
    );
    text(&mut d, &id_of(id, "op"), 284.0, 154.0, 100.0, "Union", 13.5);
    let mut outline = Vec::new();
    let center = [410.0_f32, 182.0_f32];
    let (rx, ry) = (44.0_f32, 56.0_f32);
    // The union of the circle and rectangle: follow the circle arc outside the rectangle,
    // then the rectangle's three exposed corners, closing back at the top intersection.
    let start = -0.48_f32;
    let end = -4.74_f32;
    for step in 0..=28 {
        let t = step as f32 / 28.0;
        let angle = start + (end - start) * t;
        outline.push([center[0] + rx * angle.cos(), center[1] + ry * angle.sin()]);
    }
    for point in [
        [410.0, 238.0],
        [410.0, 252.0],
        [516.0, 252.0],
        [516.0, 156.0],
    ] {
        outline.push(point);
    }
    outline.push(outline[0]);
    stroke(
        &mut d,
        &id_of(id, "result"),
        &outline,
        Brush::Ink,
        "#2b8a3e",
        2.5,
    );
    if let Some(result) = d.elements.last_mut() {
        result.style.fill = "#d3f9d8".into();
    }
    text(
        &mut d,
        &id_of(id, "result-label"),
        432.0,
        188.0,
        90.0,
        "Union",
        14.0,
    );
    text(
        &mut d,
        &id_of(id, "result-note"),
        404.0,
        260.0,
        180.0,
        "Editable closed outline",
        12.5,
    );
    text(
        &mut d,
        &id_of(id, "hint-1"),
        56.0,
        298.0,
        540.0,
        "Subtract cuts from the first selected shape; one undo restores every operand.",
        12.5,
    );
    text(
        &mut d,
        &id_of(id, "hint-2"),
        56.0,
        324.0,
        540.0,
        "Results keep the subject's style and label; connectors and pins rebind; holes stay holes.",
        12.5,
    );
    text(
        &mut d,
        &id_of(id, "hint-3"),
        56.0,
        350.0,
        540.0,
        "Over 64 rings is refused before applying; locked, hidden and open shapes do not count.",
        12.5,
    );
    d
}

fn default_style(id: &str) -> Document {
    let mut d = base("Choose the default style");
    frame(
        &mut d,
        &id_of(id, "list"),
        42.0,
        84.0,
        270.0,
        222.0,
        "Styles · Shift+Tab once",
    );
    for (key, y, fill, stroke, label) in [
        ("builtin", 124.0, "#f8f9fa", "#adb5bd", "Default · built-in"),
        ("chosen", 168.0, "#e5dbff", "#6741d9", "Blueprint · default"),
        (
            "sketch",
            212.0,
            "#f8f9fa",
            "#adb5bd",
            "Sketch · needs compile",
        ),
    ] {
        boxed(
            &mut d,
            &id_of(id, key),
            60.0,
            y,
            234.0,
            36.0,
            fill,
            stroke,
            label,
        );
    }
    text(
        &mut d,
        &id_of(id, "keys"),
        60.0,
        264.0,
        238.0,
        "Alt+S sets default · Alt+D duplicates",
        12.5,
    );
    arrow(
        &mut d,
        &id_of(id, "to-ask"),
        [314.0, 180.0],
        [352.0, 180.0],
        Arrowhead::Arrow,
    );
    text(
        &mut d,
        &id_of(id, "alt-s"),
        314.0,
        146.0,
        80.0,
        "Alt+S",
        12.5,
    );
    frame(
        &mut d,
        &id_of(id, "ask"),
        356.0,
        84.0,
        230.0,
        170.0,
        "Ask AI",
    );
    boxed(
        &mut d,
        &id_of(id, "picker"),
        376.0,
        128.0,
        190.0,
        38.0,
        "#f8f9fa",
        "#adb5bd",
        "Style: Blueprint",
    );
    text(
        &mut d,
        &id_of(id, "note"),
        376.0,
        182.0,
        190.0,
        "Opens on the default",
        12.5,
    );
    text(
        &mut d,
        &id_of(id, "hint-1"),
        48.0,
        326.0,
        548.0,
        "Shift+Tab once Styles, twice Templates · agents read the default with crtalo.style().",
        12.5,
    );
    text(
        &mut d,
        &id_of(id, "hint-2"),
        48.0,
        352.0,
        548.0,
        "Only compiled styles can be default; guidance only, never saved on the drawing.",
        12.5,
    );
    d
}

fn import_ai_redraw(id: &str) -> Document {
    let mut d = base("AI redraw an imported slide");
    frame(
        &mut d,
        &id_of(id, "review"),
        40.0,
        84.0,
        244.0,
        242.0,
        "Review · Slide 4",
    );
    boxed(
        &mut d,
        &id_of(id, "auto"),
        58.0,
        128.0,
        208.0,
        62.0,
        "#f8f9fa",
        "#1971c2",
        "Automatic result",
    );
    boxed(
        &mut d,
        &id_of(id, "fallback"),
        58.0,
        204.0,
        208.0,
        34.0,
        "#d3f9d8",
        "#2b8a3e",
        "Kept as fallback",
    );
    text(
        &mut d,
        &id_of(id, "preview-label"),
        58.0,
        258.0,
        216.0,
        "Converted preview",
        12.5,
    );
    arrow(
        &mut d,
        &id_of(id, "send"),
        [288.0, 190.0],
        [326.0, 190.0],
        Arrowhead::Arrow,
    );
    frame(
        &mut d,
        &id_of(id, "redraw"),
        328.0,
        84.0,
        272.0,
        242.0,
        "AI redraw",
    );
    text(
        &mut d,
        &id_of(id, "agent"),
        346.0,
        122.0,
        238.0,
        "Agent: OpenCode · model",
        12.5,
    );
    for (key, x, w, fill, stroke, label) in [
        ("original", 346.0, 76.0, "#e7f5ff", "#1971c2", "Original"),
        ("clean", 428.0, 66.0, "#f8f9fa", "#adb5bd", "Clean"),
        ("hand", 500.0, 86.0, "#f8f9fa", "#adb5bd", "Hand-drawn"),
    ] {
        boxed(
            &mut d,
            &id_of(id, &format!("style-{key}")),
            x,
            150.0,
            w,
            28.0,
            fill,
            stroke,
            label,
        );
    }
    text(
        &mut d,
        &id_of(id, "policies"),
        346.0,
        192.0,
        240.0,
        "Preserve · Improve · Reuse images",
        12.5,
    );
    text(
        &mut d,
        &id_of(id, "instructions"),
        346.0,
        220.0,
        240.0,
        "Instructions 0 / 8,000",
        12.5,
    );
    boxed(
        &mut d,
        &id_of(id, "run"),
        346.0,
        250.0,
        236.0,
        38.0,
        "#f3d9fa",
        "#862e9c",
        "Run AI redraw for this unit",
    );
    text(
        &mut d,
        &id_of(id, "hint-1"),
        44.0,
        338.0,
        552.0,
        "Only this unit's sanitized text, objects and approved images are sent.",
        13.0,
    );
    text(
        &mut d,
        &id_of(id, "hint-2"),
        44.0,
        364.0,
        552.0,
        "No agent? Automatic import works; failure or cancel keeps the automatic result.",
        12.5,
    );
    d
}

fn persistent_share(id: &str) -> Document {
    let mut d = base("Persistent share links");
    boxed(
        &mut d,
        &id_of(id, "drawing"),
        42.0,
        102.0,
        160.0,
        72.0,
        "#f8f9fa",
        "#adb5bd",
        "Drawing · saved",
    );
    arrow(
        &mut d,
        &id_of(id, "to-chooser"),
        [204.0, 138.0],
        [224.0, 138.0],
        Arrowhead::Arrow,
    );
    frame(
        &mut d,
        &id_of(id, "chooser"),
        226.0,
        84.0,
        186.0,
        140.0,
        "Share chooser",
    );
    boxed(
        &mut d,
        &id_of(id, "quick"),
        240.0,
        118.0,
        158.0,
        32.0,
        "#ffffff",
        "#adb5bd",
        "Quick link",
    );
    boxed(
        &mut d,
        &id_of(id, "persistent"),
        240.0,
        160.0,
        158.0,
        38.0,
        "#e5dbff",
        "#6741d9",
        "Persistent link…",
    );
    arrow(
        &mut d,
        &id_of(id, "to-link"),
        [414.0, 154.0],
        [432.0, 154.0],
        Arrowhead::Arrow,
    );
    boxed(
        &mut d,
        &id_of(id, "link"),
        434.0,
        102.0,
        170.0,
        72.0,
        "#e5dbff",
        "#6741d9",
        "Persistent link",
    );
    text(
        &mut d,
        &id_of(id, "days"),
        434.0,
        180.0,
        180.0,
        "1, 7 or 30 days · 30 default",
        12.0,
    );
    database(
        &mut d,
        &id_of(id, "service"),
        434.0,
        244.0,
        170.0,
        60.0,
        "Crtalo service",
    );
    arrow(
        &mut d,
        &id_of(id, "to-service"),
        [519.0, 178.0],
        [519.0, 244.0],
        Arrowhead::Arrow,
    );
    boxed(
        &mut d,
        &id_of(id, "guest"),
        42.0,
        240.0,
        160.0,
        66.0,
        "#e7f5ff",
        "#1971c2",
        "Guest joins · no window",
    );
    arrow(
        &mut d,
        &id_of(id, "to-guest"),
        [434.0, 280.0],
        [204.0, 280.0],
        Arrowhead::Arrow,
    );
    text(
        &mut d,
        &id_of(id, "hint"),
        42.0,
        336.0,
        550.0,
        "Renew at 3 days · link is a credential · there is no never option",
        13.0,
    );
    d
}

fn web_sharing(id: &str) -> Document {
    let mut d = base("Share in a browser");
    boxed(
        &mut d,
        &id_of(id, "drawing"),
        60.0,
        110.0,
        150.0,
        60.0,
        "#f8f9fa",
        "#adb5bd",
        "Saved drawing",
    );
    arrow(
        &mut d,
        &id_of(id, "to-link"),
        [210.0, 140.0],
        [232.0, 140.0],
        Arrowhead::Arrow,
    );
    frame(
        &mut d,
        &id_of(id, "link"),
        234.0,
        84.0,
        190.0,
        130.0,
        "Persistent link",
    );
    boxed(
        &mut d,
        &id_of(id, "enable-browser"),
        250.0,
        120.0,
        158.0,
        36.0,
        "#e5dbff",
        "#6741d9",
        "Enable browser…",
    );
    boxed(
        &mut d,
        &id_of(id, "native"),
        250.0,
        166.0,
        158.0,
        32.0,
        "#ffffff",
        "#adb5bd",
        "Can edit · native",
    );
    arrow(
        &mut d,
        &id_of(id, "to-web"),
        [424.0, 140.0],
        [442.0, 140.0],
        Arrowhead::Arrow,
    );
    boxed(
        &mut d,
        &id_of(id, "loopback"),
        444.0,
        100.0,
        170.0,
        44.0,
        "#e7f5ff",
        "#1971c2",
        "127.0.0.1 · loopback",
    );
    boxed(
        &mut d,
        &id_of(id, "publish"),
        444.0,
        162.0,
        170.0,
        44.0,
        "#fff3bf",
        "#f08c00",
        "Publish · OpenTunnel",
    );
    boxed(
        &mut d,
        &id_of(id, "view-only"),
        444.0,
        224.0,
        170.0,
        44.0,
        "#d3f9d8",
        "#2f9e44",
        "always view only",
    );
    text(
        &mut d,
        &id_of(id, "hint"),
        60.0,
        300.0,
        540.0,
        "Separate web secret · hidden layers shown · service stays on",
        13.0,
    );
    d
}

fn live_connections(id: &str) -> Document {
    let mut d = base("Manage live connections");
    frame(
        &mut d,
        &id_of(id, "dialog"),
        44.0,
        84.0,
        552.0,
        236.0,
        "Live connections",
    );
    boxed(
        &mut d,
        &id_of(id, "allow"),
        64.0,
        114.0,
        250.0,
        30.0,
        "#f8f9fa",
        "#adb5bd",
        "Allow persistent links · on",
    );
    boxed(
        &mut d,
        &id_of(id, "stop-all"),
        328.0,
        114.0,
        248.0,
        30.0,
        "#fff5f5",
        "#e03131",
        "Stop all",
    );
    for (key, y, fill, stroke, label) in [
        (
            "active",
            158.0,
            "#ebfbee",
            "#2b8a3e",
            "● Active · Can edit · Now 2 · Renew",
        ),
        (
            "paused",
            204.0,
            "#f8f9fa",
            "#adb5bd",
            "● Paused · View only · Resume",
        ),
        (
            "offline",
            250.0,
            "#fff9db",
            "#f08c00",
            "● Expired · Drawing missing · Service offline",
        ),
    ] {
        boxed(
            &mut d,
            &id_of(id, &format!("row-{key}")),
            64.0,
            y,
            512.0,
            38.0,
            fill,
            stroke,
            label,
        );
    }
    text(
        &mut d,
        &id_of(id, "actions"),
        64.0,
        298.0,
        512.0,
        "Join log · Last used · Merge a copy… · Rotate · Revoke",
        12.5,
    );
    text(
        &mut d,
        &id_of(id, "hint"),
        50.0,
        338.0,
        540.0,
        "Refreshes every two seconds; a guest on a paused link stays read-only.",
        13.0,
    );
    d
}

fn fallback(id: &str) -> Document {
    let mut d = base("Crtalo");
    boxed(
        &mut d,
        &id_of(id, "a"),
        90.0,
        130.0,
        170.0,
        100.0,
        "#e7f5ff",
        "#1971c2",
        "Try it",
    );
    arrow(
        &mut d,
        &id_of(id, "go"),
        [260.0, 180.0],
        [380.0, 180.0],
        Arrowhead::Arrow,
    );
    flourish(&mut d, &id_of(id, "ink"), 390.0, 180.0, 150.0);
    text(
        &mut d,
        &id_of(id, "hint"),
        90.0,
        290.0,
        480.0,
        "Draw, keep, and share the idea.",
        13.0,
    );
    d
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every catalogued card has its own demonstration: the generic fallback (titled "Crtalo") is
    /// never used for a card.
    #[test]
    fn every_card_has_its_own_demo() {
        for card in crate::tutorials::all() {
            let demo = demo_document(card.id);
            assert_ne!(
                demo.meta.title, "Crtalo",
                "{} uses the generic fallback demo",
                card.id
            );
            assert!(demo.elements.len() >= 2, "{} has an empty demo", card.id);
        }
    }

    /// The first card teaches keys before any tool, so its authored demo is text only.
    #[test]
    fn first_demo_is_text_only() {
        let demo = demo_document("first-five-minutes");
        assert!(demo.elements.len() >= 2, "first demo needs its typed tips");
        for element in &demo.elements {
            assert_eq!(
                element.kind, "text",
                "first-five-minutes demo must contain only text, found {}",
                element.kind
            );
        }
        let labels = labels(&demo);
        assert!(labels.contains("draw a mark"));
        assert!(labels.contains("every shortcut"));
        assert!(labels.contains("present the drawing"));
    }

    fn labels(demo: &Document) -> String {
        demo.elements
            .iter()
            .filter_map(|element| element.label.as_deref())
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Each new feature card must show its own real demonstration, not a generic placeholder:
    /// the labels name the actual controls, states and safeguards the card teaches.
    #[test]
    fn new_demos_show_their_real_feature() {
        let expectations: &[(&str, &[&str])] = &[
            (
                "templates",
                &[
                    "Template board",
                    "Save template",
                    "Enter · New drawing",
                    "Alt+I · Paste fresh copies",
                    "Shift+Tab once Styles, twice Templates",
                ],
            ),
            (
                "merge",
                &[
                    "Ours",
                    "Theirs",
                    "Merge",
                    "Merged · Apply once",
                    "One review, one undo",
                ],
            ),
            (
                "conflict-compare",
                &[
                    "Conflict · 1",
                    "Base",
                    "Ours",
                    "Theirs",
                    "Both",
                    "Compare",
                    "read-only",
                ],
            ),
            (
                "persistent-share",
                &[
                    "Share chooser",
                    "Quick link",
                    "Persistent link…",
                    "1, 7 or 30 days",
                    "Crtalo service",
                    "Guest joins · no window",
                    "Renew at 3 days",
                ],
            ),
            (
                "live-connections",
                &[
                    "Live connections",
                    "Allow persistent links",
                    "Stop all",
                    "Active",
                    "Paused",
                    "Expired",
                    "Merge a copy",
                ],
            ),
            (
                "paste-as",
                &[
                    "Clipboard",
                    "Table · available",
                    "Picture · available",
                    "Text · not on clipboard",
                    "Only readings the clipboard really offers",
                ],
            ),
            (
                "palette",
                &[
                    "Command palette",
                    "Commands",
                    "Find & replace",
                    "Templates",
                    "Styles",
                    "Shift+Tab once Styles · twice Templates",
                    "greyed with its reason",
                ],
            ),
            (
                "find-replace",
                &[
                    "Find & replace",
                    "Find   Dashboard",
                    "Replace   Overview",
                    "Replace all is one undo",
                    "locked and AI-claimed hits",
                ],
            ),
            (
                "quality-inspector",
                &[
                    "Inspect · 2",
                    "Blocking · Text clipped",
                    "Warning · Overlap",
                    "Apply fix…",
                    "Alt+I opens",
                ],
            ),
            (
                "auto-layout",
                &[
                    "Before",
                    "After · flow",
                    "flow, graph, tree",
                    "Apply is one undo",
                    "Alt+Shift+R reroutes only",
                ],
            ),
            (
                "boolean",
                &[
                    "Union",
                    "first selected is subject",
                    "Subtract cuts",
                    "64 rings",
                    "connectors and pins rebind",
                ],
            ),
            (
                "default-style",
                &[
                    "Styles · Shift+Tab once",
                    "Blueprint · default",
                    "Ask AI",
                    "Opens on the default",
                    "crtalo.style()",
                ],
            ),
            (
                "import-ai-redraw",
                &[
                    "Review · Slide 4",
                    "Automatic result",
                    "Kept as fallback",
                    "AI redraw",
                    "Original",
                    "Clean",
                    "Hand-drawn",
                    "Run AI redraw for this unit",
                    "0 / 8,000",
                    "Only this unit's sanitized text",
                ],
            ),
            (
                "shape-packs",
                &[
                    "60 shapes · 4 packs",
                    "Tech & Cloud",
                    "Process",
                    "UML",
                    "Flowchart",
                    "Change shape…",
                    "Picture / Ink",
                ],
            ),
            (
                "uml-diagrams",
                &[
                    "Order",
                    "- total: Money",
                    "placeOrder()",
                    "hollow triangle = generalization",
                    "UML pack · use case / state / activity",
                ],
            ),
            (
                "smart-grid-flow",
                &[
                    "Smart grid · elbow around the box",
                    "Bridge / Gap at crossings",
                    "Stills: no particles",
                    "Flow: dots · dashes · comet · pulse in motion only",
                ],
            ),
            (
                "narrated-video",
                &[
                    "Caption cue · spoken narration",
                    "MP4 · audio + captions",
                    ".srt / .vtt files",
                    "GIF · burned captions only — notes never exported",
                ],
            ),
            (
                "web-sharing",
                &[
                    "Enable browser…",
                    "127.0.0.1 · loopback",
                    "Publish · OpenTunnel",
                    "always view only",
                    "Separate web secret",
                ],
            ),
            (
                "paste-diagrams",
                &[
                    "Diagram block · default",
                    "Shapes · explicit loose shapes",
                    "Default: one editable block",
                ],
            ),
            (
                "file-dialog",
                &["Crtalo project · 12 drawings", "Open drawings", "Projects"],
            ),
            (
                "mcp-tools",
                &[
                    "script",
                    "packs · UML",
                    "no generate_image · chat-made share links",
                ],
            ),
        ];
        for (id, needles) in expectations {
            let demo = demo_document(id);
            assert!(
                demo.elements.len() >= 4,
                "{id} demo should be an authored scene"
            );
            let mut ids = std::collections::HashSet::new();
            for element in &demo.elements {
                assert!(
                    ids.insert(element.id.clone()),
                    "{id} demo repeats element id {}",
                    element.id
                );
            }
            let text = labels(&demo);
            for needle in *needles {
                assert!(text.contains(needle), "{id} demo should show {needle:?}");
            }
        }
    }
}
