//! Brand, file menu trigger, navigation and status panels. The icon toolbar itself lives in
//! `toolbar.rs`.
use super::toolbar;
use super::{Palette, chrome_button, chrome_button_live, panel, small};
use crate::app::{AppState, Command, Popover};
use crate::shortcut_text::shortcut_label;
use rune::{El, row, text};

pub(super) fn chrome(
    mut root: El,
    s: &AppState,
    w: f32,
    h: f32,
    minimap_shown: bool,
    p: &Palette,
) -> El {
    let toolbar = toolbar::placement(w);
    // The AI button shows how many jobs are working, so the count is visible at a glance, and
    // it lights up while any of them is running.
    let working = s.room_working_jobs();
    let blocking = s.inspect.report.as_ref().map_or(0, |r| {
        r.count(crate::canvas_api::inspect::Severity::Blocking)
    });
    let inspect_label = if blocking > 0 {
        format!("Inspect {blocking}")
    } else {
        "Inspect".to_owned()
    };
    let ai_label = match working {
        0 => "AI".to_owned(),
        n => format!("AI · {n}"),
    };
    let share_label = if s.is_collab_active() {
        format!("Live · {}", s.collab.peer_count())
    } else if let Some(link) = s.expiring_link() {
        format!(
            "{} · Renew",
            link.expiry_text(crate::app::share_links::now_ms())
        )
    } else {
        "Share".to_owned()
    };
    let brand_subtitle = if s.is_collab_active() {
        format!("{} · Live", s.store.document.meta.title)
    } else {
        s.store.document.meta.title.clone()
    };
    root = root
        .child(
            panel(p)
                .key("chrome-brand")
                .absolute(20.0, 20.0)
                .max_w(p.sp(166.0).max(132.0))
                .px(p.sp(12.0).max(8.0))
                .py(p.sp(8.0).max(5.0))
                .gap(p.sp(4.0).max(2.0))
                .child(
                    row()
                        .gap(p.sp(6.0).max(4.0))
                        .items_center()
                        .child(text("Crtalo").font(p.font_title()).color(p.ink))
                        .child(
                            // Opens the compact file menu beneath the title, in place of a
                            // second toolbar row (New, Open, Save, Save as, Export).
                            row()
                                .key("file-menu-trigger")
                                .px(p.sp(6.0).max(4.0))
                                .py(p.sp(2.0).max(2.0))
                                .radius(p.sp(5.0).max(4.0))
                                .fill(if s.popover == Some(Popover::FileMenu) {
                                    p.wash
                                } else {
                                    rune::Color::TRANSPARENT
                                })
                                .role("button")
                                .label("File menu")
                                .focusable(true)
                                .help(shortcut_label(
                                    "File (Alt+F) — New, Open, Save, Save as, Export",
                                ))
                                .child(text("File ▾").font(p.font_label()).color(p.muted))
                                .on_press(|s: &mut AppState| {
                                    if s.popover == Some(Popover::FileMenu) {
                                        s.popover = None;
                                    } else {
                                        s.open_file_menu();
                                    }
                                }),
                        ),
                )
                .child(
                    text(brand_subtitle)
                        .font(p.font_label())
                        .color(p.muted)
                        .truncate()
                        .w_full(),
                ),
        )
        .child(
            panel(p)
                .key("chrome-toolbar")
                .absolute(toolbar.x, toolbar.y)
                .child(toolbar::toolbar(s, w, p)),
        )
        .child(
            // Single top-right pill combining AI, Help and Settings so the bottom-right
            // corner stays clear for the minimap. Compact horizontal padding keeps the wide
            // toolbar fitting at 1200 pt without overlap.
            panel(p)
                .key("chrome-settings")
                .pin(None, Some(21.0), Some(20.0), None)
                .child(
                    row()
                        .padding(p.sp(4.0).max(2.0))
                        .items_center()
                        .child(
                            chrome_button(p, &ai_label, working > 0)
                                .px(p.sp(5.0).max(4.0))
                                .key("open-ai")
                                .label("Ask AI")
                                .help(shortcut_label(
                                    "Ask AI (Ctrl+K) — draw, diagram, annotate or tidy; select or mark a region to limit where",
                                ))
                                .on_press(|s: &mut AppState| s.show_prompt()),
                        )
                        .child(
                            chrome_button(p, &share_label, s.is_collab_active())
                                .px(p.sp(5.0).max(4.0))
                                .key("share-toggle")
                                .label("Live Share")
                                .help(if s.is_collab_active() {
                                    "Live Share session — manage peers, access, and link"
                                } else {
                                    "Share drawing live over P2P and copy join link"
                                })
                                .on_press_tx(|s: &mut AppState, tx| {
                                    if s.popover == Some(Popover::Share) {
                                        s.popover = None;
                                    } else {
                                        s.start_share(tx);
                                    }
                                }),
                        )
                        // Scripts entry point: hidden while SHOW_AUTOMATION_UI is false
                        // (scripts stay an agent surface, with no editor entry point).
                        .child(if crate::app::automation::SHOW_AUTOMATION_UI {
                            chrome_button(p, "Scripts", s.automation.open)
                                .px(p.sp(7.0).max(5.0))
                                .key("open-automation")
                                .label("Automation panel")
                                .help(shortcut_label(
                                    "Automation (Ctrl+Alt+A) — scripts & recipes with a canvas preview",
                                ))
                                .on_press(|s: &mut AppState| s.toggle_automation_panel())
                        } else {
                            rune::el()
                        })
                        .child(
                            rune::el()
                                .w(1.0)
                                .h(p.sp(18.0).max(14.0))
                                .mx(p.sp(2.0).max(1.0))
                                .fill(p.border),
                        )
                        .child(
                            // The quality inspector lives here, not in the bottom-left pill:
                            // that pill's width is reserved by the replay bar's layout.
                            chrome_button(p, &inspect_label, s.inspect.open)
                                .px(p.sp(5.0).max(4.0))
                                .key("inspect-toggle")
                                .label("Quality inspector")
                                .help(shortcut_label(
                                    "Quality inspector (Alt+I) \u{2014} findings by severity, with fixes",
                                ))
                                .on_press(|s: &mut AppState| s.toggle_inspect_panel()),
                        )
                        .child(
                            chrome_button(p, "?", false)
                                .px(p.sp(5.0).max(4.0))
                                .key("help")
                                .label("Keyboard shortcuts")
                                .help("Shortcuts, Tutorial library & Guided tour")
                                .on_press(|s: &mut AppState| {
                                    if s.modal == crate::app::Modal::None {
                                        s.modal = crate::app::Modal::Help
                                    }
                                }),
                        )
                        .child(
                            chrome_button(p, "⚙", false)
                                .px(p.sp(5.0).max(4.0))
                                .key("settings")
                                .label("Settings")
                                .help(shortcut_label(
                                    "Settings (Ctrl+,) — theme, AI model & agent connections",
                                ))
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
                        .padding(p.sp(4.0).max(2.0))
                        .items_center()
                        .child(
                            chrome_button(p, "−", false)
                                .key("zoom-out")
                                .label("Drawing zoom out")
                                .help(shortcut_label("Drawing zoom out (Ctrl+-)"))
                                .on_press_tx(|s: &mut AppState, tx| {
                                    s.run(Command::ZoomBy(1.0 / 1.2), tx)
                                }),
                        )
                        .child(
                            // A live readout of the drawing zoom (1 world unit per logical
                            // point at 100%), independent of Settings type and OS display
                            // scaling: a pan or zoom repaints it without a view run.
                            chrome_button_live(p, "1000%", s.camera.zoom_label(), false)
                                .key("zoom-level")
                                .label("Drawing zoom, click for 100%")
                                .help(shortcut_label(
                                    "Drawing zoom — click to reset to 100% (Ctrl+0)",
                                ))
                                .on_press_tx(|s: &mut AppState, tx| {
                                    s.run(Command::ZoomTo(1.0), tx)
                                }),
                        )
                        .child(
                            chrome_button(p, "+", false)
                                .key("zoom-in")
                                .label("Drawing zoom in")
                                .help(shortcut_label("Drawing zoom in (Ctrl+=)"))
                                .on_press_tx(|s: &mut AppState, tx| {
                                    s.run(Command::ZoomBy(1.2), tx)
                                }),
                        )
                        .child(nav_divider(p))
                        .child(
                            chrome_button(p, "Fit", false)
                                .key("fit")
                                .help(shortcut_label(
                                    "Fit content (Shift+1) or selection (Shift+2)",
                                ))
                                .on_press_tx(|s: &mut AppState, tx| {
                                    s.run(
                                        Command::Fit {
                                            selection: !s.selected.is_empty(),
                                        },
                                        tx,
                                    )
                                }),
                        )
                        .child(nav_divider(p))
                        .child(
                            chrome_button(p, "↶", false)
                                .key("undo")
                                .label("Undo")
                                .help(shortcut_label("Undo (Ctrl+Z)"))
                                .on_press_tx(|s: &mut AppState, tx| s.run(Command::Undo, tx)),
                        )
                        .child(
                            chrome_button(p, "↷", false)
                                .key("redo")
                                .label("Redo")
                                .help(shortcut_label("Redo (Ctrl+Shift+Z)"))
                                .on_press_tx(|s: &mut AppState, tx| s.run(Command::Redo, tx)),
                        )
                        .child(nav_divider(p))
                        .child(
                            chrome_button(p, "Layers", s.layers_panel)
                                .key("layers-toggle")
                                .help(shortcut_label("Layers (Shift+L)"))
                                .on_press(|s: &mut AppState| s.layers_panel = !s.layers_panel),
                        )
                        .child(
                            chrome_button(p, "Map", minimap_shown)
                                .key("minimap-toggle")
                                .help(shortcut_label("Minimap (Alt+M)"))
                                .on_press_tx(|s: &mut AppState, tx| {
                                    s.run(Command::ToggleMinimap, tx)
                                }),
                        ),
                ),
        );

    // The restart offer floats under the settings cluster, so it never covers the toolbar.
    if s.updates.restart_needed() {
        root = root.child(
            panel(p)
                .key("restart-to-update-panel")
                .pin(None, Some(72.0), Some(21.0), None)
                .padding(p.sp(4.0).max(2.0))
                .child(
                    chrome_button(p, "Update installed · Restart", true)
                        .key("restart-to-update")
                        .help("An update is installed. Restart Crtalo to use it; an unsaved drawing is saved first.")
                        .on_press_tx(|s: &mut AppState, tx: &mut rune::Tx| s.restart_for_update(tx)),
                ),
        );
    } else if let Some(version) = s.updates.offer.clone() {
        // A newer version the launch check found while the window was busy. It waits behind the restart pill.
        root = root.child(
            panel(p)
                .key("update-offer-panel")
                .pin(None, Some(72.0), Some(21.0), None)
                .padding(p.sp(4.0).max(2.0))
                .child(
                    chrome_button(p, format!("Update {version} available"), true)
                        .key("update-offer")
                        .help("A newer Crtalo is ready. Open Updates to read what changed and install it.")
                        .on_press(|s: &mut AppState| s.open_offer()),
                ),
        );
    }

    if s.quick_start_visible() {
        root = root.child(super::quick_start::card(s, w, h, p));
    } else if s.store.document.elements.is_empty()
        && s.modal == crate::app::Modal::None
        && s.guide.tour.is_none()
    {
        root = root.child(
            panel(p)
                .key("empty-hint")
                .absolute(
                    (w - p.sp(350.0).max(240.0)) / 2.0,
                    (h - p.sp(70.0).max(50.0)) / 2.0,
                )
                .px(p.sp(18.0).max(12.0))
                .py(p.sp(14.0).max(10.0))
                .child(small(
                    p,
                    &*shortcut_label("Press R to add a box · Ctrl+K to ask AI"),
                )),
        );
    }
    root
}

fn nav_divider(p: &Palette) -> El {
    rune::el()
        .w(1.0)
        .h(p.sp(18.0).max(14.0))
        .mx(p.sp(3.0).max(2.0))
        .fill(p.border)
}

pub(super) fn status(mut root: El, s: &AppState, w: f32, minimap_shown: bool, p: &Palette) -> El {
    let right = if minimap_shown { 236.0 } else { 20.0 };
    let nav_reserve = (390.0 * p.scale).round().max(310.0);
    let max_w = (w - right - nav_reserve).max(100.0);
    let gap = p.sp(8.0).max(4.0);
    let status = if s.room_working_jobs() > 0 {
        let frame = ["◴", "◷", "◶", "◵"][s.spinner % 4];
        let local_working = s.working_jobs();
        let working = s.room_working_jobs();
        let words = if working == 1 {
            "1 AI job working".to_owned()
        } else {
            format!("{working} AI jobs working")
        };
        let mut row_el = row()
            .gap(gap)
            .center_y()
            .child(text(frame).font(p.font_title()).color(p.accent))
            .child(small(p, &words).truncate().shrink());
        if local_working > 0 {
            row_el = row_el.child(
                chrome_button(p, "Cancel", false)
                    .key("cancel-ai")
                    .help(shortcut_label(if local_working == 1 {
                        "Cancel AI job (Shift+Esc)"
                    } else {
                        "Cancel all AI jobs (Shift+Esc stops the newest)"
                    }))
                    .on_press(|s: &mut AppState| s.cancel_ai()),
            );
        }
        row_el
    } else {
        let label = if s.is_collab_guest() && s.collab.disconnected_reason.is_none() {
            format!("Live · {}", s.collab.transport.label())
        } else if s.collab.is_ended() {
            crate::app::collab::SESSION_ENDED_REFUSAL.to_owned()
        } else if s.file.is_none() && !s.status.contains("Unsaved") {
            format!("{} · Unsaved", s.status)
        } else {
            s.status.clone()
        };
        let mut line = row()
            .gap(gap)
            .center_y()
            .child(small(p, label).truncate().shrink());
        if !s.is_collab_active() && s.collab.disconnected_reason.is_some() {
            // Reconnect would replace an ended window's drawing with the room's, so it is offered
            // only for a session that is not ended.
            if !s.collab.is_ended() {
                line = line.child(
                    chrome_button(p, "Reconnect", false)
                        .key("collab-reconnect")
                        .on_press(|s: &mut AppState| s.reconnect_collab()),
                );
            }
            line = line.child(
                chrome_button(p, "Save copy…", false)
                    .key("collab-save-copy")
                    .on_press_tx(|s: &mut AppState, tx| s.save_collab_copy(tx)),
            );
        }
        if !s.changes.is_empty() {
            let toggle = if s.changes.shown {
                "Hide changes"
            } else {
                "Show changes"
            };
            line = line.child(
                chrome_button(p, toggle, s.changes.shown)
                    .key("toggle-changes")
                    .help(shortcut_label("Highlight AI changes (Alt+D)"))
                    .on_press(|s: &mut AppState| s.toggle_changes()),
            );
        }
        line
    };
    root = root.child(
        panel(p)
            .pin(None, None, Some(right), Some(20.0))
            .max_w(max_w)
            .px(p.sp(12.0).max(8.0))
            .py(p.sp(6.0).max(4.0))
            .key("status")
            .child(status),
    );
    if let Some(error) = &s.error {
        root = root.child(
            panel(p)
                .key("error-banner")
                .absolute(20.0, 130.0)
                .size(
                    p.sp(360.0).max(260.0).min((w - 40.0).max(200.0)),
                    p.sp(90.0).max(72.0),
                )
                .padding(p.sp(12.0).max(8.0))
                .child(
                    text("Attention")
                        .font(p.font_title())
                        .color(rune::color::hex("#ae303c").unwrap()),
                )
                .child(
                    text(error.clone())
                        .w_full()
                        .wrap()
                        .font(p.font_label())
                        .color(p.ink),
                ),
        );
    }
    root
}
