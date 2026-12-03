//! Draws a document. Knows nothing about the editor.
use crate::scene::{Document, Viewport};
use rune::tok;
use rune::tok::type_;
use rune::{Color, El, Shape, canvas, el, text};

pub struct RenderContext<'a> {
    pub viewport: &'a Viewport,
    pub size: [f32; 2],
    pub dark: bool,
}

impl RenderContext<'_> {
    fn to_screen(&self, x: f32, y: f32) -> [f32; 2] {
        let v = self.viewport;
        [x * v.zoom + v.pan_x, y * v.zoom + v.pan_y]
    }
}

fn color(s: &str, fallback: Color) -> Color {
    if s == "transparent" {
        Color::TRANSPARENT
    } else {
        rune::color::hex(s).unwrap_or(fallback)
    }
}

pub fn document(mut root: El, doc: &Document, context: &RenderContext) -> El {
    let v = context.viewport;
    let [w, h] = context.size;
    let hex = |light: &str, dark: &str| {
        rune::color::hex(if context.dark { dark } else { light }).unwrap()
    };
    let ink = hex("#282839", "#f0eef8");
    let accent = hex("#5541bf", "#bda9ff");
    let wash = hex("#eeebff", "#40345d");
    for element in &doc.elements {
        let [x, y] = context.to_screen(element.x, element.y);
        let width = element.w * v.zoom;
        let height = element.h * v.zoom;
        // Bound arrows can move far outside their original stored bounds.
        if element.kind != "arrow"
            && (x > w + 200.0 || y > h + 200.0 || x + width < -200.0 || y + height < -200.0)
        {
            continue;
        }
        let mut stroke = color(&element.style.stroke, accent);
        let fill = color(&element.style.fill, wash);
        if context.dark
            && matches!(element.kind.as_str(), "arrow" | "line" | "freehand")
            && stroke.luminance() < 0.1
        {
            stroke = accent;
        }
        let label_color = if element.kind == "text" || fill.a < 0.1 {
            ink
        } else if fill.luminance() > 0.3 {
            rune::color::hex("#282839").unwrap()
        } else {
            Color::WHITE
        };
        let lw = (element.style.stroke_width * v.zoom).max(0.7);
        match element.kind.as_str() {
            "freehand" | "line" | "arrow" => {
                let mut pts: Vec<[f32; 2]> = if element.kind == "arrow" {
                    crate::scene::arrow_points(doc, element)
                        .iter()
                        .map(|p| context.to_screen(p[0], p[1]))
                        .collect()
                } else {
                    element
                        .points
                        .iter()
                        .map(|p| [x + p[0] * v.zoom, y + p[1] * v.zoom])
                        .collect()
                };
                if pts.len() < 2 {
                    pts = vec![[x, y], [x + width, y + height]];
                }
                let mut shape = Shape::new().stroke(pts.clone(), lw, stroke);
                if element.kind == "arrow" {
                    let a = pts[pts.len() - 2];
                    let b = pts[pts.len() - 1];
                    let angle = (b[1] - a[1]).atan2(b[0] - a[0]);
                    let size = 10.0 * v.zoom;
                    shape = shape.stroke(
                        vec![
                            [
                                b[0] - size * (angle - 0.5).cos(),
                                b[1] - size * (angle - 0.5).sin(),
                            ],
                            b,
                            [
                                b[0] - size * (angle + 0.5).cos(),
                                b[1] - size * (angle + 0.5).sin(),
                            ],
                        ],
                        lw,
                        stroke,
                    );
                }
                root = root.child(
                    canvas(shape)
                        .key(format!("path-{}", element.id))
                        .size(w, h)
                        .absolute(0.0, 0.0),
                );
            }
            "diamond" => {
                let points = vec![
                    [x + width / 2.0, y],
                    [x + width, y + height / 2.0],
                    [x + width / 2.0, y + height],
                    [x, y + height / 2.0],
                ];
                let shape = Shape::new().fill(points.clone(), fill).stroke(
                    vec![points[0], points[1], points[2], points[3], points[0]],
                    lw,
                    stroke,
                );
                root = root.child(
                    canvas(shape)
                        .key(format!("diamond-{}", element.id))
                        .size(w, h)
                        .absolute(0.0, 0.0),
                );
                if let Some(label) = &element.label {
                    root = root.child(
                        el().key(format!("diamond-label-{}", element.id))
                            .absolute(x, y)
                            .size(width, height)
                            .center()
                            .child(text(label.clone()).font(type_::BODY).color(label_color)),
                    );
                }
            }
            _ => {
                let radius = if element.kind == "ellipse" {
                    width.max(height)
                } else {
                    element.style.corner_radius * v.zoom
                };
                let base = el()
                    .absolute(x, y)
                    .size(width.max(1.0), height.max(1.0))
                    .radius(radius)
                    .fill(if element.kind == "text" {
                        Color::TRANSPARENT
                    } else {
                        fill
                    })
                    .border(if element.kind == "text" { 0.0 } else { lw }, stroke)
                    .center()
                    .key(format!("element-{}", element.id));
                let base = if let Some(label) = &element.label {
                    base.child(
                        text(label.clone())
                            .font(tok::TextStyle::new((14.0 * v.zoom).clamp(7.0, 40.0), 550.0))
                            .color(label_color),
                    )
                } else {
                    base
                };
                root = root.child(base);
            }
        }
    }
    root
}
