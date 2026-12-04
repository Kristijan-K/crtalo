//! The window: canvas, chrome, style panel and dialogs.
mod canvas;
mod chrome;
mod modal;
mod style_panel;
mod toolbar;

use crate::app::{AppState, Modal, Popover};
use crate::render::{Theme, overlay};
use rune::tok::{self, type_};
use rune::{Color, Cx, El, col, el, text};

#[derive(Clone, Copy)]
pub(super) struct Palette {
    pub(super) ink: Color,
    pub(super) muted: Color,
    pub(super) accent: Color,
    pub(super) border: Color,
    pub(super) wash: Color,
    pub(super) shadow: Color,
    pub(super) panel: Color,
    pub(super) dark: bool,
}
impl Palette {
    pub(super) fn new(dark: bool) -> Self {
        let c = |light: &str, dark_color: &str| {
            rune::color::hex(if dark { dark_color } else { light }).unwrap()
        };
        Self {
            ink: c("#282839", "#f0eef8"),
            muted: c("#656378", "#b8b2ca"),
            accent: c("#5541bf", "#bda9ff"),
            border: c("#e2dfef", "#494358"),
            wash: c("#eeebff", "#40345d"),
            panel: c("#ffffff", "#282530"),
            shadow: c("#c8c1df", "#000000").alpha(if dark { 0.4 } else { 0.25 }),
            dark,
        }
    }
}

pub(super) fn small(p: &Palette, s: impl Into<String>) -> El {
    text(s.into()).font(type_::LABEL).color(p.muted)
}

pub(super) fn panel(p: &Palette) -> El {
    col()
        .fill(p.panel)
        .border(1.0, p.border)
        .radius(12.0)
        .shadow(3.0, 12.0, p.shadow)
}

pub(super) fn button(p: &Palette, label: impl Into<String>, active: bool) -> El {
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

pub(super) fn title(p: &Palette, s: impl Into<String>) -> El {
    text(s.into())
        .font(tok::TextStyle::new(18.0, 650.0))
        .color(p.ink)
}

pub fn view(s: &AppState, cx: &mut Cx<AppState>) -> El {
    let p = Palette::new(cx.env().system_dark);
    let layout = cx.layout("root").unwrap_or([0.0, 0.0, 1200.0, 800.0]);
    // The editor's panels need some room; a picture is exactly the size asked for.
    let least = if s.canvas_only {
        [1.0, 1.0]
    } else {
        [420.0, 350.0]
    };
    let w = layout[2].max(least[0]);
    let h = layout[3].max(least[1]);
    s.dark.set(p.dark);
    let viewport = s.drawn_viewport([w, h]);
    let context = s.render_context(&viewport, [w, h], p.dark);
    let theme = Theme::new(s.drawn_document(), &context);
    let mut root = el()
        .key("root")
        .w_full()
        .h_full()
        .fill(theme.paper)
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

    // The canvas follows its paper, which need not match the app's theme.
    let canvas_palette = Palette::new(theme.dark);
    if !(s.canvas_only && s.headless.plain) {
        root = root.child(canvas::grid(&context, &canvas_palette));
    }
    root = root.child(canvas::document(s, &context, &theme, &canvas_palette));
    if s.canvas_only && s.headless.grid_overlay {
        root = root.child(overlay::grid(&viewport, [w, h]));
    }
    if s.canvas_only {
        return root;
    }
    root = chrome::chrome(root, s, w, h, &p);
    root = style_panel::panel_view(root, s, h, &p);
    root = chrome::status(root, s, &p);
    if s.popover.is_some() {
        root = root.child(
            el()
                .key("popover-scrim")
                .absolute(0.0, 0.0)
                .size(w, h)
                .on_press(|s: &mut AppState| s.popover = None),
        );
    }
    match s.popover {
        Some(Popover::FileMenu) => root = root.child(toolbar::file_menu(&p)),
        Some(Popover::BrushFlyout) => root = root.child(toolbar::brush_flyout(s, &p)),
        Some(Popover::PaletteSets) => root = root.child(style_panel::palette_set_popover(&p)),
        _ => {}
    }
    if s.modal != Modal::None {
        root = root.child(modal::modal(s, w, h, &p));
    }
    root
}
