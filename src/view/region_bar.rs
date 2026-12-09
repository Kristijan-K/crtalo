//! The bar beside a marked region: what it holds, and what to do with only that.
use super::{Palette, button, panel, small};
use crate::app::{AppState, Modal};
use rune::{El, row};

const BAR_W: f32 = 412.0;
const BAR_H: f32 = 48.0;

/// Mounts the bar under the region (above it when there is no room), or returns `root` when no
/// region is marked or the person is busy with something else.
pub(super) fn bar(
    root: El,
    s: &AppState,
    w: f32,
    h: f32,
    minimap_shown: bool,
    p: &Palette,
) -> El {
    let Some(region) = s.region else {
        return root;
    };
    if s.modal != Modal::None {
        return root;
    }
    let [x0, y0] = s.world_to_screen(region[0], region[1]);
    let [_, y1] = s.world_to_screen(region[2], region[3]);
    let left_edge = if super::style_panel::is_shown(s) {
        20.0 + super::style_panel::panel_width(p.scale) + 8.0
    } else {
        8.0
    };
    let right_edge = if s.ai_panel.open {
        w - super::ai_panel::panel_width(w, p.scale) - 20.0 - 8.0
    } else if s.layers_panel {
        w - super::layers::panel_width(p.scale) - 20.0 - 8.0
    } else if s.versions.open {
        w - super::history::panel_width(p.scale) - 16.0 - 8.0
    } else {
        w - 8.0
    };
    let bar_w = (BAR_W * p.scale)
        .round()
        .min((right_edge - left_edge).max(180.0));
    let bar_h = (BAR_H * p.scale).round().max(38.0);
    let x = x0.clamp(left_edge, (right_edge - bar_w).max(left_edge));

    let top_bound = if super::toolbar::placement(w).y >= 60.0 {
        130.0
    } else {
        76.0
    };
    let bottom_bound = if minimap_shown && x + bar_w > w - super::minimap::MINIMAP_W - 28.0 {
        h - super::minimap::MINIMAP_H - 32.0
    } else {
        h - 76.0
    };
    let max_y = (bottom_bound - bar_h).max(top_bound);
    let below = y1 + 10.0;
    let above = y0 - bar_h - 10.0;
    let y = if below + bar_h <= bottom_bound {
        below.clamp(top_bound, max_y)
    } else if above >= top_bound && above <= max_y {
        above
    } else {
        below.clamp(top_bound, max_y)
    };
    let name = s
        .scope_name()
        .unwrap_or_else(|| "Region · 0 objects".to_owned());
    let empty = s.region_ids().is_empty();
    let mut tidy = button(p, "Tidy", false).key("region-tidy");
    let make_scene = button(p, "Make scene", false)
        .key("region-make-scene")
        .label("Make the marked region a scene")
        .on_press(|s: &mut AppState| s.make_scene_from_region());
    let mut ask = button(p, "Ask AI", true).key("region-ai");
    if !empty {
        tidy = tidy.on_press(|s: &mut AppState| s.tidy_scope());
    }
    ask = ask.on_press(|s: &mut AppState| s.ask_ai_in_scope());
    root.child(
        panel(p)
            .key("region-bar")
            .absolute(x, y)
            .w(bar_w)
            .h(bar_h)
            .px(p.sp(10.0).max(6.0))
            .child(
                row()
                    .gap(p.sp(8.0).max(4.0))
                    .items_center()
                    .h_full()
                    .child(small(p, name).key("region-label").truncate().grow(1.0))
                    .child(tidy)
                    .child(make_scene)
                    .child(ask)
                    .child(
                        button(p, "×", false)
                            .key("region-clear")
                            .label("Clear region")
                            .on_press(|s: &mut AppState| s.clear_region()),
                    ),
            ),
    )
}
