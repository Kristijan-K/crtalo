//! The bar beside a marked region: what it holds, and what to do with only that.
use super::{Palette, button, panel, small};
use crate::app::{AppState, Modal};
use rune::{El, row};

/// Where the style panel on the left ends. It shows whenever something is selected, and a region
/// that holds elements selects them, so the bar stays to its right.
const STYLE_EDGE: f32 = 236.0;
const BAR_W: f32 = 412.0;
const BAR_H: f32 = 48.0;

/// Mounts the bar under the region (above it when there is no room), or returns `root` when no
/// region is marked or the person is busy with something else.
pub(super) fn bar(root: El, s: &AppState, w: f32, h: f32, p: &Palette) -> El {
    let Some(region) = s.region else {
        return root;
    };
    if s.modal != Modal::None || s.active_session.is_some() {
        return root;
    }
    let [x0, y0] = s.world_to_screen(region[0], region[1]);
    let [_, y1] = s.world_to_screen(region[2], region[3]);
    let least = if s.selected.is_empty() {
        8.0
    } else {
        STYLE_EDGE + 8.0
    };
    let x = x0.clamp(least, (w - BAR_W - 8.0).max(least));
    let below = y1 + 10.0;
    let y = if below + BAR_H <= h - 80.0 {
        below
    } else if y0 - BAR_H - 10.0 >= 80.0 {
        y0 - BAR_H - 10.0
    } else {
        (h - BAR_H - 90.0).max(80.0)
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
            .w(BAR_W)
            .h(BAR_H)
            .px(10.0)
            .child(
                row()
                    .gap(8.0)
                    .items_center()
                    .h_full()
                    .child(small(p, name).key("region-label"))
                    .child(rune::el().grow(1.0))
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
