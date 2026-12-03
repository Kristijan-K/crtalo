//! Toolbar, file, navigation and status panels.
use super::{Palette, button, panel, small};
use crate::app::{AppState, Modal, Mode};
use rune::tok::type_;
use rune::{El, row, text};

pub(super) fn chrome(mut root: El, s: &AppState, w: f32, h: f32, p: &Palette) -> El {
    let toolbar_width = 545.0_f32.min((w - 250.0).max(360.0));
    let toolbar_x = ((w - toolbar_width) / 2.0).max(155.0);
    let tools = row()
        .gap(1.0)
        .padding(5.0)
        .child(
            button(p, "↖  Select", s.mode == Mode::Select)
                .key("tool-select")
                .on_press(|s: &mut AppState| {
                    if s.modal == Modal::None {
                        s.mode = Mode::Select
                    }
                }),
        )
        .child(
            button(p, "□  Box", false)
                .key("tool-rect")
                .on_press(|s: &mut AppState| s.insert("rect")),
        )
        .child(
            button(p, "○  Ellipse", false)
                .key("tool-ellipse")
                .on_press(|s: &mut AppState| s.insert("ellipse")),
        )
        .child(
            button(p, "↗  Arrow", s.mode == Mode::Arrow)
                .key("tool-arrow")
                .on_press(|s: &mut AppState| {
                    if s.modal == Modal::None {
                        s.mode = Mode::Arrow
                    }
                }),
        )
        .child(
            button(p, "Pen", s.mode == Mode::Pen)
                .key("tool-pen")
                .on_press(|s: &mut AppState| {
                    if s.modal == Modal::None {
                        s.mode = Mode::Pen
                    }
                }),
        )
        .child(
            button(p, "T  Text", false)
                .key("tool-text")
                .on_press(|s: &mut AppState| s.open_text()),
        )
        .child(
            button(p, "UI", false)
                .key("tool-ui")
                .on_press(|s: &mut AppState| {
                    if s.modal == Modal::None {
                        s.modal = Modal::Picker
                    }
                }),
        );
    root = root
        .child(
            panel(p)
                .key("chrome-brand")
                .absolute(20.0, 20.0)
                .px(14.0)
                .py(8.0)
                .child(text("OpenDraw").font(type_::TITLE).color(p.ink))
                .child(small(p, s.store.document.meta.title.clone())),
        )
        .child(
            panel(p)
                .key("chrome-toolbar")
                .absolute(toolbar_x, 22.0)
                .child(tools),
        )
        .child(
            panel(p)
                .key("chrome-settings")
                .pin(None, Some(21.0), Some(20.0), None)
                .child(
                    row()
                        .padding(4.0)
                        .child(
                            button(p, "AI", false)
                                .key("open-ai")
                                .on_press(|s: &mut AppState| s.show_prompt(false)),
                        )
                        .child(
                            button(p, "⚙", false)
                                .key("settings")
                                .label("Settings")
                                .on_press(|s: &mut AppState| s.open_settings()),
                        ),
                ),
        )
        .child(
            panel(p).key("chrome-files").absolute(20.0, 80.0).child(
                row()
                    .padding(3.0)
                    .child(
                        button(p, "New", false)
                            .key("new")
                            .on_press(|s: &mut AppState| s.new_document()),
                    )
                    .child(
                        button(p, "Open", false)
                            .key("open")
                            .on_press_tx(|s: &mut AppState, tx| s.open_file(tx)),
                    )
                    .child(
                        button(p, "Save", false)
                            .key("save")
                            .on_press(|s: &mut AppState| s.save_drawing()),
                    )
                    .child(
                        button(p, "Save as", false)
                            .key("save-as")
                            .on_press_tx(|s: &mut AppState, tx| s.save_as(tx)),
                    )
                    .child(
                        button(p, "PNG", false)
                            .key("export")
                            .label("Export PNG")
                            .on_press_tx(|s: &mut AppState, tx| s.export_png(tx)),
                    ),
            ),
        )
        .child(
            panel(p)
                .key("chrome-navigation")
                .pin(Some(20.0), None, None, Some(20.0))
                .child(
                    row()
                        .padding(4.0)
                        .child(button(p, "−", false).key("zoom-out").on_press(
                            |s: &mut AppState| {
                                s.zoom_by(1.0 / 1.2);
                            },
                        ))
                        .child(button(
                            p,
                            format!("{:.0}%", s.store.document.viewport.zoom * 100.0),
                            false,
                        ))
                        .child(
                            button(p, "+", false)
                                .key("zoom-in")
                                .on_press(|s: &mut AppState| {
                                    s.zoom_by(1.2);
                                }),
                        )
                        .child(
                            button(p, "↶", false)
                                .key("undo")
                                .label("Undo")
                                .on_press(|s: &mut AppState| s.undo(false)),
                        )
                        .child(
                            button(p, "↷", false)
                                .key("redo")
                                .label("Redo")
                                .on_press(|s: &mut AppState| s.undo(true)),
                        ),
                ),
        )
        .child(
            panel(p)
                .key("chrome-assist")
                .pin(None, None, Some(20.0), Some(20.0))
                .child(
                    row()
                        .padding(4.0)
                        .child(
                            button(p, "Beautify", false)
                                .key("beautify")
                                .on_press(|s: &mut AppState| s.show_prompt(true)),
                        )
                        .child(
                            button(p, "?", false)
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
            panel(p)
                .key("empty-hint")
                .absolute((w - 350.0) / 2.0, (h - 70.0) / 2.0)
                .px(18.0)
                .py(14.0)
                .child(small(p, "Press R to add a box · Ctrl+K to ask AI")),
        );
    }
    root
}

pub(super) fn status(mut root: El, s: &AppState, p: &Palette) -> El {
    let status = if s.active_session.is_some() {
        let frame = ["◴", "◷", "◶", "◵"][s.spinner % 4];
        row()
            .gap(8.0)
            .center_y()
            .child(text(frame).font(type_::TITLE).color(p.accent))
            .child(small(p, "Working…"))
            .child(
                button(p, "Cancel", false)
                    .key("cancel-ai")
                    .on_press(|s: &mut AppState| s.cancel_ai()),
            )
    } else {
        let label = if s.file.is_none() && !s.status.contains("Unsaved") {
            format!("{} · Unsaved", s.status)
        } else {
            s.status.clone()
        };
        row().gap(8.0).child(small(p, label))
    };
    root = root.child(
        panel(p)
            .pin(None, None, Some(20.0), Some(78.0))
            .px(12.0)
            .py(6.0)
            .key("status")
            .child(status),
    );
    if let Some(error) = &s.error {
        root = root.child(
            panel(p)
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
    root
}
