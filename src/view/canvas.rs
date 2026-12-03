//! The canvas layer: grid, document, gesture preview and selection.
use super::Palette;
use crate::app::AppState;
use crate::geometry::{self, Index};
use crate::render::{self, RenderContext, Theme};
use crate::scene::Document;
use rune::{Color, El, Shape, canvas, el};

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
    if let Some(points) = s.gesture_points() {
        let points: Vec<[f32; 2]> = points
            .iter()
            .map(|p| s.world_to_screen(p[0], p[1]))
            .collect();
        let width = (2.0 * context.viewport.zoom).max(0.7);
        drawing = drawing.child(
            canvas(Shape::new().stroke(points, width, theme.ink))
                .key("gesture-preview")
                .size(w, h)
                .absolute(0.0, 0.0),
        );
    }
    drawing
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
        if geometry::has_corner_handle(element) {
            let [x, y] = s.world_to_screen(element.x + element.w, element.y + element.h);
            root = root.child(
                el().key(format!("selection-handle-{}", element.id))
                    .absolute(x - 4.0, y - 4.0)
                    .size(8.0, 8.0)
                    .radius(2.0)
                    .fill(Color::WHITE)
                    .border(1.5, p.accent),
            );
        }
    }
    root
}
