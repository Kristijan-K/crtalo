//! Brand, file menu trigger, navigation and status panels. The icon toolbar itself lives in
//! `toolbar.rs`.
use super::toolbar;
use super::{Palette, button, panel, small};
use crate::app::{AppState, Command, Popover};
use rune::tok::type_;
use rune::{El, row, text};

pub(super) fn chrome(mut root: El, s: &AppState, w: f32, h: f32, p: &Palette) -> El {
    let (toolbar_x, _, _) = toolbar::placement(w);
    root = root
        .child(
            panel(p)
                .key("chrome-brand")
                .absolute(20.0, 20.0)
                .px(14.0)
                .py(8.0)
                .gap(4.0)
                .child(
                    row()
                        .gap(6.0)
                        .items_center()
                        .child(text("OpenDraw").font(type_::TITLE).color(p.ink))
                        .child(
                            // Opens the compact file menu beneath the title, in place of a
                            // second toolbar row (New, Open, Save, Save as, Export).
                            row()
                                .key("file-menu-trigger")
                                .px(6.0)
                                .py(2.0)
                                .radius(5.0)
                                .fill(if s.popover == Some(Popover::FileMenu) {
                                    p.wash
                                } else {
                                    rune::Color::TRANSPARENT
                                })
                                .role("button")
                                .label("File menu")
                                .focusable(true)
                                .help("File — New, Open, Save, Save as, Export")
                                .child(text("File ▾").font(type_::LABEL).color(p.muted))
                                .on_press(|s: &mut AppState| {
                                    s.popover = if s.popover == Some(Popover::FileMenu) {
                                        None
                                    } else {
                                        Some(Popover::FileMenu)
                                    };
                                }),
                        ),
                )
                .child(small(p, s.store.document.meta.title.clone()))
                .child(
                    row()
                        .key("diagram-menu-trigger")
                        .px(6.0)
                        .py(2.0)
                        .radius(5.0)
                        .fill(if s.popover == Some(Popover::DiagramMenu) {
                            p.wash
                        } else {
                            rune::Color::TRANSPARENT
                        })
                        .role("button")
                        .label("Insert diagram")
                        .focusable(true)
                        .help("Insert diagram — swimlanes, database, ERD table")
                        .child(text("Insert ▾").font(type_::LABEL).color(p.muted))
                        .on_press(|s: &mut AppState| {
                            s.popover = if s.popover == Some(Popover::DiagramMenu) {
                                None
                            } else {
                                Some(Popover::DiagramMenu)
                            };
                        }),
                ),
        )
        .child(
            panel(p)
                .key("chrome-toolbar")
                .absolute(toolbar_x, 22.0)
                .child(toolbar::toolbar(s, w, p)),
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
            panel(p)
                .key("chrome-navigation")
                .pin(Some(20.0), None, None, Some(20.0))
                .child(
                    row()
                        .padding(4.0)
                        .child(button(p, "−", false).key("zoom-out").on_press_tx(
                            |s: &mut AppState, tx| s.run(Command::ZoomBy(1.0 / 1.2), tx),
                        ))
                        .child(
                            button(
                                p,
                                format!("{:.0}%", s.store.document.viewport.zoom * 100.0),
                                false,
                            )
                            .key("zoom-level")
                            .label("Zoom level, click for 100%")
                            .help("Click to reset the zoom to 100%")
                            .on_press_tx(|s: &mut AppState, tx| s.run(Command::ZoomTo(1.0), tx)),
                        )
                        .child(
                            button(p, "+", false).key("zoom-in").on_press_tx(
                                |s: &mut AppState, tx| s.run(Command::ZoomBy(1.2), tx),
                            ),
                        )
                        .child(nav_divider(p))
                        .child(button(p, "Fit", false).key("fit").on_press_tx(
                            |s: &mut AppState, tx| {
                                s.run(
                                    Command::Fit {
                                        selection: !s.selected.is_empty(),
                                    },
                                    tx,
                                )
                            },
                        ))
                        .child(nav_divider(p))
                        .child(
                            button(p, "↶", false)
                                .key("undo")
                                .label("Undo")
                                .on_press_tx(|s: &mut AppState, tx| s.run(Command::Undo, tx)),
                        )
                        .child(
                            button(p, "↷", false)
                                .key("redo")
                                .label("Redo")
                                .on_press_tx(|s: &mut AppState, tx| s.run(Command::Redo, tx)),
                        )
                        .child(nav_divider(p))
                        .child(
                            button(p, "Layers", s.layers_panel)
                                .key("layers-toggle")
                                .on_press(|s: &mut AppState| s.layers_panel = !s.layers_panel),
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
                                    if s.modal == crate::app::Modal::None {
                                        s.modal = crate::app::Modal::Help
                                    }
                                }),
                        ),
                ),
        );

    if s.store.document.elements.is_empty() && s.modal == crate::app::Modal::None {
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

fn nav_divider(p: &Palette) -> El {
    rune::el().w(1.0).h(18.0).mx(3.0).fill(p.border)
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
        let mut line = row().gap(8.0).center_y().child(small(p, label));
        if !s.changes.is_empty() {
            let toggle = if s.changes.shown {
                "Hide changes"
            } else {
                "Show changes"
            };
            line = line.child(
                button(p, toggle, s.changes.shown)
                    .key("toggle-changes")
                    .on_press(|s: &mut AppState| s.toggle_changes()),
            );
        }
        line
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
