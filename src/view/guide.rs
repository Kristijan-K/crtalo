//! The first-run welcome card and the guided-tour overlay.
//!
//! The tour is drawn over the window, never into the drawing. Its spotlights come from the
//! previous frame's real layout for keyed controls; the shade is four rectangles around the
//! target, so the target itself keeps taking clicks and the canvas stays usable.
use super::{Palette, button, centred, panel, small, title};
use crate::app::guide::Requirement;
use crate::app::{AppState, Modal};
use crate::shortcut_text::shortcut_label;
use rune::tok::type_;
use rune::{Color, Cx, El, el, row, text};

/// The welcome, shown once for a blank first start. It is a normal modal: a decision card with
/// a shade, not a tour step.
pub(super) fn welcome(_s: &AppState, w: f32, h: f32, p: &Palette) -> El {
    let width = 400.0_f32.min((w - 32.0).max(280.0));
    let features = row()
        .gap(6.0)
        .child(chip(p, "Sketch"))
        .child(chip(p, "Diagram"))
        .child(chip(p, "Annotate"));
    let card = panel(p)
        .key("guide-welcome")
        .w(width)
        .padding(22.0)
        .gap(10.0)
        .role("dialog")
        .label("Welcome to Crtalo")
        // A modal focus trap: Tab cycles the two answers and clicks cannot reach the chrome
        // behind the shade. Escape takes the same quiet way out as Start drawing.
        .modal(false, |s: &mut AppState| s.welcome_skip())
        .child(title(p, "Welcome to Crtalo"))
        .child(
            text("Sketch, diagram and annotate locally. Open several drawings and switch by number in the File bar.")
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
                    button(p, "Start drawing", false)
                        .key("guide-welcome-skip")
                        .label("Start drawing without the tour")
                        .on_press(|s: &mut AppState| s.welcome_skip()),
                )
                .child(
                    button(p, "Quick tour", true)
                        .key("guide-welcome-start")
                        .label("Take the quick guided tour")
                        .on_press(|s: &mut AppState| s.welcome_start()),
                ),
        );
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

/// A step's spotlight: the first laid-out target in preference order. Fallbacks only replace a
/// hidden or conditional primary control, so a sidebar, board bar or style panel never lights up
/// together with the launcher it replaces, and a far-away fallback never stretches the
/// spotlight across the whole window.
fn spotlight_rects(targets: &[&str], cx: &Cx<AppState>) -> Vec<[f32; 4]> {
    for key in targets {
        if let Some(rect) = cx.window_layout(key) {
            return vec![padded(rect, 5.0)];
        }
    }
    Vec::new()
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
    // The sidebar is optional. Follow it if the reader opens it, without changing
    // their workspace. Use the bar while a conditional control is still laying out.
    // The first pill can have scrolled out of the sliding strip. Point at the
    // real active pill, and use only visible drawer rows, never clipped content.
    let active = format!("image-pill-{}", s.active_image() + 1);
    let mut spotlights = match step.targets {
        ["image-pill-1"] => spotlight_rects(&[&active], cx),
        ["image-row-1", ..] | ["image-close-1", ..] => {
            let close = step.targets[0] == "image-close-1";
            let mut target = None;
            if s.images_open
                && h >= 500.
                && let Some([_, top, _, height]) = cx.window_layout("images-scroll")
            {
                let prefix = if close { "image-close" } else { "image-row" };
                target = (1..=s.image_count())
                    .map(|n| format!("{prefix}-{n}"))
                    .find(|key| {
                        cx.window_layout(key)
                            .is_some_and(|[_, y, _, rh]| y >= top && y + rh <= top + height)
                    });
            }
            let fallback = if close {
                active.as_str()
            } else {
                "images-toggle"
            };
            spotlight_rects(&[target.as_deref().unwrap_or(fallback)], cx)
        }
        _ => spotlight_rects(step.targets, cx),
    };
    if spotlights.is_empty() && step.targets.iter().any(|key| key.starts_with("image")) {
        spotlights = spotlight_rects(&["chrome-brand"], cx);
    }
    let bounds = union(&spotlights);

    // Every step dims and blurs the rest of the window the same way. Hands-on steps keep a bit
    // more of the drawing readable (a lighter shade and a gentler blur), but no shade takes
    // input, so the spotlighted control and the canvas below stay usable.
    let drawing = matches!(step.requirement, Requirement::Pen | Requirement::Mark);
    let shade = Color::BLACK.alpha(if drawing { 0.34 } else { 0.48 });
    let blur = if drawing { 2.0 } else { 4.0 };
    if let Some(b) = bounds {
        let right = (b[0] + b[2]).min(w);
        let bottom = (b[1] + b[3]).min(h);
        let top = b[1].max(0.0);
        let left = b[0].max(0.0);
        // All four strips are always drawn, so the target is a clear hole in an even shade.
        let shades = [
            ("guide-shade-top", 0.0, 0.0, w, top),
            ("guide-shade-left", 0.0, top, left, (bottom - top).max(0.0)),
            (
                "guide-shade-right",
                right,
                top,
                (w - right).max(0.0),
                (bottom - top).max(0.0),
            ),
            ("guide-shade-bottom", 0.0, bottom, w, (h - bottom).max(0.0)),
        ];
        for (key, x, y, sw, sh) in shades {
            root = root.child(
                el().key(key)
                    .absolute(x, y)
                    .size(sw.max(0.0), sh.max(0.0))
                    .fill(shade)
                    .backdrop_blur(blur),
            );
        }
        for (index, rect) in spotlights.iter().enumerate() {
            root = root.child(
                el().key(format!("guide-spotlight-{index}"))
                    .absolute(rect[0], rect[1])
                    .size(rect[2], rect[3])
                    .radius(10.0)
                    .border(2.5, p.accent)
                    .shadow(0.0, 14.0, p.accent.alpha(0.55)),
            );
        }
    }

    let card_width = 320.0_f32.min((w - 32.0).max(260.0));
    let last = tour.step + 1 == tour.len();
    let estimate = if tour.is_welcome() && last {
        252.0_f32
    } else {
        212.0_f32
    };
    let gap = 14.0;
    let (x, y) = match bounds {
        Some(b) => {
            // b is [x, y, w, h]. A target in the upper half gets the card below it and one in
            // the lower half gets it above, so the card never covers the spotlight; either way
            // it stays inside the window margins.
            let x = (b[0] + b[2] / 2.0 - card_width / 2.0)
                .clamp(16.0, (w - card_width - 16.0).max(16.0));
            let below = b[1] + b[3] + gap;
            let above = b[1] - estimate - gap;
            let prefer_below = b[1] + b[3] * 0.5 < h * 0.5;
            let y = if prefer_below {
                if below + estimate <= h - 16.0 {
                    below
                } else {
                    above
                }
            } else if above >= 16.0 {
                above
            } else {
                below
            };
            (x, y.clamp(16.0, (h - estimate - 16.0).max(16.0)))
        }
        None => (
            ((w - card_width) / 2.0).max(16.0),
            ((h - estimate) / 2.0).max(16.0),
        ),
    };

    let count = tour.len();
    let index = tour.step;
    let done = tour.is_done(index);

    let mut dots = row().gap(4.0).items_center();
    for i in tour.first..count {
        dots = dots.child(
            el().w(if i == index { 14.0 } else { 6.0 })
                .h(6.0)
                .radius(3.0)
                .fill(if i <= index { p.accent } else { p.wash }),
        );
    }
    let progress = row()
        .key("guide-progress")
        .gap(8.0)
        .items_center()
        .w_full()
        .child(small(
            p,
            format!("STEP {} OF {}", index + 1 - tour.first, count - tour.first),
        ))
        .child(el().grow(1.0))
        .child(dots);

    // A look-only step keeps the card quiet: no filler line at all.
    let hint = match step.requirement {
        Requirement::None => None,
        _ if done => Some(("✓ Nice — click Next.", p.accent)),
        _ => Some(("Try it, or press Next to continue.", p.muted)),
    };

    let mut back = button(p, "Back", false).key("guide-back");
    if index > tour.first {
        back = back.on_press(|s: &mut AppState| s.guide_back());
    } else {
        back = back.opacity(0.4).focusable(false);
    }

    let mut next = button(p, if last { "Done" } else { "Next →" }, true).key("guide-next");
    if s.guide_can_advance() {
        next = next.on_press(|s: &mut AppState| s.guide_next());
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

    let mut card = panel(p)
        .key("guide-card")
        .absolute(x, y)
        .w(card_width)
        .padding(16.0)
        .gap(8.0)
        .role("dialog")
        .label("Guided tour")
        .child(progress)
        .child(title(p, step.title))
        .child(
            text(shortcut_label(step.body).into_owned())
                .font(type_::BODY)
                .color(p.ink)
                .w_full()
                .wrap(),
        );
    if let Some((hint, color)) = hint {
        card = card.child(text(hint).font(type_::LABEL).color(color));
    }
    if tour.is_welcome() && last {
        // The tour ends with optional paths into setup and the library; Done and Skip stay
        // side by side with them, so AI and tutorials are never required.
        let optional = row()
            .key("guide-optional")
            .gap(8.0)
            .items_center()
            .w_full()
            .child(
                button(p, "Set up AI…", false)
                    .key("guide-setup")
                    .label("Set up AI and chat, optional")
                    .on_press(|s: &mut AppState| {
                        s.finish_tour();
                        s.open_setup_guide();
                    }),
            )
            .child(
                button(p, "Tutorials", false)
                    .key("guide-tutorials")
                    .label("Open the Tutorial library")
                    .on_press(|s: &mut AppState| {
                        s.finish_tour();
                        s.open_tutorial_library();
                    }),
            );
        card = card.child(optional);
    }
    root.child(card.child(actions))
}
