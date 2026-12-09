//! Looping demo drawings for the tutorial library.
//!
//! Every tutorial's detail page shows a small, animated OpenDraw drawing that demonstrates the
//! feature: it is played back with the same replay engine as the real canvas. A person can also
//! record their own version by saving the current drawing as the tutorial's demo; that saved file
//! wins over the built-in demonstration until it is reset.
//!
//! The built-in demonstrations are ordinary documents, so they animate exactly like real work:
//! labels are written, shapes are outlined, highlighter bands sweep across text, and timelines and
//! charts reveal over their own clock.

use crate::architecture::{self, Field};
use crate::scene::{
    Arrowhead, Brush, CodeData, Document, Element, Hand, LaneOrientation, MarkdownData, Style,
    TableData,
};
use std::path::{Path, PathBuf};

/// The folder the app keeps recorded tutorial demos in.
pub fn demos_dir() -> PathBuf {
    crate::app::tutorial_state::tutorial_demos_dir()
}

/// A demo shipped with the repository, relative to its root.
fn repo_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("demo/tutorials")
}

/// The file a recorded demo for a tutorial is kept in.
pub fn demo_path(tutorial_id: &str) -> PathBuf {
    demos_dir().join(format!("{tutorial_id}.rune-canvas.json"))
}

/// Whether a recorded demo exists for this tutorial.
pub fn has_custom_demo(tutorial_id: &str) -> bool {
    demo_path(tutorial_id).is_file()
}

/// Load a demo document from a folder, if it is there and valid.
fn load_from(folder: &Path, tutorial_id: &str) -> Option<Document> {
    let path = folder.join(format!("{tutorial_id}.rune-canvas.json"));
    let bytes = std::fs::read(path).ok()?;
    let document = crate::persistence::read_document(&bytes).ok()?;
    document.validate().ok()?;
    (!document.elements.is_empty()).then_some(document)
}

/// The saved demo wins when there is one; then a demo shipped in the repository; otherwise the
/// built-in demonstration for the tutorial.
pub fn demo_document(tutorial_id: &str) -> Document {
    demo_document_in(&demos_dir(), tutorial_id)
}

/// The demo for a tutorial, looking first in the given folder for a recorded one.
pub fn demo_document_in(folder: &Path, tutorial_id: &str) -> Document {
    load_from(folder, tutorial_id)
        .or_else(|| load_from(&repo_dir(), tutorial_id))
        .unwrap_or_else(|| built_in(tutorial_id))
}

/// Save a document as the recorded demo for a tutorial in the app's demo folder.
pub fn save_demo(tutorial_id: &str, document: &Document) -> Result<PathBuf, String> {
    save_demo_in(&demos_dir(), tutorial_id, document)
}

/// Save a document as the recorded demo for a tutorial in the given folder.
pub fn save_demo_in(
    folder: &Path,
    tutorial_id: &str,
    document: &Document,
) -> Result<PathBuf, String> {
    document.validate()?;
    std::fs::create_dir_all(folder)
        .map_err(|e| format!("Cannot create {}: {e}", folder.display()))?;
    let path = folder.join(format!("{tutorial_id}.rune-canvas.json"));
    let bytes = serde_json::to_vec_pretty(document).map_err(|e| e.to_string())?;
    std::fs::write(&path, bytes).map_err(|e| format!("Cannot save {}: {e}", path.display()))?;
    Ok(path)
}

/// Delete a recorded demo, going back to the built-in one.
pub fn delete_custom_demo(tutorial_id: &str) -> Result<(), String> {
    let path = demo_path(tutorial_id);
    match std::fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("Cannot delete {}: {e}", path.display())),
    }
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
        "pen-brushes-hands" => pen_brushes(tutorial_id),
        "highlighter" => highlighter(tutorial_id),
        "eraser-eyedropper" => eraser(tutorial_id),
        "style-panel" => style_panel(tutorial_id),
        "hand-calibration" => hand_calibration(tutorial_id),
        "stylus-pressure" => stylus_pressure(tutorial_id),
        "insert-shapes" => insert_shapes(tutorial_id),
        "connectors-bind" => connectors(tutorial_id),
        "connector-ends" => connector_ends(tutorial_id),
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
        "paste-anything" => paste_anything(tutorial_id),
        "paste-diagrams" => paste_diagrams(tutorial_id),
        "file-content" => file_content(tutorial_id),
        "import-images" => import_images(tutorial_id),
        "image-crop-spotlight" => image_crop(tutorial_id),
        "image-redact" => image_redact(tutorial_id),
        "image-trace" => image_trace(tutorial_id),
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
        "replay-drawing" => replay_drawing(tutorial_id),
        "present" => present(tutorial_id),
        "frames-scenes" => frames_scenes(tutorial_id),
        "export-drawing" => export_drawing(tutorial_id),
        "export-replay" => export_replay(tutorial_id),
        "headless-export" => headless_export(tutorial_id),
        "file-dialog" => file_dialog(tutorial_id),
        "single-file" => single_file(tutorial_id),
        "history-versions" => history_versions(tutorial_id),
        "autosave-recovery" => autosave_recovery(tutorial_id),
        "chat-mcp" => chat_mcp(tutorial_id),
        "live-window" => live_window(tutorial_id),
        "http-jobs" => http_jobs(tutorial_id),
        "mcp-tools" => mcp_tools(tutorial_id),
        "headless-conflict" => headless_conflict(tutorial_id),
        "import-copy" => import_copy(tutorial_id),
        "stamps" => stamps(tutorial_id),
        // A catalogued tutorial that predates its own builder still gets a real demonstration.
        other => fallback(other),
    }
}

// ---------------------------------------------------------------------------------------------
// One builder per group of features.

fn first_five_minutes(id: &str) -> Document {
    let mut d = base("First five minutes");
    text(
        &mut d,
        &id_of(id, "hint"),
        40.0,
        64.0,
        560.0,
        "Draw, pan, undo — and find every shortcut.",
        15.0,
    );
    boxed(
        &mut d,
        &id_of(id, "card"),
        56.0,
        118.0,
        520.0,
        236.0,
        "#f8f9fa",
        "#ced4da",
        "",
    );
    flourish(&mut d, &id_of(id, "mark"), 92.0, 232.0, 300.0);
    arrow(
        &mut d,
        &id_of(id, "undo"),
        [404.0, 196.0],
        [340.0, 164.0],
        Arrowhead::Arrow,
    );
    text(
        &mut d,
        &id_of(id, "undo-label"),
        408.0,
        178.0,
        120.0,
        "Ctrl+Z",
        14.0,
    );
    text(
        &mut d,
        &id_of(id, "key"),
        92.0,
        288.0,
        300.0,
        "Press P, then drag to draw",
        14.0,
    );
    d
}

fn open_save_start(id: &str) -> Document {
    let mut d = base("Open & save files");
    frame(
        &mut d,
        &id_of(id, "page"),
        70.0,
        96.0,
        300.0,
        240.0,
        "travel-notes.rune-canvas.json",
    );
    if let Some(page) = d.elements.last_mut() {
        page.style.dash = crate::scene::Dash::Solid;
    }
    stroke(
        &mut d,
        &id_of(id, "fold"),
        &[[310.0, 96.0], [370.0, 156.0], [310.0, 156.0], [310.0, 96.0]],
        Brush::Ink,
        "#adb5bd",
        2.0,
    );
    boxed(
        &mut d,
        &id_of(id, "recent"),
        410.0,
        120.0,
        180.0,
        92.0,
        "#e7f5ff",
        "#74c0fc",
        "Recent",
    );
    boxed(
        &mut d,
        &id_of(id, "recent2"),
        410.0,
        226.0,
        180.0,
        92.0,
        "#f8f9fa",
        "#ced4da",
        "Open",
    );
    arrow(
        &mut d,
        &id_of(id, "save"),
        [370.0, 216.0],
        [410.0, 166.0],
        Arrowhead::Arrow,
    );
    text(
        &mut d,
        &id_of(id, "hint"),
        70.0,
        348.0,
        500.0,
        "Ctrl+O opens · Ctrl+S saves · Ctrl+Shift+S saves as",
        13.0,
    );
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
        let mut points = Vec::new();
        for k in 0..=26 {
            let t = k as f32 / 26.0;
            points.push([
                90.0 + 360.0 * t,
                y + (t * std::f32::consts::TAU).sin() * 12.0,
            ]);
        }
        stroke(
            &mut d,
            &id_of(id, &format!("press-{i}")),
            &points,
            Brush::Ink,
            "#1971c2",
            3.0 + i as f32 * 2.0,
        );
    }
    text(
        &mut d,
        &id_of(id, "hint"),
        90.0,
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

fn paste_diagrams(id: &str) -> Document {
    let mut d = base("Paste diagrams");
    boxed(
        &mut d,
        &id_of(id, "a"),
        90.0,
        120.0,
        150.0,
        80.0,
        "#e7f5ff",
        "#1971c2",
        "Source",
    );
    boxed(
        &mut d,
        &id_of(id, "b"),
        400.0,
        120.0,
        150.0,
        80.0,
        "#fff3bf",
        "#f08c00",
        "Diagram",
    );
    arrow(
        &mut d,
        &id_of(id, "link"),
        [240.0, 160.0],
        [400.0, 160.0],
        Arrowhead::Arrow,
    );
    code_card(
        &mut d,
        &id_of(id, "mermaid"),
        90.0,
        240.0,
        460.0,
        100.0,
        "flowchart.mmd",
        "flowchart LR\n  A[Source] --> B[Diagram]\n",
        "mermaid",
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
        "opendraw annotate screenshot.png \\\n  --pin 420,180 \"Error here\"\n",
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
        "One command writes the annotated PNG.",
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
    d
}

fn ai_setup(id: &str) -> Document {
    let mut d = base("AI setup");
    ui_modal(
        &mut d,
        &id_of(id, "dialog"),
        150.0,
        100.0,
        340.0,
        220.0,
        "Connect a model",
    );
    ui_input(
        &mut d,
        &id_of(id, "key"),
        180.0,
        200.0,
        280.0,
        42.0,
        "API key",
    );
    ui_button(
        &mut d,
        &id_of(id, "check"),
        180.0,
        258.0,
        120.0,
        40.0,
        "Test",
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
        "The drawing never leaves this machine.",
        14.0,
    );
    text(
        &mut d,
        &id_of(id, "line2"),
        300.0,
        162.0,
        300.0,
        "Only the prompt you approve is sent.",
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
        "Each frame is a camera stop during the replay.",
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
        "Choose the size, the pace and whether to embed images.",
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
        "Export a video of the replay, with the pen cursor.",
        13.0,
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
        "opendraw render drawing.rune-canvas.json \\\n  --png out.png --width 1600\n",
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
        110.0,
        96.0,
        420.0,
        250.0,
        "Open drawing",
    );
    ui_input(
        &mut d,
        &id_of(id, "path"),
        140.0,
        190.0,
        360.0,
        42.0,
        "~/Drawings",
    );
    ui_button(
        &mut d,
        &id_of(id, "open"),
        380.0,
        252.0,
        120.0,
        40.0,
        "Open",
    );
    d
}

fn single_file(id: &str) -> Document {
    let mut d = base("A single file");
    frame(
        &mut d,
        &id_of(id, "file"),
        170.0,
        100.0,
        300.0,
        240.0,
        "drawing.rune-canvas.json",
    );
    for i in 0..3 {
        boxed(
            &mut d,
            &id_of(id, &format!("row-{i}")),
            200.0,
            160.0 + i as f32 * 48.0,
            240.0,
            30.0,
            "#f1f3f5",
            "#dee2e6",
            "",
        );
    }
    text(
        &mut d,
        &id_of(id, "hint"),
        170.0,
        356.0,
        400.0,
        "Images travel inside the same file.",
        13.0,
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
        "Ctrl+Z steps back; history keeps each state.",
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
        "OpenDraw",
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
        "OpenDraw",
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
        70.0,
        140.0,
        160.0,
        110.0,
        "#fff3bf",
        "#f08c00",
        "Agent",
    );
    for (i, name) in ["draw", "revise", "look", "export"].iter().enumerate() {
        boxed(
            &mut d,
            &id_of(id, &format!("tool-{i}")),
            360.0,
            104.0 + i as f32 * 62.0,
            170.0,
            48.0,
            "#e7f5ff",
            "#1971c2",
            name,
        );
    }
    arrow(
        &mut d,
        &id_of(id, "call"),
        [230.0, 195.0],
        [360.0, 160.0],
        Arrowhead::Arrow,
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
        "OpenDraw asks which version to keep; it never guesses.",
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
            "#e8590c",
            2.5,
        );
    }
    text(
        &mut d,
        &id_of(id, "hint"),
        130.0,
        286.0,
        480.0,
        "Select something, save it as a stamp, place it again.",
        13.0,
    );
    d
}

fn fallback(id: &str) -> Document {
    let mut d = base("OpenDraw");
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
