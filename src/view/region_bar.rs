//! The bar beside what is being worked on: a marked region, or a selection of two or more
//! elements. Both offer Tidy (no AI) and Ask AI about exactly that scope.
use super::{Palette, button, panel, small};
use crate::app::{AppState, Modal, Tool};
use crate::boolean_ops::BooleanOp;
use rune::{El, col, row};

const BAR_W: f32 = 472.0;
const BAR_H: f32 = 48.0;
/// Extra height of the boolean row under the selection bar, when the selection can combine.
const BOOLEAN_ROW_H: f32 = 36.0;

/// Mounts the bar under the region or selection (above it when there is no room), or returns
/// `root` when there is nothing to act on or the person is busy with something else.
pub(super) fn bar(root: El, s: &AppState, w: f32, h: f32, minimap_shown: bool, p: &Palette) -> El {
    if s.modal != Modal::None {
        return root;
    }
    if let Some(region) = s.region {
        let at = placement(s, region, w, h, minimap_shown, p);
        return root.child(region_panel(s, at, p));
    }
    match s.selection_world_bounds() {
        Some(rect) if selection_shown(s) => {
            let at = placement(s, rect, w, h, minimap_shown, p);
            root.child(selection_panel(s, at, p))
        }
        _ => root,
    }
}

/// The selection bar is offered for two or more selected elements, with the Select tool, and
/// nothing else in the way: no gesture, no text being edited, no pan or move. A single element's
/// own bars (picture, chart, table) never reach here because they need exactly one element.
fn selection_shown(s: &AppState) -> bool {
    s.tool == Tool::Select
        && s.selected.len() >= 2
        && s.region.is_none()
        && !s.is_gesture_active()
        && s.editing_target().is_none()
        && !s.is_moving_or_panning()
}

/// Where a bar for the world `rect` goes: `[x, y, width, height]` in screen points, under the
/// rect and above it when there is no room, kept clear of the open side panels.
fn placement(
    s: &AppState,
    rect: [f32; 4],
    w: f32,
    h: f32,
    minimap_shown: bool,
    p: &Palette,
) -> [f32; 4] {
    let [x0, y0] = s.world_to_screen(rect[0], rect[1]);
    let [_, y1] = s.world_to_screen(rect[2], rect[3]);
    let (left_edge, right_edge) = clear_span(s, w, p);
    let bar_w = (BAR_W * p.scale)
        .round()
        .min((right_edge - left_edge).max(180.0));
    let extra = if shows_boolean(s, bar_w, p) {
        BOOLEAN_ROW_H
    } else {
        0.0
    };
    let bar_h = ((BAR_H + extra) * p.scale).round().max(38.0);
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
    [x, y, bar_w, bar_h]
}

/// The horizontal span, `[left, right]` in screen points, that a floating bar may use: between the
/// open side panels (the style panel on the left; the layout, AI, layers or history panel on the
/// right), so a bar never covers one. Shared by every bar that floats over the canvas.
pub(super) fn clear_span(s: &AppState, w: f32, p: &Palette) -> (f32, f32) {
    let inset = super::images::inset(s, w, p);
    let right = right_edge(s, w, p);
    let left = if super::style_panel::is_shown(s) && super::style_panel::fits(s, w, p) {
        inset.max(20.) + super::style_panel::panel_width(p.scale) + 8.0
    } else {
        inset.max(8.)
    };
    (left, right)
}

pub(super) fn right_edge(s: &AppState, w: f32, p: &Palette) -> f32 {
    if s.inspect.open {
        w - super::inspect_panel::panel_width(p.scale) - 24.
    } else if s.automation.open {
        w - super::automation_panel::panel_width(w, p.scale) - 28.
    } else if s.layoutui.open {
        w - super::layoutui::panel_width(w, p.scale) - 20.0 - 8.0
    } else if s.ai_panel.open {
        w - super::ai_panel::panel_width(w, p.scale) - 20.0 - 8.0
    } else if s.layers_panel {
        w - super::layers::panel_width(p.scale) - 20.0 - 8.0
    } else if s.versions.open {
        w - super::history::panel_width(p.scale) - 16.0 - 8.0
    } else {
        w - 8.0
    }
}

/// The panel frame shared by both bars, placed at `at`.
fn frame(p: &Palette, key: &str, at: [f32; 4], content: El) -> El {
    let [x, y, bar_w, bar_h] = at;
    panel(p)
        .key(key)
        .absolute(x, y)
        .w(bar_w)
        .h(bar_h)
        .px(p.sp(10.0).max(6.0))
        .child(content)
}

fn region_panel(s: &AppState, at: [f32; 4], p: &Palette) -> El {
    let name = s
        .scope_name()
        .unwrap_or_else(|| "Region · 0 objects".to_owned());
    let empty = s.region_ids().is_empty();
    let mut tidy = button(p, "Tidy", false).key("region-tidy");
    let layout = button(p, "Layout", false)
        .key("region-layout")
        .label("Auto-layout the region")
        .on_press(|s: &mut AppState| s.open_auto_layout());
    let make_scene = button(p, "Make scene", false)
        .key("region-make-scene")
        .label("Make the marked region a scene")
        .on_press(|s: &mut AppState| s.make_scene_from_region());
    let mut ask = button(p, "Ask AI", true).key("region-ai");
    if !empty {
        tidy = tidy.on_press(|s: &mut AppState| s.tidy_scope());
    }
    ask = ask.on_press(|s: &mut AppState| s.ask_ai_in_scope());
    frame(
        p,
        "region-bar",
        at,
        row()
            .gap(p.sp(8.0).max(4.0))
            .items_center()
            .h_full()
            .child(small(p, name).key("region-label").truncate().grow(1.0))
            .child(tidy)
            .child(layout)
            .child(make_scene)
            .child(ask)
            .child(
                button(p, "×", false)
                    .key("region-clear")
                    .label("Clear region")
                    .on_press(|s: &mut AppState| s.clear_region()),
            ),
    )
}

/// Whether the selection bar grows a boolean row: a combinable selection (see
/// AppState::can_boolean) and enough width for four buttons. On a narrow window the row is
/// hidden and the operations stay reachable from the context menu and Alt+Shift+U/I/S/O.
fn shows_boolean(s: &AppState, bar_w: f32, p: &Palette) -> bool {
    s.region.is_none() && bar_w >= 330.0 * p.scale && s.can_boolean()
}

fn selection_panel(s: &AppState, at: [f32; 4], p: &Palette) -> El {
    let name = format!("Selection · {} objects", s.selected.len());
    let tidy = button(p, "Tidy", false)
        .key("selection-tidy")
        .on_press(|s: &mut AppState| s.tidy_scope());
    let layout = button(p, "Layout", false)
        .key("selection-layout")
        .label("Auto-layout the selection")
        .on_press(|s: &mut AppState| s.open_auto_layout());
    let ask = button(p, "Ask AI", true)
        .key("selection-ai")
        .on_press(|s: &mut AppState| s.ask_ai_in_scope());
    let main = row()
        .gap(p.sp(8.0).max(4.0))
        .items_center()
        .w_full()
        .child(small(p, name).key("selection-label").truncate().grow(1.0))
        .child(tidy)
        .child(layout)
        .child(ask)
        .child(
            button(p, "×", false)
                .key("selection-clear")
                .label("Clear selection")
                .on_press(|s: &mut AppState| s.clear_selection()),
        );
    if !shows_boolean(s, at[2], p) {
        return frame(p, "selection-bar", at, main.h_full());
    }
    let mut boolean_row = row()
        .gap(p.sp(6.0).max(3.0))
        .items_center()
        .w_full()
        .child(small(p, "Shape").key("selection-boolean-label"));
    for op in BooleanOp::ALL {
        boolean_row = boolean_row.child(boolean_button(p, *op));
    }
    frame(
        p,
        "selection-bar",
        at,
        col()
            .w_full()
            .h_full()
            .gap(p.sp(4.0).max(2.0))
            .child(main.h((BAR_H * p.scale).round().max(38.0) - 8.0))
            .child(boolean_row.h((BOOLEAN_ROW_H * p.scale).round().max(28.0) - 4.0)),
    )
}

/// One boolean operation button in the selection bar's second row.
fn boolean_button(p: &Palette, op: BooleanOp) -> El {
    let key = format!("selection-boolean-{}", op.name());
    button(p, op.label(), false)
        .key(key)
        .label(format!("{} shapes", op.label()))
        .on_press(move |s: &mut AppState| {
            s.boolean_selected(op);
        })
}

#[cfg(test)]
mod tests {
    use crate::app::tests::{rt_for, state};
    use crate::app::{AppState, Tool};
    use crate::scene::Element;
    use rune::Runtime;

    fn has(rt: &Runtime<AppState>, key: &str) -> bool {
        rt.elements().iter().any(|e| e.key.as_deref() == Some(key))
    }

    fn click(rt: &mut Runtime<AppState>, key: &str) {
        let [x, y, w, h] = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("{key} is not on screen"))
            .rect;
        rt.pointer_down(x + w / 2.0, y + h / 2.0);
        rt.pointer_up(x + w / 2.0, y + h / 2.0);
        rt.frame(0.02);
    }

    /// A box of 96 by 48 at `(x, y)` with the id `id`.
    fn boxed(id: &str, x: f32, y: f32) -> Element {
        let mut e = Element::new("rect", x, y);
        e.id = id.into();
        e.w = 96.0;
        e.h = 48.0;
        e
    }

    /// Two untidy boxes on the canvas, and a third one far away.
    fn three_boxes() -> AppState {
        let mut s = state();
        s.store.document.elements.push(boxed("a", 213.0, 301.0));
        s.store.document.elements.push(boxed("b", 389.0, 313.0));
        s.store.document.elements.push(boxed("c", 800.0, 300.0));
        s
    }

    fn select(rt: &mut Runtime<AppState>, ids: &[&str]) {
        rt.state.selected = ids.iter().map(|id| id.to_string()).collect();
        rt.frame(0.02);
    }

    #[test]
    fn the_bar_is_absent_with_no_selection_or_only_one_element() {
        let mut rt = rt_for(three_boxes());
        assert!(!has(&rt, "selection-bar"), "nothing is selected");
        select(&mut rt, &["a"]);
        assert!(!has(&rt, "selection-bar"), "one element has its own bars");
        assert!(!has(&rt, "region-bar"));
    }

    #[test]
    fn two_selected_elements_get_tidy_ask_ai_and_clear_but_no_make_scene() {
        let mut rt = rt_for(three_boxes());
        select(&mut rt, &["a", "b"]);
        assert!(has(&rt, "selection-bar"));
        assert!(has(&rt, "selection-label"));
        assert!(has(&rt, "selection-tidy"));
        assert!(has(&rt, "selection-ai"));
        assert!(has(&rt, "selection-clear"));
        assert!(!has(&rt, "selection-make-scene"));
        assert!(!has(&rt, "region-bar"), "no region is marked");
    }

    #[test]
    fn tidy_on_a_selection_levels_only_the_selected_elements() {
        let mut rt = rt_for(three_boxes());
        select(&mut rt, &["a", "b"]);
        let before = rt.state.store.document.clone();
        click(&mut rt, "selection-tidy");
        let after = &rt.state.store.document;
        assert_ne!(*after, before, "Tidy changed the drawing");
        let find = |id: &str| after.elements.iter().find(|e| e.id == id).unwrap().clone();
        let (a, b) = (find("a"), find("b"));
        assert_eq!(
            a.y + a.h / 2.0,
            b.y + b.h / 2.0,
            "the two selected boxes are level"
        );
        assert_eq!(
            find("c"),
            before
                .elements
                .iter()
                .find(|e| e.id == "c")
                .unwrap()
                .clone(),
            "the unselected box does not move"
        );
        assert!(rt.state.status.starts_with("Tidied"), "{}", rt.state.status);
        assert!(rt.state.store.undo(), "Tidy is one undo step");
        assert_eq!(rt.state.store.document, before);
    }

    #[test]
    fn the_clear_button_empties_the_selection_and_the_bar_goes() {
        let mut rt = rt_for(three_boxes());
        select(&mut rt, &["a", "b"]);
        click(&mut rt, "selection-clear");
        assert!(rt.state.selected.is_empty());
        assert!(!has(&rt, "selection-bar"));
    }

    #[test]
    fn a_marked_region_keeps_its_own_bar_and_wins_over_the_selection_bar() {
        let mut s = three_boxes();
        s.set_region([180.0, 270.0, 520.0, 400.0]);
        let mut rt = rt_for(s);
        rt.frame(0.02);
        assert!(has(&rt, "region-bar"), "the region bar shows");
        assert!(has(&rt, "region-make-scene"));
        assert!(!has(&rt, "selection-bar"), "the selection bar does not");
    }

    #[test]
    fn the_bar_waits_while_a_gesture_or_a_modal_is_up_and_the_tool_is_not_select() {
        let with_tool = |tool: Tool| {
            let mut s = three_boxes();
            s.selected = vec!["a".into(), "b".into()];
            s.tool = tool;
            rt_for(s)
        };
        assert!(has(&with_tool(Tool::Select), "selection-bar"));
        assert!(
            !has(&with_tool(Tool::Rect), "selection-bar"),
            "only the Select tool offers it"
        );

        let mut s = three_boxes();
        s.selected = vec!["a".into(), "b".into()];
        s.modal = crate::app::Modal::Settings;
        assert!(!has(&rt_for(s), "selection-bar"), "a modal covers it");
    }

    #[test]
    fn two_combinable_shapes_get_boolean_buttons_that_apply() {
        let mut s = three_boxes();
        // Move b exactly onto a so the union is one piece.
        let a_at = {
            let a = s
                .store
                .document
                .elements
                .iter()
                .find(|e| e.id == "a")
                .unwrap();
            (a.x, a.y)
        };
        let b = s
            .store
            .document
            .elements
            .iter_mut()
            .find(|e| e.id == "b")
            .unwrap();
        b.x = a_at.0;
        b.y = a_at.1;
        let mut rt = rt_for(s);
        select(&mut rt, &["a", "b"]);
        assert!(has(&rt, "selection-boolean-label"));
        for key in [
            "selection-boolean-union",
            "selection-boolean-intersect",
            "selection-boolean-subtract",
            "selection-boolean-xor",
        ] {
            assert!(has(&rt, key), "{key} is on the bar");
        }
        click(&mut rt, "selection-boolean-union");
        let ids: Vec<&str> = rt
            .state
            .store
            .document
            .elements
            .iter()
            .map(|e| e.id.as_str())
            .collect();
        assert_eq!(ids.len(), 2, "one result plus the unselected box: {ids:?}");
        assert!(rt.state.status.starts_with("Union"), "{}", rt.state.status);
        assert!(rt.state.store.undo(), "the union is one undo step");
    }

    #[test]
    fn no_boolean_row_without_two_combinable_shapes() {
        let mut lone = rt_for(three_boxes());
        select(&mut lone, &["a"]);
        assert!(!has(&lone, "selection-bar"));
        assert!(!has(&lone, "selection-boolean-union"));

        let mut rt = rt_for(three_boxes());
        select(&mut rt, &["a", "b"]);
        assert!(
            has(&rt, "selection-boolean-union"),
            "two shapes can combine"
        );

        // With b locked from the start only one operand remains: the bar stays, the row never comes.
        let mut locked_state = three_boxes();
        locked_state
            .store
            .document
            .elements
            .iter_mut()
            .find(|e| e.id == "b")
            .unwrap()
            .locked = true;
        let mut locked_rt = rt_for(locked_state);
        select(&mut locked_rt, &["a", "b"]);
        assert!(has(&locked_rt, "selection-bar"), "the bar itself stays");
        assert!(
            !has(&locked_rt, "selection-boolean-union"),
            "one operand cannot combine"
        );
    }
}
