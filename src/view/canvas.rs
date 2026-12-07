//! The canvas layer: grid, document, gesture preview, selection and its handles.
use super::Palette;
use crate::app::{AppState, Handle, HandleSet};
use crate::geometry::{self, Index};
use crate::ink::{self, StrokeInput};
use crate::render::{self, RenderContext, Theme};
use crate::scene::{Document, Hand};
use rune::{Color, El, LineCap, Shape, canvas, el};

pub(super) fn grid(context: &RenderContext, p: &Palette) -> El {
    let v = context.viewport;
    let [w, h] = context.size;
    let version = (
        w.to_bits(),
        h.to_bits(),
        v.pan_x.to_bits(),
        v.pan_y.to_bits(),
        v.zoom.to_bits(),
        p.dark,
    );
    rune::memo("canvas-grid", version, || {
        let mut grid = Shape::new();
        if v.zoom >= 0.35 {
            let spacing = (24.0 * v.zoom).max(10.0);
            let x_offset = v.pan_x.rem_euclid(spacing);
            let y_offset = v.pan_y.rem_euclid(spacing);
            let mut y = y_offset;
            while y < h {
                let mut x = x_offset;
                while x < w {
                    grid = grid.fill(
                        vec![[x, y], [x + 1.35, y], [x + 1.35, y + 1.35], [x, y + 1.35]],
                        p.border,
                    );
                    x += spacing;
                }
                y += spacing;
            }
        }
        canvas(grid).size(w, h).absolute(0.0, 0.0)
    })
}

pub(super) fn document(s: &AppState, context: &RenderContext, theme: &Theme, p: &Palette) -> El {
    let [w, h] = context.size;
    // Keep changing document children separate from persistent toolbar siblings.
    // Without this boundary an inserted shape can be matched to a toolbar panel.
    let mut drawing = el().key("document-layer").size(w, h).absolute(0.0, 0.0);
    let doc = s.drawn_document();
    drawing = render::document(drawing, doc, context);
    if s.preview.is_none() {
        drawing = selection(drawing, s, doc, p);
    }
    drawing = super::scenes::overlay(drawing, s, p, w, h);
    drawing = changes(drawing, s, p, w, h);
    drawing = gesture_preview(drawing, s, context, theme, w, h);
    drawing = connector_preview(drawing, s, p, w, h);
    drawing = marquee(drawing, s, p, w, h);
    drawing = region(drawing, s, p, w, h);
    drawing = claim_frames(drawing, s, p, w, h);
    drawing = image_drag(drawing, s, p);
    drawing = snap_guides(drawing, s, p, w, h);
    drawing = laser(drawing, s, p, w, h);
    drawing
}

/// What is being drawn right now: a hand-drawn stroke (through the same ink engine a finished
/// stroke replays with, so the preview is what stays) or the straight line of a connector
/// being dragged out.
fn gesture_preview(
    mut root: El,
    s: &AppState,
    context: &RenderContext,
    theme: &Theme,
    w: f32,
    h: f32,
) -> El {
    if let Some((points, time_ms)) = s.gesture_pen() {
        if points.len() < 2 {
            return root;
        }
        let hand = ink::profile(Hand::Clean);
        let brush = s.gesture_brush().unwrap_or(s.defaults.brush);
        let stroke = ink::ink(&StrokeInput {
            points,
            d: None,
            closed: false,
            brush,
            hand: &hand,
            size: s.defaults.width,
            pressure: &[],
            tilt: &[],
            time_ms,
            seed: "gesture-preview",
            natural: true,
        });
        let zoom = context.viewport.zoom;
        // The preview is drawn with the opacity the committed stroke will keep.
        let opacity = if brush == crate::scene::Brush::Highlighter {
            s.defaults.opacity.min(0.55)
        } else {
            s.defaults.opacity
        };
        let base = theme.color(&s.defaults.stroke);
        let color = base.alpha(base.a * opacity);
        let mut shape = Shape::new();
        for pair in stroke.samples.windows(2) {
            if pair[0].width <= 0.0 || pair[1].width <= 0.0 {
                continue;
            }
            let a = s.world_to_screen(pair[0].x, pair[0].y);
            let b = s.world_to_screen(pair[1].x, pair[1].y);
            let width = ((pair[0].width + pair[1].width) / 2.0 * zoom).max(0.7);
            shape = shape.line(a, b, width, LineCap::Round, color);
        }
        return root.child(
            canvas(shape)
                .key("gesture-preview")
                .size(w, h)
                .absolute(0.0, 0.0),
        );
    }
    if let Some(points) = s.gesture_points() {
        let points: Vec<[f32; 2]> = points
            .iter()
            .map(|p| s.world_to_screen(p[0], p[1]))
            .collect();
        // A connector preview matches the committed line's width, colour and opacity.
        let width = (s.defaults.width * context.viewport.zoom).max(0.7);
        let base = theme.color(&s.defaults.stroke);
        let color = base.alpha(base.a * s.defaults.opacity);
        root = root.child(
            canvas(Shape::new().stroke(points, width, color))
                .key("gesture-preview")
                .size(w, h)
                .absolute(0.0, 0.0),
        );
    }
    root
}

/// The connector a drag or a waiting click is placing: a waiting click's line to the pointer, and
/// an outline on each shape it would bind to, so the binding shows before the click or release.
fn connector_preview(mut root: El, s: &AppState, p: &Palette, w: f32, h: f32) -> El {
    let Some(draft) = s.connector_draft() else {
        return root;
    };
    let index = Index::new(&s.store.document);
    let mut shape = Shape::new();
    if draft.pending {
        let a = s.world_to_screen(draft.start[0], draft.start[1]);
        let b = s.world_to_screen(draft.end[0], draft.end[1]);
        shape = shape.line(a, b, 2.0, LineCap::Round, p.accent);
    }
    let mut outlined = false;
    for id in [&draft.start_id, &draft.end_id].into_iter().flatten() {
        if let Some(element) = s.store.document.elements.iter().find(|e| &e.id == id) {
            let rect = geometry::bounds(&index, element);
            shape = outline(shape, s, rect, p.accent, false);
            outlined = true;
        }
    }
    if !draft.pending && !outlined {
        return root;
    }
    root = root.child(
        canvas(shape)
            .key("connector-preview")
            .size(w, h)
            .absolute(0.0, 0.0),
    );
    root
}

/// The rectangle an image tool is drawing: a crop, redaction, spotlight or callout box.
fn image_drag(mut root: El, s: &AppState, p: &Palette) -> El {
    let Some([left, top, right, bottom]) = s.image_drag_rect().or(s.crop_draft()) else {
        return root;
    };
    let [x, y] = s.world_to_screen(left, top);
    let [x2, y2] = s.world_to_screen(right, bottom);
    let mut outline = el()
        .key("image-drag")
        .absolute(x, y)
        .size((x2 - x).max(0.0), (y2 - y).max(0.0))
        .border(1.0, p.accent);
    if s.image_mode() == crate::app::annotate::Mode::Redact {
        outline = outline.fill(p.ink.alpha(0.55));
    }
    root = root.child(outline);
    root
}

fn marquee(mut root: El, s: &AppState, p: &Palette, w: f32, h: f32) -> El {
    let Some([left, top, right, bottom]) = s.marquee_world() else {
        return root;
    };
    let [x, y] = s.world_to_screen(left, top);
    let [x2, y2] = s.world_to_screen(right, bottom);
    root = root.child(
        canvas(Shape::new().fill(
            vec![[x, y], [x2, y], [x2, y2], [x, y2]],
            p.accent.alpha(0.08),
        ))
        .key("marquee")
        .size(w, h)
        .absolute(0.0, 0.0),
    );
    root.child(
        el().key("marquee-outline")
            .absolute(x, y)
            .size((x2 - x).max(0.0), (y2 - y).max(0.0))
            .border(1.0, p.accent),
    )
}

/// Each working AI job's claim: a dashed frame in the job's colour, with its caption at the
/// top-left corner. A whole-drawing job frames the visible canvas edge.
fn claim_frames(mut root: El, s: &AppState, p: &Palette, w: f32, h: f32) -> El {
    for job in s.jobs.iter().filter(|j| j.working()) {
        let colour = rune::color::hex(job.hex()).unwrap_or(p.accent);
        let (x0, y0, x1, y1) = match job.area.rect() {
            Some([left, top, right, bottom]) => {
                let [x0, y0] = s.world_to_screen(left, top);
                let [x1, y1] = s.world_to_screen(right, bottom);
                (x0, y0, x1, y1)
            }
            None => (0.0, 0.0, w, h),
        };
        let (x0, y0, x1, y1) = (x0.max(0.0), y0.max(0.0), x1.min(w), y1.min(h));
        if x1 <= x0 || y1 <= y0 {
            continue;
        }
        let mut shape = Shape::new();
        for (a, b) in [
            ([x0, y0], [x1, y0]),
            ([x1, y0], [x1, y1]),
            ([x1, y1], [x0, y1]),
            ([x0, y1], [x0, y0]),
        ] {
            shape = dash_line(shape, a, b, colour);
        }
        root = root.child(
            canvas(shape)
                .key(format!("claim-frame-{}", job.claim))
                .size(w, h)
                .absolute(0.0, 0.0),
        );
        root = root.child(
            el().key(format!("claim-label-{}", job.claim))
                .absolute(x0 + 6.0, y0 + 6.0)
                .px(7.0)
                .py(3.0)
                .radius(6.0)
                .fill(colour)
                .child(
                    rune::text(job.caption())
                        .font(rune::tok::type_::LABEL)
                        .color(Color::WHITE),
                ),
        );
    }
    root
}

/// One dashed straight edge, drawn as short segments like the Region tool's.
fn dash_line(shape: Shape, a: [f32; 2], b: [f32; 2], colour: Color) -> Shape {
    let length = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt();
    let (ux, uy) = (
        (b[0] - a[0]) / length.max(1.0),
        (b[1] - a[1]) / length.max(1.0),
    );
    let mut shape = shape;
    let mut at = 0.0;
    while at < length {
        let end = (at + 7.0).min(length);
        shape = shape.line(
            [a[0] + ux * at, a[1] + uy * at],
            [a[0] + ux * end, a[1] + uy * end],
            1.8,
            LineCap::Butt,
            colour,
        );
        at += 12.0;
    }
    shape
}

/// The marked region: everything outside it is dimmed, and its edge is dashed with a handle at
/// each corner. While the Region tool is dragging, the same picture follows the pointer.
fn region(mut root: El, s: &AppState, p: &Palette, w: f32, h: f32) -> El {
    let Some([left, top, right, bottom]) = s.region_world() else {
        return root;
    };
    let [x0, y0] = s.world_to_screen(left, top);
    let [x1, y1] = s.world_to_screen(right, bottom);
    let (x0, y0, x1, y1) = (x0.max(0.0), y0.max(0.0), x1.min(w), y1.min(h));
    if x1 <= x0 || y1 <= y0 {
        return root;
    }
    let dim = rune::color::hex("#000000")
        .unwrap_or(p.ink)
        .alpha(if p.dark { 0.38 } else { 0.10 });
    let rect = |a: f32, b: f32, c: f32, d: f32| vec![[a, b], [c, b], [c, d], [a, d]];
    let mut shape = Shape::new()
        .fill(rect(0.0, 0.0, w, y0), dim)
        .fill(rect(0.0, y1, w, h), dim)
        .fill(rect(0.0, y0, x0, y1), dim)
        .fill(rect(x1, y0, w, y1), dim)
        .fill(rect(x0, y0, x1, y1), p.accent.alpha(0.05));
    // A dashed edge, drawn as short segments.
    let dash = |shape: Shape, a: [f32; 2], b: [f32; 2]| {
        let length = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt();
        let (ux, uy) = (
            (b[0] - a[0]) / length.max(1.0),
            (b[1] - a[1]) / length.max(1.0),
        );
        let mut shape = shape;
        let mut at = 0.0;
        while at < length {
            let end = (at + 7.0).min(length);
            shape = shape.line(
                [a[0] + ux * at, a[1] + uy * at],
                [a[0] + ux * end, a[1] + uy * end],
                1.8,
                LineCap::Butt,
                p.accent,
            );
            at += 12.0;
        }
        shape
    };
    shape = dash(shape, [x0, y0], [x1, y0]);
    shape = dash(shape, [x1, y0], [x1, y1]);
    shape = dash(shape, [x1, y1], [x0, y1]);
    shape = dash(shape, [x0, y1], [x0, y0]);
    for [cx, cy] in [[x0, y0], [x1, y0], [x1, y1], [x0, y1]] {
        shape = shape.fill(rect(cx - 4.0, cy - 4.0, cx + 4.0, cy + 4.0), p.accent);
    }
    root = root.child(
        canvas(shape)
            .key("region-overlay")
            .size(w, h)
            .absolute(0.0, 0.0),
    );
    root
}

fn snap_guides(mut root: El, s: &AppState, p: &Palette, w: f32, h: f32) -> El {
    if s.snap_guides.is_empty() {
        return root;
    }
    let mut shape = Shape::new();
    for g in &s.snap_guides {
        let a = s.world_to_screen(g[0], g[1]);
        let b = s.world_to_screen(g[2], g[3]);
        shape = shape.line(a, b, 1.0, LineCap::Butt, p.accent);
    }
    root = root.child(
        canvas(shape)
            .key("snap-guides")
            .size(w, h)
            .absolute(0.0, 0.0),
    );
    root
}

fn laser(mut root: El, s: &AppState, p: &Palette, w: f32, h: f32) -> El {
    if s.laser_trail.len() < 2 {
        return root;
    }
    const LIFETIME_SECS: f32 = 0.65;
    let now = std::time::Instant::now();
    let mut shape = Shape::new();
    for pair in s.laser_trail.windows(2) {
        let age = now.saturating_duration_since(pair[1].1).as_secs_f32() / LIFETIME_SECS;
        if age >= 1.0 {
            continue;
        }
        let a = s.world_to_screen(pair[0].0[0], pair[0].0[1]);
        let b = s.world_to_screen(pair[1].0[0], pair[1].0[1]);
        shape = shape.line(a, b, 4.0, LineCap::Round, p.accent.alpha(1.0 - age));
    }
    root = root.child(canvas(shape).key("laser").size(w, h).absolute(0.0, 0.0));
    root
}

/// Outlines what the last AI run changed until the next edit: green for added elements, amber
/// for changed ones, and faint dashed ghosts where removed elements were.
fn changes(root: El, s: &AppState, p: &Palette, w: f32, h: f32) -> El {
    let set = &s.changes;
    if !set.shown || set.is_empty() {
        return root;
    }
    let doc = &s.store.document;
    let index = Index::new(doc);
    let green = rune::color::hex("#2f9e44").unwrap();
    let amber = rune::color::hex("#e67700").unwrap();
    let mut shape = Shape::new();
    for element in &doc.elements {
        let colour = if set.added.contains(&element.id) {
            green
        } else if set.changed.contains(&element.id) {
            amber
        } else {
            continue;
        };
        let rect = geometry::bounds(&index, element);
        shape = outline(shape, s, rect, colour, false);
    }
    for ghost in &set.ghosts {
        shape = outline(shape, s, *ghost, p.muted.alpha(0.6), true);
    }
    root.child(
        canvas(shape)
            .key("ai-changes")
            .size(w, h)
            .absolute(0.0, 0.0),
    )
}

/// A rectangle's outline on screen, padded a little. Dashed outlines are for removed elements.
fn outline(mut shape: Shape, s: &AppState, rect: [f32; 4], colour: Color, dashed: bool) -> Shape {
    const PAD: f32 = 5.0;
    let a = s.world_to_screen(rect[0], rect[1]);
    let b = s.world_to_screen(rect[2], rect[3]);
    let (l, t, r, bottom) = (a[0] - PAD, a[1] - PAD, b[0] + PAD, b[1] + PAD);
    let corners = [[l, t], [r, t], [r, bottom], [l, bottom], [l, t]];
    for pair in corners.windows(2) {
        let (from, to) = (pair[0], pair[1]);
        if !dashed {
            shape = shape.line(from, to, 2.5, LineCap::Round, colour);
            continue;
        }
        let (dx, dy) = (to[0] - from[0], to[1] - from[1]);
        let length = dx.hypot(dy).max(1.0);
        let (ux, uy) = (dx / length, dy / length);
        let mut at = 0.0;
        while at < length {
            let end = (at + 8.0).min(length);
            let p0 = [from[0] + ux * at, from[1] + uy * at];
            let p1 = [from[0] + ux * end, from[1] + uy * end];
            shape = shape.line(p0, p1, 1.5, LineCap::Butt, colour);
            at += 14.0;
        }
    }
    shape
}

fn selection(mut root: El, s: &AppState, doc: &Document, p: &Palette) -> El {
    if s.selected.is_empty() {
        return root;
    }
    let zoom = s.store.document.viewport.zoom;
    let index = Index::new(doc);
    for element in doc.elements.iter().filter(|e| s.selected.contains(&e.id)) {
        let [left, top, right, bottom] = if geometry::is_path(element) {
            geometry::bounds(&index, element)
        } else {
            [
                element.x,
                element.y,
                element.x + element.w,
                element.y + element.h,
            ]
        };
        let [x, y] = s.world_to_screen(left, top);
        let width = (right - left) * zoom;
        let height = (bottom - top) * zoom;
        let mut outline = el()
            .key(format!("selection-outline-{}", element.id))
            .absolute(x - 6.0, y - 6.0)
            .size((width + 12.0).max(12.0), (height + 12.0).max(12.0))
            .radius(5.0)
            .border(1.0, p.accent);
        if !geometry::is_path(element) && element.rotation != 0.0 {
            outline = outline.rotate(element.rotation.to_radians());
        }
        root = root.child(outline);
    }
    if let [ref id] = s.selected[..]
        && let Some(e) = doc.elements.iter().find(|e| &e.id == id)
        && geometry::is_connector(e)
    {
        let path = geometry::arrow_points(doc, e);
        for (key, point) in [("start", path.first()), ("end", path.last())] {
            let Some(point) = point else { continue };
            let [x, y] = s.world_to_screen(point[0], point[1]);
            root = root.child(
                el().key(format!("connector-handle-{key}-{}", e.id))
                    .absolute(x - 5.0, y - 5.0)
                    .size(10.0, 10.0)
                    .radius(5.0)
                    .fill(Color::WHITE)
                    .border(1.5, p.accent),
            );
        }
        return root;
    }
    if let Some(set) = crate::app::handles_for(doc, &s.selected) {
        root = handles(root, s, p, &set);
    }
    root
}

fn handles(mut root: El, s: &AppState, p: &Palette, set: &HandleSet) -> El {
    for handle in crate::app::HANDLES {
        let world = set.point(handle);
        let [x, y] = s.world_to_screen(world[0], world[1]);
        let key = format!("selection-handle-{}", handle_key(handle));
        root = if handle == Handle::Rotate {
            root.child(
                el().key(key)
                    .absolute(x - 5.0, y - 5.0)
                    .size(10.0, 10.0)
                    .radius(5.0)
                    .fill(Color::WHITE)
                    .border(1.5, p.accent),
            )
        } else {
            root.child(
                el().key(key)
                    .absolute(x - 4.0, y - 4.0)
                    .size(8.0, 8.0)
                    .radius(2.0)
                    .fill(Color::WHITE)
                    .border(1.5, p.accent),
            )
        };
    }
    root
}

fn handle_key(handle: Handle) -> &'static str {
    match handle {
        Handle::N => "n",
        Handle::S => "s",
        Handle::E => "e",
        Handle::W => "w",
        Handle::Ne => "ne",
        Handle::Nw => "nw",
        Handle::Se => "se",
        Handle::Sw => "sw",
        Handle::Rotate => "rotate",
    }
}
