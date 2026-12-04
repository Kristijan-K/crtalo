//! The chooser beside the last paste: the other readings of the same text, the current one
//! highlighted. Escape, the next edit or eight seconds dismiss it.
use super::{Palette, panel, small};
use crate::app::AppState;
use crate::app::paste::PasteChoice;
use rune::tok::type_;
use rune::{El, col, row, text};

/// Space kept between the chooser and the pasted content, and between it and the window's edge.
const GAP: f32 = 12.0;
const MARGIN: f32 = 8.0;

/// Where the chooser goes, given the pasted content's screen rectangle `[left, top, right,
/// bottom]`, the chooser's `[width, height]` and the window's size. It sits beside the content:
/// right of it, else left, else below, else above, the first that fits on screen without covering
/// it. When none fits it is pushed onto the screen, beside the content where it can be.
pub(super) fn place(content: [f32; 4], size: [f32; 2], window: [f32; 2]) -> [f32; 2] {
    let [left, top, right, bottom] = content;
    let [width, height] = size;
    let [w, h] = window;
    let fits = |x: f32, y: f32| {
        x >= MARGIN && y >= MARGIN && x + width <= w - MARGIN && y + height <= h - MARGIN
    };
    // Beside the content the chooser may slide up or down to stay on screen.
    let beside_y = top.clamp(MARGIN, (h - height - MARGIN).max(MARGIN));
    let candidates = [
        [right + GAP, beside_y],
        [left - GAP - width, beside_y],
        [left, bottom + GAP],
        [left, top - GAP - height],
    ];
    if let Some(at) = candidates.into_iter().find(|[x, y]| fits(*x, *y)) {
        return at;
    }
    // Nothing clear of the content: beside it on the right, pulled back onto the window.
    [(right + GAP).min(w - width - MARGIN).max(MARGIN), beside_y]
}

pub(super) fn paste_chooser(s: &AppState, w: f32, h: f32, p: &Palette) -> Option<El> {
    let choice: &PasteChoice = s.live_paste_choice()?;
    let width = 180.0_f32;
    let height = 44.0 + 36.0 * choice.alternatives().len() as f32;
    let content =
        match crate::geometry::content_bounds(&s.store.document, |e| choice.ids.contains(&e.id)) {
            Some([x0, y0, x1, y1]) => {
                let [l, t] = s.world_to_screen(x0, y0);
                let [r, b] = s.world_to_screen(x1, y1);
                [l, t, r, b]
            }
            None => {
                let [x, y] = s.world_to_screen(choice.at[0], choice.at[1]);
                [x, y, x, y]
            }
        };
    let [x, y] = place(content, [width, height], [w, h]);
    let current = PasteChoice::row_of(choice.chosen);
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

    const WINDOW: [f32; 2] = [1200.0, 800.0];
    const SIZE: [f32; 2] = [180.0, 152.0];

    fn overlaps(a: [f32; 4], x: f32, y: f32) -> bool {
        let b = [x, y, x + SIZE[0], y + SIZE[1]];
        a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
    }

    fn on_screen(at: [f32; 2]) -> bool {
        at[0] >= 0.0 && at[1] >= 0.0 && at[0] + SIZE[0] <= WINDOW[0] && at[1] + SIZE[1] <= WINDOW[1]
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
