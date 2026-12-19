//! The chooser beside the last paste: the other readings of the same text, the current one
//! highlighted. Escape, the next edit or eight seconds dismiss it.
use super::{Palette, panel, small};
use crate::app::AppState;
use crate::app::paste::PasteChoice;
use rune::tok::type_;
use rune::{Cx, El, col, row, text};

/// Space kept between the chooser and the pasted content, and between it and the window's edge.
const GAP: f32 = 12.0;
const MARGIN: f32 = 8.0;

/// Where the chooser goes, given the pasted content's screen rectangle `[left, top, right,
/// bottom]`, the chooser's `[width, height]` and the window's size. Prefer the right, left,
/// bottom, then top with a little breathing room. If that won't fit, use the same sides flush to
/// the content or window edges. Only overlap when there is no completely clear position.
pub(super) fn place(content: [f32; 4], size: [f32; 2], window: [f32; 2]) -> [f32; 2] {
    let [left, top, right, bottom] = content;
    let [width, height] = size;
    let [w, h] = window;
    for (gap, margin) in [(GAP, MARGIN), (0.0, 0.0)] {
        let fits = |[x, y]: &[f32; 2]| {
            *x >= margin && *y >= margin && *x + width <= w - margin && *y + height <= h - margin
        };
        // Along each side the chooser can slide to remain in the viewport.
        let x = left.clamp(margin, (w - width - margin).max(margin));
        let y = top.clamp(margin, (h - height - margin).max(margin));
        let candidates = [
            [right + gap, y],
            [left - gap - width, y],
            [x, bottom + gap],
            [x, top - gap - height],
        ];
        if let Some(at) = candidates.into_iter().find(fits) {
            return at;
        }
    }
    // The overlap of two axis-aligned rectangles is the product of their horizontal and
    // vertical overlaps. Each factor is minimised at an end of its allowed interval, so one
    // of the four window corners gives the global minimum, including content offscreen.
    let max_x = (w - width).max(0.0);
    let max_y = (h - height).max(0.0);
    let overlap = |[x, y]: [f32; 2]| {
        ((x + width).min(right) - x.max(left)).max(0.0)
            * ((y + height).min(bottom) - y.max(top)).max(0.0)
    };
    [[max_x, 0.0], [0.0, 0.0], [max_x, max_y], [0.0, max_y]]
        .into_iter()
        .min_by(|a, b| overlap(*a).total_cmp(&overlap(*b)))
        .unwrap_or([0.0, 0.0])
}

/// Slide along a clear side to keep the chooser out from under the editor's floating panels.
/// If the panels leave no such place, content takes priority and the chooser floats above them.
fn place_avoiding(
    content: [f32; 4],
    size: [f32; 2],
    window: [f32; 2],
    obstacles: &[[f32; 4]],
) -> [f32; 2] {
    let [left, top, right, bottom] = content;
    let [width, height] = size;
    let [w, h] = window;
    for (gap, margin) in [(GAP, MARGIN), (0.0, 0.0)] {
        let sides = [
            right + gap,
            left - gap - width,
            bottom + gap,
            top - gap - height,
        ];
        for (side, fixed) in sides.into_iter().enumerate() {
            let vertical = side < 2;
            let (fixed_size, fixed_limit, along_size, along_limit, anchor) = if vertical {
                (width, w, height, h, top)
            } else {
                (height, h, width, w, left)
            };
            if fixed < margin
                || fixed + fixed_size > fixed_limit - margin
                || along_limit < along_size + 2.0 * margin
            {
                continue;
            }
            let max = along_limit - along_size - margin;
            let mut offsets = vec![anchor.clamp(margin, max)];
            for &[x, y, ow, oh] in obstacles {
                let (start, end) = if vertical { (y, y + oh) } else { (x, x + ow) };
                // Include a little separation as well as flush positions for a tight fit.
                for offset in [end + GAP, start - along_size - GAP, end, start - along_size] {
                    offsets.push(offset.clamp(margin, max));
                }
            }
            // Obstacle order must not send a chooser to the far side of the window when a
            // nearer clear spot exists along this same edge of the paste.
            offsets.sort_by(|a, b| (a - anchor).abs().total_cmp(&(b - anchor).abs()));
            for offset in offsets {
                let at = if vertical {
                    [fixed, offset]
                } else {
                    [offset, fixed]
                };
                let clear = obstacles.iter().all(|&[x, y, ow, oh]| {
                    at[0] + width <= x || x + ow <= at[0] || at[1] + height <= y || y + oh <= at[1]
                });
                if clear {
                    return at;
                }
            }
        }
    }
    place(content, size, window)
}

pub(super) fn paste_chooser(
    s: &AppState,
    w: f32,
    h: f32,
    p: &Palette,
    cx: &Cx<AppState>,
    viewport: &crate::scene::Viewport,
) -> Option<El> {
    let choice: &PasteChoice = s.live_paste_choice()?;
    let width = 180.0_f32;
    // Rune settles layout reads on the first frame and re-runs the view when the rows change.
    // Use the rendered size, not an estimate, so even a snug clear space is found.
    let size = cx
        .layout_size("paste-chooser")
        .unwrap_or([width, 44.0 + 36.0 * choice.alternatives().len() as f32]);
    let content =
        match crate::geometry::content_bounds(&s.store.document, |e| choice.ids.contains(&e.id)) {
            Some([x0, y0, x1, y1]) => {
                let [l, t] = [
                    x0 * viewport.zoom + viewport.pan_x,
                    y0 * viewport.zoom + viewport.pan_y,
                ];
                let [r, b] = [
                    x1 * viewport.zoom + viewport.pan_x,
                    y1 * viewport.zoom + viewport.pan_y,
                ];
                [l, t, r, b]
            }
            None => {
                let [x, y] = [
                    choice.at[0] * viewport.zoom + viewport.pan_x,
                    choice.at[1] * viewport.zoom + viewport.pan_y,
                ];
                [x, y, x, y]
            }
        };
    let obstacles: Vec<[f32; 4]> = if s.canvas_only || s.presenting() {
        Vec::new()
    } else {
        [
            "chrome-brand",
            "images-panel",
            "chrome-toolbar",
            "chrome-settings",
            "chrome-navigation",
            "minimap",
            "style-panel",
            "layers-panel",
            "history-panel",
            "ai-panel",
            "recovery-banner",
            "status",
            "error-banner",
            "image-tools",
        ]
        .into_iter()
        .filter_map(|key| cx.layout(key))
        .collect()
    };
    let [x, y] = place_avoiding(content, size, [w, h], &obstacles);
    let current = choice.current_row(choice.chosen);
    let mut body = col().key("paste-chooser-list").padding(6.0).gap(1.0);
    body = body.child(small(p, "Read the paste as"));
    for (label, format) in choice.alternatives() {
        let active = label == current;
        body = body.child(
            row()
                .key(format!("paste-choice-{label}"))
                .px(10.0)
                .py(7.0)
                .radius(6.0)
                .fill(if active { p.wash } else { p.panel })
                .role("menuitem")
                .label(label)
                .focusable(true)
                .child(
                    text(label)
                        .font(type_::BODY)
                        .color(if active { p.accent } else { p.ink }),
                )
                .on_press(move |s: &mut AppState| s.choose_paste(format)),
        );
    }
    Some(
        panel(p)
            .key("paste-chooser")
            .absolute(x, y)
            .w(width)
            .child(body),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{rect_at, state};
    use crate::import::Format;
    use rune::{Env, Key, KeyEvent, Mods, Runtime, WheelEvent};
    use std::time::Instant;

    const WINDOW: [f32; 2] = [1200.0, 800.0];
    const SIZE: [f32; 2] = [180.0, 152.0];

    fn overlaps(a: [f32; 4], x: f32, y: f32) -> bool {
        let b = [x, y, x + SIZE[0], y + SIZE[1]];
        a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
    }

    fn on_screen(at: [f32; 2]) -> bool {
        at[0] >= 0.0 && at[1] >= 0.0 && at[0] + SIZE[0] <= WINDOW[0] && at[1] + SIZE[1] <= WINDOW[1]
    }

    fn chooser_runtime(content: [f32; 4]) -> Runtime<AppState> {
        let mut s = state();
        let mut e = rect_at("paste", content[0] + 1.0, content[1] + 1.0);
        e.w = content[2] - content[0] - 2.0;
        e.h = content[3] - content[1] - 2.0;
        s.store.document.elements.push(e);
        s.selected = vec!["paste".into()];
        s.paste_choice = Some(PasteChoice {
            chart: false,
            revision: s.store.revision,
            text: "flowchart LR\n A --> B".into(),
            at: [0.0, 0.0],
            block: None,
            shapes: Some(Format::Mermaid),
            markdown: false,
            chosen: Format::Mermaid,
            shown: Instant::now(),
            ids: vec!["paste".into()],
            from_html: false,
        });
        let mut rt = Runtime::new(
            s,
            crate::view::view,
            (900.0, 600.0),
            Env {
                system_dark: false,
                scale: 1.0,
            },
        );
        rt.frame(0.0);
        rt.frame(0.02);
        rt
    }

    fn chooser_rect(rt: &Runtime<AppState>) -> [f32; 4] {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("paste-chooser"))
            .unwrap()
            .rect
    }

    fn rect_for(rt: &Runtime<AppState>, key: &str) -> [f32; 4] {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap()
            .rect
    }

    fn intersect_rects([x, y, w, h]: [f32; 4], [a, b, c, d]: [f32; 4]) -> bool {
        x < a + c && a < x + w && y < b + d && b < y + h
    }

    #[test]
    fn headless_chooser_uses_the_clear_space_below_a_wide_paste() {
        let content = [-90.0, 50.0, 890.0, 330.0];
        let rt = chooser_runtime(content);
        let [x, y, width, height] = chooser_rect(&rt);
        assert!(x >= 0.0 && y >= 0.0 && x + width <= 900.0 && y + height <= 600.0);
        assert!(
            y >= content[3],
            "{content:?} -> {:?}",
            [x, y, width, height]
        );
    }

    #[test]
    fn headless_chooser_slides_away_from_chrome_without_covering_the_paste() {
        for content in [[-90.0, 50.0, 890.0, 330.0], [-40.0, 280.0, 940.0, 580.0]] {
            let rt = chooser_runtime(content);
            let rect = chooser_rect(&rt);
            assert!(
                !intersect_rects(rect, rect_for(&rt, "style-panel")),
                "chooser {rect:?} hidden by style panel"
            );
            assert!(
                rect[1] >= content[3] || rect[1] + rect[3] <= content[1],
                "chooser {rect:?} covers {content:?}"
            );
        }
    }

    #[test]
    fn headless_chooser_uses_its_actual_size_in_a_snug_gap() {
        let content = [0.0, 0.0, 900.0, 470.0];
        let rt = chooser_runtime(content);
        let rect = chooser_rect(&rt);
        assert!(
            rect[1] >= content[3],
            "chooser {rect:?} fits below {content:?}"
        );
        assert!(rect[1] + rect[3] <= 600.0);
    }

    #[test]
    fn headless_chooser_stays_clear_at_each_view_edge_in_a_small_window() {
        for content in [
            [0.0, 200.0, 300.0, 400.0],
            [600.0, 200.0, 900.0, 400.0],
            [250.0, 0.0, 550.0, 150.0],
            [250.0, 450.0, 550.0, 600.0],
        ] {
            let rt = chooser_runtime(content);
            let rect = chooser_rect(&rt);
            assert!(
                rect[0] >= 0.0
                    && rect[1] >= 0.0
                    && rect[0] + rect[2] <= 900.0
                    && rect[1] + rect[3] <= 600.0,
                "{rect:?}"
            );
            let content_rect = [
                content[0],
                content[1],
                content[2] - content[0],
                content[3] - content[1],
            ];
            assert!(
                !intersect_rects(rect, content_rect),
                "{content:?} -> {rect:?}"
            );
        }
    }

    #[test]
    fn avoiding_chrome_keeps_the_chooser_near_its_paste() {
        let rt = chooser_runtime([300.0, 450.0, 600.0, 600.0]);
        let [_, y, _, h] = chooser_rect(&rt);
        assert!(
            y + h >= 450.0,
            "the right-hand chooser should remain beside the paste, not jump to the top: {y}"
        );
    }

    #[test]
    fn headless_chooser_follows_the_paste_as_the_view_pans_and_zooms() {
        let mut rt = chooser_runtime([300.0, 180.0, 430.0, 280.0]);
        let before = chooser_rect(&rt);
        rt.wheel_event(WheelEvent::new(30.0, 40.0).at(800.0, 300.0));
        rt.frame(0.04);
        let panned = chooser_rect(&rt);
        assert_eq!([panned[0] - before[0], panned[1] - before[1]], [30.0, 40.0]);
        assert!(rt.state.live_paste_choice().is_some());

        rt.wheel_event(WheelEvent::new(0.0, 100.0).at(600.0, 350.0).mods(Mods {
            ctrl: true,
            ..Mods::default()
        }));
        rt.frame(0.06);
        let zoomed = chooser_rect(&rt);
        let v = &rt.state.store.document.viewport;
        assert!(v.zoom > 1.0);
        let expected = [430.0 * v.zoom + v.pan_x + GAP, 180.0 * v.zoom + v.pan_y];
        assert!(
            (zoomed[0] - expected[0]).abs() < 0.1 && (zoomed[1] - expected[1]).abs() < 0.1,
            "{zoomed:?} vs {expected:?}"
        );
        assert!(rt.state.live_paste_choice().is_some());
    }

    #[test]
    fn headless_canvas_only_uses_the_view_actually_drawn() {
        let mut rt = chooser_runtime([300.0, 180.0, 430.0, 280.0]);
        rt.state.canvas_only = true;
        rt.state.headless.view = Some([100.0, 100.0, 450.0, 300.0]);
        // A wheel event asks Rune for a new frame without editing the paste.
        rt.wheel_event(WheelEvent::new(0.0, 1.0).at(800.0, 300.0));
        rt.frame(0.04);
        let rect = chooser_rect(&rt);
        let v = rt.state.drawn_viewport([900.0, 600.0]);
        let expected = [430.0 * v.zoom + v.pan_x + GAP, 180.0 * v.zoom + v.pan_y];
        assert!(
            (rect[0] - expected[0]).abs() < 0.1 && (rect[1] - expected[1]).abs() < 0.1,
            "{rect:?} vs {expected:?}"
        );
    }

    #[test]
    fn a_real_wide_paste_keeps_its_chooser_clickable_and_undoable() {
        let mut rt = Runtime::new(
            state(),
            crate::view::view,
            (900.0, 600.0),
            Env {
                system_dark: false,
                scale: 1.0,
            },
        );
        rt.on_key = Some(crate::app::on_key);
        rt.frame(0.0);
        rt.pointer_move(400.0, 190.0);
        rt.frame(0.02);
        rt.paste(r#"[{"id":"one","kind":"rect","x":0,"y":0,"w":980,"h":280}]"#);
        rt.frame(0.04);
        assert!(rt.state.live_paste_choice().is_some());
        let [x, y, w, h] = rect_for(&rt, "paste-choice-Code");
        rt.pointer_down(x + w / 2.0, y + h / 2.0);
        rt.pointer_up(x + w / 2.0, y + h / 2.0);
        rt.frame(0.06);
        assert_eq!(
            rt.state.live_paste_choice().unwrap().chosen,
            Format::Code,
            "click switches reading and survives its internal undo"
        );
        rt.key(KeyEvent {
            key: Key::Command('z'),
            mods: Mods {
                cmd: true,
                ..Mods::default()
            },
        });
        rt.frame(0.08);
        assert!(
            rt.state.store.document.elements.is_empty(),
            "one user undo removes the whole paste"
        );
        assert!(
            rt.state.live_paste_choice().is_none(),
            "undo dismisses the chooser as before"
        );
    }

    #[test]
    fn the_least_overlap_fallback_remains_clickable_above_chrome() {
        let mut rt = Runtime::new(
            state(),
            crate::view::view,
            (900.0, 600.0),
            Env {
                system_dark: false,
                scale: 1.0,
            },
        );
        rt.frame(0.0);
        rt.pointer_move(490.0, 315.0);
        rt.frame(0.02);
        rt.paste(r#"[{"id":"one","kind":"rect","x":0,"y":0,"w":680,"h":470}]"#);
        rt.frame(0.04);
        let chooser = chooser_rect(&rt);
        assert!(
            intersect_rects(chooser, rect_for(&rt, "chrome-brand")),
            "fixture exercises the over-chrome fallback"
        );
        let [x, y, w, h] = rect_for(&rt, "paste-choice-Code");
        rt.pointer_down(x + w / 2.0, y + h / 2.0);
        rt.pointer_up(x + w / 2.0, y + h / 2.0);
        rt.frame(0.06);
        assert_eq!(rt.state.live_paste_choice().unwrap().chosen, Format::Code);
    }

    #[test]
    fn the_chooser_sits_right_of_the_content_when_there_is_room() {
        let content = [300.0, 300.0, 600.0, 500.0];
        let at = place(content, SIZE, WINDOW);
        assert_eq!(at, [600.0 + GAP, 300.0]);
        assert!(!overlaps(content, at[0], at[1]));
    }

    #[test]
    fn it_moves_left_when_the_content_is_at_the_right_edge() {
        let content = [900.0, 300.0, 1190.0, 500.0];
        let at = place(content, SIZE, WINDOW);
        assert_eq!(at, [900.0 - GAP - SIZE[0], 300.0]);
        assert!(!overlaps(content, at[0], at[1]));
        assert!(on_screen(at));
    }

    #[test]
    fn it_goes_below_when_the_content_fills_the_width() {
        let content = [8.0, 100.0, 1192.0, 400.0];
        let at = place(content, SIZE, WINDOW);
        assert_eq!(at, [8.0, 400.0 + GAP]);
        assert!(!overlaps(content, at[0], at[1]));
        assert!(on_screen(at));
    }

    #[test]
    fn it_goes_above_when_only_the_top_is_clear() {
        let content = [8.0, 200.0, 1192.0, 790.0];
        let at = place(content, SIZE, WINDOW);
        assert_eq!(at, [8.0, 200.0 - GAP - SIZE[1]]);
        assert!(on_screen(at));
    }

    #[test]
    fn a_small_window_still_keeps_the_chooser_on_screen() {
        let window = [400.0, 300.0];
        let content = [100.0, 100.0, 300.0, 250.0];
        let at = place(content, SIZE, window);
        assert!(at[0] >= 0.0 && at[1] >= 0.0);
        assert!(
            at[0] + SIZE[0] <= window[0] && at[1] + SIZE[1] <= window[1],
            "{at:?}"
        );
    }

    #[test]
    fn a_paste_off_the_top_left_is_placed_beside_it() {
        let content = [-50.0, -40.0, 20.0, 30.0];
        let at = place(content, SIZE, WINDOW);
        assert_eq!(at, [20.0 + GAP, MARGIN]);
        assert!(on_screen(at));
    }

    #[test]
    fn a_wide_paste_slides_the_chooser_below_even_if_its_left_edge_is_offscreen() {
        let window = [900.0, 600.0];
        let content = [-90.0, 50.0, 890.0, 330.0];
        let at = place(content, SIZE, window);
        assert!(at[0] >= 0.0 && at[0] + SIZE[0] <= window[0]);
        assert!(at[1] >= 0.0 && at[1] + SIZE[1] <= window[1]);
        assert!(!overlaps(content, at[0], at[1]), "{content:?} -> {at:?}");
    }

    #[test]
    fn the_edge_gap_is_optional_when_it_is_the_only_clear_space() {
        let window = [900.0, 600.0];
        for content in [
            [0.0, 0.0, 720.0, 600.0],
            [180.0, 0.0, 900.0, 600.0],
            [0.0, 0.0, 900.0, 448.0],
            [0.0, 152.0, 900.0, 600.0],
        ] {
            let at = place(content, SIZE, window);
            assert!(at[0] >= 0.0 && at[0] + SIZE[0] <= window[0]);
            assert!(at[1] >= 0.0 && at[1] + SIZE[1] <= window[1]);
            assert!(!overlaps(content, at[0], at[1]), "{content:?} -> {at:?}");
        }
    }

    #[test]
    fn when_the_paste_fills_most_of_the_view_it_chooses_the_least_overlap() {
        let window = [900.0, 600.0];
        let content = [150.0_f32, 80.0, 830.0, 550.0];
        let at = place(content, SIZE, window);
        let overlap = |[x, y]: [f32; 2]| {
            ((x + SIZE[0]).min(content[2]) - x.max(content[0])).max(0.0)
                * ((y + SIZE[1]).min(content[3]) - y.max(content[1])).max(0.0)
        };
        let best_corner = [[0.0, 0.0], [720.0, 0.0], [0.0, 448.0], [720.0, 448.0]]
            .into_iter()
            .map(overlap)
            .fold(f32::INFINITY, f32::min);
        assert!(
            overlap(at) <= best_corner,
            "{content:?} -> {at:?}: {} > {best_corner}",
            overlap(at)
        );
    }

    #[test]
    fn crowded_placements_never_overlap_if_any_clear_position_exists() {
        let size = [180.0, 120.0];
        let window = [900.0, 600.0];
        let obstacles = [[20.0, 130.0, 200.0, 390.0], [200.0, 20.0, 550.0, 50.0]];
        for left in [-100.0, 0.0, 150.0, 500.0, 800.0] {
            for top in [-100.0, 0.0, 80.0, 300.0, 500.0] {
                for width in [100.0, 500.0, 850.0, 1100.0] {
                    for height in [100.0, 350.0, 550.0, 800.0] {
                        let content = [left, top, left + width, top + height];
                        let overlap = |[x, y]: [f32; 2]| {
                            ((x + size[0]).min(content[2]) - x.max(content[0])).max(0.0)
                                * ((y + size[1]).min(content[3]) - y.max(content[1])).max(0.0)
                        };
                        let best = [[0.0, 0.0], [720.0, 0.0], [0.0, 480.0], [720.0, 480.0]]
                            .into_iter()
                            .map(overlap)
                            .fold(f32::INFINITY, f32::min);
                        let at = place_avoiding(content, size, window, &obstacles);
                        assert!(
                            at[0] >= 0.0
                                && at[1] >= 0.0
                                && at[0] + size[0] <= window[0]
                                && at[1] + size[1] <= window[1]
                        );
                        if best == 0.0 {
                            assert_eq!(overlap(at), 0.0, "{content:?} -> {at:?}");
                        } else {
                            assert!(overlap(at) <= best, "{content:?} -> {at:?}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn many_placements_never_cover_the_content_when_a_side_is_free() {
        for x in (0..1000).step_by(97) {
            for y in (0..700).step_by(83) {
                let content = [x as f32, y as f32, x as f32 + 150.0, y as f32 + 90.0];
                let at = place(content, SIZE, WINDOW);
                let free = [
                    content[2] + GAP + SIZE[0] <= WINDOW[0] - MARGIN,
                    content[0] - GAP - SIZE[0] >= MARGIN,
                    content[3] + GAP + SIZE[1] <= WINDOW[1] - MARGIN,
                    content[1] - GAP - SIZE[1] >= MARGIN,
                ];
                if free.iter().any(|f| *f) {
                    assert!(!overlaps(content, at[0], at[1]), "{content:?} -> {at:?}");
                    assert!(on_screen(at), "{content:?} -> {at:?}");
                }
            }
        }
    }
}
