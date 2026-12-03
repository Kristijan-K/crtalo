//! The canvas layer: grid, document, gesture preview and selection.
use super::Palette;
use crate::app::AppState;
use crate::render::{self, RenderContext};
use crate::scene::Document;
use rune::{Color, El, Shape, canvas, el};

pub(super) fn grid(s: &AppState, w: f32, h: f32, p: &Palette) -> El {
    let v = &s.store.document.viewport;
    let grid_version = (
        w.to_bits(),
        h.to_bits(),
        v.pan_x.to_bits(),
        v.pan_y.to_bits(),
        v.zoom.to_bits(),
        p.dark,
    );
    rune::memo("canvas-grid", grid_version, || {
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

pub(super) fn document(s: &AppState, w: f32, h: f32, p: &Palette) -> El {
    // Keep changing document children separate from persistent toolbar siblings.
    // Without this boundary an inserted shape can be matched to a toolbar panel.
    let mut drawing = el().key("document-layer").size(w, h).absolute(0.0, 0.0);
    let doc = s.preview.as_ref().unwrap_or(&s.store.document);
    drawing = render::document(
        drawing,
        doc,
        &RenderContext {
            viewport: &s.store.document.viewport,
            size: [w, h],
            dark: p.dark,
        },
    );
    if s.preview.is_none() {
        drawing = selection(drawing, s, doc, p);
    }
    if let Some(points) = s.gesture_points() {
        let points: Vec<[f32; 2]> = points
            .iter()
            .map(|p| s.world_to_screen(p[0], p[1]))
            .collect();
        drawing = drawing.child(
            canvas(Shape::new().stroke(points, 2.0, p.accent))
                .key("gesture-preview")
                .size(w, h)
                .absolute(0.0, 0.0),
        );
    }
    drawing
}

fn selection(mut root: El, s: &AppState, doc: &Document, p: &Palette) -> El {
    let v = &s.store.document.viewport;
    for element in doc.elements.iter().filter(|e| s.selected.contains(&e.id)) {
        let [x, y] = s.world_to_screen(element.x, element.y);
        let width = element.w * v.zoom;
        let height = element.h * v.zoom;
        root = root.child(
            el().key(format!("selection-outline-{}", element.id))
                .absolute(x - 6.0, y - 6.0)
                .size((width + 12.0).max(12.0), (height + 12.0).max(12.0))
                .radius(5.0)
                .border(1.0, p.accent),
        );
        root = root.child(
            el().key(format!("selection-handle-{}", element.id))
                .absolute(x + width - 4.0, y + height - 4.0)
                .size(8.0, 8.0)
                .radius(2.0)
                .fill(Color::WHITE)
                .border(1.5, p.accent),
        );
    }
    root
}
