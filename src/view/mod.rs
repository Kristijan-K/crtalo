//! The window: canvas, chrome, style panel and dialogs.
mod ai_panel;
mod automation_panel;
mod calibrate;
mod canvas;
mod chart_panel;
mod chrome;
mod command_palette;
mod components_panel;
mod diagram_panel;
mod doc_import;
mod export;
mod files;
mod guide;
mod help;
#[cfg(test)]
mod help_tests;
mod history;
mod image_tools;
mod images;
mod inline_text;
mod inspect_panel;
mod layers;
mod layoutui;
mod lease;
mod link_ui;
mod live_connections;
mod merge;
mod minimap;
mod modal;
#[cfg(test)]
mod panel_tests;
mod paste_as;
mod paste_chooser;
mod present;
mod presentation_settings;
mod quick_start;
mod recovery;
mod region_bar;
mod replay_bar;
mod scene_preview;
mod scenes;
mod setup_wizard;
mod shapes_panel;
mod share;
mod stamps;
mod style_bar;
mod style_panel;
mod table_editor;
mod template_bar;
mod timeline_panel;
mod toolbar;
mod tutorial_browser;
mod uml_panel;
mod updates;
#[cfg(test)]
mod updates_tests;

use crate::app::{Align2, AppState, Command, Modal, Popover};
use crate::boolean_ops::BooleanOp;
use crate::render::{Theme, overlay};
use crate::themes::Chrome;
use rune::tok::{self, type_};
use rune::{Color, Cursor, Cx, El, col, el, row, text};

#[derive(Clone, Copy)]
pub(super) struct Palette {
    pub(super) ink: Color,
    pub(super) muted: Color,
    pub(super) accent: Color,
    pub(super) danger: Color,
    pub(super) warning: Color,
    pub(super) border: Color,
    pub(super) wash: Color,
    pub(super) shadow: Color,
    pub(super) panel: Color,
    pub(super) dark: bool,
    pub(super) scale: f32,
}

fn nudge_contrast(base: Color, on: Color, min_ratio: f32, dark: bool) -> Color {
    let target = if dark { Color::WHITE } else { Color::BLACK };
    let mut out = base;
    for _ in 0..12 {
        if Theme::contrast_ratio(out, on) >= min_ratio {
            return out;
        }
        out = out.mix(target, 0.15);
    }
    out
}

impl Palette {
    /// The window's chrome colours for a theme.
    pub(super) fn from_chrome(c: &Chrome) -> Self {
        let panel = c.panel.color();
        let danger_base = rune::color::hex(if c.dark { "#ff6b6b" } else { "#ae303c" })
            .unwrap_or(c.accent.color());
        let warning_base = rune::color::hex(if c.dark { "#f0b44c" } else { "#9a5b00" })
            .unwrap_or(c.accent.color());
        Self {
            ink: c.ink.color(),
            muted: c.muted.color(),
            accent: c.accent.color(),
            danger: nudge_contrast(danger_base, panel, 4.5, c.dark),
            warning: nudge_contrast(warning_base, panel, 4.5, c.dark),
            border: c.border.color(),
            wash: c.wash.color(),
            panel,
            shadow: c.shadow.color().alpha(c.shadow_alpha),
            dark: c.dark,
            scale: 1.0,
        }
    }

    /// Readable ink on a surface colour (`bg`), composited over `panel` when translucent.
    pub(super) fn on(&self, bg: Color) -> Color {
        if bg.a < 0.1 {
            return self.ink;
        }
        let effective_bg = Theme::composite_over(bg, self.panel);
        if Theme::contrast_ratio(self.ink, effective_bg) >= 4.5 {
            return self.ink;
        }
        let dark_ink = rune::color::hex("#282839").unwrap_or(Color::BLACK);
        let light_ink = Color::WHITE;
        if Theme::contrast_ratio(dark_ink, effective_bg)
            >= Theme::contrast_ratio(light_ink, effective_bg)
        {
            dark_ink
        } else {
            light_ink
        }
    }

    pub(super) fn with_scale(mut self, scale: f32) -> Self {
        self.scale = scale;
        self
    }

    pub(super) fn sp(&self, v: f32) -> f32 {
        (v * self.scale).round()
    }

    pub(super) fn font_body(&self) -> tok::TextStyle {
        if (self.scale - 1.0).abs() < 0.001 {
            type_::BODY
        } else {
            tok::TextStyle::new((13.0 * self.scale).max(10.5), 400.0)
        }
    }

    pub(super) fn font_label(&self) -> tok::TextStyle {
        if (self.scale - 1.0).abs() < 0.001 {
            type_::LABEL
        } else {
            tok::TextStyle::new((12.0 * self.scale).max(9.5), 500.0)
        }
    }

    pub(super) fn font_section(&self) -> tok::TextStyle {
        if (self.scale - 1.0).abs() < 0.001 {
            type_::SECTION
        } else {
            tok::TextStyle::new((11.5 * self.scale).max(9.5), 600.0)
        }
    }

    pub(super) fn font_title(&self) -> tok::TextStyle {
        if (self.scale - 1.0).abs() < 0.001 {
            type_::TITLE
        } else {
            tok::TextStyle::new((13.0 * self.scale).max(10.5), 600.0)
        }
    }

    pub(super) fn font_heading(&self) -> tok::TextStyle {
        if (self.scale - 1.0).abs() < 0.001 {
            tok::TextStyle::new(18.0, 650.0)
        } else {
            tok::TextStyle::new((18.0 * self.scale).max(14.0), 650.0)
        }
    }
}

/// Resolution-aware UI chrome scale: `1.0` on standard desktop windows, scaled down proportionally
/// on smaller screens down to `0.76`.
pub(super) fn ui_scale(w: f32, h: f32) -> f32 {
    if w >= 1200.0 && h >= 760.0 {
        1.0
    } else {
        (w / 1200.0).min(h / 760.0).clamp(0.76, 1.0)
    }
}

pub(super) fn small(p: &Palette, s: impl Into<String>) -> El {
    text(s.into()).font(p.font_label()).color(p.muted)
}

/// Muted prose, hint or status line that wraps within its container (including unbroken tokens
/// such as URLs and paths) instead of overflowing horizontally.
pub(super) fn muted_wrap(p: &Palette, s: impl Into<String>) -> El {
    small(p, s).w_full().min_w(0.0).wrap_anywhere()
}

/// Body prose that wraps within its container (including unbroken tokens).
pub(super) fn body_wrap(p: &Palette, s: impl Into<String>) -> El {
    text(s.into())
        .font(p.font_body())
        .color(p.ink)
        .w_full()
        .min_w(0.0)
        .wrap_anywhere()
}

/// A single-line text input with `min_w(0.0)` so long pasted strings (links, paths) scroll
/// inside the field rather than expanding flex rows past the dialog edge.
pub(super) fn single_line_input(
    p: &Palette,
    edit: &rune::TextEdit,
    key: impl Into<String>,
    label: impl Into<String>,
) -> El {
    rune::text_input(edit, p.font_body())
        .key(key.into())
        .label(label.into())
        .single_line()
        .min_w(0.0)
        .caret(p.accent, p.wash)
        .color(p.ink)
}

pub(super) fn panel(p: &Palette) -> El {
    col()
        .fill(p.panel)
        .border(1.0, p.border)
        .radius(p.sp(12.0).max(8.0))
        .shadow(3.0, 12.0, p.shadow)
}

pub(super) fn button(p: &Palette, label: impl Into<String>, active: bool) -> El {
    let label = label.into();
    // Every button has a surface and an edge of its own, so it reads as a control rather than
    // as a line of text. Primary buttons are accent-tinted; secondary ones sit on the wash.
    let (fill, edge, hover_fill, hover_edge, ink) = if active {
        (
            p.accent.alpha(if p.dark { 0.26 } else { 0.14 }),
            p.accent.alpha(0.70),
            p.accent.alpha(if p.dark { 0.36 } else { 0.20 }),
            p.accent,
            p.accent,
        )
    } else {
        (
            p.wash.alpha(0.80),
            p.border,
            p.wash,
            p.accent.alpha(0.55),
            p.ink,
        )
    };
    col()
        .center()
        .px(p.sp(10.0).max(6.0))
        .py(p.sp(7.0).max(4.0))
        .radius(p.sp(7.0).max(5.0))
        .fill(fill)
        .border(1.0, edge)
        .hover_fill(hover_fill)
        .hover_border(hover_edge)
        .cursor(Cursor::Pointer)
        .role("button")
        .label(label.clone())
        .focusable(true)
        .child(text(label).font(p.font_body()).color(ink))
}

/// A compact button for the floating chrome pills. It stays borderless at rest so a bar full of
/// tiny icons does not turn into a grid of boxes, but it still lights up under the pointer and
/// shows the hand cursor, so it reads as clickable.
pub(super) fn chrome_button(p: &Palette, label: impl Into<String>, active: bool) -> El {
    let label = label.into();
    col()
        .center()
        .px(p.sp(10.0).max(6.0))
        .py(p.sp(7.0).max(4.0))
        .radius(p.sp(7.0).max(5.0))
        .fill(if active { p.wash } else { Color::TRANSPARENT })
        .hover_fill(if active { p.wash } else { p.wash.alpha(0.65) })
        .cursor(Cursor::Pointer)
        .role("button")
        .label(label.clone())
        .focusable(true)
        .child(
            text(label)
                .font(p.font_body())
                .color(if active { p.accent } else { p.ink }),
        )
}

/// `chrome_button` whose text is a live value: the placeholder reserves the box, and the live
/// text repaints it without a view run. Used by the zoom readout.
pub(super) fn chrome_button_live(
    p: &Palette,
    placeholder: &str,
    label: &rune::LiveText,
    active: bool,
) -> El {
    col()
        .center()
        .px(p.sp(10.0).max(6.0))
        .py(p.sp(7.0).max(4.0))
        .radius(p.sp(7.0).max(5.0))
        .fill(if active { p.wash } else { Color::TRANSPARENT })
        .hover_fill(if active { p.wash } else { p.wash.alpha(0.65) })
        .cursor(Cursor::Pointer)
        .role("button")
        .label(placeholder)
        .focusable(true)
        .child(
            text(placeholder)
                .font(p.font_body())
                .color(if active { p.accent } else { p.ink })
                .live_text(label),
        )
}

/// Centres a dialog card in the window. The card keeps its own height, so it can size to its content.
pub(super) fn centred(w: f32, h: f32, card: El) -> El {
    col().absolute(0.0, 0.0).size(w, h).center().child(card)
}

/// The scrolling middle of a dialog whose content can be taller than the window. Buttons stay
/// outside it so they remain in view.
pub(super) fn scroll_body(key: &str, body: El) -> El {
    col()
        .key(key)
        .w_full()
        .shrink()
        .min_h(0.0)
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        })
        .child(body)
}

pub(super) fn title(p: &Palette, s: impl Into<String>) -> El {
    text(s.into()).font(p.font_heading()).color(p.ink)
}

/// The keys of the panels drawn over the canvas. A file dropped over one of them is placed
/// beside it, the wheel over one scrolls it instead of panning, and the viewport fit
/// ('AppState::unobstructed_canvas_rect') keeps fitted content clear of all of them:
/// the floating toolbar and navigation, the AI panel, layers (with scenes), the style
/// inspector and minimap, and the context bars and menus. Full-window shades are not
/// listed: they cover everything, so they would only poison the fit. The blank-canvas
/// surfaces under the key "empty-hint" (the classic one-line hint and the quick-start
/// card) are not listed either: they exist only while the drawing is empty, so treating
/// the centred card as a panel would block the canvas centre for the pointer, drops and
/// inserts that dismiss it by adding the first element.
const CHROME_KEYS: &[&str] = &[
    "chrome-brand",
    "chrome-toolbar",
    "chrome-settings",
    "chrome-navigation",
    "minimap",
    "status",
    "error-banner",
    "style-panel",
    "layers-panel",
    "history-panel",
    "inspect-panel",
    "ai-panel",
    "layout-panel",
    "automation-panel",
    "region-bar",
    "selection-bar",
    "image-tools",
    "table-bar",
    "timeline-bar",
    "timeline-editor",
    "chart-bar",
    "diagram-bar",
    "recovery-banner",
    "lease-banner",
    "restart-to-update-panel",
    "update-offer-panel",
    "context-menu",
    "replay-bar",
    "guide-card",
    "paste-chooser",
    "paste-as-menu",
    "file-menu",
    "diagram-menu",
    "more-tools",
    "brush-flyout",
    "palette-set-popover",
    "stamps",
    "components-panel",
    "shapes-panel",
    "share-popover",
    "style-board-bar",
    "template-board-bar",
    "merge-panel",
    "merge-notice",
];

pub fn view(s: &AppState, cx: &mut Cx<AppState>) -> El {
    // The window's theme: Auto, System or a named one. Headless snapshots keep Crtalo's palette.
    let system_dark = cx.env().system_dark;
    s.system_dark.set(system_dark);
    s.full_screen.set(cx.is_full_screen());
    // Tiles are sized in device pixels, so the canvas needs the window's scale.
    s.display_scale.set(cx.env().scale);
    let resolved = s.resolved_theme(system_dark);
    let p = Palette::from_chrome(&resolved.chrome);
    // Where the panels were laid out last, so a drop over them can be placed on the canvas.
    let mut chrome: Vec<[f32; 4]> = CHROME_KEYS
        .iter()
        .filter_map(|key| cx.window_layout(key))
        .map(|[x, y, w, h]| [x, y, x + w, y + h])
        .collect();
    let layout = cx.layout("root").unwrap_or([0.0, 0.0, 1200.0, 800.0]);
    // The editor's panels need some room; a picture is exactly the size asked for.
    let least = if s.canvas_only {
        [1.0, 1.0]
    } else {
        [420.0, 350.0]
    };
    let w = layout[2].max(least[0]);
    let h = layout[3].max(least[1]);
    // The person's interface size multiplies the responsive chrome scale; canvas
    // content keeps world units and is unaffected.
    let p = p.with_scale(ui_scale(w, h) * s.interface_scale());
    // Unlike last-frame measurements, this is valid immediately on toggle,
    // including the first wheel event and layout-triggered Fit.
    if s.images_open && !s.canvas_only && !s.presenting() {
        chrome.push(images::bounds(s, w, h, &p));
    }
    s.chrome.replace(chrome);
    s.dark.set(p.dark);
    let viewport = s.drawn_viewport([w, h]);
    let mut context = s.render_context(&viewport, [w, h], p.dark);
    if s.themed() {
        context.canvas = Some(resolved.chrome);
    }
    // The interactive editor hands its pan and zoom to the live camera; everything else keeps
    // the full renderer and its overscan margin.
    if s.editor_view() {
        s.camera.on_view(&viewport);
    }
    if s.tiled_view() {
        // The tiles keep their own ring of margin, so no element is built twice over.
        context.overscan = false;
    } else {
        // Non-tiled paths (presentation, replay, direct rendering) advance the decoded-cache
        // epoch here so the 256 MiB cache cap protects live-frame entries.
        s.assets.begin_frame();
        // A frame that changes the zoom skips the margin: it would build every element twice over.
        let zoomed = s.last_zoom.replace(viewport.zoom) != viewport.zoom;
        context.overscan = s.editor_view() && !zoomed;
    }
    let theme = Theme::new(s.drawn_document(), &context);
    let mut root = el()
        .key("root")
        .w_full()
        .h_full()
        .fill(theme.paper)
        // A drawing is direct manipulation, not an animated layout transition.
        // Land inserts, removals and selection changes in the same frame.
        .instant_changes()
        .on_layout(|s: &mut AppState, r| {
            s.canvas_size = [r[2], r[3]];
            s.apply_pending_fit();
        })
        .on_pointer_move_local(|s: &mut AppState, p, tx| {
            // While presenting, a moving pointer wakes the presenter HUD; nothing else in the
            // drawing responds to it.
            if s.presenting() {
                s.present_pointer_move(p.window_x, p.window_y);
                // With the presenter bar hidden the pointer wakes nothing, so it costs no frame.
                if s.presenting_hidden() {
                    tx.live_only();
                }
                return;
            }
            // A Space pan whose drag the toolkit ended goes on with the pointer.
            let was_panning = s.is_moving_or_panning();
            let panned = s.continue_space_pan_tx(p.window_x, p.window_y, p.pressing, tx);
            let ended_pan = was_panning && !s.is_moving_or_panning();
            // Cursor position affects the next command, but is not rendered.
            let needs_redraw_base = panned
                || ended_pan
                || s.connector_pending()
                || s.has_placement_preview()
                || s.chart_tooltip_shown()
                || !s.laser_trail.is_empty();
            let hint_was_shown = !needs_redraw_base && s.segment_hint_shown();
            let link_hover_changed = s.update_link_hover([p.window_x, p.window_y], tx.mods());
            s.track_canvas_cursor(p.window_x, p.window_y);
            // A waiting connector's line follows the pointer, a chart's tooltip moves with it,
            // a smart elbow segment hint appears or clears there, a link badge hover changes,
            // and a laser trail is drawn from the pointer, so those views are redrawn. Everything
            // else is live-only (except ending a Space pan, which commits to settle crisp tiles).
            if !needs_redraw_base
                && !hint_was_shown
                && !s.segment_hint_shown()
                && !link_hover_changed
            {
                tx.live_only();
            }
        })
        .on_hover_change(|s: &mut AppState, inside, tx| {
            // The pointer left the window's canvas: clear the tracked cursor so presence
            // clears, and ask for a poll (live-only: nothing local redraws) to send that.
            if inside {
                tx.live_only();
            } else {
                let hint_was_shown = s.segment_hint_shown();
                s.clear_canvas_cursor();
                // A clean leave stays live-only; leaving a segment handle rebuilds so its hint clears.
                if !hint_was_shown {
                    tx.live_only();
                }
                tx.request_poll();
            }
        })
        .on_drag(|s: &mut AppState, d, tx| s.drag_tx(d, tx))
        .on_key_up(|s: &mut AppState, e, _| {
            let was_panning = s.is_moving_or_panning();
            let handled = s.key_up(e);
            if was_panning && !s.is_moving_or_panning() {
                s.tiles.set_panning(false);
                s.overview_tiles.set_panning(false);
                if s.camera.end_pan_draft() {
                    s.overview_tiles.clear();
                }
            }
            handled
        })
        .on_window_focus(|s: &mut AppState, focused, _| {
            s.flow.window_focused = focused;
            let was_panning = s.is_moving_or_panning();
            s.window_focus(focused);
            if was_panning && !s.is_moving_or_panning() {
                s.tiles.set_panning(false);
                s.overview_tiles.set_panning(false);
                if s.camera.end_pan_draft() {
                    s.overview_tiles.clear();
                }
            }
        })
        .on_wheel(|s: &mut AppState, e, tx| s.wheel_tx(e, tx))
        .on_secondary_press_local(|s: &mut AppState, p, _tx| {
            let world = s.screen_to_world(p.window_x, p.window_y);
            s.open_context_menu(world, [p.window_x, p.window_y]);
        })
        .on_paste_content(|s: &mut AppState, content, tx| s.handle_paste_content(content, tx))
        .on_drop_files(|s: &mut AppState, files, tx| {
            // Files dropped from another app never move the pointer, so the drop's own point is
            // where they go, unless a panel covers it: then they go to the nearest free canvas point.
            // Only a drop without a position falls back to the last pointer.
            // One dropped presentation, PDF or workbook opens the Import window. See doc_import/mod.rs.
            if s.route_dropped_document(files) {
                return;
            }
            if s.ask_about_dropped_drawing(files) {
                return;
            }
            let at = match tx.drop_point() {
                Some(p) => s.drop_world([p.window_x, p.window_y]),
                None => s.cursor_world(),
            };
            s.paste_files(files, at);
        });

    // Space held shows a hand over the canvas; armed shape tools / stencils show a crosshair.
    if let Some(cursor) = s.placement_cursor() {
        root = root.cursor(cursor);
    }
    // The canvas follows its paper, which need not match the app's theme.
    let canvas_palette = if context.follows_theme(s.drawn_document()) {
        p
    } else {
        Palette::from_chrome(&Chrome::crtalo(theme.dark))
    };
    if !(s.canvas_only && s.headless.plain) && !s.presenting() {
        root = root.child(canvas::grid(s, &context, &canvas_palette));
    }
    root = root.child(canvas::document(s, &context, &theme, &canvas_palette));
    root = diagram_panel::inner_overlay(root, s, w, h, &p);
    if s.modal == Modal::Calibrate {
        s.minimap_shown_last_view.set(false);
        return calibrate::view(root, s, w, h, &p);
    }
    let chooser = paste_chooser::paste_chooser(s, w, h, &p, cx, &viewport);

    if s.canvas_only && s.headless.grid_overlay {
        root = root.child(overlay::grid(&viewport, [w, h]));
    }
    if s.canvas_only {
        s.minimap_shown_last_view.set(false);
        if let Some(chooser) = chooser {
            root = root.child(chooser);
        }
        return root;
    }
    // A presentation is the slide alone: no chrome, panels or status.
    if s.presenting() {
        s.minimap_shown_last_view.set(false);
        if let Some(chooser) = chooser {
            root = root.child(chooser);
        }
        return present::overlay(root, s, w, h, &p);
    }
    let minimap_shown = s.minimap_is_shown(h);
    root = chrome::chrome(root, s, w, h, minimap_shown, &p);
    root = style_panel::panel_view(root, s, w, h, &p);
    if !s.images_open || images::inset(s, w, &p) <= region_bar::right_edge(s, w, &p) {
        root = layers::panel_view(root, s, h, minimap_shown, &p, context.canvas);
        root = inspect_panel::panel_view(root, s, w, h, minimap_shown, &p);
        root = history::panel_view(root, s, w, h, minimap_shown, &p);
        root = ai_panel::panel_view(root, s, w, h, minimap_shown, &p);
        root = layoutui::panel_view(root, s, w, h, minimap_shown, &p);
        root = automation_panel::panel_view(root, s, w, h, minimap_shown, &p);
    }
    if s.images_open {
        root = root.child(images::sidebar(s, w, h, &p));
    }
    root = region_bar::bar(root, s, w, h, minimap_shown, &p);
    root = style_bar::bar(root, s, w, h, &p);
    root = template_bar::bar(root, s, w, h, &p);
    root = recovery::banner(root, s, w, h, &p);
    root = lease::banner(root, s, w, &p);
    root = chrome::status(root, s, w, minimap_shown, &p);
    root = minimap::view(root, s, w, h, &viewport, &p, &theme);
    // Above the chrome, so the picture's tools are never hidden behind the title or toolbar.
    // Hidden while panning or moving elements so floating bars never force view commits mid-drag.
    if s.modal == Modal::None && !s.is_moving_or_panning() {
        if let Some(pill) = link_ui::selection_pill(s, &viewport, w, h, &p) {
            root = root.child(pill);
        }
        if let Some(tip) = link_ui::tooltip(s, &viewport, w, h, &p) {
            root = root.child(tip);
        }
        if let Some(tools) = image_tools::bar(s, w, &p) {
            root = root.child(tools);
        }
        if let Some(bar) = timeline_panel::bar(s, w, &p) {
            root = root.child(bar);
        }
        if let Some(bar) = chart_panel::bar(s, w, &p) {
            root = root.child(bar);
        }
        if let Some(bar) = diagram_panel::bar(s, w, &p) {
            root = root.child(bar);
        }
        if let Some(bar) = table_editor::bar(s, w, &p) {
            root = root.child(bar);
        }
        if let Some(bar) = uml_panel::bar(s, w, &p) {
            root = root.child(bar);
        }
        if let Some(tip) = chart_panel::hover(s, &p) {
            root = root.child(tip);
        }
    }
    // The guided tour sits above the chrome so its spotlights line up with the real controls,
    // but below popovers and dialogs, which the person may open from it.
    root = guide::tour(root, s, w, h, &p, cx);
    // A cramped view may leave no content-clear position outside the chrome. Keep the chooser
    // usable in that case, while placement normally slides it away from the editor's panels.
    if let Some(chooser) = chooser {
        root = root.child(chooser);
    }
    if s.popover.is_some() {
        root = root.child(
            el().key("popover-scrim")
                .absolute(0.0, 0.0)
                .size(w, h)
                .on_press(|s: &mut AppState| {
                    s.popover = None;
                    s.uml.submenu_open = false;
                    s.shapes_panel.query.focused = false;
                    s.shapes_panel.manager_open = false;
                    s.shapes_panel.replace_mode = false;
                }),
        );
    }
    match s.popover {
        Some(Popover::FileMenu) => {
            root = root.child(toolbar::file_menu(
                &p,
                s.scenes_layer,
                s.file.is_some(),
                &s.menu_previews,
                s.menu_thumbs.as_ref(),
                w,
                h,
            ))
        }
        Some(Popover::PresentationSettings) => {
            root = root.child(presentation_settings::popover(s, &p, w, h, context.canvas));
        }
        Some(Popover::DiagramMenu) => {
            root = root.child(toolbar::diagram_menu(&p, w, h, s.uml.submenu_open))
        }
        Some(Popover::BrushFlyout) => root = root.child(toolbar::brush_flyout(s, &p, w)),
        Some(Popover::PaletteSets) => root = root.child(style_panel::palette_set_popover(s, w, &p)),
        Some(Popover::Stamps) => root = root.child(stamps::popover(s, &p, w, h)),
        Some(Popover::Components) => root = root.child(components_panel::popover(s, &p, w, h)),
        Some(Popover::Shapes) => root = root.child(shapes_panel::popover(s, &p, w, h)),
        Some(Popover::MoreTools) => {
            root = root.child(toolbar::more_flyout(s, &p, w, h));
        }
        Some(Popover::Share) => {
            root = root.child(share::popover(s, &p, w, h));
        }
        Some(Popover::PasteAs) => {
            root = root.child(paste_as::popover(s, &p, w, h));
        }
        _ => {}
    }
    if let Some(banner) = live_connections::banner(s, w, &p) {
        root = root.child(banner);
    }
    if let Some(point) = s.context_menu {
        root = root.child(
            el().key("context-menu-scrim")
                .absolute(0.0, 0.0)
                .size(w, h)
                .on_press(|s: &mut AppState| s.context_menu = None)
                .on_secondary_press(|s: &mut AppState, _, _| s.context_menu = None),
        );
        root = root.child(context_menu(s, point, w, h, &p));
    }
    if s.modal == Modal::Tutorials {
        let demo = tutorial_browser::Demo {
            player: s.tutorials.demo.as_ref(),
            assets: &s.assets,
            toggle: tutorial_demo_toggle,
            restart: tutorial_demo_restart,
        };
        root = root.child(tutorial_browser::browser(
            w,
            h,
            &p,
            &s.tutorials.query,
            s.tutorials.selected,
            s.tutorials.category,
            tutorial_query_edit,
            tutorial_select,
            tutorial_back,
            tutorial_close,
            tutorial_category,
            demo,
        ));
    } else if s.modal == Modal::Text && s.uml.inline_member.is_some() {
        root = uml_panel::inline_row(root, s, w, h, &p);
    } else if s.modal == Modal::Text && s.uml.inline_message.is_some() {
        root = uml_panel::inline_sequence_label(root, s, w, h, &p);
    } else if s.modal == Modal::Text {
        root = inline_text::inline_text(root, s, w, h, &p, &theme);
    } else if s.modal == Modal::Replay {
        root = replay_bar::bar(root, s, w, h, &p);
    } else if s.modal == Modal::Export {
        root = export::dialog(root, s, w, h, &p);
    } else if s.modal == Modal::Files {
        root = files::dialog(root, s, w, h, &p);
    } else if s.modal == Modal::Timeline {
        root = timeline_panel::editor(root, s, w, h, &p);
    } else if s.modal == Modal::Chart && s.chart_edit.inline.is_some() {
        root = chart_panel::inline_title(root, s, w, h, &p);
    } else if s.modal == Modal::Chart {
        root = chart_panel::editor(root, s, w, h, &p);
    } else if s.modal == Modal::Table {
        root = table_editor::editor(root, s, w, h, &p, &theme);
    } else if s.modal == Modal::LinkEditor {
        if let Some(m) = link_ui::editor_modal(s, w, h, &p) {
            root = root.child(m);
        }
    } else if s.modal == Modal::ConfirmOpenLink {
        if let Some(m) = link_ui::confirm_modal(s, w, h, &p) {
            root = root.child(m);
        }
    } else if s.modal == Modal::Setup {
        root = root.child(setup_wizard(s, &p, w, h));
    } else if s.modal == Modal::CommandPalette {
        root = root.child(command_palette::palette(s, w, h, &p));
    } else if s.modal == Modal::DocImport {
        root = doc_import::dialog(root, s, w, h, &p, context.canvas);
    } else if s.modal != Modal::None {
        root = root.child(modal::modal(s, w, h, &p));
    }
    let root = merge::notice_banner(root, s, w, &p);
    merge::panel_view(root, s, w, h, &p)
}

fn tutorial_query_edit(s: &mut AppState) -> &mut rune::TextEdit {
    &mut s.tutorials.query
}

fn tutorial_select(s: &mut AppState, id: &'static str) {
    s.select_tutorial(id);
}

fn tutorial_demo_toggle(s: &mut AppState) {
    s.toggle_tutorial_demo_play();
}

fn tutorial_demo_restart(s: &mut AppState) {
    s.restart_tutorial_demo();
}

fn tutorial_category(s: &mut AppState, category: Option<&'static str>) {
    s.tutorials.category = category;
}

fn tutorial_back(s: &mut AppState) {
    s.tutorials.back();
}

fn tutorial_close(s: &mut AppState) {
    s.close_tutorial_library();
}

fn setup_wizard(s: &AppState, p: &Palette, w: f32, h: f32) -> El {
    // The wizard is a pure view of the guide; these lines outlive the call below.
    // The OpenCode lines only describe OpenCode, so they are left out for the other agents.
    let opencode = if s.settings_agent == crate::agents::Agent::OpenCode {
        s.setup.opencode_status()
    } else {
        String::new()
    };
    let model_status = s.model_message.clone();
    let mcp_status = s.setup.mcp_status();
    let fragment = s.setup.fragment();
    let start_info = if s.setup.service_started() {
        String::new()
    } else {
        s.setup.start_info()
    };
    let verify_warning = if s.setup.can_verify() {
        s.setup.verify_warning()
    } else {
        String::new()
    };
    let notice = s.setup.message().unwrap_or_default().to_owned();
    let model_ready = if s.model_message.is_empty() || s.model_message == "Loading models…" {
        None
    } else {
        Some(!s.models.is_empty())
    };
    let wizard = setup_wizard::SetupWizard {
        step: s.setup.step,
        model: &s.settings_model,
        server: &s.settings_server,
        agent: s.settings_agent,
        agents_found: &s.setup_agents_found,
        opencode_status: &opencode,
        model_status: &model_status,
        models: &s.models,
        default_model: s.default_model.as_ref(),
        model_picker_open: s.model_picker_open,
        model_search: &s.model_search,
        model_ready,
        mcp_status: &mcp_status,
        mcp_preview: &fragment,
        mcp_start_info: &start_info,
        mcp_start_confirmation: s.setup.start_confirmation,
        mcp_start_busy: s.setup.starting(),
        mcp_verify_warning: &verify_warning,
        mcp_verify_confirmation: s.setup.verify_confirmation,
        mcp_verify_busy: s.setup.verifying(),
        notice: &notice,
        show_manual: s.setup.show_manual,
        actions: setup_wizard::Actions {
            edit_model_search: setup_edit_model_search,
            edit_server: setup_edit_server,
            cycle_agent: AppState::setup_cycle_agent,
            toggle_model_picker: AppState::setup_toggle_model_picker,
            pick_model: AppState::setup_pick_model,
            pick_custom_model: AppState::setup_pick_custom_model,
            pick_variant: AppState::setup_pick_variant,
            refresh_models: AppState::setup_refresh_models,
            default_model: AppState::setup_default_model,
            save_settings: AppState::setup_save_settings,
            check_mcp: AppState::setup_check_connection,
            review_start: AppState::setup_review_start,
            cancel_start: AppState::setup_cancel_start,
            confirm_start: AppState::setup_confirm_start,
            review_verify: AppState::setup_review_verify,
            cancel_verify: AppState::setup_cancel_verify,
            confirm_verify: AppState::setup_verify_connection,
            copy_instructions: AppState::setup_copy_instructions,
            toggle_manual: AppState::setup_toggle_manual,
            previous_page: AppState::setup_previous_page,
            next_page: AppState::setup_next_page,
            skip: AppState::setup_skip,
            close: AppState::close_setup_guide,
        },
    };
    setup_wizard::view(w, h, p, &wizard)
}

fn setup_edit_model_search(s: &mut AppState) -> &mut rune::TextEdit {
    &mut s.model_search
}

fn setup_edit_server(s: &mut AppState) -> &mut rune::TextEdit {
    &mut s.settings_server
}

/// The commands that apply to the current selection, via `AppState::can`.
const MENU: &[(&str, Command)] = &[
    ("Edit text", Command::EditSource),
    ("Delete", Command::Delete),
    ("Duplicate", Command::Duplicate),
    ("Chart this", Command::ChartThis),
    ("Copy", Command::Copy),
    ("Cut", Command::Cut),
    ("Paste", Command::Paste),
    ("Paste as…", Command::PasteAs),
    ("Bring to front", Command::BringToFront),
    ("Bring forward", Command::BringForward),
    ("Send backward", Command::SendBackward),
    ("Send to back", Command::SendToBack),
    ("Group", Command::Group),
    ("Ungroup", Command::Ungroup),
    ("Union shapes", Command::Boolean(BooleanOp::Union)),
    ("Intersect shapes", Command::Boolean(BooleanOp::Intersect)),
    ("Subtract shapes", Command::Boolean(BooleanOp::Subtract)),
    ("XOR shapes", Command::Boolean(BooleanOp::Xor)),
    ("Lock", Command::Lock),
    ("Unlock", Command::Unlock),
    ("Hide", Command::Hide),
    ("Show", Command::Show),
    ("Align left", Command::Align(Align2::Left)),
    ("Align centre", Command::Align(Align2::CenterH)),
    ("Align right", Command::Align(Align2::Right)),
    ("Align top", Command::Align(Align2::Top)),
    ("Align middle", Command::Align(Align2::CenterV)),
    ("Align bottom", Command::Align(Align2::Bottom)),
    ("Distribute horizontally", Command::DistributeHorizontal),
    ("Distribute vertically", Command::DistributeVertical),
    ("Match width", Command::MatchWidth),
    ("Match height", Command::MatchHeight),
    ("Match size", Command::MatchSize),
    ("Flip horizontal", Command::FlipHorizontal),
    ("Flip vertical", Command::FlipVertical),
    ("Paste style", Command::PasteStyle),
    ("Save as stamp", Command::SaveStamp),
    ("Make reusable component", Command::CreateComponent),
    ("Insert component", Command::InsertComponent),
    ("Update component from master", Command::UpdateComponents),
    ("Update all components", Command::UpdateAllComponents),
    ("Update master from instance", Command::AdoptComponent),
    ("Reset component", Command::ResetComponent),
    ("Detach component", Command::DetachComponent),
    ("Components", Command::ComponentLibrary),
    ("Stop tracing", Command::StopTracing),
    ("Change look", Command::ChangeIconLook),
    ("Change shape…", Command::ChangeShape),
    ("Release pinned segment", Command::UnpinSegment),
    ("Renumber pins", Command::RenumberPins),
    ("Edit pin note", Command::EditPinNote),
    (
        "Insert lane above or left",
        Command::InsertLane { after: false },
    ),
    (
        "Insert lane below or right",
        Command::InsertLane { after: true },
    ),
    ("Move lane up or left", Command::MoveLane { later: false }),
    ("Move lane down or right", Command::MoveLane { later: true }),
    ("Add / edit link…", Command::EditLink),
    ("Open link", Command::OpenLink),
    ("Remove link", Command::RemoveLink),
];

fn context_menu(s: &AppState, at: [f32; 2], w: f32, h: f32, p: &Palette) -> El {
    let width = p.sp(224.0).max(180.0).min((w - 16.0).max(140.0));
    let items: Vec<_> = MENU.iter().filter(|(_, cmd)| s.can(cmd)).collect();
    let row_h = p.sp(32.0).max(26.0);
    let height = (items.len() as f32 * row_h + 12.0).max(32.0);
    let x = at[0].min((w - width - 8.0).max(8.0));
    let y = at[1].min((h - height - 8.0).max(8.0));
    let mut body = col()
        .key("context-menu-list")
        .w_full()
        .padding(p.sp(6.0).max(4.0))
        .gap(1.0);
    if items.is_empty() {
        body = body.child(small(p, "No actions here"));
    }
    for (label, command) in items {
        let command = command.clone();
        body = body.child(
            row()
                .key(format!("context-{label}"))
                .w_full()
                .px(p.sp(10.0).max(7.0))
                .py(p.sp(7.0).max(4.0))
                .radius(p.sp(6.0).max(4.0))
                .role("menuitem")
                .label(*label)
                .focusable(true)
                .child(text(*label).font(p.font_body()).color(p.ink).truncate())
                .on_press(move |s: &mut AppState, tx: &mut rune::Tx| {
                    s.context_menu = None;
                    s.run(command.clone(), tx);
                }),
        );
    }
    panel(p)
        .key("context-menu")
        .absolute(x, y)
        .w(width)
        .max_h((h - y - 8.0).max(40.0))
        .child(scroll_body("context-menu-scroll", body))
}

#[cfg(test)]
mod palette_tests {
    use super::*;
    use crate::themes::Chrome;

    fn hex(text: &str) -> Color {
        rune::color::hex(text).expect("a colour")
    }

    /// The window's chrome for Crtalo's own palettes is exactly what it was before themes.
    #[test]
    fn crtalo_palettes_are_todays_palette() {
        let light = Palette::from_chrome(&Chrome::crtalo(false));
        assert_eq!(light.ink, hex("#282839"));
        assert_eq!(light.muted, hex("#656378"));
        assert_eq!(light.accent, hex("#5541bf"));
        assert_eq!(light.border, hex("#e2dfef"));
        assert_eq!(light.wash, hex("#eeebff"));
        assert_eq!(light.panel, hex("#ffffff"));
        assert_eq!(light.shadow, hex("#c8c1df").alpha(0.25));
        assert!(!light.dark);

        let dark = Palette::from_chrome(&Chrome::crtalo(true));
        assert_eq!(dark.ink, hex("#f0eef8"));
        assert_eq!(dark.muted, hex("#b8b2ca"));
        assert_eq!(dark.accent, hex("#bda9ff"));
        assert_eq!(dark.border, hex("#494358"));
        assert_eq!(dark.wash, hex("#40345d"));
        assert_eq!(dark.panel, hex("#282530"));
        assert_eq!(dark.shadow, hex("#000000").alpha(0.4));
        assert!(dark.dark);
    }
}
