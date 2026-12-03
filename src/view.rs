use crate::app::{AppState, Modal, Mode};
use crate::scene::Document;
use rune::tok::{self, type_};
use rune::{Color, Cx, El, Shape, canvas, col, el, row, text, text_input};

fn color(s: &str, fallback: Color) -> Color {
    if s == "transparent" {
        Color::TRANSPARENT
    } else {
        rune::color::hex(s).unwrap_or(fallback)
    }
}

#[derive(Clone, Copy)]
struct Palette {
    ink: Color,
    muted: Color,
    accent: Color,
    border: Color,
    wash: Color,
    paper: Color,
    shadow: Color,
    panel: Color,
    dark: bool,
}
impl Palette {
    fn new(dark: bool) -> Self {
        let c = |light: &str, dark_color: &str| {
            rune::color::hex(if dark { dark_color } else { light }).unwrap()
        };
        Self {
            ink: c("#282839", "#f0eef8"),
            muted: c("#656378", "#b8b2ca"),
            accent: c("#5541bf", "#bda9ff"),
            border: c("#e2dfef", "#494358"),
            wash: c("#eeebff", "#40345d"),
            paper: c("#f9f8fd", "#18161f"),
            panel: c("#ffffff", "#282530"),
            shadow: c("#c8c1df", "#000000").alpha(if dark { 0.4 } else { 0.25 }),
            dark,
        }
    }
}
fn small(p: &Palette, s: impl Into<String>) -> El {
    text(s.into()).font(type_::LABEL).color(p.muted)
}
fn panel(p: &Palette) -> El {
    col()
        .fill(p.panel)
        .border(1.0, p.border)
        .radius(12.0)
        .shadow(3.0, 12.0, p.shadow)
}
fn button(p: &Palette, label: impl Into<String>, active: bool) -> El {
    let label = label.into();
    col()
        .center()
        .px(10.0)
        .py(7.0)
        .radius(7.0)
        .fill(if active { p.wash } else { p.panel })
        .role("button")
        .label(label.clone())
        .focusable(true)
        .child(
            text(label)
                .font(type_::BODY)
                .color(if active { p.accent } else { p.ink }),
        )
}
fn title(p: &Palette, s: impl Into<String>) -> El {
    text(s.into())
        .font(tok::TextStyle::new(18.0, 650.0))
        .color(p.ink)
}

pub fn view(s: &AppState, cx: &mut Cx<AppState>) -> El {
    let p = Palette::new(cx.env().system_dark);
    let layout = cx.layout("root").unwrap_or([0.0, 0.0, 1200.0, 800.0]);
    let w = layout[2].max(420.0);
    let h = layout[3].max(350.0);
    let mut root = el()
        .key("root")
        .w_full()
        .h_full()
        .fill(p.paper)
        // A drawing is direct manipulation, not an animated layout transition.
        // Land inserts, removals and selection changes in the same frame.
        .instant_changes()
        .on_layout(|s: &mut AppState, r| s.canvas_size = [r[2], r[3]])
        .on_pointer_move_local(|s: &mut AppState, p, tx| {
            // Cursor position affects the next command, but is not rendered.
            s.track_canvas_cursor(p.window_x, p.window_y);
            tx.live_only();
        })
        .on_drag(|s: &mut AppState, d, tx| s.drag(d, tx.mods()))
        .on_wheel(|s: &mut AppState, e, _| s.wheel(e));

    let v = &s.store.document.viewport;
    let grid_version = (
        w.to_bits(),
        h.to_bits(),
        v.pan_x.to_bits(),
        v.pan_y.to_bits(),
        v.zoom.to_bits(),
        p.dark,
    );
    root = root.child(rune::memo("canvas-grid", grid_version, || {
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
    }));
    // Keep changing document children separate from persistent toolbar siblings.
    // Without this boundary an inserted shape can be matched to a toolbar panel.
    let mut drawing = el().key("document-layer").size(w, h).absolute(0.0, 0.0);
    let doc = s.preview.as_ref().unwrap_or(&s.store.document);
    drawing = draw_document(drawing, s, doc, w, h, &p);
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
    root = root.child(drawing);
    if s.canvas_only {
        return root;
    }

    let toolbar_width = 545.0_f32.min((w - 250.0).max(360.0));
    let toolbar_x = ((w - toolbar_width) / 2.0).max(155.0);
    let tools = row()
        .gap(1.0)
        .padding(5.0)
        .child(
            button(&p, "↖  Select", s.mode == Mode::Select)
                .key("tool-select")
                .on_press(|s: &mut AppState| {
                    if s.modal == Modal::None {
                        s.mode = Mode::Select
                    }
                }),
        )
        .child(
            button(&p, "□  Box", false)
                .key("tool-rect")
                .on_press(|s: &mut AppState| s.insert("rect")),
        )
        .child(
            button(&p, "○  Ellipse", false)
                .key("tool-ellipse")
                .on_press(|s: &mut AppState| s.insert("ellipse")),
        )
        .child(
            button(&p, "↗  Arrow", s.mode == Mode::Arrow)
                .key("tool-arrow")
                .on_press(|s: &mut AppState| {
                    if s.modal == Modal::None {
                        s.mode = Mode::Arrow
                    }
                }),
        )
        .child(
            button(&p, "Pen", s.mode == Mode::Pen)
                .key("tool-pen")
                .on_press(|s: &mut AppState| {
                    if s.modal == Modal::None {
                        s.mode = Mode::Pen
                    }
                }),
        )
        .child(
            button(&p, "T  Text", false)
                .key("tool-text")
                .on_press(|s: &mut AppState| s.open_text()),
        )
        .child(
            button(&p, "UI", false)
                .key("tool-ui")
                .on_press(|s: &mut AppState| {
                    if s.modal == Modal::None {
                        s.modal = Modal::Picker
                    }
                }),
        );
    root = root
        .child(
            panel(&p)
                .key("chrome-brand")
                .absolute(20.0, 20.0)
                .px(14.0)
                .py(8.0)
                .child(text("OpenDraw").font(type_::TITLE).color(p.ink))
                .child(small(&p, s.store.document.meta.title.clone())),
        )
        .child(
            panel(&p)
                .key("chrome-toolbar")
                .absolute(toolbar_x, 22.0)
                .child(tools),
        )
        .child(
            panel(&p)
                .key("chrome-settings")
                .pin(None, Some(21.0), Some(20.0), None)
                .child(
                    row()
                        .padding(4.0)
                        .child(
                            button(&p, "AI", false)
                                .key("open-ai")
                                .on_press(|s: &mut AppState| s.show_prompt(false)),
                        )
                        .child(
                            button(&p, "⚙", false)
                                .key("settings")
                                .label("Settings")
                                .on_press(|s: &mut AppState| s.open_settings()),
                        ),
                ),
        )
        .child(
            panel(&p).key("chrome-files").absolute(20.0, 80.0).child(
                row()
                    .padding(3.0)
                    .child(
                        button(&p, "New", false)
                            .key("new")
                            .on_press(|s: &mut AppState| s.new_document()),
                    )
                    .child(
                        button(&p, "Open", false)
                            .key("open")
                            .on_press_tx(|s: &mut AppState, tx| s.open_file(tx)),
                    )
                    .child(
                        button(&p, "Save", false)
                            .key("save")
                            .on_press(|s: &mut AppState| s.save_drawing()),
                    )
                    .child(
                        button(&p, "Save as", false)
                            .key("save-as")
                            .on_press_tx(|s: &mut AppState, tx| s.save_as(tx)),
                    )
                    .child(
                        button(&p, "PNG", false)
                            .key("export")
                            .label("Export PNG")
                            .on_press_tx(|s: &mut AppState, tx| s.export_png(tx)),
                    ),
            ),
        )
        .child(
            panel(&p)
                .key("chrome-navigation")
                .pin(Some(20.0), None, None, Some(20.0))
                .child(
                    row()
                        .padding(4.0)
                        .child(button(&p, "−", false).key("zoom-out").on_press(
                            |s: &mut AppState| {
                                s.zoom_by(1.0 / 1.2);
                            },
                        ))
                        .child(button(
                            &p,
                            format!("{:.0}%", s.store.document.viewport.zoom * 100.0),
                            false,
                        ))
                        .child(button(&p, "+", false).key("zoom-in").on_press(
                            |s: &mut AppState| {
                                s.zoom_by(1.2);
                            },
                        ))
                        .child(
                            button(&p, "↶", false)
                                .key("undo")
                                .label("Undo")
                                .on_press(|s: &mut AppState| s.undo(false)),
                        )
                        .child(
                            button(&p, "↷", false)
                                .key("redo")
                                .label("Redo")
                                .on_press(|s: &mut AppState| s.undo(true)),
                        ),
                ),
        )
        .child(
            panel(&p)
                .key("chrome-assist")
                .pin(None, None, Some(20.0), Some(20.0))
                .child(
                    row()
                        .padding(4.0)
                        .child(
                            button(&p, "Beautify", false)
                                .key("beautify")
                                .on_press(|s: &mut AppState| s.show_prompt(true)),
                        )
                        .child(
                            button(&p, "?", false)
                                .key("help")
                                .label("Keyboard shortcuts")
                                .on_press(|s: &mut AppState| {
                                    if s.modal == Modal::None {
                                        s.modal = Modal::Help
                                    }
                                }),
                        ),
                ),
        );

    if s.store.document.elements.is_empty() && s.modal == Modal::None {
        root = root.child(
            panel(&p)
                .key("empty-hint")
                .absolute((w - 350.0) / 2.0, (h - 70.0) / 2.0)
                .px(18.0)
                .py(14.0)
                .child(small(&p, "Press R to add a box · Ctrl+K to ask AI")),
        );
    }
    if !s.selected.is_empty() && s.modal == Modal::None {
        root = root.child(
            panel(&p)
                .key("selection-inspector")
                .absolute(20.0, 130.0)
                .padding(10.0)
                .gap(5.0)
                .child(small(&p, "FILL"))
                .child(
                    row()
                        .gap(4.0)
                        .child(
                            button(&p, "Violet", false)
                                .on_press(|s: &mut AppState| s.set_fill("#eeebff")),
                        )
                        .child(
                            button(&p, "Blue", false)
                                .on_press(|s: &mut AppState| s.set_fill("#e5f1ff")),
                        )
                        .child(
                            button(&p, "Mint", false)
                                .on_press(|s: &mut AppState| s.set_fill("#e5f6ed")),
                        ),
                )
                .child(
                    button(&p, "Delete", false)
                        .key("delete-selected")
                        .on_press(|s: &mut AppState| s.delete_selected()),
                ),
        );
    }
    let status = if s.active_session.is_some() {
        let frame = ["◴", "◷", "◶", "◵"][s.spinner % 4];
        row()
            .gap(8.0)
            .center_y()
            .child(text(frame).font(type_::TITLE).color(p.accent))
            .child(small(&p, "Working…"))
            .child(
                button(&p, "Cancel", false)
                    .key("cancel-ai")
                    .on_press(|s: &mut AppState| s.cancel_ai()),
            )
    } else {
        let label = if s.file.is_none() && !s.status.contains("Unsaved") {
            format!("{} · Unsaved", s.status)
        } else {
            s.status.clone()
        };
        row().gap(8.0).child(small(&p, label))
    };
    root = root.child(
        panel(&p)
            .pin(None, None, Some(20.0), Some(78.0))
            .px(12.0)
            .py(6.0)
            .key("status")
            .child(status),
    );
    if let Some(error) = &s.error {
        root = root.child(
            panel(&p)
                .key("error-banner")
                .absolute(20.0, 130.0)
                .size(360.0, 90.0)
                .padding(12.0)
                .child(
                    text("Attention")
                        .font(type_::TITLE)
                        .color(rune::color::hex("#ae303c").unwrap()),
                )
                .child(
                    text(error.clone())
                        .w_full()
                        .wrap()
                        .font(type_::LABEL)
                        .color(p.ink),
                ),
        );
    }
    if s.modal != Modal::None {
        root = root.child(modal(s, w, h, &p));
    }
    root
}

fn draw_document(mut root: El, s: &AppState, doc: &Document, w: f32, h: f32, p: &Palette) -> El {
    let v = &s.store.document.viewport;
    for element in &doc.elements {
        let [x, y] = s.world_to_screen(element.x, element.y);
        let width = element.w * v.zoom;
        let height = element.h * v.zoom;
        // Bound arrows can move far outside their original stored bounds.
        if element.kind != "arrow"
            && (x > w + 200.0 || y > h + 200.0 || x + width < -200.0 || y + height < -200.0)
        {
            continue;
        }
        let mut stroke = color(&element.style.stroke, p.accent);
        let fill = color(&element.style.fill, p.wash);
        if p.dark
            && matches!(element.kind.as_str(), "arrow" | "line" | "freehand")
            && stroke.luminance() < 0.1
        {
            stroke = p.accent;
        }
        let label_color = if element.kind == "text" || fill.a < 0.1 {
            p.ink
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
                        .map(|p| s.world_to_screen(p[0], p[1]))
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
        if s.selected.contains(&element.id) && s.preview.is_none() {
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
    }
    root
}

fn modal(s: &AppState, w: f32, h: f32, p: &Palette) -> El {
    let mut shade = el()
        .key("modal-shade")
        .absolute(0.0, 0.0)
        .size(w, h)
        .fill(Color::BLACK.alpha(0.30))
        .on_press(|_: &mut AppState| {});
    let width = 560.0_f32.min(w - 32.0);
    let left = (w - width) / 2.0;
    let height = if s.modal == Modal::Settings {
        440.0
    } else {
        300.0
    };
    let top = (h - height) / 2.0;
    let mut body = panel(p)
        .absolute(left, top)
        .size(width, height)
        .padding(22.0)
        .gap(11.0);
    body = match s.modal {
        Modal::Prompt => {
            let heading = if s.cleanup {
                "Correct and beautify"
            } else {
                "Ask OpenDraw"
            };
            let scope = if s.cleanup && !s.selected.is_empty() {
                format!("Selection · {} object(s)", s.selected.len())
            } else if s.cleanup {
                "Whole canvas".into()
            } else {
                "Generate near cursor".into()
            };
            body.child(small(p, "OPENDRAW  /  AI"))
                .child(title(p, heading))
                .child(small(p, scope))
                .child(
                    text_input(&s.prompt, type_::BODY)
                        .key("prompt-input")
                        .label("AI prompt")
                        .on_edit(|s: &mut AppState| &mut s.prompt)
                        .on_submit(|s: &mut AppState, tx| s.submit_prompt(tx))
                        .placeholder(
                            "Describe a diagram, architecture, or UI wireframe…",
                            p.muted,
                        )
                        .caret(p.accent, p.wash)
                        .color(p.ink)
                        .w_full()
                        .h(84.0)
                        .padding(10.0)
                        .radius(8.0)
                        .fill(p.wash),
                )
                .child(
                    row()
                        .gap(8.0)
                        .child(button(p, "Cancel", false).key("prompt-cancel").on_press(
                            |s: &mut AppState| {
                                s.modal = Modal::None;
                                s.prompt.focused = false;
                            },
                        ))
                        .child(
                            button(p, "Run  ↵", true)
                                .key("prompt-run")
                                .on_press_tx(|s: &mut AppState, tx| s.submit_prompt(tx)),
                        ),
                )
        }
        Modal::Text => body
            .child(small(p, "TEXT"))
            .child(title(p, "Add a label"))
            .child(
                text_input(&s.edit, type_::BODY)
                    .key("text-input")
                    .label("Text")
                    .on_edit(|s: &mut AppState| &mut s.edit)
                    .on_submit(|s: &mut AppState, _| s.finish_text(false))
                    .placeholder("Type your text…", p.muted)
                    .caret(p.accent, p.wash)
                    .color(p.ink)
                    .w_full()
                    .h(70.0)
                    .padding(10.0)
                    .radius(8.0)
                    .fill(p.wash),
            )
            .child(
                row()
                    .gap(8.0)
                    .child(
                        button(p, "Cancel", false).on_press(|s: &mut AppState| s.finish_text(true)),
                    )
                    .child(
                        button(p, "Add text", true)
                            .on_press(|s: &mut AppState| s.finish_text(false)),
                    ),
            ),
        Modal::Picker => body
            .child(small(p, "UI PRIMITIVES"))
            .child(title(p, "Add a component"))
            .child(small(p, "Placed under your pointer"))
            .child(
                row()
                    .gap(8.0)
                    .child(button(p, "Button  B", false).key("ui-button").on_press(
                        |s: &mut AppState| {
                            s.modal = Modal::None;
                            s.insert("ui_button");
                        },
                    ))
                    .child(button(p, "Input  I", false).key("ui-input").on_press(
                        |s: &mut AppState| {
                            s.modal = Modal::None;
                            s.insert("ui_input");
                        },
                    ))
                    .child(button(p, "Card  K", false).key("ui-card").on_press(
                        |s: &mut AppState| {
                            s.modal = Modal::None;
                            s.insert("ui_card");
                        },
                    ))
                    .child(button(p, "Navbar  N", false).key("ui-navbar").on_press(
                        |s: &mut AppState| {
                            s.modal = Modal::None;
                            s.insert("ui_navbar");
                        },
                    )),
            )
            .child(
                button(p, "Modal", false)
                    .key("ui-modal")
                    .on_press(|s: &mut AppState| {
                        s.modal = Modal::None;
                        s.insert("ui_modal");
                    }),
            ),
        Modal::Settings => {
            body.child(small(p, "SETTINGS"))
                .child(title(p, "OpenCode connection"))
                .child(small(
                    p,
                    "Model · blank = server default · provider/model#variant",
                ))
                .child(
                    text_input(&s.settings_model, type_::BODY)
                        .key("settings-model")
                        .label("Model")
                        .single_line()
                        .on_edit(|s: &mut AppState| &mut s.settings_model)
                        .caret(p.accent, p.wash)
                        .color(p.ink)
                        .w_full()
                        .h(36.0)
                        .padding(8.0)
                        .radius(6.0)
                        .fill(p.wash),
                )
                .child(small(
                    p,
                    "Server URL  ·  leave blank to use the existing service",
                ))
                .child(
                    text_input(&s.settings_server, type_::BODY)
                        .key("settings-server")
                        .label("Server URL")
                        .single_line()
                        .on_edit(|s: &mut AppState| &mut s.settings_server)
                        .caret(p.accent, p.wash)
                        .color(p.ink)
                        .w_full()
                        .h(36.0)
                        .padding(8.0)
                        .radius(6.0)
                        .fill(p.wash),
                )
                .child(small(p, &s.model_message))
                .child(
                    row()
                        .gap(4.0)
                        .child(button(p, "Default", false).on_press(|s: &mut AppState| {
                            s.settings_model = rune::TextEdit::new("")
                        }))
                        .child(
                            button(p, "Refresh", false)
                                .on_press(|s: &mut AppState| s.refresh_models()),
                        )
                        .child(button(p, "−10", false).on_press(|s: &mut AppState| {
                            s.model_index = s.model_index.saturating_sub(10)
                        }))
                        .child(button(p, "‹", false).on_press(|s: &mut AppState| {
                            s.model_index = s.model_index.saturating_sub(1)
                        }))
                        .child(button(p, "›", false).on_press(|s: &mut AppState| {
                            if s.model_index + 1 < s.models.len() {
                                s.model_index += 1;
                            }
                        }))
                        .child(button(p, "+10", false).on_press(|s: &mut AppState| {
                            if !s.models.is_empty() {
                                s.model_index = (s.model_index + 10).min(s.models.len() - 1);
                            }
                        })),
                )
                .child(small(
                    p,
                    s.models
                        .get(s.model_index)
                        .map(|m| {
                            format!(
                                "{} / {} · {} · {}",
                                s.model_index + 1,
                                s.models.len(),
                                m.name,
                                m.id
                            )
                        })
                        .unwrap_or_else(|| "No tool-capable models loaded".into()),
                ))
                .child(
                    row()
                        .gap(8.0)
                        .child(
                            button(p, "Select model", false)
                                .on_press(|s: &mut AppState| s.choose_model()),
                        )
                        .child(
                            button(p, "Next variant", false)
                                .on_press(|s: &mut AppState| s.next_variant()),
                        ),
                )
                .child(
                    row()
                        .gap(8.0)
                        .child(
                            button(p, "Cancel", false)
                                .on_press(|s: &mut AppState| s.modal = Modal::None),
                        )
                        .child(
                            button(p, "Save settings", true)
                                .key("settings-save")
                                .on_press(|s: &mut AppState| s.apply_settings()),
                        ),
                )
        }
        Modal::Help => body
            .child(small(p, "SHORTCUTS"))
            .child(title(p, "Draw without breaking flow"))
            .child(small(
                p,
                "R  Rectangle      O  Ellipse       D / P  Pen       A  Arrow",
            ))
            .child(small(
                p,
                "T  Text                 U  UI primitive                 V  Select",
            ))
            .child(small(
                p,
                "Ctrl+K  Generate              Ctrl+Enter / Shift+C  Beautify",
            ))
            .child(small(
                p,
                "Ctrl+Z  Undo                     Ctrl+Shift+Z  Redo",
            ))
            .child(small(
                p,
                "Ctrl+N  New          Ctrl+O  Open          Ctrl+S  Save",
            ))
            .child(small(p, "Ctrl+Shift+S  Save as"))
            .child(button(p, "Close", true).on_press(|s: &mut AppState| s.modal = Modal::None)),
        Modal::ConfirmDiscard => {
            let mut body = body
                .child(small(p, "UNSAVED DRAWING"))
                .child(title(p, "Save your drawing first?"))
                .child(small(
                    p,
                    "Your unsaved drawing will be lost if you continue without saving.",
                ));
            if let Some(error) = &s.error {
                body = body.child(text(error.clone()).wrap().font(type_::LABEL).color(p.ink));
            }
            body.child(
                row()
                    .gap(8.0)
                    .child(
                        button(p, "Cancel", false)
                            .key("discard-cancel")
                            .on_press(|s: &mut AppState| s.cancel_document_action()),
                    )
                    .child(
                        button(p, "Discard", false)
                            .key("discard-confirm")
                            .on_press(|s: &mut AppState| s.confirm_document_action(false)),
                    )
                    .child(
                        button(p, "Save & continue", true)
                            .key("discard-save")
                            .on_press(|s: &mut AppState| s.confirm_document_action(true)),
                    ),
            )
        }
        Modal::None => body,
    };
    shade = shade.child(body);
    shade
}
