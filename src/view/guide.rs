//! The first-run welcome card and the guided-tour overlay.
//!
//! The tour is drawn over the window, never into the drawing. Its spotlights come from the
//! previous frame's real layout for keyed controls; the shade is four rectangles around the
//! target, so the target itself keeps taking clicks and the canvas stays usable.
use super::{Palette, button, centred, panel, small, title};
use crate::app::guide::{Requirement, STEPS};
use crate::app::{AppState, Modal};
use rune::tok::type_;
use rune::{Color, Cx, El, el, row, text};

/// The welcome, shown once for a blank first start. It is a normal modal: a decision card with
/// a shade, not a tour step.
pub(super) fn welcome(_s: &AppState, w: f32, h: f32, p: &Palette) -> El {
    let width = 470.0_f32.min((w - 32.0).max(280.0));
    let features = row()
        .gap(6.0)
        .child(chip(p, "Sketch"))
        .child(chip(p, "Diagram"))
        .child(chip(p, "Annotate"));
    let card = panel(p)
        .key("guide-welcome")
        .w(width)
        .padding(24.0)
        .gap(11.0)
        .role("dialog")
        .label("Welcome to OpenDraw")
        .child(small(p, "WELCOME"))
        .child(title(p, "Draw freely. Keep it local."))
        .child(
            text(
                "OpenDraw is a canvas for sketches, diagrams and wireframes. \
                 Every drawing is a file on this computer.",
            )
            .font(type_::BODY)
            .color(p.ink)
            .w_full()
            .wrap(),
        )
        .child(features)
        .child(
            row()
                .gap(8.0)
                .items_center()
                .child(
                    button(p, "Skip", false)
                        .key("guide-welcome-skip")
                        .label("Skip the welcome")
                        .on_press(|s: &mut AppState| s.welcome_skip()),
                )
                .child(
                    button(p, "Take the short tour", true)
                        .key("guide-welcome-start")
                        .label("Take the short guided tour")
                        .on_press(|s: &mut AppState| s.welcome_start()),
                ),
        )
        .child(small(p, "You can restart the tour from Help or Settings."));
    el().key("guide-welcome-shade")
        .absolute(0.0, 0.0)
        .size(w, h)
        .fill(Color::BLACK.alpha(0.30))
        .on_press(|_: &mut AppState| {})
        .child(centred(w, h, card))
}

fn chip(p: &Palette, label: &'static str) -> El {
    el().px(9.0)
        .py(4.0)
        .radius(999.0)
        .fill(p.wash)
        .child(small(p, label))
}

fn padded(rect: [f32; 4], by: f32) -> [f32; 4] {
    [
        rect[0] - by,
        rect[1] - by,
        rect[2] + by * 2.0,
        rect[3] + by * 2.0,
    ]
}

fn union(rects: &[[f32; 4]]) -> Option<[f32; 4]> {
    let first = *rects.first()?;
    Some(rects.iter().skip(1).fold(first, |mut acc, r| {
        let right = (acc[0] + acc[2]).max(r[0] + r[2]);
        let bottom = (acc[1] + acc[3]).max(r[1] + r[3]);
        acc[0] = acc[0].min(r[0]);
        acc[1] = acc[1].min(r[1]);
        acc[2] = right - acc[0];
        acc[3] = bottom - acc[1];
        acc
    }))
}

/// Draws the active tour above the chrome. Called by the window view; a modal dialog hides it
/// until the dialog closes, leaving the tour where it was.
pub(super) fn tour(
    mut root: El,
    s: &AppState,
    w: f32,
    h: f32,
    p: &Palette,
    cx: &Cx<AppState>,
) -> El {
    if s.modal != Modal::None {
        return root;
    }
    let Some(tour) = s.guide.tour.as_ref() else {
        return root;
    };
    let Some(step) = s.guide.current_step() else {
        return root;
    };
    let spotlights: Vec<[f32; 4]> = step
        .targets
        .iter()
        .filter_map(|key| cx.window_layout(key))
        .map(|rect| padded(rect, 5.0))
        .collect();
    let bounds = union(&spotlights);
    let available = !spotlights.is_empty();

    // Four passive shades leave the target uncovered. None of them takes input, so the real
    // button and the canvas underneath keep working exactly as they do without the tour.
    if let Some(b) = bounds {
        let right = (b[0] + b[2]).min(w);
        let bottom = (b[1] + b[3]).min(h);
        let shade = Color::BLACK.alpha(0.36);
        let top = b[1].max(0.0);
        let left = b[0].max(0.0);
        let mut shades = vec![
            ("guide-shade-top", 0.0, 0.0, w, top),
            ("guide-shade-bottom", 0.0, bottom, w, (h - bottom).max(0.0)),
            ("guide-shade-left", 0.0, top, left, (bottom - top).max(0.0)),
            (
                "guide-shade-right",
                right,
                top,
                (w - right).max(0.0),
                (bottom - top).max(0.0),
            ),
        ];
        for (key, x, y, sw, sh) in shades.drain(..) {
            root = root.child(
                el().key(key)
                    .absolute(x, y)
                    .size(sw.max(0.0), sh.max(0.0))
                    .fill(shade),
            );
        }
        for (index, rect) in spotlights.iter().enumerate() {
            root = root.child(
                el().key(format!("guide-spotlight-{index}"))
                    .absolute(rect[0], rect[1])
                    .size(rect[2], rect[3])
                    .radius(9.0)
                    .border(2.0, p.accent),
            );
        }
    }

    let card_width = 350.0_f32.min((w - 32.0).max(260.0));
    let estimate = 252.0_f32;
    let (x, y) = match bounds {
        Some(b) if b[3] + 14.0 + estimate <= h - 16.0 => (
            (b[0] + b[2] / 2.0 - card_width / 2.0).clamp(16.0, (w - card_width - 16.0).max(16.0)),
            b[3] + 14.0,
        ),
        Some(b) => (
            (b[0] + b[2] / 2.0 - card_width / 2.0).clamp(16.0, (w - card_width - 16.0).max(16.0)),
            (b[1] - estimate - 14.0).max(16.0),
        ),
        None => (
            ((w - card_width) / 2.0).max(16.0),
            ((h - estimate) / 2.0).max(16.0),
        ),
    };

    let count = STEPS.len();
    let index = tour.step;
    let last = index + 1 == count;
    let done = tour.is_done(index);
    let required = step.requirement != Requirement::None && available;
    let can_advance = s.guide_can_advance(available);

    let hint = if required && !done {
        "Try it with the highlighted control, then continue."
    } else if required {
        "Done — that is the whole idea."
    } else if step.requirement != Requirement::None && !available {
        "This control is hidden at this window size, so this step is optional."
    } else {
        "Have a look, then continue."
    };

    let mut back = button(p, "Back", false).key("guide-back");
    if index > 0 {
        back = back.on_press(|s: &mut AppState| s.guide_back());
    } else {
        back = back.opacity(0.4).focusable(false);
    }

    let mut next = button(p, if last { "Finish" } else { "Next →" }, true).key("guide-next");
    if can_advance {
        next = next.on_press(move |s: &mut AppState| s.guide_next(available));
    } else {
        next = next.opacity(0.45).focusable(false);
    }

    let actions = row()
        .gap(8.0)
        .items_center()
        .w_full()
        .child(
            button(p, "Skip tour", false)
                .key("guide-skip")
                .label("Skip the guided tour")
                .on_press(|s: &mut AppState| s.skip_tour()),
        )
        .child(el().grow(1.0))
        .child(back)
        .child(next);

    let card = panel(p)
        .key("guide-card")
        .absolute(x, y)
        .w(card_width)
        .padding(18.0)
        .gap(9.0)
        .role("dialog")
        .label("Guided tour")
        .child(small(p, format!("STEP {} OF {}", index + 1, count)))
        .child(title(p, step.title))
        .child(
            text(step.body)
                .font(type_::BODY)
                .color(p.ink)
                .w_full()
                .wrap(),
        )
        .child(if done {
            text(hint).font(type_::LABEL).color(p.accent)
        } else {
            text(hint).font(type_::LABEL).color(p.muted)
        })
        .child(actions);

    // After the last step there is nothing left to tour, so offer the optional next steps.
    let card = if last {
        card.child(
            row()
                .gap(8.0)
                .items_center()
                .w_full()
                .child(
                    button(p, "Set up AI and chat…", false)
                        .key("guide-setup")
                        .on_press(|s: &mut AppState| {
                            s.finish_tour();
                            s.open_setup_guide();
                        }),
                )
                .child(
                    button(p, "Open Settings", false)
                        .key("guide-settings")
                        .on_press(|s: &mut AppState| {
                            s.finish_tour();
                            s.open_settings();
                        }),
                ),
        )
    } else {
        card
    };

    root.child(card)
}
