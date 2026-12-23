//! Visuals and modals for clickable element links:
//! - Corner link badges on canvas elements (web URL vs local file editor glyph)
//! - Hover tooltip showing actual domain or file path:line
//! - Floating selection pill (`[Open] [Edit] [Copy] [×]`)
//! - `Modal::LinkEditor` (Web URL / Local file tabs + Browse…)
//! - `Modal::ConfirmOpenLink` (trust gate for external/executable files & http:// URLs)

use super::{Palette, button, centred, muted_wrap, panel, single_line_input, small, title};
use crate::app::AppState;
use crate::app::links::LinkEditorTab;
use crate::links;
use crate::scene::{LinkTarget, Viewport};
use rune::{Color, Cursor, El, Tx, col, el, row, text};

const BADGE_SIZE: f32 = 20.0;
const BADGE_INSET: f32 = 4.0;
const BADGE_MIN_ZOOM: f32 = 0.25;

fn scrim_color(p: &Palette) -> Color {
    Color::BLACK.alpha(if p.dark { 0.55 } else { 0.35 })
}

/// Corner badges for all visible elements with an effective link, laid out in
/// `canvas-overlays` at `vp` (the overlay viewport) so live panning moves them
/// with the canvas. Also records overlay-space hit rects in `s.link_ui.badge_rects`.
pub(super) fn badges(s: &AppState, vp: &Viewport, w: f32, h: f32, p: &Palette) -> Option<El> {
    if s.canvas_only
        || s.modal != crate::app::Modal::None
        || s.is_moving_or_panning()
        || s.presenting()
    {
        s.link_ui.badge_rects.borrow_mut().clear();
        s.link_ui.badges_shown.set(false);
        return None;
    }

    let index = crate::geometry::Index::new(&s.store.document);
    let mut rects = Vec::new();
    let mut layer = el()
        .key("element-link-badges")
        .absolute(0.0, 0.0)
        .size(w, h);
    let mut any = false;

    for e in &s.store.document.elements {
        if e.hidden {
            continue;
        }
        let Some(link) = links::effective_link(e) else {
            continue;
        };
        let is_selected = s.selected.contains(&e.id);
        let is_hovered = s.link_ui.hovered_badge.as_deref() == Some(e.id.as_str())
            || s.link_ui.ctrl_hovered_link.as_deref() == Some(e.id.as_str());
        if vp.zoom < BADGE_MIN_ZOOM && !is_selected && !is_hovered {
            continue;
        }

        let b = crate::geometry::bounds(&index, e);
        let sx1 = b[2] * vp.zoom + vp.pan_x;
        let sy0 = b[1] * vp.zoom + vp.pan_y;
        let bx = sx1 - BADGE_SIZE - BADGE_INSET;
        let by = sy0 + BADGE_INSET;
        if bx + BADGE_SIZE < 0.0 || bx > w || by + BADGE_SIZE < 0.0 || by > h {
            continue;
        }
        let rect = [bx, by, bx + BADGE_SIZE, by + BADGE_SIZE];
        rects.push((e.id.clone(), rect));
        any = true;

        let is_web = matches!(link.target, LinkTarget::Web { .. });
        let glyph = if is_web { "↗" } else { "✎" };
        let bg = if is_hovered {
            p.accent
        } else {
            p.panel.alpha(0.95)
        };
        let fg = if is_hovered {
            p.panel
        } else if is_web {
            p.accent
        } else {
            p.ink
        };
        let border_c = if is_hovered { p.accent } else { p.border };

        layer = layer.child(
            el().key(format!("link-badge-{}", e.id))
                .absolute(bx, by)
                .size(BADGE_SIZE, BADGE_SIZE)
                .radius(BADGE_SIZE * 0.5)
                .fill(bg)
                .border(1.0, border_c)
                .center()
                .cursor(Cursor::Pointer)
                .child(text(glyph).font(p.font_label()).color(fg)),
        );
    }

    *s.link_ui.badge_rects.borrow_mut() = rects;
    s.link_ui.badges_shown.set(any);

    any.then_some(layer)
}

/// Screen-space tooltip for a hovered link badge or Ctrl/Cmd-hovered linked element.
/// Drawn above the chrome so it is never hidden behind panels.
pub(super) fn tooltip(s: &AppState, vp: &Viewport, w: f32, h: f32, p: &Palette) -> Option<El> {
    if s.is_moving_or_panning() || s.presenting() {
        s.link_ui.tooltip_shown.set(false);
        return None;
    }
    let hovered_id = s
        .link_ui
        .hovered_badge
        .as_deref()
        .or(s.link_ui.ctrl_hovered_link.as_deref());
    let Some(id) = hovered_id else {
        s.link_ui.tooltip_shown.set(false);
        return None;
    };
    let Some(e) = s
        .store
        .document
        .elements
        .iter()
        .find(|e| !e.hidden && e.id == id)
    else {
        s.link_ui.tooltip_shown.set(false);
        return None;
    };
    let Some(link) = links::effective_link(e) else {
        s.link_ui.tooltip_shown.set(false);
        return None;
    };
    let index = crate::geometry::Index::new(&s.store.document);
    let b = crate::geometry::bounds(&index, e);
    let sx1 = b[2] * vp.zoom + vp.pan_x;
    let sy0 = b[1] * vp.zoom + vp.pan_y;
    let bx = sx1 - BADGE_SIZE - BADGE_INSET;
    let by = sy0 + BADGE_INSET;
    let rect = [bx, by, bx + BADGE_SIZE, by + BADGE_SIZE];

    let short = links::short_target(&link);
    let tip = match &link.label {
        Some(lbl) => format!("{lbl} ({short})"),
        None => match link.target {
            LinkTarget::Web { .. } => format!("{short} · open in browser"),
            LinkTarget::File { .. } => format!("{short} · open in editor"),
        },
    };
    s.link_ui.tooltip_shown.set(true);

    let tx = rect[0].min((w - 280.0).max(8.0)).max(8.0);
    let ty = (rect[3] + 6.0).min((h - 36.0).max(8.0));
    Some(
        panel(p)
            .key("element-link-tooltip")
            .absolute(tx, ty)
            .px(8.0)
            .py(4.0)
            .max_w(280.0)
            .child(small(p, tip)),
    )
}

/// Compact floating pill anchored below a single selected linked element.
pub(super) fn selection_pill(
    s: &AppState,
    vp: &Viewport,
    w: f32,
    h: f32,
    p: &Palette,
) -> Option<El> {
    if s.selected.len() != 1 || s.modal != crate::app::Modal::None || s.is_moving_or_panning() {
        return None;
    }
    let id = &s.selected[0];
    let e = s.store.document.elements.iter().find(|e| &e.id == id)?;
    let link = links::effective_link(e)?;
    let is_web = matches!(link.target, LinkTarget::Web { .. });
    let has_explicit = e.link.is_some();
    let short = links::short_target(&link);
    let index = crate::geometry::Index::new(&s.store.document);
    let b = crate::geometry::bounds(&index, e);
    let pill_w = 340.0_f32.min((w - 16.0).max(200.0));
    let sx_center = ((b[0] + b[2]) * 0.5) * vp.zoom + vp.pan_x;
    let sy_bottom = b[3] * vp.zoom + vp.pan_y;
    let sy_top = b[1] * vp.zoom + vp.pan_y;
    let x = (sx_center - pill_w * 0.5).clamp(8.0, (w - pill_w - 8.0).max(8.0));
    let y = if sy_bottom + 48.0 <= h - 12.0 {
        (sy_bottom + 8.0).max(60.0)
    } else {
        (sy_top - 42.0).max(60.0)
    };

    let open_id = id.clone();
    let mut actions = row().gap(4.0).items_center();
    actions = actions.child(
        button(p, if is_web { "Open ↗" } else { "Open" }, true)
            .key("link-pill-open")
            .on_press(move |s: &mut AppState, tx: &mut Tx| s.trigger_element_link(&open_id, tx)),
    );
    if !e.locked {
        actions = actions.child(
            button(p, "Edit", false)
                .key("link-pill-edit")
                .on_press(|s: &mut AppState| s.open_link_editor()),
        );
    }
    actions = actions.child(
        button(p, "Copy", false)
            .key("link-pill-copy")
            .on_press(|s: &mut AppState, tx: &mut Tx| s.copy_selected_link(tx)),
    );
    if has_explicit && !e.locked {
        actions = actions.child(
            button(p, "×", false)
                .key("link-pill-remove")
                .on_press(|s: &mut AppState| s.remove_selected_links()),
        );
    }

    Some(
        panel(p)
            .key("element-link-pill")
            .absolute(x, y)
            .max_w(pill_w)
            .px(8.0)
            .py(5.0)
            .child(
                row()
                    .gap(8.0)
                    .items_center()
                    .child(
                        text(if is_web { "↗" } else { "✎" })
                            .font(p.font_label())
                            .color(if is_web { p.accent } else { p.muted }),
                    )
                    .child(
                        text(short)
                            .font(p.font_label())
                            .color(p.ink)
                            .truncate()
                            .grow(1.0),
                    )
                    .child(actions),
            ),
    )
}

/// `Modal::LinkEditor`: create or edit a Web URL or Local file link.
pub(super) fn editor_modal(s: &AppState, w: f32, h: f32, p: &Palette) -> Option<El> {
    let form = s.link_ui.editor.as_ref()?;
    let card_w = p.sp(460.0).min((w - 24.0).max(280.0));
    let mut body = col().w_full().gap(10.0);

    body = body.child(title(
        p,
        if form.has_existing {
            "Edit link"
        } else {
            "Add link"
        },
    ));

    // Mode tabs
    body = body.child(
        row()
            .key("link-editor-tabs")
            .gap(6.0)
            .child(
                button(p, "Web URL", form.tab == LinkEditorTab::Web)
                    .key("link-tab-web")
                    .on_press(|s: &mut AppState| {
                        if let Some(f) = s.link_ui.editor.as_mut() {
                            f.tab = LinkEditorTab::Web;
                            f.error = None;
                        }
                    }),
            )
            .child(
                button(p, "Local file", form.tab == LinkEditorTab::File)
                    .key("link-tab-file")
                    .on_press(|s: &mut AppState| {
                        if let Some(f) = s.link_ui.editor.as_mut() {
                            f.tab = LinkEditorTab::File;
                            f.error = None;
                        }
                    }),
            ),
    );

    match form.tab {
        LinkEditorTab::Web => {
            body = body.child(small(p, "URL (https:// or http://)"));
            body = body.child(
                single_line_input(p, &form.url, "link-url-input", "https://example.com")
                    .w_full()
                    .h(34.0)
                    .padding(6.0)
                    .border(1.0, p.border)
                    .radius(6.0)
                    .on_edit(|s: &mut AppState| {
                        let f = s.link_ui.editor.as_mut().expect("link editor open");
                        f.error = None;
                        &mut f.url
                    }),
            );
        }
        LinkEditorTab::File => {
            body = body.child(small(
                p,
                "File path (relative to drawing/project, ~/…, or path:line:col)",
            ));
            body = body.child(
                row()
                    .w_full()
                    .gap(6.0)
                    .items_center()
                    .child(
                        single_line_input(p, &form.path, "link-path-input", "src/main.rs:42:1")
                            .grow(1.0)
                            .h(34.0)
                            .padding(6.0)
                            .border(1.0, p.border)
                            .radius(6.0)
                            .on_edit(|s: &mut AppState| {
                                let f = s.link_ui.editor.as_mut().expect("link editor open");
                                f.error = None;
                                &mut f.path
                            }),
                    )
                    .child(
                        button(p, "Browse…", false)
                            .key("link-browse-btn")
                            .on_press(|s: &mut AppState, tx: &mut Tx| s.pick_file_for_link(tx)),
                    ),
            );
            body = body.child(
                row()
                    .w_full()
                    .gap(8.0)
                    .child(
                        col()
                            .grow(1.0)
                            .gap(3.0)
                            .child(small(p, "Line (optional)"))
                            .child(
                                single_line_input(p, &form.line, "link-line-input", "1")
                                    .w_full()
                                    .h(34.0)
                                    .padding(6.0)
                                    .border(1.0, p.border)
                                    .radius(6.0)
                                    .on_edit(|s: &mut AppState| {
                                        let f = s.link_ui.editor.as_mut().expect("link editor open");
                                        f.error = None;
                                        &mut f.line
                                    }),
                            ),
                    )
                    .child(
                        col()
                            .grow(1.0)
                            .gap(3.0)
                            .child(small(p, "Column (optional)"))
                            .child(
                                single_line_input(p, &form.column, "link-col-input", "1")
                                    .w_full()
                                    .h(34.0)
                                    .padding(6.0)
                                    .border(1.0, p.border)
                                    .radius(6.0)
                                    .on_edit(|s: &mut AppState| {
                                        let f = s.link_ui.editor.as_mut().expect("link editor open");
                                        f.error = None;
                                        &mut f.column
                                    }),
                            ),
                    ),
            );
            body = body.child(
                button(
                    p,
                    if form.keep_relative {
                        "☑ Store relative path when inside project"
                    } else {
                        "☐ Store relative path when inside project"
                    },
                    false,
                )
                .key("link-relative-toggle")
                .on_press(|s: &mut AppState| {
                    if let Some(f) = s.link_ui.editor.as_mut() {
                        f.keep_relative = !f.keep_relative;
                    }
                }),
            );
        }
    }

    body = body.child(small(p, "Label / tooltip (optional)"));
    body = body.child(
        single_line_input(p, &form.label, "link-label-input", "Short description")
            .w_full()
            .h(34.0)
            .padding(6.0)
            .border(1.0, p.border)
            .radius(6.0)
            .on_edit(|s: &mut AppState| {
                &mut s.link_ui.editor.as_mut().expect("link editor open").label
            }),
    );

    if let Some(err) = &form.error {
        body = body.child(text(err).font(p.font_label()).color(p.danger));
    }

    let mut footer = row().w_full().gap(8.0).items_center();
    if form.has_existing {
        footer = footer.child(
            button(p, "Remove", false)
                .key("link-remove-btn")
                .on_press(|s: &mut AppState| s.remove_link_from_editor()),
        );
    }
    footer = footer
        .child(el().grow(1.0))
        .child(
            button(p, "Cancel", false)
                .key("link-cancel-btn")
                .on_press(|s: &mut AppState| s.close_link_editor()),
        )
        .child(
            button(p, "Save", true)
                .key("link-save-btn")
                .on_press(|s: &mut AppState| {
                    s.save_link_editor();
                }),
        );
    body = body.child(footer);

    let card = panel(p)
        .key("link-editor-modal")
        .w(card_w)
        .padding(p.sp(18.0))
        .child(body);
    Some(
        el().key("link-editor-backdrop")
            .absolute(0.0, 0.0)
            .size(w, h)
            .fill(scrim_color(p))
            .child(centred(w, h, card)),
    )
}

/// `Modal::ConfirmOpenLink`: safety prompt before opening external/executable files or http:// links.
pub(super) fn confirm_modal(s: &AppState, w: f32, h: f32, p: &Palette) -> Option<El> {
    let confirm = s.link_ui.confirm.as_ref()?;
    let card_w = p.sp(440.0).min((w - 24.0).max(280.0));
    let mut body = col().w_full().gap(10.0);
    body = body.child(title(p, "Open external link?"));
    body = body.child(muted_wrap(p, confirm.reason.clone()));
    body = body.child(
        el().w_full()
            .padding(8.0)
            .radius(6.0)
            .fill(p.wash)
            .border(1.0, p.border)
            .child(
                text(confirm.target_display.clone())
                    .font(p.font_label())
                    .color(p.ink),
            ),
    );
    body = body.child(small(p, format!("Command: {}", confirm.command_preview)));
    body = body.child(
        row()
            .w_full()
            .gap(8.0)
            .child(el().grow(1.0))
            .child(
                button(p, "Cancel", false)
                    .key("confirm-link-cancel")
                    .on_press(|s: &mut AppState| s.cancel_open_link()),
            )
            .child(
                button(p, "Open", true)
                    .key("confirm-link-open")
                    .on_press(|s: &mut AppState, tx: &mut Tx| s.confirm_open_link(tx)),
            ),
    );
    let card = panel(p)
        .key("confirm-link-modal")
        .w(card_w)
        .padding(p.sp(18.0))
        .child(body);
    Some(
        el().key("confirm-link-backdrop")
            .absolute(0.0, 0.0)
            .size(w, h)
            .fill(scrim_color(p))
            .child(centred(w, h, card)),
    )
}
